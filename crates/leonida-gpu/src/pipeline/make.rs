//! Host pipelines are made by workers, beside the title, which keeps its
//! input: one an earlier run drew or dispatched with when the title creates
//! it, every other at its first draw or dispatch ([`starts_at_creation`],
//! [`ready`]). The pipelines
//! the title ever created (Mandy's book, `super::known`) are made before it, by the
//! first start (`leonida first-start`): the game finds their blobs, and
//! compiles only one the book never saw, which it learns for the next start. Translating a shader and
//! the host driver's compile take from milliseconds to seconds each, and
//! the title draws with any of its 84,000 pipelines with no word before:
//! made at the first draw, each held the title's thread for its making
//! (one run: 1,050 first uses in 19 minutes of driving, 809 made by
//! title threads).
//!
//! A draw or dispatch whose pipeline is still not made (a first run has no
//! list, and the title creates its second batch 23 s before its world)
//! asks for it ahead of the queue and waits ([`ready`]).
//!
//! By default, a graphics pipeline made before any draw asked for it is released as
//! soon as it is made ([`Pending::make`]): what its making leaves is its
//! cached blob on disk (`super::blobs`), compiled if the host had none or
//! refused the one it had, and the first draw with it makes it again from
//! that blob, in milliseconds, on the thread that asks ([`claim`]). Kept
//! alive, each of the 95,000 held its own cache of the driver's code and
//! its SPIR-V in the host's memory for the whole run (11.7 GB resident in
//! one run, the size of the blobs on disk), for the few thousand a
//! session draws with. Set `keep_graphics_pipelines = on` or
//! `LEONIDA_KEEP_GRAPHICS_PIPELINES=1` to retain those pipelines through first use.
//!
//! A compute pipeline is kept from its making on, as the title holds its
//! own: it creates each of its few thousand before its world. They are the
//! slowest to make again from a blob, a thread that dispatches with one not
//! made makes it itself, and a dispatch dropped meanwhile loses what later
//! passes and frames read ([`Pending::lasting`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::fallback::Standing;
use super::host::{GraphicsState, HostPipeline};
use super::worked::{Began, Worked};
use super::{Shader, admission};

/// What a host pipeline is made from, and the host pipeline once made.
pub(crate) struct Pending {
    shaders: Vec<Arc<Shader>>,
    pub(crate) graphics: Option<Arc<GraphicsState>>,
    queue_state: AtomicU8,
    /// The worker making it now, as its index plus one; 0 while no worker
    /// is ([`Queue::pop`] sets it, the worker clears it when done): whose
    /// priority a thread that waits for it raises ([`boost_maker`]).
    maker: AtomicU32,
    /// How long its last making took, and how much of that its thread was at work.
    worked: Worked,
    made: OnceLock<Option<HostPipeline>>,
    /// What identifies it across runs (shader containers and state).
    key: String,
    /// A compute one's place among those earlier runs asked for ([`super::entry`]).
    entry: Option<u32>,
    /// The frame a draw or dispatch first asked for it in ([`first_ask`]).
    asked: AtomicU64,
    /// It was made with nothing asking for it and released
    /// ([`Pending::make`]): the title's creation of it queues it no more
    /// ([`queue`]), the first draw or dispatch with it does.
    warmed: AtomicBool,
    /// Created by the title during its world's load (after its first batch
    /// was made, before the render phases): made and kept, since the world draws it
    /// within seconds ([`created`]).
    world: AtomicBool,
    /// Draws and dispatches dropped while it was being made: how many, the
    /// first and the last frame ([`note_dropped`]).
    #[cfg(feature = "diagnostics")]
    dropped: Mutex<Option<(u64, u64, u64)>>,
    /// A budgeted wait already dropped a draw or dispatch with this
    /// pipeline: never budget-drop it again (`ready` waits in full), so a
    /// one-time draw unknown to [`Pending::lasting`] can only be lost once
    /// per pipeline, not forever (#335).
    dropped_once: AtomicBool,
    /// Leonida: refused because `warm-bad.txt` lists it ([`Pending::make`]): its draws and
    /// dispatches are dropped for that ([`listed_out`]).
    listed: AtomicBool,
    /// The quad mask variant of this one's pipeline ([`Pending::quad_of`]),
    /// made with its graphics state.
    base: Option<Arc<Pending>>,
    /// Its draws dropped in play while it was being made ([`note_skipped`]): the frame of the first (`u64::MAX`:
    /// none) and of the last (0: none), when the first was (host ms), and whether a draw has had it since it was made
    /// ([`SKIP_NONE`], [`SKIP_WAITING`], [`SKIP_SHOWN`]).
    skips: Skips,
    /// Title threads waiting for it in [`until_made`] now: a worker that takes it is raised only then
    /// ([`boost_on_pop`]); a draw that went without it waits for nothing.
    waiters: AtomicU32,
    /// Queued at the title's creation in play and asked for by nothing yet ([`start_with`]): not counted for
    /// the watchdog's feeding ([`BACKLOG`]) nor kept by `LEONIDA_KEEP_GRAPHICS_PIPELINES` once made.
    backlog: AtomicBool,
    /// An earlier run (or this one) drew with it: queued ahead of the graphics pipelines none did ([`Queue::drawn`]).
    drawn: AtomicBool,
    /// Its draws have gone without it for [`STARVED_MS`] or more ([`starving`]): taken before every other
    /// ([`Queue::starved`]), its worker raised as for a thread that waits while among the oldest starved
    /// ([`starved_turn`], [`boost_on_pop`], [`boost_maker`]).
    starved: AtomicBool,
    /// Whether it draws once what the title then keeps ([`Pending::bakes`]), once asked.
    bakes: OnceLock<bool>,
}

/// [`Pending::skips`].
struct Skips {
    first: AtomicU64,
    last: AtomicU64,
    at_ms: AtomicU64,
    /// When it was made after a draw first went without it (host ms, [`note_made`]); 0: not made since.
    made_ms: AtomicU64,
    state: AtomicU8,
}

impl Skips {
    const fn new() -> Self {
        Self {
            first: AtomicU64::new(u64::MAX),
            // (Raised by each drop, `fetch_max`: from 0.)
            last: AtomicU64::new(0),
            at_ms: AtomicU64::new(0),
            made_ms: AtomicU64::new(0),
            state: AtomicU8::new(SKIP_NONE),
        }
    }
}

/// [`Skips::state`]: no draw of it was dropped; one was and none has had it since it was made; one has.
const SKIP_NONE: u8 = 0;
const SKIP_WAITING: u8 = 1;
const SKIP_SHOWN: u8 = 2;

// SAFETY: D3D12 objects are free-threaded; the graphics state (whose input
// elements point into its own names) is only read after creation.
unsafe impl Send for Pending {}
// SAFETY: as above.
unsafe impl Sync for Pending {}

impl Pending {
    pub(crate) fn new(shaders: Vec<Arc<Shader>>, graphics: Option<Arc<GraphicsState>>) -> Pending {
        let described = graphics.as_deref().map(GraphicsState::describe);
        Self::new_described(shaders, graphics, described.as_deref().unwrap_or(""))
    }

    pub(crate) fn new_described(
        shaders: Vec<Arc<Shader>>,
        graphics: Option<Arc<GraphicsState>>,
        described: &str,
    ) -> Pending {
        let key = key_of_described(shaders.iter().map(|s| (s.stage, s.hash.as_str())), described);
        let compute = matches!(shaders.as_slice(), [only] if only.stage == "compute");
        Pending {
            entry: if compute { super::entry::place(&key) } else { None },
            shaders,
            graphics,
            queue_state: AtomicU8::new(NOT_QUEUED),
            maker: AtomicU32::new(0),
            worked: Worked::new(),
            made: OnceLock::new(),
            key,
            asked: AtomicU64::new(u64::MAX),
            warmed: AtomicBool::new(false),
            world: AtomicBool::new(false),
            #[cfg(feature = "diagnostics")]
            dropped: Mutex::new(None),
            dropped_once: AtomicBool::new(false),
            listed: AtomicBool::new(false),
            base: None,
            skips: Skips::new(),
            waiters: AtomicU32::new(0),
            backlog: AtomicBool::new(false),
            drawn: AtomicBool::new(false),
            starved: AtomicBool::new(false),
            bakes: OnceLock::new(),
        }
    }

    /// What the quad mask variant of `base`'s host pipeline is made from
    /// (`super::quad_pipeline`): the same shaders and graphics state, and a key
    /// of its own.
    pub(crate) fn quad_of(base: &Arc<Pending>) -> Pending {
        Pending {
            entry: None,
            shaders: base.shaders.clone(),
            graphics: None,
            queue_state: AtomicU8::new(NOT_QUEUED),
            maker: AtomicU32::new(0),
            worked: Worked::new(),
            made: OnceLock::new(),
            key: quad_key(&base.key),
            asked: AtomicU64::new(u64::MAX),
            warmed: AtomicBool::new(false),
            world: AtomicBool::new(false),
            #[cfg(feature = "diagnostics")]
            dropped: Mutex::new(None),
            dropped_once: AtomicBool::new(false),
            listed: AtomicBool::new(false),
            base: Some(base.clone()),
            skips: Skips::new(),
            waiters: AtomicU32::new(0),
            backlog: AtomicBool::new(false),
            drawn: AtomicBool::new(false),
            starved: AtomicBool::new(false),
            bakes: OnceLock::new(),
        }
    }

    /// Its host pipeline, if it is made.
    #[cfg(test)]
    pub(super) fn made_now(&self) -> Option<&HostPipeline> {
        self.made.get()?.as_ref()
    }

    /// What identifies it across runs ([`key_of`]).
    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    /// Makes the host pipeline, and keeps it if it is a compute pipeline,
    /// if a draw has asked for it or if it cannot be made (which is kept
    /// as the answer); a graphics pipeline nothing has asked for is
    /// released, its blob on disk, and stands as not queued again. That
    /// choice is made under the queue's lock, where a first ask queues it
    /// ([`start`]): an ask before the choice is seen by it, and one after
    /// finds the pipeline not queued.
    pub(super) fn make(&self) {
        self.make_unwinding(|| self.make_once());
    }

    /// `make` run so that a panic in it (the translator's, the driver's
    /// wrapper's) ends this pipeline with no host pipeline, its waiters
    /// woken, instead of ending the worker thread with waiters left asleep
    /// on [`DONE`] and one worker fewer for the rest of the run.
    fn make_unwinding(&self, make: impl FnOnce()) {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(make)).is_ok() {
            return;
        }
        MAKE_PANICKED.fetch_add(1, Ordering::Relaxed);
        tracing::error!(pipeline = %self.key, shaders = ?self.shaders, "pipeline: making it panicked; it is not made");
        self.refuse();
    }

    fn make_once(&self) {
        if self.made.get().is_some() {
            return;
        }
        // Leonida (Mandy's `make_with`, `super::guard`): a pipeline `warm-bad.txt` lists (the driver's
        // compiler ended a precompile's process on it, `leonida warm`) is never made by the game, but as translated
        // where that was a replacement's doing and the precompile made it so (`super::fallback`).
        let mut translated = None;
        let listed = match super::guard::standing(&self.key, &self.shaders) {
            None | Some((Standing::Clear, _)) => None,
            Some((Standing::Translated { proven: true }, why)) => match super::refused::as_translated(&self.shaders) {
                Some((shaders, set)) => {
                    if !set.is_empty() {
                        tracing::warn!(
                            pipeline = %self.key,
                            "shader replacement given up on this PC: {set:?} runs as translated in this pipeline, its \
                             replacement ended the precompile's process ({why}; LEONIDA_SHADER_REPLACE_FALLBACK=0: left out)"
                        );
                    }
                    translated = Some(shaders);
                    None
                }
                None => Some(why),
            },
            Some((_, why)) => Some(why),
        };
        let shaders = translated.as_deref().unwrap_or(&self.shaders);
        if let Some(why) = listed {
            tracing::warn!(pipeline = %self.key, shaders = ?self.shaders, "{}", super::guard::not_made(&why));
            NOT_MADE_BAD.fetch_add(1, Ordering::Relaxed);
            self.listed.store(true, Ordering::Relaxed);
            self.refuse();
            return;
        }
        if let Some(why) = left_out(&self.shaders) {
            tracing::info!(pipeline = %self.key, reason = why, "pipeline: left out");
            self.refuse();
            return;
        }
        let host = || {
            // Leonida (Mandy's `Pending::make`): the misses met are this title pipeline's
            // (`super::library::making_title`), and a long making is noted (`slow-pipelines.txt`).
            let (began, work) = (Instant::now(), Began::now());
            let _running = super::compiler_guard::making();
            let made = super::apart::making_of(shaders, || super::library::making_title(&self.key, || match &self.base {
                None => HostPipeline::new(shaders, super::plain_raster::state(shaders, self.graphics.as_deref()).as_deref(), false),
                Some(base) => {
                    let made = HostPipeline::new(shaders, super::plain_raster::state(shaders, base.graphics.as_deref()).as_deref(), true);
                    if let Some(p) = &made {
                        tracing::debug!(shaders = ?self.shaders, pixel_stage_added = p.quad_stage, "quad mask variant: made");
                        #[cfg(feature = "diagnostics")]
                        crate::draw::quad_variant_made(p.quad_stage);
                    }
                    made
                }
            }));
            // The AMD driver's compiler faulted on it and was caught: listed, not made again.
            if super::compiler_guard::take_fault() {
                super::guard::note_faulted(&self.key);
            }
            // (A pipeline passed over makes nothing: no time to note.)
            if !super::library::naming() {
                super::library::note_time(&self.key, began.elapsed().as_millis() as u64);
            }
            self.worked.ended(&work);
            made
        };
        // A graphics pipeline nothing has asked for is made only for its
        // blob (released below), so not at all when its blob is there
        // already (`super::library::unless_kept`): at a start after the
        // first, the listed ones were all read and created from their blobs
        // and released again, 102,687 in 43 to 47 s (the menu's hold then)
        // (two runs: 17 GB of blobs read). A draw asking for it
        // since makes it now; one asking later finds it released.
        // In resident mode an existing blob must still become a live D3D12
        // object during warmup, including for a quad-mask variant. Graphics
        // pipelines that draws asked for in earlier runs (`early-pipelines.txt`)
        // are also kept resident unless opted out or Windows commit headroom is low.
        let compute = self.computes();
        let keep_drawn = !compute && keep_drawn_pipeline(&self.key);
        // A quad mask variant is kept once made, under the same commit
        // guard as the drawn ones: the runs learn a few hundred
        // (`super::known::learn`) and make them while the title is
        // held; released there, each was made again at its first draw, and
        // drawn whole with its base pipeline until then ([`ready`]), which
        // shows (dithered clouds flickering).
        let keep_quad = !compute && keeps_quad_variant(self.base.is_some(), DRAWN_COMMIT_LOW.load(Ordering::Relaxed));
        // One the title created during its world's load (`LEONIDA_KEEP_WORLD_LOAD`)
        // is made and kept too, as if a draw had asked for it, under the same
        // commit guard as the drawn ones and the quad mask variants.
        let world = !compute
            && kept_under_commit_guard(self.world.load(Ordering::Relaxed), DRAWN_COMMIT_LOW.load(Ordering::Relaxed));
        // `LEONIDA_KEEP_GRAPHICS_PIPELINES` keeps what the title's draws and loading ask for, not the in-play
        // backlog's creations nothing asked for yet ([`Pending::backlog`]): those are made for their blob.
        let keep_all = keep_graphics_pipelines() && !self.backlog.load(Ordering::Relaxed);
        let keep_resident = compute || keep_quad || keep_all || keep_drawn || world;
        let warming = self.needs_blob_only(keep_resident);
        let warmed = warm_or_make(
            // Leonida (Mandy's `make_with`): one made only for its blob is passed over when its blob is kept
            // (`super::library::unless_kept`).
            || if warming { super::library::unless_kept(host) } else { (host(), false) },
            || self.release_if_unasked(keep_resident),
            host,
        );
        // Passed over and released: only now is it not made.
        if warmed.is_none() {
            PASSED_OVER.fetch_add(1, Ordering::Relaxed);
        }
        let Some(made) = warmed else {
            let (lock, done) = &DONE;
            let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
            done.notify_all();
            return;
        };
        // Leonida (Mandy's `Pending::make`): made here and now in the game, one the title never created is learned
        // for the next precompile (`super::known::learn`; the book's own are not). On this base the game makes
        // only one kind the title never created: a quad mask variant (Mandy's masked twin), with its base's state.
        let (graphics, quad) = self.learned_as();
        if made.is_some()
            && super::known::learn_on()
            && super::known::learn(&self.key, &self.shaders, graphics, quad)
        {
            LEARNED.fetch_add(1, Ordering::Relaxed);
        }
        if made.is_none() || !self.release_if_unasked(keep_resident) {
            if world && made.is_some() {
                WORLD_LOAD_KEPT.fetch_add(1, Ordering::Relaxed);
            }
            let kept = if compute { &KEPT_COMPUTE } else { &KEPT_FOR_DRAWS };
            let prev = kept.fetch_add(u64::from(made.is_some()), Ordering::Relaxed);
            if (keep_drawn || keep_quad || world) && made.is_some() && (prev + 1).is_multiple_of(DRAWN_COMMIT_CHECK_STRIDE) {
                refresh_drawn_commit_guard();
            }
            let shown = made.is_some();
            let _ = self.made.set(made);
            if shown {
                note_made(&self.skips, crate::host::now_ms());
            }
        } else {
            RELEASED.fetch_add(1, Ordering::Relaxed);
            // (On an Intel card on Windows nothing the driver made goes while a submission runs, with the command
            // memory: `crate::list`.)
            if crate::arc::on_windows().is_some() {
                crate::host::retire(made);
            } else {
                super::apart::making_of(shaders, || super::apart::call(|| drop(made)));
            }
        }
        {
            let (lock, done) = &DONE;
            let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
            done.notify_all();
        }
        #[cfg(feature = "diagnostics")]
        if let Some((count, first, last)) = self.dropped.lock().unwrap_or_else(|e| e.into_inner()).take() {
            tracing::debug!(
                count,
                first,
                last,
                shaders = %self.named(),
                "pipeline: made after draws or dispatches with it were dropped while it was being made"
            );
        }
    }

    /// Leaves a disk-warmed pipeline available to be queued by its first
    /// draw. An ask racing the warmup observes this change under QUEUE.
    pub(super) fn release_if_unasked(&self, keep_resident: bool) -> bool {
        if keep_resident {
            return false;
        }
        let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        if self.asked.load(Ordering::Relaxed) != u64::MAX {
            return false;
        }
        self.warmed.store(true, Ordering::Relaxed);
        self.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
        true
    }

    pub(super) fn needs_blob_only(&self, keep_resident: bool) -> bool {
        !keep_resident && self.asked.load(Ordering::Relaxed) == u64::MAX
    }

    /// Ends it with no host pipeline, its waiters woken.
    fn refuse(&self) {
        let _ = self.made.set(None);
        let (lock, done) = &DONE;
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        done.notify_all();
    }

    /// Whether it is a compute pipeline.
    fn computes(&self) -> bool {
        matches!(self.shaders.as_slice(), [only] if only.stage == "compute")
    }

    /// The programs the host driver compiles for it, one key per shader
    /// ([`Queue::pop`]): the shared container's address (never freed), with
    /// the low bit set for a quad mask variant's pixel stage, a program of
    /// its own.
    fn stage_keys(&self) -> impl Iterator<Item = usize> + '_ {
        let quad = self.base.is_some();
        self.shaders
            .iter()
            .map(move |s| Arc::as_ptr(s) as usize | usize::from(quad && s.stage == "pixel"))
    }

    /// Leonida (this base): how the game learns it once made ([`Pending::make`], Mandy's `known::learn`): the state it
    /// was made with (a quad mask variant's is its base's, which it has none of its own) and whether it is a quad mask
    /// variant (Mandy's masked twin).
    fn learned_as(&self) -> (Option<&GraphicsState>, bool) {
        (self.base.as_ref().map_or(self.graphics.as_deref(), |base| base.graphics.as_deref()), self.base.is_some())
    }

    /// Whether what a draw or dispatch with it would have written can be
    /// lost for good when it is dropped ([`wait_lasting`]): a dispatch's
    /// results are read by later passes and frames, and the title's
    /// decoration bake draws its characters' skin once, while it loads.
    fn lasting(&self) -> bool {
        self.computes() || self.bakes()
    }

    /// Whether it draws something once that the title then keeps: a table listed by its hash
    /// ([`crate::draw::BAKE_PIXEL_SHADERS`]), or a character's tattoos, badges and dirt, whichever of
    /// the title's forms draws them ([`decorates`]).
    fn bakes(&self) -> bool {
        *self.bakes.get_or_init(|| {
            self.shaders.iter().any(|s| {
                crate::draw::BAKE_PIXEL_SHADERS.contains(&s.hash.as_str()) || s.stage == "pixel" && decorates(&s.container)
            })
        })
    }

    /// Its graphics state: its own, or its base's for a quad mask variant (which has none of its own).
    fn graphics_state(&self) -> Option<&GraphicsState> {
        self.learned_as().0
    }

    /// Whether a draw with it may go without it while the workers make it, in play ([`waits_in_full`]): a
    /// graphics pipeline whose loss does not last ([`Pending::lasting`]) that draws depth-tested geometry into
    /// colour targets ([`GraphicsState::is_depth_tested_geometry`]). Its draw is dropped for the frames until it
    /// is made, and the title draws it again in the next one. Not a quad mask variant when
    /// `LEONIDA_QUAD_VARIANT_WAIT=1` asks its draws to wait for it ([`quad_variant_waits`]).
    ///
    /// Adapted from skuza-oss/vodka v0.2.1 (`6ac2444`, GPL-3.0-or-later): `Pending::is_async_geometry`.
    fn is_async_geometry(&self) -> bool {
        async_geometry_of(
            self.lasting(),
            self.graphics_state().is_some_and(GraphicsState::is_depth_tested_geometry),
            self.base.is_some(),
            quad_variant_waits(),
        )
    }

    /// Its shaders with the title's names for them, from their containers
    /// (diagnostics).
    #[cfg(feature = "diagnostics")]
    fn named(&self) -> String {
        let named: Vec<String> = self
            .shaders
            .iter()
            .map(|s| format!("{} {} {}", s.stage, s.hash, entry_name(&s.container).unwrap_or("?")))
            .collect();
        named.join(", ")
    }
}

/// Whether `p` draws depth-tested geometry into colour targets it writes (its own state, or its base's for a
/// quad mask variant): what counts for the render size (`crate::draw`).
pub(crate) fn draws_geometry(p: &Pending) -> bool {
    p.graphics_state().is_some_and(GraphicsState::is_depth_tested_geometry)
}

/// Whether `p` tests each pixel's depth against what its target holds and the nearer wins, as geometry is drawn; not a
/// pass over the whole of it that takes every pixel.
pub(crate) fn nearer_wins(p: &Pending) -> bool {
    use windows::Win32::Graphics::Direct3D12::{D3D12_COMPARISON_FUNC_LESS, D3D12_COMPARISON_FUNC_LESS_EQUAL};
    p.graphics_state().is_some_and(|g| {
        g.depth.DepthEnable.as_bool() && matches!(g.depth.DepthFunc, D3D12_COMPARISON_FUNC_LESS | D3D12_COMPARISON_FUNC_LESS_EQUAL)
    })
}

/// [`nearer_wins`] the other way round: the farther pixel wins.
pub(crate) fn farther_wins(p: &Pending) -> bool {
    use windows::Win32::Graphics::Direct3D12::{D3D12_COMPARISON_FUNC_GREATER, D3D12_COMPARISON_FUNC_GREATER_EQUAL};
    p.graphics_state().is_some_and(|g| {
        g.depth.DepthEnable.as_bool()
            && matches!(g.depth.DepthFunc, D3D12_COMPARISON_FUNC_GREATER | D3D12_COMPARISON_FUNC_GREATER_EQUAL)
    })
}

/// Whether the pixel program in `container` draws decorations onto a character's skin or clothes, by the
/// name the title's compiler left in it: 322 of its programs are `PS_BakeDecorations_*` and 17
/// `PS_DecorationBlend_*`, over its two consoles, and which of them a player's characters need shows only
/// as they load. Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn decorates(container: &[u8]) -> bool {
    [&b"PS_BakeDecorations_"[..], b"PS_DecorationBlend_"]
        .into_iter()
        .any(|name| container.windows(name.len()).any(|w| w == name))
}

/// [`Pending::is_async_geometry`] of a pipeline whose loss lasts or not (`lasting`), that draws depth-tested
/// geometry or not (`geometry`), a quad mask variant or not (`quad`), with `LEONIDA_QUAD_VARIANT_WAIT=1` or
/// not (`quad_waits`).
fn async_geometry_of(lasting: bool, geometry: bool, quad: bool, quad_waits: bool) -> bool {
    !lasting && geometry && !(quad && quad_waits)
}

/// Here and not in `host.rs`: `host.rs` is one of the sources whose hash names the pipelines' blobs
/// (`super::precompile::naming`), and a change there would make the first start go over its list again.
impl GraphicsState {
    /// Whether it draws depth-tested geometry into colour targets: the depth test on, a depth format, and at
    /// least one render target it writes (a write mask not 0). A pass with no colour target written (a shadow
    /// map, the shadow cache's cascades, a depth prepass, with no target or with its targets masked) is not:
    /// dropped, a cached shadow would be kept without its casters. Neither are the full-screen passes, the
    /// post-processing and the interface, which draw without a depth test.
    ///
    /// Adapted from skuza-oss/vodka v0.2.1 (`6ac2444`, GPL-3.0-or-later): `GraphicsState::is_depth_tested_geometry`; the
    /// write mask is ours.
    pub(super) fn is_depth_tested_geometry(&self) -> bool {
        self.depth.DepthEnable.as_bool()
            && self.depth_format != windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN
            && self.writes_a_colour_target()
    }

    /// Whether one of its render targets is written: of the first `NumRenderTargets`, one with a write mask
    /// not 0 (the first one's for all of them without independent blending, as D3D12 reads it).
    fn writes_a_colour_target(&self) -> bool {
        let n = (self.targets.NumRenderTargets as usize).min(self.blend.RenderTarget.len());
        if self.blend.IndependentBlendEnable.as_bool() {
            self.blend.RenderTarget[..n].iter().any(|t| t.RenderTargetWriteMask != 0)
        } else {
            n > 0 && self.blend.RenderTarget[0].RenderTargetWriteMask != 0
        }
    }
}

/// What identifies a title pipeline across runs: its shaders, by stage and
/// container hash, and a preformatted `GraphicsState::describe()` string.
pub(crate) fn key_of_described<'a>(
    shaders: impl Iterator<Item = (&'a str, &'a str)>,
    described: &str,
) -> String {
    let mut key = blake3::Hasher::new();
    for (stage, hash) in shaders {
        key.update(stage.as_bytes());
        key.update(hash.as_bytes());
    }
    key.update(described.as_bytes());
    key.finalize().to_hex()[..32].to_owned()
}

/// What identifies a title pipeline across runs: its shaders, by stage and
/// container hash, and all its graphics state holds.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn key_of<'a>(shaders: impl Iterator<Item = (&'a str, &'a str)>, graphics: Option<&GraphicsState>) -> String {
    let described = graphics.map(GraphicsState::describe);
    key_of_described(shaders, described.as_deref().unwrap_or(""))
}

/// The title's name of a shader (`PS_<name>_<hash>_Wrapped`), as its
/// container holds it (diagnostics).
#[cfg(feature = "diagnostics")]
fn entry_name(container: &[u8]) -> Option<&str> {
    const END: &[u8] = b"_Wrapped";
    let end = container.windows(END.len()).position(|w| w == END)? + END.len();
    let start = container[..end]
        .iter()
        .rposition(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
        .map_or(0, |i| i + 1);
    std::str::from_utf8(&container[start..end]).ok()
}

/// A draw or dispatch with `p` was dropped while it was being made
/// (diagnostics): its first such drop is said at once, with the shaders'
/// names; how many there were, and in which frames, when it is made. (The
/// frame lines' counts of drops by reason cover one second in five.)
#[cfg(feature = "diagnostics")]
pub(crate) fn note_dropped(p: &Pending) {
    let frame = crate::frame::current();
    let mut dropped = p.dropped.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((count, _, last)) = dropped.as_mut() {
        *count += 1;
        *last = frame;
        return;
    }
    *dropped = Some((1, frame, frame));
    drop(dropped);
    tracing::debug!(
        frame,
        lasting = p.lasting(),
        shaders = %p.named(),
        "pipeline: a draw or dispatch dropped while it is being made (the first with this pipeline)"
    );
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

static KEEP_GRAPHICS_PIPELINES: OnceLock<bool> = OnceLock::new();

// The resident gameplay run reached about 65 GiB of process private commit.
// Warn about comparable workloads at startup without imposing a hard limit.
const STARTUP_COMMIT_HEADROOM_BYTES: u64 = 64 << 30;
const LOW_COMMIT_HEADROOM_BYTES: u64 = 8 << 30;
/// Stop retaining additional previously-drawn graphics pipelines once Windows
/// commit headroom drops below 4 GiB so 16-32 GiB PCs cannot OOM.
const DRAWN_LOW_COMMIT_HEADROOM_BYTES: u64 = 4 << 30;
/// Resume that retention once the headroom is back to 6 GiB or more: 2 GiB
/// above the floor, so a reading near it does not switch the pause on and
/// off every sample (upstream #2446).
const DRAWN_RESUME_COMMIT_HEADROOM_BYTES: u64 = 6 << 30;
const DRAWN_COMMIT_CHECK_STRIDE: u64 = 64;
const COMMIT_SAMPLE_INTERVAL: Duration = Duration::from_secs(30);

static DRAWN_COMMIT_LOW: AtomicBool = AtomicBool::new(false);
static DRAWN_COMMIT_WARNED: AtomicBool = AtomicBool::new(false);

fn parse_keep_drawn_pipelines(value: Option<&str>) -> bool {
    !value.is_some_and(|v| {
        matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no")
    })
}

fn keep_drawn_pipelines_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        parse_keep_drawn_pipelines(
            std::env::var("LEONIDA_KEEP_DRAWN_PIPELINES")
                .ok()
                .as_deref(),
        )
    })
}

fn drawn_commit_headroom_low(headroom_bytes: u64) -> bool {
    headroom_bytes < DRAWN_LOW_COMMIT_HEADROOM_BYTES
}

/// Whether the progress thread samples the system commit: for the
/// warnings of full graphics retention, for drawn-pipeline retention's
/// guard, and while the guard is paused whatever the settings (a quad mask
/// variant's worker pauses it with both off, and only a sample resumes it).
fn commit_sample_wanted(keep_graphics: bool, keep_drawn: bool, paused: bool) -> bool {
    keep_graphics || keep_drawn || paused
}

/// Whether the drawn-pipeline retention is paused after a reading of
/// `headroom_bytes`, given whether it was (`paused`): it pauses below the
/// floor, and resumes only from [`DRAWN_RESUME_COMMIT_HEADROOM_BYTES`] up.
/// A pause used to last the rest of the run, so one low reading (a browser
/// opening, or a page file Windows had not grown yet) stopped retention for
/// the whole session (upstream #2446).
fn drawn_commit_paused(paused: bool, headroom_bytes: u64) -> bool {
    match paused {
        true => headroom_bytes < DRAWN_RESUME_COMMIT_HEADROOM_BYTES,
        false => drawn_commit_headroom_low(headroom_bytes),
    }
}

/// Reads the system commit and pauses or resumes the drawn-pipeline and
/// quad mask variant retention ([`drawn_commit_paused`]).
fn refresh_drawn_commit_guard() {
    // One refresh at a time, the sample taken under the lock: two callers
    // (workers, the progress thread) could otherwise store readings of
    // different moments out of order, and an older one clear a newer pause.
    let _one = GUARD_REFRESH.lock().unwrap_or_else(|e| e.into_inner());
    let Some(commit) = SystemCommit::sample() else {
        return;
    };
    apply_drawn_commit_guard(&commit);
}

/// Serializes [`refresh_drawn_commit_guard`].
static GUARD_REFRESH: Mutex<()> = Mutex::new(());

/// The pause or resume [`drawn_commit_paused`] gives for `commit`, said in
/// the log when it changes. Called with [`GUARD_REFRESH`] held.
fn apply_drawn_commit_guard(commit: &SystemCommit) {
    let was = DRAWN_COMMIT_LOW.load(Ordering::Relaxed);
    let paused = drawn_commit_paused(was, commit.headroom());
    if paused == was {
        return;
    }
    DRAWN_COMMIT_LOW.store(paused, Ordering::Relaxed);
    if paused && !DRAWN_COMMIT_WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            used_mib = commit.used >> 20,
            limit_mib = commit.limit >> 20,
            page_file_can_grow_mib = commit.growable() >> 20,
            headroom_mib = commit.headroom() >> 20,
            floor_mib = DRAWN_LOW_COMMIT_HEADROOM_BYTES >> 20,
            resume_mib = DRAWN_RESUME_COMMIT_HEADROOM_BYTES >> 20,
            "pipelines: Windows commit headroom fell below 4 GiB; pausing drawn-pipeline and quad mask variant retention to avoid OOM until it is back to 6 GiB"
        );
    } else {
        tracing::info!(
            used_mib = commit.used >> 20,
            limit_mib = commit.limit >> 20,
            headroom_mib = commit.headroom() >> 20,
            "pipelines: drawn-pipeline and quad mask variant retention {}",
            if paused {
                "paused again (Windows commit headroom below 4 GiB)"
            } else {
                "resumed (Windows commit headroom back to 6 GiB or more)"
            }
        );
    }
}

/// Whether a draw or dispatch asked for `key` in an earlier run (or this one).
///
/// Leonida: Mandy's early list (`super::library::listed`, `early-pipelines.txt`) in place of beta's
/// `drawn-pipelines.txt`; its count is said when it is read ("title pipelines to start early").
fn drawn_before(key: &str) -> bool {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(refresh_drawn_commit_guard);
    super::library::listed(key)
}

/// The host pipeline [`Pending::make`] ends with for a pipeline, or `None`
/// if it was passed over for its blob and released ([`Pending::release_if_unasked`]).
///
/// `describe` makes it, loads it or passes it over for its blob
/// (`super::library::unless_kept`), returning what it made and whether it
/// passed it over. Passed over, it is released only if nothing asked for it
/// meanwhile: the warming decision was taken before (`Pending::needs_blob_only`),
/// and a draw that asked since then, under the queue's lock, makes `release`
/// refuse, so the pipeline is made here (`host`) rather than left unmade for a
/// draw waiting for it.
///
/// Leonida (this base): beta's warm manifest, which passed a pipeline over without describing it, went with
/// Mandy's blobs; only the path without it is left.
fn warm_or_make<T>(
    describe: impl FnOnce() -> (Option<T>, bool),
    release: impl FnOnce() -> bool,
    host: impl FnOnce() -> Option<T>,
) -> Option<Option<T>> {
    let (made, passed) = describe();
    if !passed {
        return Some(made);
    }
    if release() {
        return None;
    }
    Some(host())
}

/// Graphics pipelines made only for their blob and passed over, their blob kept
/// (`super::library::unless_kept`), and released: counted once released, so one
/// a draw asked for meanwhile, and that is made after all, is not counted.
///
/// Leonida (this base): beta's `blobs::PASSED_OVER`, here (Mandy's `make.rs` keeps its own count).
static PASSED_OVER: AtomicU64 = AtomicU64::new(0);

/// Pipelines learned in the game this run (`super::known::learn`): quad mask variants.
static LEARNED: AtomicU64 = AtomicU64::new(0);

/// Whether a quad mask variant is kept resident once made: yes, unless the
/// Windows commit headroom fell below the drawn-pipeline floor
/// ([`refresh_drawn_commit_guard`]), which pauses this retention as it does
/// the drawn pipelines'.
fn keeps_quad_variant(is_quad_variant: bool, commit_low: bool) -> bool {
    kept_under_commit_guard(is_quad_variant, commit_low)
}

/// Whether a pipeline `wanted` resident is kept: not while the Windows
/// commit headroom is below the drawn-pipeline floor
/// ([`refresh_drawn_commit_guard`]). The one guard of the quad mask variants
/// ([`keeps_quad_variant`]) and of the world's load (`LEONIDA_KEEP_WORLD_LOAD`,
/// [`world_load_may_mark`]).
fn kept_under_commit_guard(wanted: bool, commit_low: bool) -> bool {
    wanted && !commit_low
}

fn keep_drawn_pipeline(key: &str) -> bool {
    keep_drawn_pipelines_enabled() && !DRAWN_COMMIT_LOW.load(Ordering::Relaxed) && drawn_before(key)
}

/// Sets the startup policy before any host pipelines are created.
pub fn configure_graphics_pipeline_residency(keep: bool) {
    if KEEP_GRAPHICS_PIPELINES.set(keep).is_ok() {
        tracing::info!(keep_graphics_pipelines = keep, "pipelines: graphics pipeline residency");
        if keep {
            if let Some(commit) = SystemCommit::sample() {
                commit.report(STARTUP_COMMIT_HEADROOM_BYTES, "startup");
            } else {
                tracing::warn!("resident graphics pipelines: could not read Windows system commit");
            }
        }
    }
}

fn keep_graphics_pipelines() -> bool {
    KEEP_GRAPHICS_PIPELINES.get().copied().unwrap_or(false)
}

struct SystemCommit {
    used: u64,
    limit: u64,
    /// The commit limit the page files can grow to: the limit and what
    /// they can still grow ([`page_file_growth`]), read at one moment.
    /// Growth is counted only beyond [`PAGEFILE_DISK_RESERVE`] of free disk.
    /// Windows extends a page file below its maximum on demand, so part of
    /// it is commit the limit does not show yet (upstream #2446); and as a file
    /// grows, the limit takes what the growth gives up, so the sum stays
    /// what it was and an older reading of it holds against a fresh limit.
    ceiling: u64,
}

/// One page file: its size now, the most Windows may grow it to, and the
/// free space on its volume (all bytes).
#[derive(Clone, Copy, Debug)]
struct PageFile {
    size: u64,
    most: u64,
    volume_free: u64,
}

/// Free disk space on a page file's volume that its growth does not count
/// on: a nearly full disk is what makes a 16 GiB machine fail to commit, so
/// growth is counted only beyond this much free space.
const PAGEFILE_DISK_RESERVE: u64 = 8 << 30;

/// The growth of one volume's page files the commit guard counts: what they
/// may grow, never more than the volume's free space less
/// [`PAGEFILE_DISK_RESERVE`].
fn counted_growth(grows: u64, volume_free: u64) -> u64 {
    grows.min(volume_free.saturating_sub(PAGEFILE_DISK_RESERVE))
}

/// How much `files` can still grow: per file, its maximum less its size
/// now, as [`counted_growth`] allows on its volume (a volume shared by two
/// files is counted once).
fn growth_of(files: &[(PageFile, char)]) -> u64 {
    let mut per_volume: Vec<(char, u64, u64)> = Vec::new();
    for &(f, volume) in files {
        let grows = f.most.saturating_sub(f.size);
        match per_volume.iter_mut().find(|v| v.0 == volume) {
            Some(v) => v.1 = v.1.saturating_add(grows),
            None => per_volume.push((volume, grows, f.volume_free)),
        }
    }
    per_volume.iter().fold(0u64, |sum, &(_, grows, free)| {
        sum.saturating_add(counted_growth(grows, free))
    })
}

/// The drive letter of a page file named as the system names it
/// (`\??\C:\pagefile.sys`).
fn page_file_volume(name: &str) -> Option<char> {
    let path = name.strip_prefix("\\??\\").unwrap_or(name);
    let mut chars = path.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => {
            Some(letter.to_ascii_uppercase())
        }
        _ => None,
    }
}

/// [`SystemCommit::ceiling`], `limit` (read now) and [`page_file_growth`]
/// added, read at most once every [`COMMIT_SAMPLE_INTERVAL`]: the guard is
/// refreshed from pipeline workers every [`DRAWN_COMMIT_CHECK_STRIDE`]
/// pipelines kept, and the page files' query with a free-space query per
/// volume is not for every one of those. The sum, not the growth, is kept:
/// a page file that grows after the reading moves commit from the growth
/// to the limit, and a kept growth added to the fresh limit would count it
/// twice.
fn commit_ceiling_cached(limit: u64) -> u64 {
    static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    cached(&LAST, Instant::now(), COMMIT_SAMPLE_INTERVAL, || {
        limit.saturating_add(page_file_growth())
    })
}

/// The value in `cell` if it was read less than `every` before `now`, else
/// `read()`, kept with `now`. Readers that find it due at once wait on the
/// lock and take the one fresh reading.
fn cached<T: Copy>(
    cell: &Mutex<Option<(Instant, T)>>,
    now: Instant,
    every: Duration,
    read: impl FnOnce() -> T,
) -> T {
    let mut last = cell.lock().unwrap_or_else(|e| e.into_inner());
    match *last {
        Some((at, value)) if now.saturating_duration_since(at) < every => value,
        _ => {
            let value = read();
            *last = Some((now, value));
            value
        }
    }
}

/// How much the system's page files can still grow (`SystemPageFileInformationEx`:
/// each file's size now and maximum, a system-managed one's included),
/// capped by its volume's free space. 0 if it cannot be read: the reading
/// without it, the safe side.
fn page_file_growth() -> u64 {
    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *const u16,
    }
    #[repr(C)]
    struct PageFileInformationEx {
        next_entry_offset: u32,
        total_size: u32,
        total_in_use: u32,
        peak_usage: u32,
        page_file_name: UnicodeString,
        minimum_size: u32,
        maximum_size: u32,
    }
    const SYSTEM_PAGE_FILE_INFORMATION_EX: u32 = 144;
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(
            class: u32,
            info: *mut std::ffi::c_void,
            length: u32,
            returned: *mut u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            root: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
    // SAFETY: a plain query into a local.
    let page = unsafe {
        let mut info: SYSTEM_INFO = std::mem::zeroed();
        GetSystemInfo(&mut info);
        u64::from(info.dwPageSize)
    };
    /// `STATUS_INFO_LENGTH_MISMATCH`: the buffer is too small for the list.
    const LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
    // u64s keep the entries (pointers inside) aligned. 4 KiB holds about a
    // hundred files; a longer list is asked for again in a buffer its size.
    let mut buffer = vec![0u64; 512];
    let mut returned = 0u32;
    let mut status = 0;
    for _ in 0..3 {
        // SAFETY: the buffer and its byte length describe writable memory.
        status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PAGE_FILE_INFORMATION_EX,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                &mut returned,
            )
        };
        if status != LENGTH_MISMATCH {
            break;
        }
        let wanted = (returned as usize).div_ceil(8).max(buffer.len() * 2);
        buffer = vec![0u64; wanted];
    }
    if status < 0 || returned == 0 || page == 0 {
        tracing::debug!(
            status = format_args!("{status:#x}"),
            returned,
            "pipelines: the page files' sizes are not read; the commit guard counts no growth"
        );
        return 0;
    }
    let bytes = (returned as usize).min(buffer.len() * 8);
    let base = buffer.as_ptr().cast::<u8>();
    let mut files = Vec::new();
    let entries = entry_offsets(bytes, size_of::<PageFileInformationEx>(), |at| {
        // SAFETY: inside the buffer: `entry_offsets` asks only where a whole
        // entry fits; its first field, 8-aligned.
        unsafe { base.add(at).cast::<u32>().read() }
    });
    for at in entries {
        // SAFETY: an entry the system wrote inside the buffer, 8-aligned.
        let entry = unsafe { &*base.add(at).cast::<PageFileInformationEx>() };
        // SAFETY: the name the system points the entry at, `length` bytes.
        let Some(name) = (unsafe {
            wide_name(entry.page_file_name.buffer, usize::from(entry.page_file_name.length))
        }) else {
            continue;
        };
        if let Some(volume) = page_file_volume(&name) {
            let root: Vec<u16> = format!("{volume}:\\").encode_utf16().chain([0]).collect();
            let mut free = 0u64;
            // SAFETY: a NUL-terminated root and a local to write.
            let known = unsafe {
                GetDiskFreeSpaceExW(
                    root.as_ptr(),
                    &mut free,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            } != 0;
            let file = PageFile {
                size: u64::from(entry.total_size) * page,
                most: u64::from(entry.maximum_size) * page,
                volume_free: if known { free } else { 0 },
            };
            files.push((file, volume));
        } else if !UNNAMED_SAID.swap(true, Ordering::Relaxed) {
            // The system names page files `\??\X:\...`; one named another
            // way (a volume device path) has its growth not counted.
            tracing::debug!(name = %name, "pipelines: a page file named without a drive letter; its growth is not counted");
        }
    }
    growth_of(&files)
}

static UNNAMED_SAID: AtomicBool = AtomicBool::new(false);

/// The UTF-16 name at `buffer`, `bytes` long; `None` for a null pointer or an
/// empty name (a slice from a null pointer is undefined behaviour).
///
/// # Safety
/// A non-null `buffer` must point at `bytes` readable bytes.
unsafe fn wide_name(buffer: *const u16, bytes: usize) -> Option<String> {
    if buffer.is_null() || bytes < 2 {
        return None;
    }
    // SAFETY: non-null, and readable for `bytes` by the caller's contract.
    Some(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(buffer, bytes / 2) }))
}

/// Where the entries of a list the system wrote lie: `bytes` long, entries
/// of `entry` bytes, each giving (`next`, from its place) how far on the
/// next one begins (0: the last). Only entries that fit whole are given;
/// an offset that would not move past the entry (a loop or an overlap)
/// ends the walk.
fn entry_offsets(bytes: usize, entry: usize, next: impl Fn(usize) -> u32) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at.checked_add(entry).is_some_and(|end| end <= bytes) {
        out.push(at);
        let step = next(at) as usize;
        if step < entry {
            break;
        }
        at += step;
    }
    out
}

/// What the page files can still grow by, in bytes ([`SystemCommit::growable`]); 0 where it cannot be read.
pub(crate) fn page_files_may_grow() -> u64 {
    SystemCommit::sample().map_or(0, |commit| commit.growable())
}

impl SystemCommit {
    fn sample() -> Option<Self> {
        let (used, limit) = crate::host::system_commit()?;
        Some(Self {
            used,
            limit,
            ceiling: commit_ceiling_cached(limit),
        })
    }

    /// What the page files can still grow by, as of [`Self::ceiling`].
    fn growable(&self) -> u64 {
        self.ceiling.saturating_sub(self.limit)
    }

    /// The commit still to be had: up to the limit the page files can grow
    /// to (Windows grows them as commit nears the limit); never less than
    /// up to the limit now.
    fn headroom(&self) -> u64 {
        self.ceiling.max(self.limit).saturating_sub(self.used)
    }

    fn report(&self, threshold: u64, phase: &str) {
        let used_mib = self.used >> 20;
        let limit_mib = self.limit >> 20;
        let page_file_can_grow_mib = self.growable() >> 20;
        let headroom_mib = self.headroom() >> 20;
        if self.headroom() < threshold {
            tracing::warn!(
                phase,
                used_mib,
                limit_mib,
                page_file_can_grow_mib,
                headroom_mib,
                warning_below_mib = threshold >> 20,
                "resident graphics pipelines: Windows commit headroom is low. Close other apps, check the Windows page file, or disable pipeline retention and restart."
            );
        } else {
            tracing::info!(
                phase,
                used_mib,
                limit_mib,
                page_file_can_grow_mib,
                headroom_mib,
                "resident graphics pipelines: Windows system commit"
            );
        }
    }
}

/// Graphics pipelines kept for draws, including those retained at warmup, compute
/// pipelines (all kept), and the graphics pipelines released as soon as
/// made because nothing had asked ([`Pending::make`]).
static KEPT_FOR_DRAWS: AtomicU64 = AtomicU64::new(0);
static KEPT_COMPUTE: AtomicU64 = AtomicU64::new(0);
static RELEASED: AtomicU64 = AtomicU64::new(0);

/// Signalled whenever a worker has made a pipeline.
static DONE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// Waiting allowed per title frame, over all threads.
const WAIT_BUDGET: Duration = Duration::from_millis(500);

/// Pipelines queued and not made yet.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Pipelines queued and not made yet (for the frame line).
pub(crate) fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// The host pipeline if it is made (or is made within the frame's budget);
/// queues it on first use. Never drops a draw of depth-tested geometry for want of it ([`ready_for`]).
pub(crate) fn ready(p: &Arc<Pending>) -> Option<&HostPipeline> {
    ready_for(p, || false)
}

/// [`ready`] for a draw that may go without its pipeline while it is made (`may_skip`, asked only then: its
/// depth target is at the render size, `crate::draw`): in play, one of depth-tested geometry not made yet is
/// not waited for ([`waits_in_full`]).
pub(crate) fn ready_for(p: &Arc<Pending>, may_skip: impl FnOnce() -> bool) -> Option<&HostPipeline> {
    let frame = crate::frame::current();
    if p.skips.state.load(Ordering::Acquire) == SKIP_WAITING && p.made.get().is_some() {
        note_shown(p, frame);
    }
    let first = p.asked.load(Ordering::Relaxed) == u64::MAX
        && p.asked.compare_exchange(u64::MAX, frame, Ordering::Relaxed, Ordering::Relaxed).is_ok();
    if first {
        // (For the report on a lost card, where the card marks the lists: the name its host pipeline gets.)
        crate::stoodin::first_asked(frame, || format!("{:?}", p.shaders));
        crate::shells::asked_for(frame, p.shaders.iter().map(|s| s.hash.as_str()));
        // The next start makes it at its creation ([`starts_at_creation`]), a graphics one kept resident once
        // made ([`drawn_before`]). Leonida: Mandy's early list (`super::library::note_used`), which notes
        // dispatches too. A quad mask variant made here is learned for the next precompile ([`Pending::make`]).
        let _ = super::library::note_used(&p.key);
        if p.computes() {
            super::entry::asked(&p.key);
        }
    }
    if p.made.get().is_none() {
        // (What indirect calls recorded meanwhile read may not be written.)
        let _waits = (p.computes() && super::writes_buffers(&p.shaders)).then(crate::unwritten::waits);
        start(p, REQUESTED);
        match budgeted_wait(
            p.lasting(),
            p.base.is_some(),
            p.dropped_once.load(Ordering::Relaxed),
            pipeline_wait_budget(),
            quad_variant_waits(),
        ) {
            BudgetedWait::SkipQuadVariant => {
                // `quad_mask` variant: `draw::State::quad_pipeline` seamlessly falls
                // back to the already-compiled `base` pipeline while workers compile
                // this variant in the background. Spend 0 ms of the frame's wait
                // budget so normal pipelines keep the full budget.
            }
            BudgetedWait::Wait(budget) => {
                wait_budgeted(p, frame, budget);
                if p.made.get().is_none() {
                    // This pipeline has now lost a draw to the budget once;
                    // the next ask waits in full (below), so an unknown
                    // one-time draw can only be lost once, never forever.
                    p.dropped_once.store(true, Ordering::Relaxed);
                }
            }
            BudgetedWait::DefaultPath => {
                if waits_for_all() {
                    if !may_go_without(p, may_skip) {
                        wait_for(p, frame);
                    } else {
                        // Among the asked for (`start` above), which any worker takes, in play too
                        // (`works_now`): no wait, the draw is dropped (`crate::draw` counts it) and asks again
                        // in the next frame, until a worker has made it.
                        // Missing for [`STARVED_MS`]: taken before every other, and (among the oldest
                        // `in_game_worker_cap` of them) its worker raised as for a wait: normal priority, every
                        // processor, whether it took it as asked for or as the backlog's.
                        on_skip(p, frame, crate::host::now_ms(), &QUEUE, &STARVED_ORDER, in_game_worker_cap(), boost_maker);
                    }
                } else {
                    wait(p, frame);
                    if p.made.get().is_none() && p.lasting() && p.asked.load(Ordering::Relaxed) == frame {
                        wait_lasting(p, frame);
                    }
                }
            }
        }
    }
    if first {
        super::vignette::first_draw(&p.shaders);
    }
    p.made.get()?.as_ref()
}

/// Whether a draw or dispatch whose pipeline is not made yet waits for it in full ([`wait_for`], where the
/// title's watchdog is fed). Not a draw at the render size ([`ready_for`]) with a pipeline of depth-tested
/// geometry (`async_geometry`, [`Pending::is_async_geometry`]) in play (`in_play`, [`in_play`]): made on the
/// waiting thread, each held the whole frame (300 to 1,500 ms, up to 25 s for one frame, at a new area's first
/// sight), and its draw dropped for a frame or two shows as an object that comes in late. The shadow passes,
/// the full-screen ones, compute, what lasts and what draws into a target of another size (a reflection
/// probe, an impostor's tile, a portrait) still wait. `LEONIDA_WAIT_PIPELINES=1` (`wait_all`) waits for every
/// one, as before. The first start and the loadings (no tick of the game in play) are not in play: unchanged.
fn waits_in_full(async_geometry: bool, in_play: bool, wait_all: bool) -> bool {
    !(async_geometry && in_play) || wait_all
}

/// Whether a draw goes without its pipeline not made yet ([`ready_for`]): not [`waits_in_full`], and the
/// draw is at the render size (`may_skip`, which looks at its targets: asked last, only then).
fn skips_draw(async_geometry: bool, in_play: bool, wait_all: bool, may_skip: impl FnOnce() -> bool) -> bool {
    !waits_in_full(async_geometry, in_play, wait_all) && may_skip()
}

/// The depth targets' sizes the draws of geometry were recorded with, sampled (`crate::draw`,
/// [`note_draw_extent`]): each size (`width << 32 | height`) and its draws since the window began, and the
/// size the window before had most.
struct ExtentVotes {
    began: Option<Instant>,
    votes: Vec<(u64, u32)>,
    before: u64,
}

impl ExtentVotes {
    const fn new() -> Self {
        Self { began: None, votes: Vec::new(), before: 0 }
    }

    /// Counts a draw at size `extent` at `now`. At the end of a window, the size with most draws if the window
    /// before had it most too (two windows agree: a window of the shadow cascades' atlas, or of the menu
    /// before play, does not move the render size); `None` otherwise.
    fn vote(&mut self, extent: u64, now: Instant) -> Option<u64> {
        let began = *self.began.get_or_insert(now);
        if let Some(at) = self.votes.iter().position(|(e, _)| *e == extent) {
            self.votes[at].1 = self.votes[at].1.saturating_add(1);
        } else if self.votes.len() < EXTENT_SIZES {
            self.votes.push((extent, 1));
        }
        if now.duration_since(began) < EXTENT_WINDOW {
            return None;
        }
        let most = most_voted(&self.votes);
        let agreed = most != 0 && most == self.before;
        self.before = most;
        self.votes.clear();
        self.began = Some(now);
        agreed.then_some(most)
    }

    /// Forgets the window's counts: play begins ([`entered_play`]). The size the last windows agreed on stays
    /// ([`RENDER_EXTENT`]), and so does the last winner: a loading does not change the render size.
    fn reset_window(&mut self) {
        self.began = None;
        self.votes.clear();
    }
}

static EXTENT_VOTES: Mutex<ExtentVotes> = Mutex::new(ExtentVotes::new());

/// The render size: the depth target size most draws of geometry in play use, two windows in agreement
/// ([`ExtentVotes::vote`]), and a plausible one for the output ([`plausible_render_size`]); 0 before. Kept
/// from one stretch of play to the next. Written under [`EXTENT_VOTES`]' lock. The world's passes draw at it; a
/// reflection probe, an impostor's tile or a portrait at a size of its own.
static RENDER_EXTENT: AtomicU64 = AtomicU64::new(0);

/// How long a window of [`ExtentVotes`] lasts, and the most sizes it counts.
const EXTENT_WINDOW: Duration = Duration::from_secs(2);
const EXTENT_SIZES: usize = 16;

/// A draw of depth-tested geometry into colour targets, its viewport over its whole depth target, was
/// recorded with a depth target of size `extent` (`width << 32 | height`; 0: none), one in every few
/// (`crate::draw`): counted for the render size ([`RENDER_EXTENT`]) in play only (not the menu's, nor a
/// loading's). Its first 16 changes are said.
pub(crate) fn note_draw_extent(extent: u64) {
    if extent == 0 || !in_play() {
        return;
    }
    WORLD_DRAWN_MS.store(crate::host::now_ms().max(1), Ordering::Relaxed);
    let mut votes = EXTENT_VOTES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(most) = votes.vote(extent, Instant::now()) else { return };
    if !plausible_render_size(most, crate::host::output_size()) {
        return;
    }
    if RENDER_EXTENT.swap(most, Ordering::Relaxed) != most {
        drop(votes);
        static SAID: AtomicU64 = AtomicU64::new(0);
        if SAID.fetch_add(1, Ordering::Relaxed) < 16 {
            tracing::info!(
                width = most >> 32,
                height = most & 0xffff_ffff,
                "pipelines: the render size (the depth target most draws of geometry in play use, two windows of \
                 2 s in agreement): geometry drawn at it may go without its pipeline while it is made in play"
            );
        }
    }
}

/// Whether `extent` (`width << 32 | height`) may be the render size for an output of size `output` (0: not
/// known, any): its sides' ratio within 5 % of the output's, and each side a third of the output's at least
/// (a little under, for the title's grid). A run of square captures (a probe's faces, a portrait) winning two
/// windows is not taken for it.
fn plausible_render_size(extent: u64, output: u64) -> bool {
    let side = |v: u64| ((v >> 32) as f64, (v & 0xffff_ffff) as f64);
    let ((w, h), (ow, oh)) = (side(extent), side(output));
    if output == 0 || ow == 0.0 || oh == 0.0 {
        return true;
    }
    if w == 0.0 || h == 0.0 {
        return false;
    }
    ((w / h) / (ow / oh) - 1.0).abs() <= 0.05 && w >= ow / 3.0 * 0.97 && h >= oh / 3.0 * 0.97
}

/// Whether a draw counts for the render size ([`note_draw_extent`]): its pipeline draws depth-tested geometry
/// into colour targets (`geometry`: not a depth-only pass, a shadow map or the cascades' atlas) and its
/// viewport covers its depth target (`full_view`: not a tile of an atlas).
pub(crate) fn votes_for_render_size(geometry: bool, full_view: bool) -> bool {
    geometry && full_view
}

/// Whether a viewport at `x`, `y` of `width` x `height` covers a target of size `extent` (`width << 32 |
/// height`): from its corner, nine tenths of each side at least (a render size on the title's grid is a few
/// lines past its viewport: 1088 lines for 1080).
pub(crate) fn covers_target(x: f32, y: f32, width: f32, height: f32, extent: u64) -> bool {
    let (w, h) = ((extent >> 32) as f32, (extent & 0xffff_ffff) as f32);
    extent != 0 && x <= 0.0 && y <= 0.0 && width >= w * 0.9 && height >= h * 0.9
}

/// The size with the most draws of `votes` (the first of those with as many); 0 for none.
fn most_voted(votes: &[(u64, u32)]) -> u64 {
    votes.iter().fold((0u64, 0u32), |best, &(e, n)| if n > best.1 { (e, n) } else { best }).0
}

/// Whether a draw with a depth target of size `extent` draws at the render size ([`RENDER_EXTENT`]): never
/// while it is not known.
pub(crate) fn at_render_extent(extent: u64) -> bool {
    extent_matches(extent, RENDER_EXTENT.load(Ordering::Relaxed))
}

/// [`at_render_extent`] against the render size `render`.
fn extent_matches(extent: u64, render: u64) -> bool {
    render != 0 && extent == render
}

/// When the title's last tick in play began (host ms, [`ingame_tick`]); 0 before the first.
static LAST_TICK_MS: AtomicU64 = AtomicU64::new(0);

/// Title threads in a full wait ([`wait_for`]) counted for play ([`InPlayWait`]), and when the last of them
/// ended (host ms): play lasts while one waits, however long, and [`IN_PLAY_WITHIN_MS`] after the last ended,
/// so that waits one after the other on a held frame keep it ([`in_play`]).
static IN_PLAY_WAITS: AtomicU64 = AtomicU64::new(0);
static IN_PLAY_WAIT_ENDED_MS: AtomicU64 = AtomicU64::new(0);

/// When the last draw that counts for the render size was recorded ([`note_draw_extent`], host ms); 0: none
/// yet. The title's main menu and its loading screens tick too, and draw none.
static WORLD_DRAWN_MS: AtomicU64 = AtomicU64::new(0);
const WORLD_WITHIN_MS: u64 = 2_000;

/// Since when title threads stand in full waits without a break ([`wait_for`], host ms); 0: none does.
static STANDS_SINCE_MS: AtomicU64 = AtomicU64::new(0);
/// The frame is held once they have for so long: a pipeline from its blob takes a few ms.
const STANDS_PAST_MS: u64 = 150;

/// Whether the workers hold back for the title now ([`works_now`]): it is in play, draws its world, and no
/// frame of it stands for a pipeline. In the menu and in a loading screen the processor is idle and nothing on
/// the screen would miss it, and a frame that stands for one pipeline will ask for others that are queued: on
/// 12 logical processors two workers made one pipeline a second there, with 4,142 queued, and the first frame of
/// the world then stood 22 s for four of them, one after the other, beside four workers that did nothing.
fn holds_back() -> bool {
    let of = |at: &AtomicU64| at.load(Ordering::Relaxed);
    in_play() && holds_back_at(of(&WORLD_DRAWN_MS), of(&STANDS_SINCE_MS), crate::host::now_ms())
}

/// [`holds_back`] in play, with the world last drawn at `drawn` and title threads standing since `stands`
/// (host ms, 0: never, none), at `now`.
fn holds_back_at(drawn: u64, stands: u64, now: u64) -> bool {
    let drawing = drawn != 0 && now.saturating_sub(drawn) < WORLD_WITHIN_MS;
    drawing && !stands_at(stands, now)
}

fn stands_at(since: u64, now: u64) -> bool {
    since != 0 && now.saturating_sub(since) >= STANDS_PAST_MS
}

/// How long after its last tick in play, or the end of a full wait counted for play, the title still counts
/// as in play: a loading screen, which does not tick, ends it. A loading that begins right after a tick is
/// taken for play for as long: no detour tells its start (the title's table has none for it). Full waits keep
/// play for longer ([`in_play`]): one counted for play holds it however long it lasts, and the ends of waits
/// one after the other carry it on until [`IN_PLAY_WAITS_AT_MOST_MS`] (30 s) after the last tick, then these
/// 1.5 s; so a loading whose first wait began within 1.5 s of a tick can be taken for play for that long
/// (said past [`HELD_SAID_PAST_MS`], [`held_without_tick`]).
const IN_PLAY_WITHIN_MS: u64 = 1_500;

/// The longest after its last tick that the ends of waits keep the title in play ([`in_play_since`]): waits
/// one after the other in a loading cannot keep it so for longer.
const IN_PLAY_WAITS_AT_MOST_MS: u64 = 30_000;

/// The title's update thread begins a tick of the game in play (`frame_game_state_ingame_tick_q`, whose
/// detour calls this): the loading screens (the world's load, a respawn, a fast travel, a save's load) do not
/// come through it. After a stretch without ticks or waits in play, play begins again ([`entered_play`]).
pub(crate) fn ingame_tick() {
    let now = crate::host::now_ms().max(1);
    let ended = IN_PLAY_WAIT_ENDED_MS.load(Ordering::Relaxed);
    let last = LAST_TICK_MS.swap(now, Ordering::Relaxed);
    if IN_PLAY_WAITS.load(Ordering::Relaxed) == 0 && !in_play_at(in_play_since(last, ended), now) {
        entered_play(last, now);
    }
}

/// Play begins at `now` (host ms), the last tick before at `last` (0: none): the render size's window counts
/// anew (the size agreed on stays, [`ExtentVotes::reset_window`]), and the first 64 are said.
fn entered_play(last: u64, now: u64) {
    EXTENT_VOTES.lock().unwrap_or_else(|e| e.into_inner()).reset_window();
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Ordering::Relaxed) < 64 {
        tracing::info!(
            frame = crate::frame::current(),
            without_ticks_ms = if last == 0 { None } else { Some(now.saturating_sub(last)) },
            being_made = waiting(),
            "{}",
            entered_play_said(wait_pipelines())
        );
    }
}

/// [`entered_play`]'s words, with `LEONIDA_WAIT_PIPELINES=1` (`wait`) or without: the draws go without
/// their pipeline only without it ([`skips_draw`]).
fn entered_play_said(wait: bool) -> &'static str {
    if wait {
        "pipelines: in play (the game ticks): geometry draws wait for a pipeline being made \
         (LEONIDA_WAIT_PIPELINES=1), at most the in-game workers make the pipelines not asked for, below normal \
         priority; until it stops ticking (a loading): every worker, normal priority"
    } else {
        "pipelines: in play (the game ticks): geometry draws at the render size go without a pipeline being \
         made, at most the in-game workers make the pipelines not asked for, below normal priority; until it \
         stops ticking (a loading): every draw waits, every worker, normal priority"
    }
}

/// How long without a tick full waits may keep the title in play before it is said ([`held_without_tick`]).
const HELD_SAID_PAST_MS: u64 = 5_000;

/// How long full waits counted for play have kept the title in play without a tick, at `now` with the last
/// tick at `last` (host ms), if past [`HELD_SAID_PAST_MS`]: a loading taken for play, or a frame held that
/// long by pipelines being made. `None` under it, or before the first tick.
fn held_without_tick(last: u64, now: u64) -> Option<u64> {
    let held = now.saturating_sub(last);
    (last != 0 && held > HELD_SAID_PAST_MS).then_some(held)
}

/// Whether a stretch without ticks since the tick at `last` is said: once a stretch (`said` keeps the last
/// tick said for), and 32 stretches a run at most (`count`).
fn held_is_said(said: &AtomicU64, count: &AtomicU64, last: u64) -> bool {
    said.swap(last, Ordering::Relaxed) != last && count.fetch_add(1, Ordering::Relaxed) < 32
}

/// A full wait counted for play ends at `now` (host ms): if waits have kept the title in play for more than
/// [`HELD_SAID_PAST_MS`] since its last tick, it is said, once a stretch.
fn note_held(now: u64) {
    static SAID_FOR: AtomicU64 = AtomicU64::new(0);
    static SAID: AtomicU64 = AtomicU64::new(0);
    let last = LAST_TICK_MS.load(Ordering::Relaxed);
    let Some(held) = held_without_tick(last, now) else { return };
    if held_is_said(&SAID_FOR, &SAID, last) {
        tracing::info!(
            frame = crate::frame::current(),
            without_ticks_ms = held,
            waits = IN_PLAY_WAITS.load(Ordering::Relaxed),
            being_made = waiting(),
            "pipelines: full waits keep the title in play without a tick for more than {} s (a loading taken for \
             play, or a frame held by pipelines being made): {}",
            HELD_SAID_PAST_MS / 1000,
            if wait_pipelines() {
                "draws wait as in play"
            } else {
                "geometry draws at the render size go without a pipeline being made meanwhile"
            }
        );
    }
}

/// Whether the title is in play: it ticked in play within the last [`IN_PLAY_WITHIN_MS`], or a full wait
/// counted for play is under way or ended within as long ([`IN_PLAY_WAITS`], bounded by
/// [`IN_PLAY_WAITS_AT_MOST_MS`]). Not during the menu and the loadings, nor in the first start's processes,
/// nor at all without the tick's hook for this build: nothing changes from the earlier behaviour then. Logs
/// nothing (asked under the queue's lock).
pub(super) fn in_play() -> bool {
    #[cfg(test)]
    if let Some(play) = TEST_IN_PLAY.get() {
        return play;
    }
    in_play_from(
        LAST_TICK_MS.load(Ordering::Relaxed),
        IN_PLAY_WAIT_ENDED_MS.load(Ordering::Relaxed),
        IN_PLAY_WAITS.load(Ordering::Relaxed),
        crate::host::now_ms(),
    )
}

/// [`in_play`] with the last tick at `last`, the last counted wait ended at `ended`, `waits` counted waits
/// under way, at `now` (host ms).
fn in_play_from(last: u64, ended: u64, waits: u64, now: u64) -> bool {
    waits != 0 || in_play_at(in_play_since(last, ended), now)
}

/// From when play is counted: the last tick (`last`), or the end of the last counted wait (`ended`) if it
/// is later and within [`IN_PLAY_WAITS_AT_MOST_MS`] of that tick.
fn in_play_since(last: u64, ended: u64) -> u64 {
    if ended > last && ended.saturating_sub(last) <= IN_PLAY_WAITS_AT_MOST_MS { ended } else { last }
}

/// Whether `now` is within [`IN_PLAY_WITHIN_MS`] of `last` (0: never).
fn in_play_at(last: u64, now: u64) -> bool {
    last != 0 && now.saturating_sub(last) < IN_PLAY_WITHIN_MS
}

/// Whether a full wait beginning at `now` counts for play ([`InPlayWait`]): within the tick's window or the
/// grace after the last counted wait ([`in_play_since`]), not because other counted waits are under way (a
/// loading's waits overlapping would keep it in play).
fn wait_counts_for_play(last: u64, ended: u64, now: u64) -> bool {
    in_play_at(in_play_since(last, ended), now)
}

/// A full wait ([`wait_for`]) for as long as it lasts: counted in [`IN_PLAY_WAITS`] if it began in play
/// ([`wait_counts_for_play`]).
struct InPlayWait(bool);

impl InPlayWait {
    fn begin() -> Self {
        let counted = wait_counts_for_play(
            LAST_TICK_MS.load(Ordering::Relaxed),
            IN_PLAY_WAIT_ENDED_MS.load(Ordering::Relaxed),
            crate::host::now_ms(),
        );
        if counted {
            IN_PLAY_WAITS.fetch_add(1, Ordering::Relaxed);
        }
        Self(counted)
    }
}

impl Drop for InPlayWait {
    fn drop(&mut self) {
        if self.0 {
            // The end first: a wait right after it on the same frame finds the grace ([`in_play_since`]).
            let now = crate::host::now_ms().max(1);
            IN_PLAY_WAIT_ENDED_MS.store(now, Ordering::Relaxed);
            IN_PLAY_WAITS.fetch_sub(1, Ordering::Relaxed);
            note_held(now);
        }
    }
}

/// `LEONIDA_WAIT_PIPELINES=1`: draws wait for their depth-tested geometry pipeline in play, as before
/// ([`waits_in_full`]).
fn wait_pipelines() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_wait_pipelines(std::env::var("LEONIDA_WAIT_PIPELINES").ok().as_deref());
        if on {
            tracing::info!("pipelines: in play, draws wait for their geometry pipeline being made (LEONIDA_WAIT_PIPELINES)");
        }
        on
    })
}

/// The value of `LEONIDA_WAIT_PIPELINES`: on only for `1`.
fn parse_wait_pipelines(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Asks for a geometry pipeline not made that were not waited for in play ([`waits_in_full`]): each one's draw
/// was dropped.
static ASYNC_SKIPS: AtomicU64 = AtomicU64::new(0);

/// The pipelines a draw went without in play, until a draw has had them once made or they are judged
/// ([`report_skips`]).
static SKIPPED: Mutex<Vec<(std::sync::Weak<Pending>, Option<Instant>)>> = Mutex::new(Vec::new());

/// What the skips came to in the window since the last line ([`report_skips`]): asks dropped, pipelines first
/// dropped, and for each pipeline a draw has had again once made ([`Shown`]).
struct SkipWindow {
    asks: u64,
    first: u64,
    shown: Vec<Shown>,
}

/// A pipeline a draw has had again once made, after draws went without it: from the first draw that went
/// without it, the frames and ms until a draw had it again (`redrawn_*`), and the ms until it was made
/// (`made_ms`). The two part where the object is not asked for again at once once made (out of sight, a
/// draw of some frames only): its draws are missing until it is, though its pipeline was made long before,
/// and only a pipeline still asked for and not made after [`STARVED_MS`] is starved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
    redrawn_frames: u64,
    redrawn_ms: u64,
    made_ms: u64,
}

static WINDOW: Mutex<SkipWindow> = Mutex::new(SkipWindow { asks: 0, first: 0, shown: Vec::new() });

/// Pipelines made whose draws were dropped in a single frame and that no draw asked for again in the
/// [`SKIP_WINDOW`] after they were made; and those dropped over more frames and not asked for again either.
/// An indicator, not a proof either way: it counts objects seen for one frame only, at no loss, and misses a
/// draw made once whose pipeline other draws use every frame, and a pipeline the title destroyed meanwhile.
static ONE_FRAME_UNSHOWN: AtomicU64 = AtomicU64::new(0);
static UNSHOWN: AtomicU64 = AtomicU64::new(0);

/// How often the skips' line is said while they happen, and how long a pipeline made may go unasked before it
/// is judged ([`report_skips`]).
const SKIP_WINDOW: Duration = Duration::from_secs(5);

/// A draw's ask for its geometry pipeline not waited for in frame `frame` ([`ASYNC_SKIPS`]); the first is said.
/// (The game goes through [`on_skip`]; the tests note skips with it.)
#[cfg(test)]
fn note_skipped(p: &Arc<Pending>, frame: u64) {
    note_skipped_at(p, frame, crate::host::now_ms());
}

/// [`note_skipped`] at host time `now` (ms).
fn note_skipped_at(p: &Arc<Pending>, frame: u64, now: u64) {
    if ASYNC_SKIPS.fetch_add(1, Ordering::Relaxed) == 0 {
        tracing::info!(
            being_made = waiting(),
            "pipelines: in play, a draw of depth-tested geometry at the render size whose pipeline is not made yet \
             is dropped until a worker has made it, not waited for (LEONIDA_WAIT_PIPELINES=1 waits)"
        );
    }
    let first = p.skips.first.load(Ordering::Relaxed) == u64::MAX
        && p.skips.first.compare_exchange(u64::MAX, frame, Ordering::Relaxed, Ordering::Relaxed).is_ok();
    if first {
        p.skips.at_ms.store(now.max(1), Ordering::Relaxed);
        p.skips.state.store(SKIP_WAITING, Ordering::Release);
        SKIPPED.lock().unwrap_or_else(|e| e.into_inner()).push((Arc::downgrade(p), None));
    }
    p.skips.last.fetch_max(frame, Ordering::Relaxed);
    let mut window = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    window.asks += 1;
    window.first += u64::from(first);
}

/// How long a pipeline's draws go without it before it is starved ([`starving`]): taken before every other
/// ([`Queue::starved`]) and its worker raised as for a wait. In time, not frames (30 frames are 0.2 s at 144
/// frames a second). Below it, the backlog's low priority and efficiency cores stay: a burst of a new area's
/// pipelines does not run at normal priority beside the frame for the short while most take.
const STARVED_MS: u64 = 1_000;

/// Pipelines whose draws went without them for [`STARVED_MS`] (said in the skips' line), and the raises of
/// their workers that took, by a draw's ask ([`on_skip`]) or by the worker that takes one ([`boost_on_pop`]).
static STARVED: AtomicU64 = AtomicU64::new(0);
static STARVED_RAISES: AtomicU64 = AtomicU64::new(0);

/// The starved pipelines not made yet, in the order they starved ([`starving`]): only the first
/// [`in_game_worker_cap`] of them have their workers raised ([`starved_turn`]), so a cold area's whole burst
/// does not go to normal priority a second after it was asked for.
static STARVED_ORDER: Mutex<VecDeque<std::sync::Weak<Pending>>> = Mutex::new(VecDeque::new());

/// A draw went without `p` in frame `frame` at host time `now` (ms): noted ([`note_skipped_at`]); starved
/// ([`starving`]), it goes into `queue`'s starved lane if it is still asked for and not taken, into `order`;
/// and, among the first `cap` of `order` ([`starved_turn`]), its maker is raised (`raise`, [`boost_maker`]).
/// Whether a raise was done.
fn on_skip(
    p: &Arc<Pending>,
    frame: u64,
    now: u64,
    queue: &Mutex<Queue>,
    order: &Mutex<VecDeque<std::sync::Weak<Pending>>>,
    cap: usize,
    raise: impl FnOnce(&Pending) -> bool,
) -> bool {
    note_skipped_at(p, frame, now);
    match starving(p, now) {
        Starving::Not => return false,
        Starving::Now => {
            order.lock().unwrap_or_else(|e| e.into_inner()).push_back(Arc::downgrade(p));
            let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
            if p.queue_state.load(Ordering::Relaxed) == REQUESTED {
                // (The entry in the asked-for lane is passed over once a worker has taken it from this one.)
                queue.starved.push_back(p.clone());
            }
        }
        Starving::Already => {}
    }
    let raised = starved_turn(p, order, cap) && raise(p);
    if raised {
        STARVED_RAISES.fetch_add(1, Ordering::Relaxed);
    }
    raised
}

/// What [`starving`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Starving {
    /// Not missing for [`STARVED_MS`] yet (or never dropped).
    Not,
    /// Starved by this ask: marked ([`Pending::starved`]) and counted ([`STARVED`]).
    Now,
    /// Starved before.
    Already,
}

/// Whether `p`'s draws have gone without it for [`STARVED_MS`] at host time `now` ([`starved_by`]).
fn starving(p: &Pending, now: u64) -> Starving {
    let dropped = p.skips.first.load(Ordering::Relaxed) != u64::MAX;
    if !starved_by(dropped, p.skips.at_ms.load(Ordering::Relaxed), now) {
        return Starving::Not;
    }
    if p.starved.swap(true, Ordering::SeqCst) {
        return Starving::Already;
    }
    STARVED.fetch_add(1, Ordering::Relaxed);
    Starving::Now
}

/// Whether draws first dropped (`dropped`) at host time `at` (ms) have gone without their pipeline for
/// [`STARVED_MS`] at `now`.
fn starved_by(dropped: bool, at: u64, now: u64) -> bool {
    dropped && at != 0 && now.saturating_sub(at) >= STARVED_MS
}

/// Whether `p` is among the first `cap` starved pipelines not made yet of `order` (the made and the dropped
/// leave it here): its worker may be raised.
fn starved_turn(p: &Pending, order: &Mutex<VecDeque<std::sync::Weak<Pending>>>, cap: usize) -> bool {
    let mut order = order.lock().unwrap_or_else(|e| e.into_inner());
    among_first(
        &mut order,
        cap,
        |w| w.upgrade().is_some_and(|q| q.made.get().is_none()),
        |w| std::ptr::eq(w.as_ptr(), p),
    )
}

/// Whether an entry that is `mine` is among the first `cap` entries of `order` that are `live`; those not
/// live before the `cap`-th live one leave `order` here. Asked at every skipped draw of a starved pipeline,
/// under the order's lock: only the front is looked at, `cap` live entries and the ones gone before them,
/// each of which leaves once. A whole pass over the order (as a `retain` was) made a burst of n starved
/// pipelines cost n times n under the lock. One not live further back leaves once it comes to the front;
/// until then it is a weak pointer kept (each pipeline starves once a run).
fn among_first<T>(
    order: &mut VecDeque<T>,
    cap: usize,
    mut live: impl FnMut(&T) -> bool,
    mine: impl Fn(&T) -> bool,
) -> bool {
    let mut front = Vec::with_capacity(cap.min(order.len()));
    while front.len() < cap
        && let Some(entry) = order.pop_front()
    {
        if live(&entry) {
            front.push(entry);
        }
    }
    let found = front.iter().any(&mine);
    for entry in front.into_iter().rev() {
        order.push_front(entry);
    }
    found
}

/// A draw has `p` again in frame `frame`, made after draws went without it ([`note_skipped`]): how long they
/// did, once.
fn note_shown(p: &Pending, frame: u64) {
    // (Acquire: `first` and `at_ms` were stored before the state, Release, `note_skipped`.)
    if p.skips.state.compare_exchange(SKIP_WAITING, SKIP_SHOWN, Ordering::Acquire, Ordering::Relaxed).is_err() {
        return;
    }
    let shown = shown_of(&p.skips, frame, crate::host::now_ms());
    WINDOW.lock().unwrap_or_else(|e| e.into_inner()).shown.push(shown);
}

/// [`Shown`] of a pipeline whose skips are `skips`, drawn again in frame `frame` at host time `now` (ms). Made
/// with no time noted ([`note_made`] ran before the first skip was: a draw and the worker at once), it counts
/// as made at the first skip.
fn shown_of(skips: &Skips, frame: u64, now: u64) -> Shown {
    let at = skips.at_ms.load(Ordering::Relaxed);
    Shown {
        redrawn_frames: frame.saturating_sub(skips.first.load(Ordering::Relaxed)),
        redrawn_ms: now.saturating_sub(at),
        made_ms: skips.made_ms.load(Ordering::Relaxed).saturating_sub(at).min(now.saturating_sub(at)),
    }
}

/// The pipeline whose skips are `skips` is made at host time `now` (ms): noted if a draw went without it
/// before ([`Shown::made_ms`]).
fn note_made(skips: &Skips, now: u64) {
    if skips.first.load(Ordering::Relaxed) != u64::MAX {
        let _ = skips.made_ms.compare_exchange(0, now.max(1), Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// What a pipeline a draw went without is now ([`judge_skipped`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Skipped {
    /// Not made yet, or made less than [`SKIP_WINDOW`] ago: looked at again.
    Pending,
    /// A draw has had it once made: done.
    Shown,
    /// Made [`SKIP_WINDOW`] ago or more and asked for by no draw since: dropped in one frame only, or in more.
    OneFrameUnshown,
    Unshown,
}

/// [`Skipped`] of a pipeline in state `state` ([`Skips::state`]), made or not (`made`), first and last dropped
/// in frames `first` and `last`, first seen made `seen_made_for` ago.
fn judge_skipped(state: u8, made: bool, first: u64, last: u64, seen_made_for: Option<Duration>) -> Skipped {
    if state == SKIP_SHOWN {
        return Skipped::Shown;
    }
    match seen_made_for {
        Some(d) if made && d >= SKIP_WINDOW => {
            if first == last { Skipped::OneFrameUnshown } else { Skipped::Unshown }
        }
        _ => Skipped::Pending,
    }
}

/// The median and the largest of `values` (0, 0 for none).
fn median_max(values: &mut [u64]) -> (u64, u64) {
    if values.is_empty() {
        return (0, 0);
    }
    values.sort_unstable();
    (values[values.len() / 2], values[values.len() - 1])
}

/// Every [`SKIP_WINDOW`] (called twice a second by the watchdog's feeder): judges the pipelines draws went
/// without ([`judge_skipped`]) and, when any draw was dropped, shown again or judged since the last one, says
/// the line: how long objects were missing (frames and ms, median and largest), and the candidates for a
/// draw lost for good. Said in release builds.
fn report_skips() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if last.is_some_and(|at| now.duration_since(at) < SKIP_WINDOW) {
            return;
        }
        *last = Some(now);
    }
    let (mut not_made, mut judged_one, mut judged_more) = (0u64, 0u64, 0u64);
    SKIPPED.lock().unwrap_or_else(|e| e.into_inner()).retain_mut(|(weak, seen_made)| {
        let Some(p) = weak.upgrade() else { return false };
        let made = p.made.get().is_some();
        if made && seen_made.is_none() {
            *seen_made = Some(Instant::now());
        }
        let judged = judge_skipped(
            p.skips.state.load(Ordering::Acquire),
            made,
            p.skips.first.load(Ordering::Relaxed),
            p.skips.last.load(Ordering::Relaxed),
            seen_made.map(|at| at.elapsed()),
        );
        match judged {
            Skipped::Pending => {
                not_made += u64::from(!made);
                true
            }
            Skipped::Shown => false,
            Skipped::OneFrameUnshown => {
                judged_one += 1;
                false
            }
            Skipped::Unshown => {
                judged_more += 1;
                false
            }
        }
    });
    let one_total = ONE_FRAME_UNSHOWN.fetch_add(judged_one, Ordering::Relaxed) + judged_one;
    let more_total = UNSHOWN.fetch_add(judged_more, Ordering::Relaxed) + judged_more;
    let (asks, first, mut shown) = {
        let mut window = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        let taken = (window.asks, window.first, std::mem::take(&mut window.shown));
        (window.asks, window.first) = (0, 0);
        taken
    };
    if asks == 0 && shown.is_empty() && judged_one == 0 && judged_more == 0 {
        return;
    }
    let mut frames: Vec<u64> = shown.iter().map(|s| s.redrawn_frames).collect();
    let (frames_median, frames_max) = median_max(&mut frames);
    let mut ms: Vec<u64> = shown.iter().map(|s| s.redrawn_ms).collect();
    let (ms_median, ms_max) = median_max(&mut ms);
    let mut made: Vec<u64> = shown.drain(..).map(|s| s.made_ms).collect();
    let (made_median, made_max) = median_max(&mut made);
    tracing::info!(
        // Asks: each a draw dropped; a draw that asks twice (an indexed rectangle draw) counts twice.
        asks_dropped = asks,
        pipelines_first_dropped = first,
        pipelines_shown = ms.len(),
        // From the first draw dropped: until a draw had it again (the object missing, out of sight included),
        // and until it was made (the workers' part).
        redrawn_frames_median = frames_median,
        redrawn_frames_max = frames_max,
        redrawn_ms_median = ms_median,
        redrawn_ms_max = ms_max,
        made_ms_median = made_median,
        made_ms_max = made_max,
        still_being_made = not_made,
        // Still asked for and not made 1 s after the first draw dropped (STARVED_MS): those pipelines, and
        // their workers raised as for a wait.
        starved_total = STARVED.load(Ordering::Relaxed),
        starved_raised_total = STARVED_RAISES.load(Ordering::Relaxed),
        one_frame_unshown_total = one_total,
        more_frames_unshown_total = more_total,
        "pipelines in play: geometry drawn late (each 5 s while it happens; one_frame_unshown is an indicator, \
         not a test: made, dropped in one frame and not drawn in the 5 s since, a draw made once maybe, or an \
         object seen for one frame only)"
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BudgetedWait {
    SkipQuadVariant,
    Wait(Duration),
    DefaultPath,
}

/// A quad mask variant that is not lasting is never waited for unless
/// `LEONIDA_QUAD_VARIANT_WAIT=1` ([`quad_variant_waits`]), with or without a
/// wait budget: its draw has the base pipeline meanwhile
/// (`draw::State::quad_pipeline`). A lasting one (its pixel program bakes
/// into a target kept across frames) keeps the default wait: drawn whole
/// there, the pixels the mask leaves out would stay.
fn budgeted_wait(
    lasting: bool,
    is_quad_variant: bool,
    dropped_once: bool,
    budget: Option<Duration>,
    quad_variant_waits: bool,
) -> BudgetedWait {
    if lasting {
        return BudgetedWait::DefaultPath;
    }
    if is_quad_variant && !quad_variant_waits {
        return BudgetedWait::SkipQuadVariant;
    }
    match budget {
        Some(_) if !lasting && is_quad_variant => BudgetedWait::SkipQuadVariant,
        Some(d) if !lasting && !dropped_once => BudgetedWait::Wait(d),
        _ => BudgetedWait::DefaultPath,
    }
}

/// Whether a draw waits for its quad mask variant (`Pending::quad_of`)
/// being made, `LEONIDA_QUAD_VARIANT_WAIT=1` (the earlier behaviour). By
/// default it does not: a variant not made yet is made on the thread that
/// waits for it, the title's, a graphics compile of up to 2.7 s in one run
/// at sea with the whole frame held. Drawn with its base pipeline meanwhile,
/// the draw covers the pixels the mask would leave out, for the frames until
/// the workers have made the variant.
fn quad_variant_waits() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LEONIDA_QUAD_VARIANT_WAIT").as_deref() == Ok("1");
        if on {
            tracing::info!("pipelines: draws wait for their quad mask variant being made (LEONIDA_QUAD_VARIANT_WAIT)");
        }
        on
    })
}

fn parse_wait_budget(raw: Option<&str>) -> Option<Duration> {
    let ms = raw?.trim().parse::<u64>().ok()?;
    (ms > 0).then(|| Duration::from_millis(ms))
}

/// Opt-in per-frame wait budget (`LEONIDA_PIPELINE_WAIT_MS=<ms>`) for
/// non-lasting graphics pipelines. Unset or 0 keeps the default wait path.
fn pipeline_wait_budget() -> Option<Duration> {
    static BUDGET: OnceLock<Option<Duration>> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let budget = parse_wait_budget(std::env::var("LEONIDA_PIPELINE_WAIT_MS").ok().as_deref());
        if let Some(d) = budget {
            tracing::info!(
                budget_ms = d.as_millis() as u64,
                "pipelines: graphics pipelines use opt-in per-frame wait budget (LEONIDA_PIPELINE_WAIT_MS)"
            );
        }
        budget
    })
}

/// Whether a draw or dispatch whose pipeline is being made waits for it,
/// however long that takes: nothing is dropped for a pipeline that is
/// being made. On where the title's watchdog can be fed
/// ([`feed_watchdog_at`]: this build of the title); otherwise the frame's
/// budget ([`wait`]) and the waits past it ([`wait_lasting`]).
///
/// Two cold runs dropped the first frames of work the title
/// sets up once and then carries from frame to frame (hair strands, the
/// sky's and the lights' caches), and stayed wrong minutes after every
/// pipeline was made (hair broken, the scene darker); a warm run,
/// same build, dropped almost nothing and was right. A warm run's late
/// pipeline is rare (18 first drops in all of it) and costs one load or
/// compile (a tenth of a second mostly; graphics ones are made on the
/// waiting thread), so it is waited for too.
fn waits_for_all() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = HEARTBEAT.load(Ordering::Relaxed) != 0;
        tracing::info!(
            on,
            "pipelines: draws and dispatches wait for every pipeline being made, however long (where the title's \
             watchdog is fed)"
        );
        on
    })
}

/// The title's watchdog heartbeat (0: not known for this build).
static HEARTBEAT: AtomicUsize = AtomicUsize::new(0);

/// The title's watchdog heartbeat is at `at` (`leonida_loader::watchdog_heartbeat`).
pub(crate) fn feed_watchdog_at(at: usize) {
    HEARTBEAT.store(at, Ordering::Relaxed);
    feeder();
}

/// Whether the watchdog is fed for the whole run and not only while a title
/// thread waits for a pipeline: with GPU-based validation on
/// (`LEONIDA_D3D12_GBV` with the debug layer; [`crate::host::d3d12_gbv_on`]). Validation
/// patches every shader, a pipeline's first use then takes a third of a
/// second to a second with no title thread in [`wait_for`], and the
/// world's first frame outlasts the watchdog's 30 seconds (one run
/// was ended by the watchdog). A frame's time under validation
/// says nothing the watchdog should judge.
fn feeds_always() -> bool {
    crate::host::d3d12_gbv_on()
}

/// Title threads waiting in [`wait_for`] now.
static IN_WAIT: AtomicU64 = AtomicU64::new(0);

/// A stretch of time in which title threads waited for pipelines
/// ([`wait_for`]), from the first wait to the last one's end with less
/// than a second between waits.
struct Episode {
    began: Instant,
    frame: u64,
    /// Library loads and compiles so far when it began, and those made by
    /// title threads ([`MADE_HERE`]).
    made: u64,
    here: u64,
    waits: u64,
    longest: Duration,
    /// When the last wait ended (`None` while one is under way).
    ended: Option<Instant>,
    /// When it was last said while under way ([`tell_episode`]).
    told: Option<Instant>,
}

static EPISODE: Mutex<Option<Episode>> = Mutex::new(None);

/// Library loads and compiles so far.
fn made_so_far() -> u64 {
    super::library::MADE.load(Ordering::Relaxed) + super::library::LOADED.load(Ordering::Relaxed)
}

/// Episodes under a second, and their milliseconds (said in the
/// "host pipelines: all made" line).
static SHORT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Every microsecond a title thread spent in a pipeline wait scope, sampled
/// or not, including time in a compile past the frame's budget. Sequential
/// waits for one draw add up; the scopes do not nest.
static BLOCKED_US: AtomicU64 = AtomicU64::new(0);

/// [`BLOCKED_US`] in ms, for the log.
fn blocked_ms() -> f64 {
    BLOCKED_US.load(Ordering::Relaxed) as f64 / 1e3
}

/// Waits for `p` until it is made: on this thread if no worker has taken
/// it, else until the worker is done. The watchdog is fed meanwhile
/// ([`feeder`]).
///
/// A compute pipeline is made here too, not put at the front of the queue
/// for a worker: in one cold run a thread that waited hid the title's next
/// dispatch, so one pipeline was made at a time (240 compute
/// pipelines, one or two in flight, 7 of the 8 workers idle). With every
/// pipeline queued at creation ([`created`]) the workers are all busy, and
/// a pipeline put at the front waited for one of them to come free; made
/// here, the title's next need is a compiler of its own beside the
/// workers. (The budgeted waits leave compute to the workers: a compile
/// can take many seconds, and those waits can end.)
fn wait_for(p: &Arc<Pending>, frame: u64) {
    let _zone = leonida_tracy::zone!("pipeline: wait until made");
    // Begun in play, the title stays in play until it ends: its frame is held, no tick comes meanwhile.
    let _in_play = InPlayWait::begin();
    feeder();
    if IN_WAIT.fetch_add(1, Ordering::Relaxed) == 0 {
        let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
        STANDS_SINCE_MS.store(crate::host::now_ms().max(1), Ordering::Relaxed);
        match episode.as_mut() {
            Some(e) => e.ended = None,
            None => {
                *episode = Some(Episode {
                    began: Instant::now(),
                    frame,
                    made: made_so_far(),
                    here: MADE_HERE.load(Ordering::Relaxed),
                    waits: 0,
                    longest: Duration::ZERO,
                    ended: None,
                    told: None,
                })
            }
        }
    }
    let started = Instant::now();
    let here = claim(p);
    if here {
        let _noted = crate::stall::doing(crate::stall::Doing::PipelineMake, frame);
        make_here(p);
    } else {
        let _noted = crate::stall::doing(crate::stall::Doing::PipelineWait, frame);
        // A worker took it ([`claim`] saw it taken, and [`Queue::pop`] set
        // its maker under the same lock): it runs below normal, this thread
        // does not, so it is raised for as long as it makes it.
        boost_maker(p);
        let (lock, done) = &DONE;
        let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut said = Duration::from_secs(60);
        while p.made.get().is_none() {
            held = done.wait_timeout(held, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
            if started.elapsed() >= said {
                said *= 2;
                tracing::warn!(
                    s = started.elapsed().as_secs(),
                    being_made = waiting(),
                    shaders = ?p.shaders,
                    "pipeline: a draw or dispatch is still waiting for it"
                );
            }
        }
    }
    let waited = started.elapsed();
    BLOCKED_US.fetch_add(waited.as_micros() as u64, Ordering::Relaxed);
    if long_in_play(waited) {
        // Said for the first 16 and then at each power of two: which pipeline
        // a frame of the world stood for, and whether this thread made it.
        static SAID: AtomicU64 = AtomicU64::new(0);
        let nth = SAID.fetch_add(1, Ordering::Relaxed) + 1;
        if nth <= 16 || nth.is_power_of_two() {
            let (from_blob, compiled) = in_play_counts();
            let (making_ms, making_at_work_ms) = p.worked.ms();
            tracing::info!(
                ms = waited.as_millis() as u64,
                making_ms,
                making_at_work_ms,
                made_by_this_thread = here,
                compute = p.computes(),
                lasting = p.lasting(),
                shaders = ?p.shaders,
                nth,
                frame,
                pso = %p.key(),
                quad = p.base.is_some(),
                base_pso = p.base.as_ref().map(|base| base.key()),
                created_in_play = from_blob.n + compiled.n,
                created_in_play_from_blob = from_blob.n,
                from_blob_driver_ms = format_args!("{:.1}", from_blob.total_ms),
                from_blob_longest_ms = format_args!("{:.1}", from_blob.longest_ms),
                created_in_play_compiled = compiled.n,
                compiled_driver_ms = format_args!("{:.1}", compiled.total_ms),
                compiled_longest_ms = format_args!("{:.1}", compiled.longest_ms),
                blocked_ms_total = format_args!("{:.3}", blocked_ms()),
                "pipeline: a draw or dispatch waited for its pipeline in play"
            );
        }
        if waited >= VERY_LONG_WAIT {
            crate::drivercache::after_a_long_wait(waited);
        }
    }
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = episode.as_mut() {
        e.waits += 1;
        e.longest = e.longest.max(waited);
        if IN_WAIT.fetch_sub(1, Ordering::Relaxed) == 1 {
            e.ended = Some(Instant::now());
            STANDS_SINCE_MS.store(0, Ordering::Relaxed);
        }
    } else if IN_WAIT.fetch_sub(1, Ordering::Relaxed) == 1 {
        STANDS_SINCE_MS.store(0, Ordering::Relaxed);
    }
}

/// A wait for a pipeline long enough to be seen as a hitch.
const LONG_WAIT: Duration = Duration::from_millis(250);
/// One as long as the driver's read of its own cache takes: whether it was that is said too.
const VERY_LONG_WAIT: Duration = Duration::from_secs(1);

/// Whether a wait of `waited` is said in the log ([`wait_for`]): a long one.
fn long_in_play(waited: Duration) -> bool {
    waited >= LONG_WAIT
}

/// Ends the episode if no wait is under way and the last ended a second
/// ago or more: said in a line if it took a second or more.
fn end_episode() {
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(e) = episode.as_ref() else { return };
    let Some(ended) = e.ended else { return };
    if IN_WAIT.load(Ordering::Relaxed) != 0 || ended.elapsed() < Duration::from_secs(1) {
        return;
    }
    let took = ended.duration_since(e.began);
    if took >= Duration::from_secs(1) {
        let (from_blob, compiled) = in_play_counts();
        tracing::debug!(
            frames_begun_meanwhile = crate::frame::current().saturating_sub(e.frame),
            first_frame = e.frame,
            s = format_args!("{:.1}", took.as_secs_f64()),
            pipelines_made_meanwhile = made_so_far().saturating_sub(e.made),
            made_by_title_threads = MADE_HERE.load(Ordering::Relaxed).saturating_sub(e.here),
            created_in_play = from_blob.n + compiled.n,
            created_in_play_from_blob = from_blob.n,
            from_blob_driver_ms = format_args!("{:.1}", from_blob.total_ms),
            from_blob_longest_ms = format_args!("{:.1}", from_blob.longest_ms),
            created_in_play_compiled = compiled.n,
            compiled_driver_ms = format_args!("{:.1}", compiled.total_ms),
            compiled_longest_ms = format_args!("{:.1}", compiled.longest_ms),
            blocked_ms_total = format_args!("{:.3}", blocked_ms()),
            waits = e.waits,
            longest_s = format_args!("{:.1}", e.longest.as_secs_f64()),
            still_being_made = waiting(),
            "pipelines: title threads waited for pipelines being made"
        );
    } else {
        SHORT[0].fetch_add(1, Ordering::Relaxed);
        SHORT[1].fetch_add(took.as_millis() as u64, Ordering::Relaxed);
    }
    *episode = None;
}

/// Says an episode under way every 30 s (its end is said by
/// [`end_episode`]; in one run it never ended, and no single wait reached
/// the minute that [`wait_for`] warns at): how long so far, the pipelines
/// made meanwhile (by anyone: loaded or compiled), and who is making what.
fn tell_episode() {
    const EVERY: Duration = Duration::from_secs(30);
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(e) = episode.as_mut() else { return };
    if e.told.unwrap_or(e.began).elapsed() < EVERY {
        return;
    }
    e.told = Some(Instant::now());
    let workers = WORKERS.load(Ordering::Relaxed);
    let busy = BUSY.load(Ordering::Relaxed);
    tracing::debug!(
        s = e.began.elapsed().as_secs(),
        first_frame = e.frame,
        frames_begun_meanwhile = crate::frame::current().saturating_sub(e.frame),
        pipelines_made_meanwhile = made_so_far().saturating_sub(e.made),
        made_by_title_threads = MADE_HERE.load(Ordering::Relaxed).saturating_sub(e.here),
        waits_ended = e.waits,
        title_threads_waiting = IN_WAIT.load(Ordering::Relaxed),
        title_threads_making = HERE_NOW.load(Ordering::Relaxed),
        workers_making = busy,
        workers_idle = workers.saturating_sub(busy),
        being_made = waiting(),
        "pipelines: title threads are waiting for pipelines being made (every 30 s while it lasts)"
    );
}

/// When a title thread began to read what earlier runs left ([`reading`]); 0: none does.
static READING: AtomicU64 = AtomicU64::new(0);
/// The longest such a reading is fed.
const READING_MOST_MS: u64 = 120_000;

/// Runs `f`, in which a title thread reads files of ours before the title's first frame (the pipelines' book,
/// some 250 MB): the title's watchdog is fed meanwhile. On a PC whose disk was busy with other programs that took
/// 0.5, 1.5 and 7 s, and once the watchdog ended the title 30 s into it.
pub(super) fn reading<R>(f: impl FnOnce() -> R) -> R {
    let began = crate::host::now_ms().max(1);
    READING.store(began, Ordering::Relaxed);
    let read = f();
    READING.store(0, Ordering::Relaxed);
    let ms = crate::host::now_ms().saturating_sub(began);
    if ms >= 5_000 {
        tracing::warn!(ms, "start: the pipelines' book took long to read; the disk is busy or slow");
    }
    read
}

/// Whether a reading that began at `began` (0: none) is fed at `now`, in ms.
fn reading_holds(began: u64, now: u64) -> bool {
    began != 0 && now.saturating_sub(began) < READING_MOST_MS
}

/// Starts, once, the thread that feeds the title's watchdog twice a second
/// while pipelines are queued or being made ([`WAITING`]) or a title thread
/// waits for one, while one reads what earlier runs left ([`reading`]), while
/// the card's driver holds a call of ours
/// ([`crate::stall::feed`]), or all the time ([`feeds_always`]) (its heartbeat
/// changes, as when the title advances: the watchdog ends the title after 30
/// seconds without a change), and ends the wait episodes ([`end_episode`]).
///
/// While the queue is not empty, and not only while a title thread waits
/// in here: at its start the title maps its memory pool for some hundred
/// frames' worth of time without ending a frame, in no call of ours, and
/// that stretch grows with what the workers compile beside it (2.3 s with
/// every pipeline loaded from its blob in one run; with the blobs refused
/// and compiled anew, 88 s in another, and three more were ended by
/// the watchdog 30 s into it with no wait of ours under way).
fn feeder() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("leonida-watchdog-feed".into()).spawn(|| {
            let mut fed = false;
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let at = HEARTBEAT.load(Ordering::Relaxed);
                // (Asked at every look: it counts the time without a frame.)
                let held = crate::stall::feed::wanted()
                    || reading_holds(READING.load(Ordering::Relaxed), crate::host::now_ms());
                // (Not for the in-play backlog alone, [`BACKLOG`].)
                let making = WAITING.load(Ordering::Relaxed).saturating_sub(BACKLOG.load(Ordering::Relaxed)) != 0
                    || IN_WAIT.load(Ordering::Relaxed) != 0
                    || feeds_always();
                if at != 0 && (making || held) {
                    // SAFETY: the heartbeat of this build of the title
                    // (`leonida_loader::watchdog_heartbeat`), an aligned
                    // 8-byte value in its mapped data; the title only
                    // stores times there and compares them.
                    unsafe { (*(at as *const AtomicU64)).fetch_add(1, Ordering::Relaxed) };
                    FEEDS.fetch_add(1, Ordering::Relaxed);
                    if making && !fed {
                        fed = true;
                        if feeds_always() {
                            tracing::info!("title's watchdog: fed for the whole run (GPU-based validation is on)");
                        } else {
                            tracing::info!("title's watchdog: fed while pipelines are being made");
                        }
                    }
                }
                end_episode();
                tell_episode();
                report_skips();
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "title's watchdog: no thread to feed it");
        }
    });
}

/// Times the watchdog was fed ([`feeder`]).
static FEEDS: AtomicU64 = AtomicU64::new(0);

/// The waits past the frame's budget ([`wait_lasting`]) go only to work
/// the title asks for once (as first made they did not):
///
/// - Only in the frame a pipeline is first asked for. A program the title
///   runs every frame asks again in the next one and loses one frame's
///   output; one it runs once has no next frame. At world entry in one cold run
///   753 pipelines' lasting work and 562 others
///   were dropped in one frame; "made after drops" showed most of them
///   running every frame (CS_ComputeImposterTransform: 16,294 dispatches
///   dropped over 54 frames), and 15 of the 17 waits were lost, at
///   4 s a frame, until the 60 s the run had were gone.
/// - The pipeline waited for goes to the front of the queue: it waited
///   behind the 1,145 asked for before it, which a 4 s wait cannot outlast.
/// - In place of 60 s per run: waits bank a quarter of the time that
///   passes, up to this, so later once-work (a character baked as it
///   streams in) still finds some, and frames are held for no more than a
///   quarter of any long stretch.
const LASTING_BANK: Duration = Duration::from_secs(8);

/// Puts `p`, asked for and not taken by a worker yet, at the front of the queue.
fn bump(p: &Arc<Pending>) {
    bump_in(&mut QUEUE.lock().unwrap_or_else(|e| e.into_inner()), p);
}

/// [`bump`] in `queue`: ahead of every pipeline asked for, and so of those no draw asks for (the in-play
/// backlog's).
fn bump_in(queue: &mut Queue, p: &Arc<Pending>) {
    if p.queue_state.load(Ordering::Relaxed) == REQUESTED {
        // The entry further back is passed over once a worker has taken it.
        queue.requested.push_front(p.clone());
    }
}

/// A draw or dispatch keeps what it would write when its pipeline is still
/// being made:
///
/// - A graphics pipeline no worker has taken yet is made by the title's
///   thread that waits for it, within the frame's wait ([`wait`]), not
///   behind the queued ones. In one run the workers were
///   at the compute programs a change had made new (1,757 queued), and the
///   decoration bake's first draw (`PS_BakeDecorations`) waited
///   its 500 ms for one of them to come free and was dropped: its pipeline
///   was made 0.8 s after its first bind, the driver's part in 11 ms.
///   Graphics pipelines took a driver at most 2.1 s in those runs
///   (90% under 0.45 s); compute pipelines up to 14 s (90% under 2.6 s),
///   and are left to the workers.
/// - A draw or dispatch whose loss lasts ([`Pending::lasting`]) waits on
///   past the frame's wait ([`wait_lasting`]).
///
/// Takes `p` from the queue for the calling thread to make, if it is queued
/// and no worker has taken it ([`Queue::pop`] passes it over then); whether
/// it did.
fn claim(p: &Pending) -> bool {
    let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let state = p.queue_state.load(Ordering::Relaxed);
    if state != QUEUED && state != REQUESTED {
        return false;
    }
    p.queue_state.store(MAKING, Ordering::Relaxed);
    true
}

/// Makes `p` on this thread ([`claim`]ed): counted as a worker counts it,
/// and the last one made says the queue ran out as a worker would (in one run
/// title threads made the last ones of world entry, and the "all
/// made" line after it never came).
///
/// Its creation is counted towards the in-play split ([`in_play_counts`]). Since geometry at the render size
/// goes without its pipeline in play ([`waits_in_full`]), that split (`created_in_play*`), [`MADE_HERE`] and
/// [`BLOCKED_US`] count what title threads still make and wait for (shadow passes, compute, full-screen and
/// off-size draws), no longer a new area's geometry: lower than in earlier runs' logs by that, not comparable.
fn make_here(p: &Pending) {
    HERE_NOW.fetch_add(1, Ordering::Relaxed);
    let _ = super::library::take_last_came();
    let began = Instant::now();
    p.make();
    note_in_play(super::library::take_last_came(), began.elapsed());
    HERE_NOW.fetch_sub(1, Ordering::Relaxed);
    MADE_HERE.fetch_add(1, Ordering::Relaxed);
    left_backlog(p);
    finished();
}

/// In-play creations of one kind (from its blob or made without one): how many, their total and longest time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InPlay {
    pub(crate) n: u64,
    pub(crate) total_ms: f64,
    pub(crate) longest_ms: f64,
}

/// The pipelines title threads that waited for them made ([`make_here`]): from their blob, and made without one;
/// each how many, the microseconds in all and the longest.
static IN_PLAY: [[AtomicU64; 3]; 2] = [const { [const { AtomicU64::new(0) }; 3] }; 2];

/// Counts a making of [`make_here`] that took `took`, as Mandy's `super::library::take_last_came` says it came
/// (1: from its blob, 2: made without one; 0: not by name, not counted).
///
/// Leonida (this base): beta's in-play split (`blobs::in_play`), from Mandy's library. The time is the whole
/// making (translation, root signature and the driver's creation), where beta's was the driver's call alone.
fn note_in_play(came: u8, took: Duration) {
    note_in_play_in(&IN_PLAY, came, took);
}

/// [`note_in_play`] into the counts `split` (its test has its own).
fn note_in_play_in(split: &[[AtomicU64; 3]; 2], came: u8, took: Duration) {
    let Some(counts) = split.get(usize::from(came).wrapping_sub(1)) else { return };
    let us = u64::try_from(took.as_micros()).unwrap_or(u64::MAX);
    counts[0].fetch_add(1, Ordering::Relaxed);
    counts[1].fetch_add(us, Ordering::Relaxed);
    counts[2].fetch_max(us, Ordering::Relaxed);
}

/// The in-play creations from their blob and made without one ([`note_in_play`]).
fn in_play_counts() -> (InPlay, InPlay) {
    in_play_of(&IN_PLAY)
}

/// [`in_play_counts`] of the counts `split`.
fn in_play_of(split: &[[AtomicU64; 3]; 2]) -> (InPlay, InPlay) {
    let one = |c: &[AtomicU64; 3]| InPlay {
        n: c[0].load(Ordering::Relaxed),
        total_ms: c[1].load(Ordering::Relaxed) as f64 / 1e3,
        longest_ms: c[2].load(Ordering::Relaxed) as f64 / 1e3,
    };
    (one(&split[0]), one(&split[1]))
}

/// Pipelines made by the title's threads that waited for them ([`claim`]).
static MADE_HERE: AtomicU64 = AtomicU64::new(0);
/// Title threads making a pipeline now ([`make_here`]), workers making one
/// now, and workers started ([`workers`]).
static HERE_NOW: AtomicU64 = AtomicU64::new(0);
static BUSY: AtomicU64 = AtomicU64::new(0);
static WORKERS: AtomicU64 = AtomicU64::new(0);

/// Pipelines being made now, by workers and by title threads.
pub(crate) fn making_now() -> u64 {
    BUSY.load(Ordering::Relaxed) + HERE_NOW.load(Ordering::Relaxed)
}

/// What all of a frame's waits past its budget may take ([`wait_lasting`]).
const LASTING_FRAME: Duration = Duration::from_secs(4);

/// Waits on for `p` after the frame's budget ([`wait`]) when what its draw
/// or dispatch writes would be lost for good: up to [`LASTING_FRAME`] for
/// all of a frame's such waits together, and what is banked
/// ([`LASTING_BANK`]), so no frame is held anywhere near the title's watchdog (about 30 s
/// without its main thread advancing, `leonida-loader` `hooks`). A compute
/// pipeline is waited for, not made here: one can take a driver many
/// seconds, and a wait can end.
fn wait_lasting(p: &Arc<Pending>, frame: u64) {
    let _zone = leonida_tracy::zone!("pipeline: wait past the frame's budget");
    /// The frame `frame_spent` is of; what was taken of it; what is
    /// banked ([`LASTING_BANK`]) and when that was last counted.
    struct Spent {
        frame: u64,
        frame_spent: Duration,
        bank: Option<(Duration, Instant)>,
    }
    static SPENT: Mutex<Spent> = Mutex::new(Spent {
        frame: u64::MAX,
        frame_spent: Duration::ZERO,
        bank: None,
    });
    let left = {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        if spent.frame != frame {
            (spent.frame, spent.frame_spent) = (frame, Duration::ZERO);
        }
        let now = Instant::now();
        let (banked, at) = spent.bank.unwrap_or((LASTING_BANK, now));
        let room = (banked + now.duration_since(at) / 4).min(LASTING_BANK);
        spent.bank = Some((room, now));
        let left = LASTING_FRAME.saturating_sub(spent.frame_spent).min(room);
        spent.frame_spent += left;
        if let Some((banked, _)) = spent.bank.as_mut() {
            *banked = banked.saturating_sub(left);
        }
        left
    };
    if left.is_zero() {
        return;
    }
    let started = Instant::now();
    if !p.computes() && claim(p) {
        make_here(p);
    } else {
        bump(p);
        until_made(p, left);
    }
    let whole = started.elapsed();
    BLOCKED_US.fetch_add(whole.as_micros() as u64, Ordering::Relaxed);
    let waited = whole.min(left);
    {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        if spent.frame == frame {
            spent.frame_spent = spent.frame_spent.saturating_sub(left - waited);
        }
        if let Some((banked, _)) = spent.bank.as_mut() {
            *banked = (*banked + (left - waited)).min(LASTING_BANK);
        }
    }
    let kept = p.made.get().is_some();
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::debug!(
            frame,
            ms = waited.as_millis() as u64,
            kept,
            "pipeline: a draw or dispatch whose loss would last waited for it past the frame's budget (the first)"
        );
    });
    KEPT[usize::from(!kept)].fetch_add(1, Ordering::Relaxed);
    KEPT_MS.fetch_add(waited.as_millis() as u64, Ordering::Relaxed);
}

/// Waits past the frames' budgets ([`wait_lasting`]) that ended with the
/// pipeline made, and those that did not; and their milliseconds.
static KEPT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static KEPT_MS: AtomicU64 = AtomicU64::new(0);

/// Waits until `p` is made or `left` has passed. At each wake the worker
/// making it, once one has taken it, is raised to normal priority
/// ([`boost_maker`]), outside `DONE`'s lock; `made` is looked at under the
/// lock before each wait, and set before the lock is taken to notify, so no
/// notification is missed. A pipeline still queued when the wait begins has
/// no maker to raise, and the next wake may be its own completion: the
/// worker that takes it raises itself then, the ask being made before
/// ([`boost_on_pop`]).
fn until_made(p: &Pending, left: Duration) {
    /// Counts the calling thread among `p`'s waiters while it waits ([`Pending::waiters`]).
    struct Waiting<'a>(&'a AtomicU32);
    impl Drop for Waiting<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    p.waiters.fetch_add(1, Ordering::SeqCst);
    let _waiting = Waiting(&p.waiters);
    let started = Instant::now();
    let (lock, done) = &DONE;
    loop {
        boost_maker(p);
        let held = lock.lock().unwrap_or_else(|e| e.into_inner());
        if p.made.get().is_some() {
            break;
        }
        let rest = left.saturating_sub(started.elapsed());
        if rest.is_zero() {
            break;
        }
        let _ = done.wait_timeout(held, rest).unwrap_or_else(|e| e.into_inner());
    }
}

/// The key of the quad mask variant of the pipeline with `key`.
pub(super) fn quad_key(key: &str) -> String {
    blake3::hash(format!("{key} quad mask").as_bytes()).to_hex()[..32].to_owned()
}

/// Title pipelines by key: the title's creation of one the list named
/// gets the one queued or made already, and so does a second creation of
/// the same.
static SHARED: Mutex<Option<HashMap<String, Arc<Pending>>>> = Mutex::new(None);

/// The one pipeline with `p`'s key.
pub(crate) fn shared(p: Pending) -> Arc<Pending> {
    let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    shared.get_or_insert_with(HashMap::new).entry(p.key.clone()).or_insert_with(|| Arc::new(p)).clone()
}

/// Hands `p` to the workers unless it is queued or made, or one of its
/// shaders is skipped (`LEONIDA_SKIP_PIPELINES`).
fn queue(p: &Arc<Pending>) {
    queue_with(p, false);
}

/// [`queue`], into the in-play backlog (`backlog`, [`BACKLOG`]).
fn queue_with(p: &Arc<Pending>, backlog: bool) {
    // One made and released already has its blob: its first draw makes it,
    // unless the title created it during its world's load: a blob on disk
    // is not a live pipeline, so that one is made and kept now.
    if queue_skips_warmed(p.warmed.load(Ordering::Relaxed), p.world.load(Ordering::Relaxed)) {
        return;
    }
    if super::skipped_shader(&p.shaders).is_none() && !p.shaders.is_empty() {
        start_with(p, QUEUED, backlog);
    }
}

/// Whether [`queue`] leaves a pipeline to its first draw: one warmed from
/// its blob and released, unless it is kept for the world's load.
fn queue_skips_warmed(warmed: bool, world: bool) -> bool {
    warmed && !world
}

/// At the title's creation of a pipeline: the one with its key, started only
/// when an earlier run drew or dispatched with it ([`starts_at_creation`]).
/// The first creation starts the progress thread ([`first_creation`]).
pub(crate) fn created(p: Pending) -> Arc<Pending> {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(first_creation);
    on_creation(p)
}

/// Leonida (this base): [`created`] after its first call's set-up ([`first_creation`]: the progress
/// thread), which its test does without.
fn on_creation(p: Pending) -> Arc<Pending> {
    CREATED[usize::from(p.computes())].fetch_add(1, Ordering::Relaxed);
    let p = shared(p);
    // The world's load (after the first batch was made, before the render phases):
    // kept once made (`LEONIDA_KEEP_WORLD_LOAD=1`, opt-in). Otherwise these
    // are made and let go with nothing asking, and the world's first frames
    // make them again at their draws (139 in the first second of one run, a
    // 1.6 s frame).
    if keep_world_load()
        && !p.computes()
        && in_world_load(
            PHASES_HOOKED.load(Ordering::Relaxed),
            PHASES_DONE.load(Ordering::Relaxed),
            BATCH_MADE_MS.load(Ordering::Relaxed),
            crate::host::now_ms(),
        )
        && world_load_admits(&p)
    {
        p.world.store(true, Ordering::Relaxed);
    }
    // Leonida (Mandy's `early_start`): a compute one an earlier run dispatched with, a graphics one an earlier
    // run drew with and kept resident (`keep_drawn_pipeline`, under the commit guard).
    // Leonida: Mandy's `library::wanted_early` for a compute one (with `LEONIDA_EARLY_ALL=1`, every one), and
    // a graphics one Mandy's early list holds kept resident ([`keep_drawn_pipeline`]); counted as Mandy's
    // (`super::library::EARLY`).
    let early = starts_early(&p);
    let queued = early || queues_at_creation(in_play(), queue_in_play(), p.computes());
    if queued && !p.computes() && drawn_first() && drawn_before(&p.key) {
        p.drawn.store(true, Ordering::Relaxed);
    }
    if early {
        super::library::EARLY.fetch_add(1, Ordering::Relaxed);
        queue(&p);
    } else if queued {
        // In play, the title creates what it will draw soon (a new area's): made now by the capped workers as
        // nothing asks for it, so its first draw finds it, or its blob (one with its blob on disk is passed
        // over, `super::library::unless_kept`; one made is let go with its blob kept, `Pending::make`).
        // Its first draw puts it among the asked for ([`ready_for`]). The in-play backlog ([`BACKLOG`]).
        QUEUED_IN_PLAY.fetch_add(1, Ordering::Relaxed);
        queue_with(&p, true);
    }
    // `LEONIDA_QUAD_PREWARM`: a creation before the render phases (the menu's
    // set, the world's load) has its quad mask variant queued with it, so
    // that the workers make both, and keep it (`keeps_quad_variant`,
    // under the commit guard). Without it, on a start with no list of
    // variants (a new install) each variant's first draw finds none: drawn
    // whole with its base pipeline until the workers have made it
    // (`BudgetedWait::SkipQuadVariant`, the dithered fade-in flickering), or
    // made on the draw thread with `LEONIDA_QUAD_VARIANT_WAIT=1`. `shared` and
    // the queue hand back the one already queued or made, so a variant is
    // never queued twice.
    if quad_prewarm()
        && !PHASES_DONE.load(Ordering::Relaxed)
        && let Some(g) = p.graphics.as_deref()
        && g.takes_quad_mask()
    {
        let q = shared(Pending::quad_of(&p));
        if q.made.get().is_none() {
            queue(&q);
            QUAD_AT_CREATION.fetch_add(1, Ordering::Relaxed);
        }
    }
    p
}

/// Leonida: whether the title's creation of `p` starts it ([`on_creation`]): a compute one by Mandy's
/// `library::wanted_early` (in her early list, or every one with `LEONIDA_EARLY_ALL=1`), a graphics one by
/// [`keep_drawn_pipeline`], or one the world's load keeps ([`starts_at_creation`]).
fn starts_early(p: &Pending) -> bool {
    let used = if p.computes() {
        super::library::wanted_early(&p.key)
    } else {
        keep_drawn_pipeline(&p.key)
    };
    starts_at_creation(used, p.world.load(Ordering::Relaxed))
}

/// Leonida (Mandy's `make::early_start` with `library::wanted_early`, by default): whether the title's creation
/// of a pipeline starts it: one an earlier run drew or dispatched with (`used`: `early-pipelines.txt`), made
/// from its blob and kept, or one the world's load keeps (`world`, `LEONIDA_KEEP_WORLD_LOAD=1`). Every other
/// is made from its blob at its first draw or dispatch ([`ready`]): nothing is made in the background for
/// being created, as the first start (`leonida first-start`) made every pipeline of the list before the title.
fn starts_at_creation(used: bool, world: bool) -> bool {
    used || world
}

/// Whether the title's creation of a pipeline not started early ([`starts_early`]) queues it: a graphics one
/// (not `compute`: a compute pipeline is kept once made, [`Pending::make`], and one never dispatched would be
/// held for nothing) in play (`in_play`, [`in_play`]), unless `LEONIDA_PIPELINE_QUEUE_IN_PLAY=0` (`on`).
/// While the title loads, and in the first start, nothing changes: made at its first draw or dispatch.
///
/// Adapted from skuza-oss/vodka `created` (GPL-3.0-or-later, `6ac2444` and later): its creations are queued as
/// made; here only graphics ones in play, and the queue's worker passes over one whose blob is on disk.
fn queues_at_creation(in_play: bool, on: bool, compute: bool) -> bool {
    in_play && on && !compute
}

/// `LEONIDA_PIPELINE_QUEUE_IN_PLAY=0`: the title's creations in play are not queued ([`queues_at_creation`]).
fn queue_in_play() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !matches!(
            std::env::var("LEONIDA_PIPELINE_QUEUE_IN_PLAY").ok().as_deref().map(str::trim),
            Some("0" | "off" | "false")
        );
        if !on {
            tracing::info!("pipelines: the title's creations in play wait for their first draw (LEONIDA_PIPELINE_QUEUE_IN_PLAY=0)");
        }
        on
    })
}

/// `LEONIDA_PIPELINE_DRAWN_FIRST=0`: the graphics pipelines are made in the order they were queued, drawn with
/// before or not ([`Queue::drawn`]).
fn drawn_first() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_PIPELINE_DRAWN_FIRST");
        tracing::info!(on, "pipelines: those earlier runs drew with are made ahead of the others (LEONIDA_PIPELINE_DRAWN_FIRST)");
        on
    })
}

/// The title's creations queued in play ([`queues_at_creation`]).
static QUEUED_IN_PLAY: AtomicU64 = AtomicU64::new(0);

/// Pipelines made and kept because the title created them during its
/// world's load ([`Pending::world`]).
static WORLD_LOAD_KEPT: AtomicU64 = AtomicU64::new(0);

/// The most creations the world's load marks to keep: the world's first
/// second made 139 at their draws in one run, so this covers the entry burst
/// while bounding what an 8-12 GB card or a 16-32 GB PC holds extra.
const WORLD_LOAD_MAX: u64 = 256;

/// Creations the world's load has marked ([`world_load_admits`]).
static WORLD_LOAD_MARKED: AtomicU64 = AtomicU64::new(0);

/// Whether one more creation in the world's load may be marked to keep: not
/// past [`WORLD_LOAD_MAX`], and not once Windows commit headroom is low (the
/// same 4 GiB floor that pauses drawn-pipeline retention).
fn world_load_admits(p: &Pending) -> bool {
    if p.world.load(Ordering::Relaxed) {
        return true;
    }
    let marked = WORLD_LOAD_MARKED.load(Ordering::Relaxed);
    if world_load_reads_commit(marked) && !DRAWN_COMMIT_LOW.load(Ordering::Relaxed) {
        refresh_drawn_commit_guard();
    }
    if !world_load_may_mark(marked, DRAWN_COMMIT_LOW.load(Ordering::Relaxed)) {
        return false;
    }
    WORLD_LOAD_MARKED.fetch_add(1, Ordering::Relaxed) < WORLD_LOAD_MAX
}

/// Whether [`world_load_admits`] reads the system's commit first, with
/// `marked` creations marked so far: at every [`DRAWN_COMMIT_CHECK_STRIDE`]th
/// one, while the load still marks. Once [`WORLD_LOAD_MAX`] (a multiple of
/// the stride) is reached the count stands still, and every later creation
/// of the load would read the commit again, one at a time under the guard's
/// lock: a call that walks every process of the system, a few ms each, with
/// nothing left to decide.
fn world_load_reads_commit(marked: u64) -> bool {
    marked < WORLD_LOAD_MAX && marked.is_multiple_of(DRAWN_COMMIT_CHECK_STRIDE)
}

/// [`world_load_admits`] for `marked` creations so far and the commit guard.
fn world_load_may_mark(marked: u64, commit_low: bool) -> bool {
    kept_under_commit_guard(marked < WORLD_LOAD_MAX, commit_low)
}

/// Whether `LEONIDA_KEEP_WORLD_LOAD` keeps the pipelines made for the world's
/// load: opt-in, only when it is `1`.
fn parse_keep_world_load(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

fn keep_world_load() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| parse_keep_world_load(std::env::var("LEONIDA_KEEP_WORLD_LOAD").ok().as_deref()))
}

/// The detour of the title's render-phase build is placed
/// ([`render_phases_hooked`]): only then is [`render_phases_built`] called,
/// so only then can [`PHASES_DONE`] close the world-load window.
static PHASES_HOOKED: AtomicBool = AtomicBool::new(false);

/// When (host ms) the title's first batch of pipelines was made
/// ([`progress`]); 0 while it is not.
static BATCH_MADE_MS: AtomicU64 = AtomicU64::new(0);

/// The longest the world-load window stays open after the first batch was
/// made, in case the render phases are never built (a title left at its
/// menu).
const WORLD_LOAD_WINDOW_MS: u64 = 600_000;

/// The title's first batch is made: opens the world-load window
/// ([`in_world_load`]). The clock is read only with `LEONIDA_KEEP_WORLD_LOAD=1`.
fn note_batch_made() {
    if keep_world_load() {
        BATCH_MADE_MS.store(crate::host::now_ms().max(1), Ordering::Relaxed);
    }
}

/// Called when the detour of the title's render-phase build is placed.
pub(crate) fn render_phases_hooked() {
    PHASES_HOOKED.store(true, Ordering::Relaxed);
}

/// Whether a creation now falls in the world's load: the render-phase
/// detour is placed, the title's first batch is made, the phases are not
/// built yet, and the batch was made less than [`WORLD_LOAD_WINDOW_MS`]
/// ago. Without the detour nothing would close the window, so it never
/// opens.
fn in_world_load(hooked: bool, phases_done: bool, batch_made_ms: u64, now_ms: u64) -> bool {
    hooked
        && !phases_done
        && batch_made_ms != 0
        && now_ms.saturating_sub(batch_made_ms) < WORLD_LOAD_WINDOW_MS
}

/// The title's first creation of a pipeline: the thread that says when the
/// title's first batch is made starts ([`progress`]). Nothing else is
/// queued: the pipelines the title ever created were made before it by the
/// first start (`leonida first-start`), and each is made from its blob at
/// its first draw or dispatch, or at its creation when an earlier run used
/// it ([`starts_at_creation`]).
///
/// Leonida (this base): beta's warm manifest, which this loaded, went with Mandy's blobs.
fn first_creation() {
    progress();
    // What the driver reads at the first shader it does not know, before the
    // world rather than in it (`LEONIDA_DRIVER_CACHE_WARM`).
    crate::drivercache::warm();
}

/// `LEONIDA_QUAD_PREWARM=1`: [`created`] also prewarms the quad
/// mask variant of every pipeline that can take the mask
/// (`GraphicsState::takes_quad_mask`), not only those a draw asked for in an
/// earlier run. Opt-in: upstream's #109 narrowed the startup prewarm to
/// previously used variants because guessing caused real creations on warm
/// starts. Since v1.2.1 every quad mask variant made is kept resident while
/// the commit headroom holds (`keeps_quad_variant`), so the guessed ones cost
/// memory too; the drawn-pipeline commit guard pauses that.
fn quad_prewarm() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_quad_prewarm(std::env::var("LEONIDA_QUAD_PREWARM").ok().as_deref());
        if on {
            tracing::info!("pipelines (LEONIDA_QUAD_PREWARM): quad mask variants of every depth-tested triangle pipeline are prewarmed");
        }
        on
    })
}

/// The value of `LEONIDA_QUAD_PREWARM`: on only for `1`.
fn parse_quad_prewarm(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Quad mask variants queued with their pipeline's creation before the
/// render phases (`LEONIDA_QUAD_PREWARM`).
static QUAD_AT_CREATION: AtomicU64 = AtomicU64::new(0);

/// How long the workers' queue stays empty before the title's first batch
/// counts as made ([`progress`]): the menu's own first batch is created
/// within 4 s of the first creation, far faster than the workers make it,
/// so a queue that long empty has no more coming then.
const BATCH_EMPTY: Duration = Duration::from_secs(3);

/// The title's render phases are built ([`render_phases_built`]): its
/// creations from then are in play.
static PHASES_DONE: AtomicBool = AtomicBool::new(false);

/// Called on the title's thread at the end of the routine that builds its
/// render phases (`frame_render_phases_create`): its creations from then
/// are in play (the world-load window closes, `LEONIDA_KEEP_WORLD_LOAD`;
/// `LEONIDA_QUAD_PREWARM` stops). Nothing waits here: the title's
/// pipelines were made before it by the first start.
pub fn render_phases_built() {
    PHASES_DONE.store(true, Ordering::Relaxed);
    tracing::info!(
        queued_now = WAITING.load(Ordering::Relaxed),
        in_game_workers = in_game_worker_cap(),
        geometry_waited = wait_pipelines(),
        "pipelines: the title's render phases are built (in play from now)"
    );
    if keep_world_load() {
        tracing::info!(
            world_load_kept = WORLD_LOAD_KEPT.load(Ordering::Relaxed),
            world_load_marked = WORLD_LOAD_MARKED.load(Ordering::Relaxed),
            "pipelines (LEONIDA_KEEP_WORLD_LOAD): the world's load is over"
        );
    }
}

/// Pipelines made of those ever queued (by workers and by title threads).
static FINISHED: AtomicU64 = AtomicU64::new(0);

/// Pipelines not made because `warm-bad.txt` lists them ([`Pending::make`]).
static NOT_MADE_BAD: AtomicU64 = AtomicU64::new(0);

/// Pipelines whose making panicked and that were ended unmade
/// ([`Pending::make_unwinding`]).
static MAKE_PANICKED: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    /// For the tests on this thread: whether the title is in play.
    pub(crate) static TEST_IN_PLAY: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// For tests: a graphics state with the depth test and a depth format, or without, and so many colour targets.
#[cfg(test)]
pub(crate) fn state_for_a_test(depth_test: bool, depth_format: bool, targets: u32) -> GraphicsState {
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_UNKNOWN};
    let mut g = GraphicsState::default();
    g.depth.DepthEnable = depth_test.into();
    g.depth_format = if depth_format { DXGI_FORMAT_D32_FLOAT } else { DXGI_FORMAT_UNKNOWN };
    g.targets.NumRenderTargets = targets;
    for f in g.targets.RTFormats.iter_mut().take(targets as usize) {
        *f = DXGI_FORMAT_R8G8B8A8_UNORM;
    }
    g
}

/// For tests: a pipeline of the state `g` whose host pipeline `made` is there.
#[cfg(test)]
pub(crate) fn made_for_a_test(key: &str, g: Option<GraphicsState>, made: HostPipeline) -> Arc<Pending> {
    let mut p = Pending::new(Vec::new(), g.map(Arc::new));
    p.key = key.to_owned();
    assert!(p.made.set(Some(made)).is_ok());
    Arc::new(p)
}

/// Leonida (tests): a pipeline refused because `warm-bad.txt` lists its key `key`, as [`Pending::make`] refuses it.
#[cfg(test)]
pub(crate) fn refused_for_a_list(key: &str) -> Arc<Pending> {
    refused_with(key, None)
}

/// Leonida (tests): [`refused_for_a_list`] with a depth test the nearer pixel passes, or every one.
#[cfg(test)]
pub(crate) fn refused_with_a_depth_test(key: &str, nearer: bool) -> Arc<Pending> {
    use windows::Win32::Graphics::Direct3D12::{D3D12_COMPARISON_FUNC_ALWAYS, D3D12_COMPARISON_FUNC_LESS_EQUAL};
    refused_with_the_test(key, if nearer { D3D12_COMPARISON_FUNC_LESS_EQUAL } else { D3D12_COMPARISON_FUNC_ALWAYS })
}

/// [`refused_with_a_depth_test`] whose depth test the farther pixel passes.
#[cfg(test)]
pub(crate) fn refused_keeping_the_farther(key: &str) -> Arc<Pending> {
    refused_with_the_test(key, windows::Win32::Graphics::Direct3D12::D3D12_COMPARISON_FUNC_GREATER_EQUAL)
}

#[cfg(test)]
fn refused_with_the_test(key: &str, test: windows::Win32::Graphics::Direct3D12::D3D12_COMPARISON_FUNC) -> Arc<Pending> {
    let mut g = GraphicsState::default();
    g.depth.DepthEnable = true.into();
    g.depth.DepthFunc = test;
    refused_with(key, Some(Arc::new(g)))
}

#[cfg(test)]
fn refused_with(key: &str, state: Option<Arc<GraphicsState>>) -> Arc<Pending> {
    let mut p = Pending::new(Vec::new(), state);
    p.key = key.to_owned();
    super::guard::bad_keys(|keys| keys.insert(p.key.clone(), "exit code: 0xc0000005".to_owned()));
    p.make();
    Arc::new(p)
}

/// Leonida: whether `p` was refused because `warm-bad.txt` lists it ([`Pending::make`]): a
/// draw or dispatch with it is dropped for that, which `crate::draw` counts apart.
pub(crate) fn listed_out(p: &Pending) -> bool {
    p.listed.load(Ordering::Relaxed)
}

/// Whether a draw may go without `p` for some frames: while it is made ([`ready_for`], `may_skip` as there), and once it
/// is, where its first bind would meet a making (`super::apart`).
pub(crate) fn may_go_without(p: &Pending, may_skip: impl FnOnce() -> bool) -> bool {
    goes_without(p, in_play(), may_skip)
}

/// [`may_go_without`], in play or not.
fn goes_without(p: &Pending, in_play: bool, may_skip: impl FnOnce() -> bool) -> bool {
    skips_draw(p.is_async_geometry(), in_play, wait_pipelines(), may_skip)
}

/// Whether variant `p` is not made and nobody asked for it yet, and its first ask waits for nothing.
#[inline]
pub(crate) fn unasked(p: &Pending) -> bool {
    p.made.get().is_none() && p.asked.load(Ordering::Relaxed) == u64::MAX && !p.lasting() && !quad_variant_waits()
}

/// Whether the making of `p` ended without a host pipeline.
pub(crate) fn refused(p: &Pending) -> bool {
    matches!(p.made.get(), Some(None))
}

/// One left the queue made.
fn finished() {
    FINISHED.fetch_add(1, Ordering::Relaxed);
    if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
        say_drained();
    }
}

/// Leonida (this base, review A M1): what a pipeline worker does after each pipeline it made, after [`finished`]: the
/// lists beside the blobs written when their time has come (Mandy's `library::save(false)`, which her workers called
/// after a pipeline). Not the host's sweep: that runs on the thread that submits the title's work.
pub(super) fn save_after_making() {
    super::library::save(false);
}

/// Starts the thread that says when the title's first batch of pipelines
/// is made (the queue empty for [`BATCH_EMPTY`] after the first creation),
/// which opens the world-load window ([`note_batch_made`]), and that
/// samples Windows commit for the guard of the resident pipelines.
fn progress() {
    let spawned = std::thread::Builder::new().name("leonida-pipelines-progress".into()).spawn(|| {
        let mut empty_since: Option<Instant> = None;
        let mut said = false;
        let mut last_commit_sample = Instant::now();
        let mut commit_warning_active = false;
        let mut code = super::code::Rest::default();
        let mut freed = Freed::default();
        loop {
            std::thread::sleep(Duration::from_millis(250));
            super::entry::save(crate::host::now_ms());
            if freed.look(in_play() && !holds_back(), WAITING.load(Ordering::Relaxed)) {
                // Those set aside sleep for a second at a time: up now, whatever is queued may be next.
                ASKED_ONLY.notify_all();
            }
            let paused = DRAWN_COMMIT_LOW.load(Ordering::Relaxed);
            if commit_sample_wanted(keep_graphics_pipelines(), keep_drawn_pipelines_enabled(), paused)
                && last_commit_sample.elapsed() >= COMMIT_SAMPLE_INTERVAL
            {
                last_commit_sample = Instant::now();
                let _one = GUARD_REFRESH.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(commit) = SystemCommit::sample() {
                    if keep_graphics_pipelines() {
                        let low = commit.headroom() < LOW_COMMIT_HEADROOM_BYTES;
                        if low && !commit_warning_active {
                            commit.report(LOW_COMMIT_HEADROOM_BYTES, "running");
                        }
                        commit_warning_active = low;
                    }
                    // Every sample, not only a low one: a pause ends once
                    // the headroom is back (upstream #2446). A paused guard is
                    // looked at whatever the settings: a quad mask variant's
                    // worker pauses it with drawn-pipeline retention off.
                    if keep_drawn_pipelines_enabled() || DRAWN_COMMIT_LOW.load(Ordering::Relaxed) {
                        apply_drawn_commit_guard(&commit);
                    }
                }
            }
            if said {
                // Once the first batch is made, and in the world: what it was made of may go.
                code.look(WAITING.load(Ordering::Relaxed) > 0 || !in_play());
                continue;
            }
            if WAITING.load(Ordering::Relaxed) > 0 {
                empty_since = None;
                continue;
            }
            let since = *empty_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= BATCH_EMPTY {
                said = true;
                note_batch_made();
                let (shader_cache_hits, shader_cache_misses) = crate::shader_cache::counts();
                // The `_s` times are thread-seconds summed over every
                // thread since the start, as in the "host pipelines: all
                // made" line: they run past the wall time with workers
                // side by side.
                let secs = |ns: &AtomicU64| ns.load(Ordering::Relaxed) as f64 / 1e9;
                tracing::info!(
                    made = FINISHED.load(Ordering::Relaxed),
                    resident_graphics = KEPT_FOR_DRAWS.load(Ordering::Relaxed),
                    loaded_with_blob = super::library::LOADED.load(Ordering::Relaxed),
                    skipped_with_blob = PASSED_OVER.load(Ordering::Relaxed),
                    created_without_blob = super::library::MADE.load(Ordering::Relaxed),
                    translating_s = format_args!("{:.1}", secs(&super::TRANSLATION_NS[0])),
                    waiting_for_translations_s = format_args!("{:.1}", secs(&super::TRANSLATION_NS[1])),
                    workers_making_s = format_args!("{:.1}", secs(&WORKER_NS[1])),
                    pipeline_queue_peak = BATCH_PEAK.load(Ordering::Relaxed),
                    not_made_warm_bad = NOT_MADE_BAD.load(Ordering::Relaxed),
                    not_made_panicked = MAKE_PANICKED.load(Ordering::Relaxed),
                    shader_cache_hits,
                    shader_cache_misses,
                    worker_priority_boosts = BOOSTS.load(Ordering::Relaxed),
                    "pipelines: every queued one is made"
                );
                if quad_prewarm() {
                    tracing::info!(
                        quad_variants_at_creation = QUAD_AT_CREATION.load(Ordering::Relaxed),
                        "pipelines (LEONIDA_QUAD_PREWARM): quad mask variants queued with their pipeline's creation"
                    );
                }
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "pipelines: no thread to say when the first batch is made");
        note_batch_made();
    }
}

/// The stretches in play in which the workers did not hold back ([`holds_back`]), for the log.
#[derive(Default)]
struct Freed {
    /// Pipelines queued as the stretch began, and the looks since.
    began: Option<(u64, u32)>,
    said: u32,
}

impl Freed {
    /// A look, four a second: whether the title is in play and they are `free` now, with so many `queued`. Whether to
    /// wake them. The first 16 stretches of a second and more with something queued are said as they end.
    fn look(&mut self, free: bool, queued: u64) -> bool {
        match (&mut self.began, free) {
            (Some((_, looks)), true) => *looks += 1,
            (None, true) if queued != 0 => self.began = Some((queued, 0)),
            (Some((before, looks)), false) => {
                if *looks >= 4 && self.said < 16 {
                    self.said += 1;
                    tracing::info!(
                        s = f64::from(*looks) / 4.0,
                        queued_before = *before,
                        queued_now = queued,
                        "pipelines: the title drew no world, or stood for a pipeline: every worker made them meanwhile"
                    );
                }
                self.began = None;
            }
            _ => {}
        }
        free && queued != 0
    }
}

/// Title pipelines created (with shaders): graphics and mesh, compute.
static CREATED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The frame a wait budget belongs to (none before the first wait) and what
/// was waited of it, or is taken by a thread waiting now.
type FrameSpent = (Option<u64>, Duration);

/// Waits for `p` while frame `frame` has budget left ([`WAIT_BUDGET`]).
///
/// The frame's budget is one for all threads together: a thread that
/// waits takes what is left of it and gives back what it did not use.
/// Counted only when a wait had ended, the budget was one per thread: each
/// of the title's five recording threads began its first wait of a frame
/// with nothing counted yet and waited the whole half second, 2.5 s of
/// waiting in every frame in which pipelines were being made (several runs:
/// "2504 ms waiting for pipelines" in each such frame).
///
/// The budget is the newest frame's: a thread still recording an older
/// frame when a newer one has begun gets nothing. Reset for it, the count
/// went back to that older frame, the next thread on the newer frame reset
/// it again, and each of them waited a whole budget (upstream #4270).
fn run_with_frame_budget(
    spent_lock: &Mutex<FrameSpent>,
    budget: Duration,
    frame: u64,
    f: impl FnOnce(Duration),
) {
    let left = {
        let mut spent = spent_lock.lock().unwrap_or_else(|e| e.into_inner());
        match spent.0 {
            Some(newest) if frame < newest => Duration::ZERO,
            Some(newest) if frame == newest => {
                let left = budget.saturating_sub(spent.1);
                spent.1 += left;
                left
            }
            // No frame yet, or a newer one: its budget begins, taken whole.
            _ => {
                *spent = (Some(frame), budget);
                budget
            }
        }
    };
    if left.is_zero() {
        return;
    }
    let started = Instant::now();
    f(left);
    let whole = started.elapsed();
    BLOCKED_US.fetch_add(whole.as_micros() as u64, Ordering::Relaxed);
    let waited = whole.min(left);
    {
        let mut spent = spent_lock.lock().unwrap_or_else(|e| e.into_inner());
        // A frame that began meanwhile has its own budget.
        if spent.0 == Some(frame) {
            spent.1 = spent.1.saturating_sub(left - waited);
        }
    }
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(crate::copystat::C::PipelineWaitUs, whole.as_micros() as u64);
}

fn wait(p: &Pending, frame: u64) {
    let _zone = leonida_tracy::zone!("pipeline: wait in the frame's budget");
    // The frame the budget belongs to, and what was waited of it (or is
    // taken by a thread waiting now).
    static SPENT: Mutex<FrameSpent> = Mutex::new((None, Duration::ZERO));
    run_with_frame_budget(&SPENT, WAIT_BUDGET, frame, |left| {
        // (A graphics pipeline takes a driver well under the budget mostly;
        // one made here can take longer, and the frame's budget is spent then.)
        if !p.computes() && claim(p) {
            make_here(p);
        } else {
            until_made(p, left);
        }
    });
}

/// Waits up to `budget` per title frame (shared across all threads) for a
/// worker to finish `p`, never calling `make_here()` on the title thread.
fn wait_budgeted(p: &Pending, frame: u64, budget: Duration) {
    let _zone = leonida_tracy::zone!("pipeline: budgeted worker wait");
    static SPENT: Mutex<FrameSpent> = Mutex::new((None, Duration::ZERO));
    run_with_frame_budget(&SPENT, budget, frame, |left| {
        until_made(p, left);
    });
}

/// Where a pipeline stands with the makers.
const NOT_QUEUED: u8 = 0;
/// Listed, or created by the title, and asked for by nothing yet.
const QUEUED: u8 = 1;
/// A draw or dispatch asks for it now ([`ready`]): ahead of the queued.
const REQUESTED: u8 = 2;
const MAKING: u8 = 3;

/// How far into the graphics lane [`Queue::pop`] looks for a pipeline
/// whose new shaders no other worker is compiling: a material's variants
/// run to more than 64 in the world's load (a model of the queue over its
/// 22,882 pipelines left 441 such starts at 64, 4 at 256).
const GRAPHICS_SCAN: usize = 256;

/// How many pipelines of [`Queue::drawn`] are made in a row while others wait.
const DRAWN_IN_A_ROW: u8 = 3;

struct Queue {
    /// The compute pipelines earlier runs asked for, by their place among those ([`super::entry`]): what the
    /// first frames of the world will wait for in full, made before all else nobody asks for yet.
    compute_first: BTreeMap<u32, Arc<Pending>>,
    /// The other compute pipelines, made ahead of the graphics variants: the slowest
    /// to make start with every worker free, not as the last few. (Each
    /// lane in the order queued: largest shaders first took a quarter
    /// longer, 2,164 s against 1,731 s for the whole set made anew.)
    compute_queued: VecDeque<Arc<Pending>>,
    /// The graphics pipelines earlier runs drew with ([`Pending::drawn`]): in the same place the title creates
    /// hundreds more that nothing ever drew with, and in the order they came a pipeline sure to be drawn waited
    /// behind them, its first draws left out meanwhile. Three of these are made for each of the others
    /// ([`Queue::pop_graphics`]). (origin: NOTICE.md)
    drawn: VecDeque<Arc<Pending>>,
    /// How many of them were made since the last of the others.
    in_a_row: u8,
    /// The other graphics pipelines.
    queued: VecDeque<Arc<Pending>>,
    requested: VecDeque<Arc<Pending>>,
    /// Pipelines asked for whose draws have gone without them for [`STARVED_MS`] ([`starving`]), in the
    /// order they got there: taken before every other, by every worker ([`Queue::pop_of`]). The longest
    /// missing first, not the latest asked for.
    starved: VecDeque<Arc<Pending>>,
    /// Every shader a popped pipeline had ([`Pending::stage_keys`]): the
    /// first pipeline with one has the driver compile it.
    started: BTreeSet<usize>,
    /// Of those, the ones the first pipeline is still being made with, and
    /// by which worker: until that worker pops again ([`Queue::done`]).
    compiling: Vec<(usize, usize)>,
}

impl Queue {
    const fn new() -> Self {
        Self {
            compute_first: BTreeMap::new(),
            compute_queued: VecDeque::new(),
            drawn: VecDeque::new(),
            in_a_row: 0,
            queued: VecDeque::new(),
            requested: VecDeque::new(),
            starved: VecDeque::new(),
            started: BTreeSet::new(),
            compiling: Vec::new(),
        }
    }

    /// Whether a pipeline may be queued (one claimed since counts until it is passed over).
    fn has_jobs(&self) -> bool {
        !(self.starved.is_empty()
            && self.requested.is_empty()
            && self.compute_first.is_empty()
            && self.compute_queued.is_empty()
            && self.drawn.is_empty()
            && self.queued.is_empty())
    }

    /// Worker `worker` made what it popped last, or left ([`Leaving`]).
    fn done(&mut self, worker: usize) {
        self.compiling.retain(|&(w, _)| w != worker);
    }

    /// Queues a pipeline, or puts a queued one among those asked for.
    /// Returns whether it is new to the queue, or `None` if nothing changed.
    fn push(&mut self, p: &Arc<Pending>, priority: u8) -> Option<bool> {
        let prev = p.queue_state.load(Ordering::Relaxed);
        if prev >= priority {
            return None;
        }
        p.queue_state.store(priority, Ordering::Relaxed);
        if priority == REQUESTED {
            self.requested.push_back(p.clone());
        } else if p.computes() {
            // (Two pipelines with one place, of a list written by hand: the second waits with the others.)
            match p.entry {
                Some(place) if !self.compute_first.contains_key(&place) => drop(self.compute_first.insert(place, p.clone())),
                _ => self.compute_queued.push_back(p.clone()),
            }
        } else if p.drawn.load(Ordering::Relaxed) {
            self.drawn.push_back(p.clone());
        } else {
            self.queued.push_back(p.clone());
        }
        Some(prev == NOT_QUEUED)
    }

    /// The next pipeline for worker `worker` to make, marked as being made
    /// by it ([`Pending::maker`]) under the queue's lock.
    fn pop(&mut self, worker: usize) -> Option<Arc<Pending>> {
        self.pop_of(worker, true)
    }

    /// [`Queue::pop`] of the pipelines a draw asks for only: for a worker past the cap in play ([`works_now`]).
    fn pop_asked(&mut self, worker: usize) -> Option<Arc<Pending>> {
        self.pop_of(worker, false)
    }

    /// [`Queue::pop`], of every lane (`all`) or of the asked for only.
    fn pop_of(&mut self, worker: usize, all: bool) -> Option<Arc<Pending>> {
        self.done(worker);
        // The starved first, oldest first ([`Queue::starved`]); then the asked for. Either entry can have been
        // claimed by a title thread ([`claim`]) or taken from the other lane: passed over then.
        let asked = |p: &Arc<Pending>| p.queue_state.load(Ordering::Relaxed) == REQUESTED;
        let requested = std::iter::from_fn(|| self.starved.pop_front())
            .find(asked)
            .or_else(|| std::iter::from_fn(|| self.requested.pop_front()).find(asked));
        // A queued entry can have been asked for since, and claimed.
        let p = match requested {
            Some(p) => p,
            None if !all => return None,
            None => std::iter::from_fn(|| self.compute_first.pop_first().map(|(_, p)| p))
                .chain(std::iter::from_fn(|| self.compute_queued.pop_front()))
                .find(|p| p.queue_state.load(Ordering::Relaxed) == QUEUED)
                .or_else(|| self.pop_graphics())?,
        };
        for key in p.stage_keys() {
            if self.started.insert(key) {
                self.compiling.push((worker, key));
            }
        }
        p.queue_state.store(MAKING, Ordering::Relaxed);
        p.maker.store(worker_id(worker), Ordering::Release);
        Some(p)
    }

    /// The first queued graphics pipeline none of whose shaders another
    /// worker is compiling for the first time, within [`GRAPHICS_SCAN`] of
    /// the front; else the front one. The host driver compiles each new
    /// shader at the pipeline it first comes with and reuses it whatever
    /// the partner or state (NVIDIA, cold cache: 5.0 s for a pipeline with
    /// a new mesh and pixel shader, 37 ms with both compiled), and the title
    /// creates a material's variants one after another. Taken in order, 12
    /// workers started 5,943 of the world load's 22,882 pipelines while one
    /// of their shaders was being compiled elsewhere, and the driver compiled
    /// it again: 8,354 s of process time; 7 such starts and 7,164 s (-14 %)
    /// with this (2,000 of them: 1,151-1,177 s against 856-907 s).
    /// Only the order changes, never what is made.
    ///
    /// Of the two lanes, the pipelines earlier runs drew with ([`Queue::drawn`]) first, and after
    /// [`DRAWN_IN_A_ROW`] of them one of the others; the lane whose turn it is not where the other has none
    /// that is free of a shader being compiled.
    fn pop_graphics(&mut self) -> Option<Arc<Pending>> {
        // A queued entry can have been asked for since, and claimed.
        for lane in [&mut self.drawn, &mut self.queued] {
            while lane.front().is_some_and(|p| p.queue_state.load(Ordering::Relaxed) != QUEUED) {
                lane.pop_front();
            }
        }
        let compiling = &self.compiling;
        let free = |lane: &VecDeque<Arc<Pending>>| {
            lane.iter().take(GRAPHICS_SCAN).position(|p| {
                p.queue_state.load(Ordering::Relaxed) == QUEUED
                    && !p.stage_keys().any(|k| compiling.iter().any(|&(_, c)| c == k))
            })
        };
        let drawn = !self.drawn.is_empty() && (self.queued.is_empty() || self.in_a_row < DRAWN_IN_A_ROW);
        let (turn, other) = if drawn { (&self.drawn, &self.queued) } else { (&self.queued, &self.drawn) };
        let (drawn, at) = match free(turn) {
            Some(at) => (drawn, at),
            None => free(other).map_or((drawn, 0), |at| (!drawn, at)),
        };
        // (Counted only while others wait: the first of them to come is not made to wait for the row's end.)
        self.in_a_row = if drawn && !self.queued.is_empty() { self.in_a_row.saturating_add(1) } else { 0 };
        if drawn { self.drawn.remove(at) } else { self.queued.remove(at) }
    }
}
static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());

/// Held by a worker for its life: when it leaves (a panic out of a
/// pipeline's making), the shaders it was compiling are let go
/// ([`Queue::done`]). Without it they would stay marked as compiling, and
/// the graphics lane would pass over the pipelines that use them for as
/// long as another queued pipeline within [`GRAPHICS_SCAN`] of the front
/// is free: a delay until that runs out (and none for one a draw asks
/// for, made first all the same), not a wait forever. A source test
/// (`every_worker_holds_a_leaving_guard`) keeps it in the worker.
struct Leaving<'a> {
    queue: &'a Mutex<Queue>,
    worker: usize,
}

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).done(self.worker);
        if self.worker == 0 {
            // The one that always goes on ([`admission::Pool`]) is gone: the memory holds back none of the others any
            // more.
            MEMORY.lock().unwrap_or_else(|e| e.into_inner()).first_leaves();
        }
    }
}
static AVAILABLE: Condvar = Condvar::new();

/// Pipelines of the in-play backlog ([`Pending::backlog`]): queued at the title's creation in play, not
/// asked for and not made yet. The title's watchdog is fed while pipelines are queued ([`feeder`]) but not
/// for these: a backlog of a new area's creations, made over minutes by the capped workers, would keep it fed
/// for as long and hide a real hang.
static BACKLOG: AtomicU64 = AtomicU64::new(0);

/// Queues `p`, or puts it ahead of the queued for a draw that asks. Queue
/// changes and worker claims happen under the same lock.
fn start(p: &Arc<Pending>, priority: u8) {
    start_with(p, priority, false);
}

/// `p` leaves the in-play backlog ([`BACKLOG`]): asked for, or made (or passed over) by a worker or a
/// title thread.
fn left_backlog(p: &Pending) {
    if p.backlog.swap(false, Ordering::Relaxed) {
        BACKLOG.fetch_sub(1, Ordering::Relaxed);
    }
}

/// [`start`], for a pipeline of the in-play backlog (`backlog`, [`BACKLOG`]) when it is new to the queue.
fn start_with(p: &Arc<Pending>, priority: u8, backlog: bool) {
    // An ask looks under the lock ([`Queue::push`]): a worker may be about
    // to release the pipeline it is making ([`Pending::make`]). Not one asked for already: pushed as asked for,
    // its ask was set before ([`ready_for`]) and seen by the worker that takes it, which never releases it; so
    // each draw's ask of one not made yet costs no lock.
    if priority == REQUESTED && p.queue_state.load(Ordering::Relaxed) == REQUESTED {
        return;
    }
    if priority != REQUESTED && p.queue_state.load(Ordering::Relaxed) >= priority {
        return;
    }
    if !workers() {
        if p.queue_state.swap(MAKING, Ordering::Relaxed) == NOT_QUEUED {
            p.make();
        }
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if priority == REQUESTED {
        // Asked for: no longer the backlog's, counted for the watchdog's feeding.
        left_backlog(p);
    }
    if let Some(new) = push_and_wake(&mut queue, &AVAILABLE, &ASKED_ONLY, p, priority) {
        if new && backlog && !p.backlog.swap(true, Ordering::Relaxed) {
            BACKLOG.fetch_add(1, Ordering::Relaxed);
        }
        if new {
            let waiting = WAITING.fetch_add(1, Ordering::Relaxed) + 1;
            PEAK.fetch_max(waiting, Ordering::Relaxed);
            if BATCH_MADE_MS.load(Ordering::Relaxed) == 0 {
                BATCH_PEAK.fetch_max(waiting, Ordering::Relaxed);
            }
        }
    }
}

/// Pushes `p` into `queue` ([`Queue::push`]) and wakes a worker for it: one waiting on `available` (those
/// that take every pipeline), and for one asked for also one waiting on `asked` (the workers past the cap in
/// play take those too, [`works_now`]). Under the queue's lock.
fn push_and_wake(queue: &mut Queue, available: &Condvar, asked: &Condvar, p: &Arc<Pending>, priority: u8) -> Option<bool> {
    let new = queue.push(p, priority)?;
    available.notify_one();
    if priority == REQUESTED {
        asked.notify_one();
    }
    Some(new)
}

/// Where the workers past the cap in play wait ([`works_now`]): for a pipeline a draw asks for, which any
/// worker takes ([`start`]), or the end of play ([`ASKED_ONLY_LOOK`]).
static ASKED_ONLY: Condvar = Condvar::new();

/// How often a worker past the cap looks again whether the title still plays: a loading screen ends play with
/// no call of ours ([`in_play`]), and the workers past the cap then take every pipeline again.
const ASKED_ONLY_LOOK: Duration = Duration::from_secs(1);

/// What a worker takes from the queue now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Takes {
    /// Every pipeline.
    All,
    /// Those a draw asks for ([`works_now`]).
    Asked,
    /// None, for want of memory while the title loads ([`admission`]).
    Nothing,
}

fn next(worker: usize) -> Arc<Pending> {
    next_in(&QUEUE, &AVAILABLE, &ASKED_ONLY, ASKED_ONLY_LOOK, worker, |waiting| {
        let back = holds_back();
        match works_now(worker, back, in_game_worker_cap()) {
            Takes::All if waiting && !back && memory_holds(worker) => Takes::Nothing,
            takes => {
                if back {
                    memory_rests();
                }
                takes
            }
        }
    })
}

/// The memory's say over the workers while the title loads ([`admission`]): none until they are started, and with
/// `LEONIDA_PIPELINE_RECOVERY=0`.
static MEMORY: Mutex<admission::Pool> = Mutex::new(admission::Pool::new());
/// A loading asked [`MEMORY`] since the last play.
static MEMORY_ASKED: AtomicBool = AtomicBool::new(false);

/// Whether the memory keeps worker `worker` from another pipeline now. Asked under the queue's lock, right before it
/// takes one: one look at the memory every 100 ms, whoever asks.
fn memory_holds(worker: usize) -> bool {
    let mut memory = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
    MEMORY_ASKED.store(true, Ordering::Relaxed);
    let (holds, change) = memory.holds(worker, || super::headroom::sample(super::headroom::MAX_AGE), Instant::now());
    if let Some(c) = change {
        tracing::info!(
            workers = c.workers,
            of = c.of,
            why = c.cause.name(),
            commit_free_mb = ?c.commit_mb,
            ram_free_mb = ?c.phys_mb,
            "host pipeline workers: this many make pipelines now, by the memory free (LEONIDA_PIPELINE_RECOVERY)"
        );
    }
    holds
}

/// The title plays: its next loading is looked at anew.
fn memory_rests() {
    if MEMORY_ASKED.swap(false, Ordering::Relaxed) {
        MEMORY.lock().unwrap_or_else(|e| e.into_inner()).rest();
    }
}

/// The next pipeline for worker `worker` from `queue`. While it may take every pipeline (`takes`, told whether any is
/// queued) it waits on `available`; past the cap in play it takes only those a draw asks for ([`Queue::pop_asked`]:
/// the cap never keeps a draw from its pipeline, whatever the workers under it are doing), and waits for one on
/// `asked`, or `look` at most; held back by the memory, it looks again a moment later. A worker that finds itself set
/// aside after a wake on `available` passes the wake on: the queued pipeline it was for goes to a worker that may take
/// it (one `notify_one` from [`start`] is otherwise lost on a sleeper that cannot).
fn next_in(
    queue: &Mutex<Queue>,
    available: &Condvar,
    asked: &Condvar,
    look: Duration,
    worker: usize,
    takes: impl Fn(bool) -> Takes,
) -> Arc<Pending> {
    /// Where the workers the memory holds back wait: nothing wakes them but the time.
    static HELD: Condvar = Condvar::new();
    let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
    // Whether it waited elsewhere than on `available` last: a wake there is not one meant for the whole queue, and is
    // not passed on.
    let mut set_aside = false;
    loop {
        let takes = takes(queue.has_jobs());
        if takes == Takes::All {
            set_aside = false;
            if let Some(p) = queue.pop(worker) {
                return p;
            }
            queue = available.wait(queue).unwrap_or_else(|e| e.into_inner());
            continue;
        }
        if takes == Takes::Nothing {
            queue.done(worker);
        } else if let Some(p) = queue.pop_asked(worker) {
            return p;
        }
        if !set_aside {
            available.notify_one();
        }
        set_aside = true;
        let (elsewhere, long) = if takes == Takes::Nothing { (&HELD, admission::LOOK) } else { (asked, look) };
        queue = elsewhere.wait_timeout(queue, long).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// Whether worker `worker` takes every pipeline now, not only those a draw asks for: all of them while the
/// title loads (the first start's precompile, in its own processes, never comes here), shows its menu or stands
/// for a pipeline, the first `cap` ([`in_game_worker_cap`]) while they hold back for it (`back`, [`holds_back`]).
///
/// Adapted from skuza-oss/vodka `a89d025` (GPL-3.0-or-later): `Work::for_worker`; here a worker past the cap still takes
/// the pipelines asked for, whichever it is.
fn works_now(worker: usize, back: bool, cap: usize) -> Takes {
    if !back || worker < cap { Takes::All } else { Takes::Asked }
}

/// How many workers make the pipelines no draw asks for in play ([`works_now`]), by the PC: a sixth of the
/// logical processors, 1 to 3 (1 on 4 to 11, 2 on 12 to 17, 3 from 18). In play every worker (16 on 22 logical
/// processors) competed with the title's own threads, the driver's compile running on each, beside the frame.
/// While the title loads all of them make every pipeline; those a draw asks for any worker makes, always.
/// `LEONIDA_IN_GAME_PIPELINE_WORKERS=<n>` sets it (1 to 32; one at or past the workers' count is no cap).
///
/// Adapted from skuza-oss/vodka `a89d025` (GPL-3.0-or-later): `in_world_worker_cap`.
fn in_game_worker_cap() -> usize {
    static CAP: OnceLock<usize> = OnceLock::new();
    *CAP.get_or_init(|| {
        let logical = leonida_core::processors().map_or(4, |n| n.get());
        let raw = std::env::var("LEONIDA_IN_GAME_PIPELINE_WORKERS").ok();
        let (cap, valid) = in_game_workers_for(logical, raw.as_deref());
        if !valid {
            tracing::warn!(
                value = raw.as_deref().unwrap_or(""),
                default = cap,
                "host pipeline workers: LEONIDA_IN_GAME_PIPELINE_WORKERS is not a number from 1 to 32; the default is used"
            );
        }
        tracing::info!(
            in_game = cap,
            logical,
            set = raw.is_some() && valid,
            "host pipeline workers: in play, at most this many make the pipelines no draw asks for; any makes those \
             a draw asks for (LEONIDA_IN_GAME_PIPELINE_WORKERS)"
        );
        cap
    })
}

/// [`in_game_worker_cap`] for `logical` processors and the value of `LEONIDA_IN_GAME_PIPELINE_WORKERS`
/// (`raw`), and whether that value was taken: a number from 1 to 32 (one past 32 is taken as 32); unset, the
/// default; anything else (0, a word) the default, and not taken.
fn in_game_workers_for(logical: usize, raw: Option<&str>) -> (usize, bool) {
    let default = (logical / 6).clamp(1, 3);
    match raw.map(|v| v.trim().parse::<usize>()) {
        None => (default, true),
        Some(Ok(n)) if n >= 1 => (n.min(32), true),
        Some(_) => (default, false),
    }
}

/// How many workers make pipelines: three quarters of the logical
/// processors, 2 to 24. A worker is busy for the whole of a compile (the
/// driver's compiler runs on the calling thread), and the whole set is
/// made while the title loads, beside it. On a 32-thread PC (16 cores) the
/// driver's compiles run side by side, at a cost each: the 176 compute
/// pipelines over 0.2 s that one run made one or two at a time took 344 s
/// there, 427 s with eight in flight (1.24 times as long each)
/// and 710 s with 24 (an offline warm of that time on an empty cache, our
/// translation on the same threads, 2.06 times): 8 / 1.24 = 6.5 and
/// 24 / 2.06 = 11.7 compiles' worth at once. Offline, 32 threads made the
/// 83,579 listed pipelines anew in 253 s.
///
/// Fewer on a PC with less memory ([`default_workers_for`]).
/// `LEONIDA_PRELOAD_THREADS` (or `LEONIDA_PRELOAD_CPU`) sets the count:
/// `low`, `medium`, `high`, `max` or a number.
///
/// Also returns the memory free now, by which fewer of them work while there is not enough of it ([`admission`]): none
/// with a count asked for.
fn worker_count() -> (usize, Option<admission::Fit>) {
    let logical = leonida_core::processors().map_or(4, |n| n.get());
    let ram_gib = total_ram_gib();
    let card = compiling_for();
    let default = default_workers_for(logical, ram_gib).min(vendor_cap(card, ram_gib));
    let env_val = std::env::var("LEONIDA_PRELOAD_THREADS")
        .or_else(|_| std::env::var("LEONIDA_PRELOAD_CPU"))
        .ok();
    let asked = match env_val.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("low") => Some((logical / 4).max(1)),
        Some("medium" | "med") => Some((logical / 2).max(2)),
        Some("high") => Some((logical * 3 / 4).clamp(2, 24)),
        Some("max" | "full") => Some(logical.clamp(2, 32)),
        Some(n) => n.parse::<usize>().ok().map(|v| v.clamp(1, 32)),
        None => None,
    };
    let workers = asked.unwrap_or(default);
    tracing::info!(workers, logical, ram_gib = ?ram_gib, ?card, "host pipeline workers: started");
    (workers, asked.is_none().then(admission::Fit::now))
}

/// The most driver compiles at once on an AMD card: AMD's compiler (`amdxc64.dll`) has
/// crashed with more in flight in one process, other ports found (a fault inside the
/// driver, not a refusal). Asked counts (`LEONIDA_PRELOAD_THREADS`) are kept as asked.
const AMD_COMPILES: usize = 8;

/// The most driver compiles at once on an Intel card of a PC with `ram_gib` of memory: each
/// one of Intel's compiler (`igc-default64.dll`) takes up to 2 GB for itself. Another port saw
/// six at once page a 16 GB PC to a standstill, and seventeen end the process. A processor's own
/// graphics (`own_memory` false) shares that memory with the title and the compiler: two.
/// Asked counts are kept as asked.
// Adapted: see docs/credits.md.
fn intel_compiles(ram_gib: Option<u64>, own_memory: bool) -> usize {
    match ram_gib {
        _ if !own_memory => 2,
        Some(gb) if gb <= 16 => 3,
        Some(gb) if gb <= 24 => 4,
        _ => 6,
    }
}

/// The card this process compiles for, as far as [`vendor_cap`] asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Compiler {
    Amd,
    /// With memory of its own, or a processor's graphics.
    Intel { own_memory: bool },
    Other,
}

impl Compiler {
    /// Of a card of `vendor` with `vram_mb` MiB of its own. (An Arc A310 has 4 GB; what a
    /// processor's graphics keep to themselves is under 2.)
    fn of(vendor: crate::hwinfo::Vendor, vram_mb: u64) -> Compiler {
        match vendor {
            crate::hwinfo::Vendor::Amd => Compiler::Amd,
            crate::hwinfo::Vendor::Intel => Compiler::Intel { own_memory: vram_mb >= 3 << 10 },
            _ => Compiler::Other,
        }
    }
}

/// [`AMD_COMPILES`] on an AMD card, [`intel_compiles`] on an Intel one, no cap elsewhere.
fn vendor_cap(card: Compiler, ram_gib: Option<u64>) -> usize {
    match card {
        Compiler::Amd => AMD_COMPILES,
        Compiler::Intel { own_memory } => intel_compiles(ram_gib, own_memory),
        Compiler::Other => usize::MAX,
    }
}

/// The card this process compiles for: the host device's adapter once it is made (an NVIDIA
/// host is never taken for another, whatever else the PC holds), else the card DXGI puts
/// first for performance (`crate::hwinfo`), as a precompile that starts its processes before
/// any device asks.
fn compiling_for() -> Compiler {
    static FIRST: OnceLock<Compiler> = OnceLock::new();
    match crate::host::host_if_initialized() {
        Some(host) => {
            let vendor = crate::hwinfo::Vendor::of(host.adapter_vendor_id().unwrap_or(0));
            // (0x1022, AMD's processors' vendor id, is no graphics card's: as `Host::is_amd`.)
            Compiler::of(vendor, host.adapter_memory() >> 20)
        }
        None => *FIRST.get_or_init(|| {
            let pc = crate::hwinfo::detect();
            Compiler::of(pc.vendor, pc.vram_mb)
        }),
    }
}

/// Installed physical RAM in GiB (rounded down), or `None` if unavailable.
fn total_ram_gib() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: `dwLength` is initialized to the struct's exact size.
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 && mem.ullTotalPhys > 0 {
        Some(mem.ullTotalPhys >> 30)
    } else {
        None
    }
}

/// Default pipeline compiler worker count: scaled to CPU threads AND capped by
/// physical RAM so concurrent D3D12 driver compiles (~400–600 MB working set each)
/// do not exhaust system memory or thrash the pagefile on 16–32 GiB PCs.
///
/// Measured on 12 threads with 32 GiB, the whole set made anew (83,961
/// pipelines, the driver's own cache empty): 8 workers 2,104 s and 9.9 GB
/// private at most, 9 workers 1,854 s and 9.5 GB, 12 workers 1,723 s and
/// 11.5 GB with 13 GB of the PC's memory still free.
fn default_workers_for(logical: usize, ram_gib: Option<u64>) -> usize {
    let cpu_target = (logical * 3 / 4).clamp(2, 24);
    cpu_target.min(memory_cap(ram_gib)).max(2)
}

/// The most compiles this PC's memory lets run at once ([`memory_cap`] of
/// its installed memory): the precompile before the title caps its
/// processes by it (`super::precompile::compile_memory_cap`).
pub(super) fn compile_memory_cap() -> usize {
    let ram_gib = total_ram_gib();
    memory_cap(ram_gib).min(vendor_cap(compiling_for(), ram_gib))
}

/// The most workers a PC's memory lets compile at once.
fn memory_cap(ram_gib: Option<u64>) -> usize {
    // (A PC sold with n GiB reports a little under it: 31 for 32.)
    match ram_gib {
        Some(gb) if gb <= 16 => 4,
        Some(gb) if gb <= 24 => 6,
        Some(gb) if gb <= 32 => 12,
        Some(gb) if gb <= 64 => 16,
        Some(_) => 24,
        None => 8,
    }
}

/// The pipeline workers' stack size, if not the default (2 MiB).
///
/// The host driver compiles on these threads: under Wine, vkd3d-proton's
/// DXIL to SPIR-V translation recurses deep enough to pass 2 MiB on some of
/// the title's programs (taken from the Darner fork, `0a7cc751e`).
/// `LEONIDA_WORKER_STACK_MB=<n>` sets it (`0`: the default); unset, 64 MiB
/// under Wine, the default elsewhere. Reserved, not committed: it costs
/// address space, not memory.
fn worker_stack() -> Option<usize> {
    let mb = std::env::var("LEONIDA_WORKER_STACK_MB").ok().and_then(|v| v.trim().parse::<usize>().ok());
    match mb {
        Some(0) => None,
        Some(mb) => Some(mb.min(1024) << 20),
        None => crate::host::on_wine().then_some(64 << 20),
    }
}

/// Starts the workers ([`worker_count`]) on first use.
fn workers() -> bool {
    static RUNNING: OnceLock<bool> = OnceLock::new();
    *RUNNING.get_or_init(|| {
        let mut running = false;
        // Read and said here, not first under the queue's lock where the workers look at it ([`next`]).
        let _ = in_game_worker_cap();
        let (count, fit) = worker_count();
        let (mut started, mut first) = (0, false);
        for i in 0..count {
            let mut builder = std::thread::Builder::new().name(format!("leonida-pipelines-{i}"));
            if let Some(stack) = worker_stack() {
                builder = builder.stack_size(stack);
            }
            let spawned = builder.spawn(move || {
                    let _leaving = Leaving { queue: &QUEUE, worker: i };
                    register_worker(i);
                    // Its lock and mark ([`PRIORITY_LOCKS`], [`BOOSTED`]); a
                    // worker past them has its own, which no waiter raises by.
                    let spare = (Mutex::new(()), AtomicU8::new(BOOST_NONE));
                    let (lock, mark) = match (PRIORITY_LOCKS.get(i), BOOSTED.get(i)) {
                        (Some(lock), Some(mark)) => (lock, mark),
                        _ => (&spare.0, &spare.1),
                    };
                    let mut raised: Option<bool> = None;
                    // On the efficiency cores now ([`sync_worker_cores`]).
                    let mut on_slow_cores: Option<bool> = None;
                    loop {
                        let asked = Instant::now();
                        let p = next(i);
                        // A draw asked for it before this worker took it: a
                        // title thread may be waiting for it since it was
                        // queued, and found no maker to raise then
                        // ([`until_made`] raises at each wake, and the next
                        // wake may be this pipeline made). Raised from the
                        // start, and set back after it ([`after_made`]).
                        // (Starved, it is raised among the oldest `in_game_worker_cap` only, [`starved_turn`].)
                        let starved_turn =
                            p.starved.load(Ordering::SeqCst) && starved_turn(&p, &STARVED_ORDER, in_game_worker_cap());
                        if boost_on_pop(lock, mark, &p, starved_turn, || set_own_thread_priority(true)) {
                            BOOSTS.fetch_add(1, Ordering::Relaxed);
                            if starved_turn && p.waiters.load(Ordering::SeqCst) == 0 {
                                STARVED_RAISES.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        // In play, below the title's own threads (recording,
                        // streaming); at normal priority while the title
                        // loads ([`worker_normal_priority`]); not over a raise
                        // a waiter made meanwhile ([`set_own_priority`]).
                        let playing = in_play();
                        raised = set_own_priority(lock, mark, raised, worker_normal_priority(playing), |normal| {
                            set_own_thread_priority(normal);
                        });
                        // In play on a hybrid processor's efficiency cores, off the title's: only a pipeline no
                        // draw asks for (one asked for may be waited for, [`pins_to_slow_cores`]).
                        // (Nor in the menu, or while a frame stands, [`holds_back`]: the title's leave room then.)
                        sync_worker_cores(
                            pins_to_slow_cores(playing && holds_back(), p.asked.load(Ordering::Relaxed) != u64::MAX),
                            &mut on_slow_cores,
                        );
                        // A waiter raised it (and put it back on every processor) just before it placed itself
                        // on the efficiency cores: back on every processor, as the raise wanted.
                        if on_slow_cores == Some(true) && mark.load(Ordering::SeqCst) == BOOST_RAISED {
                            sync_worker_cores(false, &mut on_slow_cores);
                        }
                        let began = Instant::now();
                        BUSY.fetch_add(1, Ordering::Relaxed);
                        {
                            // Cleared however `make` ends: no stale maker
                            // for a waiter to raise.
                            let _making = Making::new(&p.maker, worker_id(i));
                            p.make();
                        }
                        BUSY.fetch_sub(1, Ordering::Relaxed);
                        // Raised by a waiter: only the worker sets itself
                        // back, at its next pipeline ([`after_made`]).
                        raised = after_made(lock, mark, raised);
                        if raised.is_none() {
                            // A waiter raised it, and put it back on every processor ([`boost_maker`]).
                            on_slow_cores = None;
                        }
                        // Out of the in-play backlog, made or passed over ([`left_backlog`]).
                        left_backlog(&p);
                        let ns = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
                        WORKER_NS[0].fetch_add(ns(began - asked), Ordering::Relaxed);
                        WORKER_NS[1].fetch_add(ns(began.elapsed()), Ordering::Relaxed);
                        finished();
                        save_after_making();
                    }
                });
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "host pipeline workers: one not started");
            } else {
                WORKERS.fetch_add(1, Ordering::Relaxed);
                running = true;
                started += 1;
                first |= i == 0;
            }
        }
        if admission::on() {
            match MEMORY.lock().unwrap_or_else(|e| e.into_inner()).opens(fit, started, first) {
                Some(working) => tracing::info!(
                    workers = working,
                    of = started,
                    "host pipeline workers: while the title loads, this many at first by the memory free \
                     (LEONIDA_PIPELINE_RECOVERY)"
                ),
                None => tracing::warn!(
                    of = started,
                    "host pipeline workers: the first is not there, so none waits for memory"
                ),
            }
        }
        running
    })
}

/// Whether a worker runs at normal priority for its next pipeline: while the title loads (not `in_play`),
/// with no frame of play to keep smooth, so what it makes is ready sooner; below normal in play, beside the
/// frame.
fn worker_normal_priority(in_play: bool) -> bool {
    !in_play
}

/// What places the calling pipeline worker on a hybrid processor's efficiency cores (true) or back on all of
/// the process's processors (false), and what puts another worker (by a handle of [`WORKER_HANDLES`]) back on
/// all of them, from the thread placement (`leonida_hle` `placement`, [`on_worker_cores`]); unset on a
/// processor with one kind of core, with `LEONIDA_PIPELINE_ECORES=0` or without placement.
static WORKER_CORES: OnceLock<(fn(bool), fn(usize))> = OnceLock::new();

/// Sets what places the pipeline workers in play ([`WORKER_CORES`]).
pub(crate) fn on_worker_cores(place: fn(bool), unpin: fn(usize)) {
    let _ = WORKER_CORES.set((place, unpin));
}

/// Whether a worker goes to the efficiency cores for its next pipeline: in play (`in_play`), and only for one
/// no draw has asked for (`asked`): a pipeline asked for may hold a frame that waits for it (a shadow pass, a
/// dispatch, a draw off the render size). A wait that comes later, while it is made there, puts the worker
/// back on every processor ([`boost_maker`]).
fn pins_to_slow_cores(in_play: bool, asked: bool) -> bool {
    in_play && !asked
}

/// Places the calling worker for its next pipeline: on the efficiency cores in play (`in_play`), on all of the
/// process's processors while the title loads; nothing when that is where it is (`current`, which it updates)
/// or nothing places workers ([`WORKER_CORES`]).
///
/// Adapted from skuza-oss/vodka `aa9281b` (GPL-3.0-or-later): `sync_worker_priority`'s placement half (the priority
/// half is [`worker_normal_priority`], under the raises of [`set_own_priority`]).
fn sync_worker_cores(in_play: bool, current: &mut Option<bool>) {
    let Some((place, _)) = WORKER_CORES.get() else { return };
    if *current == Some(in_play) {
        return;
    }
    *current = Some(in_play);
    place(in_play);
}

/// Workers a waiting thread can raise ([`boost_maker`]); any past these
/// keep their own priority throughout.
const BOOSTABLE: usize = 64;

/// Each worker's thread, duplicated with only the rights to set and read
/// its priority ([`register_worker`]); 0 before it starts or if that
/// failed. Never closed: a waiter may hold one it just read, and a closed
/// handle's value can be reused for another object; a thread that left
/// keeps a valid handle its priority calls fail on.
static WORKER_HANDLES: [AtomicUsize; BOOSTABLE] = [const { AtomicUsize::new(0) }; BOOSTABLE];

/// Boost state per worker in [`BOOSTED`]: unboosted, provisionally
/// checking ownership under [`PRIORITY_LOCKS`], or raised to normal priority.
/// Separating `BOOST_CHECKING` from `BOOST_RAISED` keeps `after_made`
/// lock-free when unboosted without letting a stale waiter's provisional
/// check make a live waiter (or `boost_on_pop`) skip raising on its
/// lock-free fast path.
const BOOST_NONE: u8 = 0;
const BOOST_CHECKING: u8 = 1;
const BOOST_RAISED: u8 = 2;

/// Workers raised to normal priority by a thread waiting for the pipeline
/// they make ([`boost_maker`]), until they set themselves back
/// ([`after_made`]). Set and cleared only under the worker's lock
/// ([`PRIORITY_LOCKS`]); read without it only to skip taking it.
static BOOSTED: [AtomicU8; BOOSTABLE] = [const { AtomicU8::new(BOOST_NONE) }; BOOSTABLE];

/// Taken around each change of worker `i`'s priority and of its mark in
/// [`BOOSTED`], by the worker and by the threads that raise it: every
/// priority call on one worker is ordered by it, so a worker never sets
/// itself back over a raise it has not seen, and a raise never lands after
/// the worker is done with the pipeline it was for. Not taken by a worker
/// whose priority stays as it knows it, nor by a waiter that finds it marked.
static PRIORITY_LOCKS: [Mutex<()>; BOOSTABLE] = [const { Mutex::new(()) }; BOOSTABLE];

/// Worker `i`'s id in [`Pending::maker`]: its index plus one.
fn worker_id(i: usize) -> u32 {
    u32::try_from(i + 1).unwrap_or(u32::MAX)
}

/// Sets the calling worker's own priority: normal, or below normal.
/// Whether it was set.
fn set_own_thread_priority(normal: bool) -> bool {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
    };
    let priority = if normal { THREAD_PRIORITY_NORMAL } else { THREAD_PRIORITY_BELOW_NORMAL };
    // SAFETY: a plain call on our own thread's pseudo handle.
    unsafe { SetThreadPriority(GetCurrentThread(), priority) != 0 }
}

/// Keeps worker `i`'s thread handle for [`boost_maker`] (on the worker's own thread).
fn register_worker(i: usize) {
    use windows_sys::Win32::Foundation::{DuplicateHandle, HANDLE};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SET_LIMITED_INFORMATION,
    };
    let Some(slot) = WORKER_HANDLES.get(i) else { return };
    let mut handle: HANDLE = std::ptr::null_mut();
    // SAFETY: duplicates this thread's pseudo handle into a real one, for
    // this process, with no options.
    let duplicated = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            GetCurrentThread(),
            GetCurrentProcess(),
            &mut handle,
            THREAD_SET_LIMITED_INFORMATION | THREAD_QUERY_LIMITED_INFORMATION,
            0,
            0,
        )
    } != 0;
    if duplicated {
        slot.store(handle as usize, Ordering::Release);
    } else {
        tracing::debug!(worker = i, "host pipeline workers: no handle to raise one by, waits on it are not boosted");
    }
}

/// The worker a thread waiting for a pipeline raises: the one making it
/// (`maker`, its index plus one, [`Pending::maker`]), unless it is made or
/// past [`BOOSTABLE`].
fn boost_target(maker: u32, made: bool) -> Option<usize> {
    let i = usize::try_from(maker).ok()?.checked_sub(1)?;
    (!made && i < BOOSTABLE).then_some(i)
}

/// Raises a worker (`raise`) and marks it raised (`mark`), under its lock
/// (`lock`), if it is not marked yet and still makes the pipeline the raise
/// is for (`still_making`): whether it raised it. A `raise` that fails
/// (false) leaves it unmarked. Once at most, never retried: the worker
/// clears the mark and sets itself back only under the same lock
/// ([`after_made`], [`set_own_priority`]), so no raise lands unmarked after
/// it set itself back, and none outlasts the pipeline it was for.
///
/// `BOOST_CHECKING` is stored before `still_making` looks, as the worker
/// gives the pipeline up ([`Making`]) before it looks at the mark
/// ([`after_made`]), all sequentially consistent: either the worker sees
/// `!= BOOST_NONE` and waits for the lock to clear it, or `still_making`
/// sees the pipeline given up and the mark returns to `BOOST_NONE` with no
/// raise. Because the lock-free fast path only skips on `BOOST_RAISED`, a
/// stale waiter checking an already-finished pipeline never causes a
/// concurrent live waiter or `boost_on_pop` to skip raising.
fn raise_marked(
    lock: &Mutex<()>,
    mark: &AtomicU8,
    still_making: impl FnOnce() -> bool,
    raise: impl FnOnce() -> bool,
) -> bool {
    if mark.load(Ordering::Acquire) == BOOST_RAISED {
        return false;
    }
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    if mark.load(Ordering::Relaxed) == BOOST_RAISED {
        return false;
    }
    mark.store(BOOST_CHECKING, Ordering::SeqCst);
    if still_making() && raise() {
        mark.store(BOOST_RAISED, Ordering::SeqCst);
        return true;
    }
    mark.store(BOOST_NONE, Ordering::SeqCst);
    false
}

/// A worker's priority as it knows it (`raised`) after a
/// pipeline: forgotten if a waiter raised it meanwhile (`mark`), so the
/// worker sets it again before its next pipeline. Waiters only raise; only
/// the worker lowers itself. Its lock (`lock`) is taken only when
/// `mark != BOOST_NONE`.
fn after_made(lock: &Mutex<()>, mark: &AtomicU8, raised: Option<bool>) -> Option<bool> {
    if mark.load(Ordering::SeqCst) == BOOST_NONE {
        return raised;
    }
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    if mark.swap(BOOST_NONE, Ordering::SeqCst) == BOOST_RAISED { None } else { raised }
}

/// Sets a worker's own priority (`set`, normal if true) to `want` for its
/// next pipeline, unless it has it already as it knows it (`raised`), or a
/// waiter raised it (`mark`): raised, it stays so until [`after_made`].
/// The priority it knows then. Under its lock (`lock`) only to change it,
/// so no waiter's raise falls between the look at the mark and the change.
fn set_own_priority(
    lock: &Mutex<()>,
    mark: &AtomicU8,
    raised: Option<bool>,
    want: bool,
    set: impl FnOnce(bool),
) -> Option<bool> {
    if raised == Some(want) {
        return raised;
    }
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    if mark.load(Ordering::Relaxed) == BOOST_RAISED {
        return raised;
    }
    set(want);
    Some(want)
}

/// Raises a worker that just took `p` ([`Queue::pop`]) itself (`raise`), if
/// a title thread waits for it ([`Pending::waiters`], counted by [`until_made`] before its first look for a
/// maker): whether it did ([`raise_marked`]). A thread that waits for `p` and looks at its maker later
/// ([`boost_maker`]) finds it marked and leaves it. A pipeline asked for by a draw that went without it (in
/// play, [`waits_in_full`]) has nobody waiting: its worker stays below normal, as a burst of a new area's
/// pipelines would otherwise run at normal priority beside the frame; until its draws have gone without it
/// for [`STARVED_MS`] and it is among the oldest starved (`starved_turn`, [`starved_turn`]): raised as for a
/// wait then.
fn boost_on_pop(
    lock: &Mutex<()>,
    mark: &AtomicU8,
    p: &Pending,
    starved_turn: bool,
    raise: impl FnOnce() -> bool,
) -> bool {
    (p.waiters.load(Ordering::SeqCst) != 0 || starved_turn) && raise_marked(lock, mark, || true, raise)
}

/// Raises the worker making `p` (`raise`, given its index), through its
/// lock and mark in `locks` and `marks` ([`raise_marked`]): whether it did.
/// Its maker is looked at again under the lock, so a worker that finished
/// `p` or gave it up to another meanwhile is left as it is.
fn boost_maker_in(p: &Pending, locks: &[Mutex<()>], marks: &[AtomicU8], raise: impl FnOnce(usize) -> bool) -> bool {
    let target = || boost_target(p.maker.load(Ordering::SeqCst), p.made.get().is_some());
    let Some(i) = target() else { return false };
    let (Some(lock), Some(mark)) = (locks.get(i), marks.get(i)) else { return false };
    raise_marked(lock, mark, || target() == Some(i), || raise(i))
}

/// Raises the worker making `p` to normal priority, for a thread that waits
/// for it: a below-normal worker is otherwise preempted by the title's own
/// threads while the title's render thread waits on it (priority
/// inversion). Once per worker until it sets itself back ([`after_made`]);
/// never one that is done with `p` ([`boost_maker_in`]).
fn boost_maker(p: &Pending) -> bool {
    let raised = boost_maker_in(p, &PRIORITY_LOCKS, &BOOSTED, |i| {
        let handle = WORKER_HANDLES[i].load(Ordering::Acquire);
        // SAFETY: a handle of ours with the right to set the priority, never closed.
        let raised = handle != 0
            && unsafe {
                use windows_sys::Win32::System::Threading::{SetThreadPriority, THREAD_PRIORITY_NORMAL};
                SetThreadPriority(handle as windows_sys::Win32::Foundation::HANDLE, THREAD_PRIORITY_NORMAL) != 0
            };
        // Off the efficiency cores too, where it made a pipeline no draw had asked for ([`pins_to_slow_cores`]):
        // the frame waits for it now. It places itself again at its next pipeline (the worker loop forgets
        // where it is once raised).
        if raised && let Some((_, unpin)) = WORKER_CORES.get() {
            unpin(handle);
        }
        raised
    });
    if raised {
        BOOSTS.fetch_add(1, Ordering::Relaxed);
    }
    raised
}

/// Workers raised by a waiting thread ([`boost_maker`]), since the start.
static BOOSTS: AtomicU64 = AtomicU64::new(0);

/// Gives up a pipeline's maker (`slot`, [`Pending::maker`]) when the worker
/// whose id it holds (`id`, [`worker_id`]) is done with it, however
/// [`Pending::make`] ends. Left to another worker that took it since: one
/// released unasked ([`Pending::release_if_unasked`]) can be asked for,
/// queued and taken again before the worker that released it gets here.
struct Making<'a> {
    slot: &'a AtomicU32,
    id: u32,
}

impl<'a> Making<'a> {
    fn new(slot: &'a AtomicU32, id: u32) -> Self {
        Self { slot, id }
    }
}

impl Drop for Making<'_> {
    fn drop(&mut self) {
        // Sequentially consistent, before the worker looks at its mark
        // ([`raise_marked`]).
        let _ = self.slot.compare_exchange(self.id, 0, Ordering::SeqCst, Ordering::SeqCst);
    }
}

/// The workers' time since the start, in ns: waiting for a pipeline to
/// make, and making them (of which the translations' and the host's are
/// `TRANSLATION_NS` and the blobs' counts). Read by [`say_drained`].
static WORKER_NS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The most pipelines waiting at once since the workers last ran out.
static PEAK: AtomicU64 = AtomicU64::new(0);

/// The most pipelines waiting at once until the title's first batch was
/// made, unlike [`PEAK`] ([`say_drained`]); said then ([`progress`]).
static BATCH_PEAK: AtomicU64 = AtomicU64::new(0);

/// The workers ran out of work: the "host pipelines: all made" line, after
/// a batch of 10 or more.
fn say_drained() {
    use super::library::{LOADED, MADE};
    if PEAK.swap(0, Ordering::Relaxed) >= 10 {
        let (from_blob, compiled) = in_play_counts();
        tracing::debug!(
            made = MADE.load(Ordering::Relaxed),
            loaded = LOADED.load(Ordering::Relaxed),
            made_by_title_threads = MADE_HERE.load(Ordering::Relaxed),
            created_in_play = from_blob.n + compiled.n,
            created_in_play_from_blob = from_blob.n,
            from_blob_driver_ms = format_args!("{:.1}", from_blob.total_ms),
            from_blob_longest_ms = format_args!("{:.1}", from_blob.longest_ms),
            created_in_play_compiled = compiled.n,
            compiled_driver_ms = format_args!("{:.1}", compiled.total_ms),
            compiled_longest_ms = format_args!("{:.1}", compiled.longest_ms),
            blocked_ms_total = format_args!("{:.3}", blocked_ms()),
            geometry_asks_not_waited = ASYNC_SKIPS.load(Ordering::Relaxed),
            queued_at_creation_in_play = QUEUED_IN_PLAY.load(Ordering::Relaxed),
            kept_for_draws = KEPT_FOR_DRAWS.load(Ordering::Relaxed),
            kept_compute = KEPT_COMPUTE.load(Ordering::Relaxed),
            released_unasked = RELEASED.load(Ordering::Relaxed),
            not_made_blob_on_disk = PASSED_OVER.load(Ordering::Relaxed),
            lasting_waits_kept = KEPT[0].load(Ordering::Relaxed),
            lasting_waits_lost = KEPT[1].load(Ordering::Relaxed),
            lasting_wait_ms = KEPT_MS.load(Ordering::Relaxed),
            created_graphics = CREATED[0].load(Ordering::Relaxed),
            created_compute = CREATED[1].load(Ordering::Relaxed),
            short_wait_episodes = SHORT[0].load(Ordering::Relaxed),
            short_wait_episode_ms = SHORT[1].load(Ordering::Relaxed),
            watchdog_feeds = FEEDS.load(Ordering::Relaxed),
            resident_gb = format_args!("{:.1}", crate::host::private_resident() as f64 / 1e9),
            workers_waiting_s = WORKER_NS[0].load(Ordering::Relaxed) / 1_000_000_000,
            workers_making_s = WORKER_NS[1].load(Ordering::Relaxed) / 1_000_000_000,
            translating_s = super::TRANSLATION_NS[0].load(Ordering::Relaxed) / 1_000_000_000,
            waiting_for_translations_s =
                super::TRANSLATION_NS[1].load(Ordering::Relaxed) / 1_000_000_000,
            "host pipelines: all made"
        );
    }
}

/// Whether the precompilation holds the title (the pipeline saves are spaced out and wait longer for the blob
/// writer, `super::library::save`).
///
/// Leonida (this base): never: Mandy's in-game precompile (`LEONIDA_PRECOMPILE_ALL`) is not ported; the book is
/// made before the title, in processes of their own (`leonida warm`).
pub(crate) fn precompiling() -> bool {
    false
}

/// The run's line on the pipelines kept, released and learned (`LEONIDA_PIPELINE_LEARN`), with the process's
/// resident memory: said at each save that waits for the blobs' writer (the end of the run, the end of a
/// precompile's store), `super::library::save`.
///
/// Leonida (this base): Mandy's said her own counters of pipelines let go and made again
/// (`LEONIDA_PIPELINE_RELEASE`, `LEONIDA_PIPELINE_LET_GO_WARMED`), which this base does not have; this one says
/// this base's: graphics pipelines kept for draws, compute ones, graphics ones released once made for their
/// blob, those passed over for their blob, and the quad mask variants learned this run.
pub(super) fn release_line() {
    tracing::info!(
        learn = super::known::learn_on(),
        kept_for_draws = KEPT_FOR_DRAWS.load(Ordering::Relaxed),
        kept_compute = KEPT_COMPUTE.load(Ordering::Relaxed),
        released_unasked = RELEASED.load(Ordering::Relaxed),
        passed_over_blob_on_disk = PASSED_OVER.load(Ordering::Relaxed),
        learned_quad_this_run = LEARNED.load(Ordering::Relaxed),
        resident_gb = format_args!("{:.1}", crate::host::private_resident() as f64 / 1e9),
        "pipelines kept, released and learned (LEONIDA_PIPELINE_LEARN)"
    );
}

/// Breakable-glass alpha prepass pixel shader that crashes AMD's `amdxc64`
/// shader compiler on RX 9060 XT / 9070 XT (RDNA 4) and on RX 6000 (RDNA 2),
/// where the precompile before the title stalls on it. Left out on AMD GPUs but
/// the RX 7000 cards where it is known to compile ([`glass_known_good`]);
/// `LEONIDA_AMD_GLASS_PREPASS` `1` keeps it, `0` leaves it out, on any AMD card.
const AMD_GLASS_PREPASS: &str = "cad3ecfdcdcf2a7d";

/// Whether the AMD card with this PCI device id compiles [`AMD_GLASS_PREPASS`]:
/// the RX 7000 (RDNA 3) cards on which players reported it compiling, by the ids
/// the public PCI id lists give them. Left out there, car glass can show black or
/// flicker. An id not listed (RX 9000, RX 6000, an APU's graphics, a card not
/// seen yet) keeps the workaround.
// Adapted from skuza-oss/vodka v0.7.1, GPL-3.0-or-later.
// RDNA 2 (Navi 21 to 24: 0x73A5, 0x73AF, 0x73BF, 0x73DF, 0x73EF, 0x73FF, 0x7424,
// 0x743F) is no longer listed: AMD's driver faults on this shader there and the
// precompile before the title never ends. Navi 33 keeps 0x73F0 (RX 7600M XT),
// which sits among the RDNA 2 ids.
fn glass_known_good(device: u32) -> bool {
    matches!(
        device,
        // Navi 31: RX 7900 GRE / XT / XTX
        0x744C
        // Navi 32: RX 7700 XT / 7800 XT
        | 0x747E
        // Navi 33: RX 7600 / 7600 XT and their mobile parts (0x73F0: RX 7600M XT)
        | 0x73F0 | 0x7480 | 0x7483 | 0x7499 | 0x749F
    )
}

/// Whether the glass prepass is left out on a card that is AMD's (`amd`) or not,
/// known to compile it (`good`) or not, `LEONIDA_AMD_GLASS_PREPASS` saying `asked`.
fn glass_left_out_on(amd: bool, good: bool, asked: Option<bool>) -> bool {
    amd && !asked.unwrap_or(good)
}

/// Parses the shader hashes of `LEONIDA_LEAVE_OUT` or `LEONIDA_MESH_FENCE` (with an optional `0x` prefix) and invalid entries.
pub(crate) fn parse_hashes(value: Option<&str>) -> (Vec<String>, Vec<String>) {
    let mut hashes = Vec::new();
    let mut invalid = Vec::new();
    for raw in value.unwrap_or_default().split(',') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let hash = token
            .strip_prefix("0x")
            .or_else(|| token.strip_prefix("0X"))
            .unwrap_or(token)
            .to_ascii_lowercase();
        if hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            if !hashes.contains(&hash) {
                hashes.push(hash);
            }
        } else {
            invalid.push(token.to_owned());
        }
    }
    (hashes, invalid)
}

/// Shader hashes whose pipelines are skipped via `LEONIDA_LEAVE_OUT=<hash>[,...]`.
fn leave_out() -> &'static [String] {
    static HASHES: OnceLock<Vec<String>> = OnceLock::new();
    HASHES.get_or_init(|| {
        let value = std::env::var("LEONIDA_LEAVE_OUT").ok();
        let (hashes, invalid) = parse_hashes(value.as_deref());
        if !invalid.is_empty() {
            tracing::warn!(
                invalid = ?invalid,
                valid = hashes.len(),
                "LEONIDA_LEAVE_OUT ignored invalid shader hash entries"
            );
        }
        hashes
    })
}

fn amd_glass_left_out(shaders: &[Arc<Shader>]) -> bool {
    if !shaders.iter().any(|s| s.hash.eq_ignore_ascii_case(AMD_GLASS_PREPASS)) {
        return false;
    }
    static LEFT_OUT: OnceLock<bool> = OnceLock::new();
    *LEFT_OUT.get_or_init(|| {
        let host = crate::host::host();
        let amd = host.is_some_and(|h| h.is_amd());
        let good = host.and_then(|h| h.device_id()).is_some_and(glass_known_good);
        let asked = leonida_shader::emit::amd::switch_word(std::env::var("LEONIDA_AMD_GLASS_PREPASS").ok().as_deref());
        let left_out = glass_left_out_on(amd, good, asked);
        if amd {
            tracing::info!(known_good = good, ?asked, left_out, "AMD card: the breakable-glass prepass");
        }
        left_out
    })
}

/// Alpha prepass pixel shader (`PS_AlphaPrepass`) of car lamp lenses: with it head and tail
/// lamps are reported to sparkle like TV static on AMD cards. Other programs draw the lens
/// itself, which stays. Left out on AMD GPUs unless `LEONIDA_AMD_LENS_PREPASS` is `1`. Not
/// tried on a Radeon here. (Origin: `native/NOTICE.md`.)
const AMD_LENS_PREPASS: &str = "3f1c61d954b46f31";

/// Whether the lamp lens prepass is left out on a card that is AMD's (`amd`) or not,
/// `LEONIDA_AMD_LENS_PREPASS` saying `asked`.
fn lens_left_out_on(amd: bool, asked: Option<bool>) -> bool {
    amd && asked != Some(true)
}

fn amd_lens_left_out(shaders: &[Arc<Shader>]) -> bool {
    if !shaders.iter().any(|s| s.hash.eq_ignore_ascii_case(AMD_LENS_PREPASS)) {
        return false;
    }
    static LEFT_OUT: OnceLock<bool> = OnceLock::new();
    *LEFT_OUT.get_or_init(|| {
        let amd = crate::host::host().is_some_and(|h| h.is_amd());
        let asked = leonida_shader::emit::amd::switch_word(std::env::var("LEONIDA_AMD_LENS_PREPASS").ok().as_deref());
        let left_out = lens_left_out_on(amd, asked);
        if amd {
            tracing::info!(?asked, left_out, "AMD card: the lamp lens prepass");
        }
        left_out
    })
}

fn left_out(shaders: &[Arc<Shader>]) -> Option<&'static str> {
    if !leave_out().is_empty() && shaders.iter().any(|s| leave_out().contains(&s.hash)) {
        return Some("named in LEONIDA_LEAVE_OUT");
    }
    if crate::shells::left_out(shaders.iter().map(|s| s.hash.as_str())) {
        return Some("new in the lists RTX 50 cards were lost in (LEONIDA_RTX50_SHELLS=bounds draws it)");
    }
    if amd_glass_left_out(shaders) {
        return Some("AMD amdxc64 breakable-glass prepass crash workaround (LEONIDA_AMD_GLASS_PREPASS=1 keeps it)");
    }
    if amd_lens_left_out(shaders) {
        return Some("sparkling car lamps on AMD cards (LEONIDA_AMD_LENS_PREPASS=1 keeps it)");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long reading at the start is fed, for two minutes at most, and none is once it is over.
    #[test]
    fn a_title_thread_that_reads_what_earlier_runs_left_is_fed() {
        assert!(!reading_holds(0, 500));
        assert!(reading_holds(1, 1) && reading_holds(1_000, 31_000) && reading_holds(1_000, 120_999));
        assert!(!reading_holds(1_000, 121_000), "a hang still ends the run");
        assert!(reading(|| reading_holds(READING.load(Ordering::Relaxed), crate::host::now_ms())));
        assert_eq!(READING.load(Ordering::Relaxed), 0);
    }

    /// The glass prepass is left out on an AMD card unless it is one known to compile it;
    /// the switch wins on any AMD card; another card always keeps it.
    #[test]
    fn the_glass_prepass_is_kept_on_known_rx_7000_cards_only() {
        // RX 7900 XTX, 7800 XT, 7600, 7600M XT and the other Navi 33 ids.
        for id in [0x744C, 0x747E, 0x7480, 0x73F0, 0x7483, 0x7499, 0x749F] {
            assert!(glass_known_good(id), "{id:#06x}");
            assert!(!glass_left_out_on(true, glass_known_good(id), None), "{id:#06x}");
        }
        // Every RDNA 2 id (RX 6000), RX 9070 XT, RX 5700 XT, an APU's graphics, an unknown id.
        for id in [0x73A5, 0x73AF, 0x73BF, 0x73DF, 0x73EF, 0x73FF, 0x7424, 0x743F, 0x7550, 0x731F, 0x164E, 0x0000] {
            assert!(!glass_known_good(id), "{id:#06x}");
            assert!(glass_left_out_on(true, glass_known_good(id), None), "{id:#06x}");
        }
        // On RDNA 2, LEONIDA_AMD_GLASS_PREPASS=1 puts it back.
        assert!(!glass_left_out_on(true, glass_known_good(0x73BF), Some(true)));
        for good in [false, true] {
            assert!(!glass_left_out_on(true, good, Some(true)));
            assert!(glass_left_out_on(true, good, Some(false)));
            for asked in [None, Some(false), Some(true)] {
                assert!(!glass_left_out_on(false, good, asked));
            }
        }
    }

    /// A draw that asks for a pipeline of the shells is told of where they are left out, and only there.
    #[test]
    fn a_draw_left_out_with_the_shells_is_told_of() {
        use crate::shells::{MESH, Shells, TEST, told};
        for (shells, said) in [(Shells::AsTheyAre, false), (Shells::LeftOut, true)] {
            TEST.set(Some(shells));
            let p = pending("mesh", MESH);
            p.refuse();
            assert!(ready(&p).is_none());
            assert_eq!(told(), said, "{shells:?}");
        }
        TEST.set(None);
    }

    /// The mesh program in the lists RTX 50 cards were lost in: no pipeline is made with it where it is left out, and its sister's is.
    #[test]
    fn a_pipeline_of_the_shells_is_not_made_where_they_are_left_out() {
        use crate::shells::{MESH, Shells, TEST};
        let of = |mesh: &str| [crate::pipeline::shader_for_test("mesh", mesh), crate::pipeline::shader_for_test("pixel", "a5650efaef2741c6")];
        for (shells, out) in [(Shells::LeftOut, true), (Shells::WithinBounds, false), (Shells::WithoutWideProducts, false), (Shells::AsTheyAre, false)] {
            TEST.set(Some(shells));
            assert_eq!(left_out(&of(MESH)).is_some_and(|why| why.contains("LEONIDA_RTX50_SHELLS=bounds")), out, "{shells:?}");
            assert_eq!(left_out(&of("4e12d1e7c112dfc2")), None, "{shells:?}");
        }
        TEST.set(None);
    }

    /// The lamp lens prepass is left out on AMD cards alone, unless the switch keeps it.
    #[test]
    fn the_lamp_lens_prepass_is_left_out_on_amd_cards_unless_kept() {
        assert_eq!([None, Some(false), Some(true)].map(|asked| lens_left_out_on(true, asked)), [true, true, false]);
        assert_eq!([None, Some(false), Some(true)].map(|asked| lens_left_out_on(false, asked)), [false; 3]);
    }

    #[test]
    fn a_paused_guard_is_sampled_with_every_retention_setting_off() {
        assert!(commit_sample_wanted(false, false, true));
        assert!(!commit_sample_wanted(false, false, false));
        assert!(commit_sample_wanted(true, false, false));
        assert!(commit_sample_wanted(false, true, false));
    }

    #[test]
    fn the_page_file_query_runs_once_per_interval_however_often_it_is_asked() {
        let cell = Mutex::new(None);
        let reads = std::cell::Cell::new(0u32);
        let read = || {
            reads.set(reads.get() + 1);
            u64::from(reads.get()) << 30
        };
        let start = Instant::now();
        let every = Duration::from_secs(30);
        // 1,000 stride checks inside one interval: one query.
        for k in 0..1000u64 {
            assert_eq!(
                cached(&cell, start + Duration::from_millis(k * 20), every, read),
                1 << 30
            );
        }
        assert_eq!(reads.get(), 1);
        // Due again at the interval: read once more, then kept.
        assert_eq!(cached(&cell, start + every, every, read), 2 << 30);
        assert_eq!(
            cached(&cell, start + every + Duration::from_secs(1), every, read),
            2 << 30
        );
        assert_eq!(reads.get(), 2);
    }

    #[test]
    fn the_world_load_marks_at_most_its_cap_and_none_when_commit_is_low() {
        assert!(world_load_may_mark(0, false));
        assert!(world_load_may_mark(WORLD_LOAD_MAX - 1, false));
        // The commit is read at each stride while the load marks, not once
        // it has marked all it may.
        assert!(world_load_reads_commit(0));
        assert!(world_load_reads_commit(DRAWN_COMMIT_CHECK_STRIDE));
        assert!(!world_load_reads_commit(DRAWN_COMMIT_CHECK_STRIDE + 1));
        assert!(!world_load_reads_commit(WORLD_LOAD_MAX));
        assert!(!world_load_reads_commit(WORLD_LOAD_MAX + DRAWN_COMMIT_CHECK_STRIDE));
        assert!(!world_load_may_mark(WORLD_LOAD_MAX, false));
        assert!(!world_load_may_mark(0, true));
    }

    #[test]
    fn a_warmed_pipeline_is_queued_again_only_for_the_world_load() {
        assert!(!queue_skips_warmed(false, false));
        assert!(!queue_skips_warmed(false, true));
        assert!(queue_skips_warmed(true, false));
        assert!(!queue_skips_warmed(true, true));
    }

    #[test]
    fn world_load_window_needs_the_detour_and_closes() {
        let made = 10_000;
        // Open: detour placed, first batch made, phases not built, within the window.
        assert!(in_world_load(true, false, made, made + 5_000));
        // No detour (no hook for this build, or not placed): never opens.
        assert!(!in_world_load(false, false, made, made + 5_000));
        // The first batch not made yet.
        assert!(!in_world_load(true, false, 0, 5_000));
        // The render phases are built: closed.
        assert!(!in_world_load(true, true, made, made + 5_000));
        // Past the time limit: closed.
        assert!(in_world_load(
            true,
            false,
            made,
            made + WORLD_LOAD_WINDOW_MS - 1
        ));
        assert!(!in_world_load(
            true,
            false,
            made,
            made + WORLD_LOAD_WINDOW_MS
        ));
    }

    #[test]
    fn keep_world_load_is_off_unless_one() {
        assert!(!parse_keep_world_load(None));
        assert!(parse_keep_world_load(Some("1")));
        assert!(parse_keep_world_load(Some(" 1 ")));
        assert!(!parse_keep_world_load(Some("")));
        assert!(!parse_keep_world_load(Some("junk")));
        assert!(!parse_keep_world_load(Some("0")));
        assert!(!parse_keep_world_load(Some(" 0 ")));
    }

    #[test]
    fn commit_headroom_saturates_at_zero() {
        let commit = SystemCommit {
            used: 60 << 30,
            limit: 64 << 30,
            ceiling: 64 << 30,
        };
        assert_eq!(commit.headroom(), 4 << 30);
        let over_limit = SystemCommit { used: 65 << 30, ..commit };
        assert_eq!(over_limit.headroom(), 0);
    }

    #[test]
    fn headroom_counts_what_the_page_file_can_still_grow() {
        const GIB: u64 = 1 << 30;
        // upstream #2446: 32 GB RAM, page file 8 GB now of 24 GB at most, 37.4 of 40.1 GB committed.
        let pf = PageFile {
            size: 8 * GIB,
            most: 24 * GIB,
            volume_free: 500 * GIB,
        };
        let growable = growth_of(&[(pf, 'C')]);
        assert_eq!(growable, 16 * GIB);
        let commit = SystemCommit {
            used: 37_387 << 20,
            limit: 40_084 << 20,
            ceiling: (40_084 << 20) + growable,
        };
        assert!(commit.headroom() > 18 * GIB);
        assert!(!drawn_commit_headroom_low(commit.headroom()));
        assert_eq!(commit.growable(), 16 * GIB);

        // A fixed page file (maximum = size) adds nothing; a full volume caps the growth.
        assert_eq!(
            growth_of(&[(
                PageFile {
                    most: 8 * GIB,
                    ..pf
                },
                'C'
            )]),
            0
        );
        assert_eq!(
            growth_of(&[(
                PageFile {
                    volume_free: 3 * GIB,
                    ..pf
                },
                'C'
            )]),
            0
        );
        assert_eq!(
            growth_of(&[(
                PageFile {
                    volume_free: 12 * GIB,
                    ..pf
                },
                'C'
            )]),
            4 * GIB
        );
        // Two files on one volume share its free space; another volume adds its own.
        let d = PageFile {
            size: GIB,
            most: 5 * GIB,
            volume_free: 10 * GIB,
        };
        assert_eq!(
            growth_of(&[
                (
                    PageFile {
                        volume_free: 14 * GIB,
                        ..pf
                    },
                    'C'
                ),
                (d, 'C')
            ]),
            6 * GIB
        );
        assert_eq!(growth_of(&[(pf, 'C'), (d, 'D')]), 18 * GIB);
        // Nothing read: nothing added.
        assert_eq!(growth_of(&[]), 0);
    }

    #[test]
    fn page_file_growth_leaves_8_gib_of_free_disk_uncounted() {
        const GIB: u64 = 1 << 30;
        assert_eq!(counted_growth(30 * GIB, 4 * GIB), 0);
        assert_eq!(counted_growth(30 * GIB, 20 * GIB), 12 * GIB);
        assert_eq!(counted_growth(2 * GIB, 50 * GIB), 2 * GIB);
    }

    #[test]
    fn page_file_names_give_their_drive() {
        assert_eq!(page_file_volume("\\??\\C:\\pagefile.sys"), Some('C'));
        assert_eq!(page_file_volume("d:\\pagefile.sys"), Some('D'));
        assert_eq!(
            page_file_volume("\\Device\\HarddiskVolume3\\pagefile.sys"),
            None
        );
        assert_eq!(page_file_volume(""), None);
    }

    #[test]
    fn a_page_file_grown_after_the_reading_is_not_counted_twice() {
        const GIB: u64 = 1 << 30;
        // Read: limit 40 GiB, the page file can grow 16 GiB more.
        let ceiling = 40 * GIB + 16 * GIB;
        // Windows then grows the file by 4 GiB: a fresh limit of 44 GiB,
        // 50 GiB in use. The kept ceiling still holds: 6 GiB left, not 10.
        let grown = SystemCommit {
            used: 50 * GIB,
            limit: 44 * GIB,
            ceiling,
        };
        assert_eq!(grown.headroom(), 6 * GIB);
        assert_eq!(grown.growable(), 12 * GIB);
        // A limit past the kept ceiling (a page file made larger since)
        // counts as it is.
        let raised = SystemCommit {
            used: 50 * GIB,
            limit: 60 * GIB,
            ceiling,
        };
        assert_eq!(raised.headroom(), 10 * GIB);
        assert_eq!(raised.growable(), 0);
    }

    #[test]
    fn the_page_file_list_is_walked_only_over_whole_entries() {
        // Entries of 48 bytes; `next` gives each entry's offset to the next.
        let chain = |nexts: &'static [(usize, u32)]| {
            move |at: usize| nexts.iter().find(|n| n.0 == at).map_or(0, |n| n.1)
        };
        // Nothing written.
        assert_eq!(entry_offsets(0, 48, chain(&[])), Vec::<usize>::new());
        // Less than one entry.
        assert_eq!(entry_offsets(40, 48, chain(&[])), Vec::<usize>::new());
        // One entry, the last.
        assert_eq!(entry_offsets(48, 48, chain(&[(0, 0)])), vec![0]);
        // Three chained.
        assert_eq!(entry_offsets(160, 48, chain(&[(0, 56), (56, 56), (112, 0)])), vec![0, 56, 112]);
        // The second entry is cut off by the end of what was written.
        assert_eq!(entry_offsets(80, 48, chain(&[(0, 56)])), vec![0]);
        // An offset that does not move past its entry (a loop, an overlap).
        assert_eq!(entry_offsets(200, 48, chain(&[(0, 8)])), vec![0]);
        // An offset far past the end.
        assert_eq!(entry_offsets(100, 48, chain(&[(0, u32::MAX)])), vec![0]);
    }

    #[test]
    fn the_page_file_query_reads_on_this_machine() {
        // Whatever the setup, the query answers without fault; a system with
        // a page file below its maximum reports some growth.
        let _ = page_file_growth();
    }

    #[test]
    fn a_null_or_empty_page_file_name_is_skipped() {
        let name: Vec<u16> = "ab".encode_utf16().collect();
        // SAFETY: a null pointer is never read; the others cover their bytes.
        unsafe {
            assert_eq!(wide_name(std::ptr::null(), 0), None);
            assert_eq!(wide_name(std::ptr::null(), 4), None);
            assert_eq!(wide_name(name.as_ptr(), 0), None);
            assert_eq!(wide_name(name.as_ptr(), 4).as_deref(), Some("ab"));
        }
    }

    #[test]
    fn only_disk_warmed_unasked_pipelines_become_eligible_for_recreation() {
        let base = Arc::new(Pending::new(Vec::new(), None));
        let quad = Pending::quad_of(&base);
        for pipeline in [&*base, &quad] {
            pipeline.queue_state.store(MAKING, Ordering::Relaxed);
            assert!(!pipeline.release_if_unasked(true));
            assert!(!pipeline.warmed.load(Ordering::Relaxed));
            assert_eq!(pipeline.queue_state.load(Ordering::Relaxed), MAKING);

            pipeline.asked.store(0, Ordering::Relaxed);
            assert!(!pipeline.release_if_unasked(false));
            assert_eq!(pipeline.queue_state.load(Ordering::Relaxed), MAKING);

            pipeline.asked.store(u64::MAX, Ordering::Relaxed);
            assert!(pipeline.release_if_unasked(false));
            assert!(pipeline.warmed.load(Ordering::Relaxed));
            assert_eq!(pipeline.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        }
    }

    #[test]
    fn parse_wait_budget_handles_opt_in_values() {
        assert_eq!(parse_wait_budget(None), None);
        assert_eq!(parse_wait_budget(Some("")), None);
        assert_eq!(parse_wait_budget(Some("0")), None);
        assert_eq!(parse_wait_budget(Some(" 0 ")), None);
        assert_eq!(parse_wait_budget(Some("-5")), None);
        assert_eq!(parse_wait_budget(Some("invalid")), None);
        assert_eq!(parse_wait_budget(Some("8")), Some(Duration::from_millis(8)));
        assert_eq!(parse_wait_budget(Some(" 12 ")), Some(Duration::from_millis(12)));
    }

    #[test]
    fn parse_quad_prewarm_is_on_only_for_one() {
        assert!(!parse_quad_prewarm(None));
        assert!(!parse_quad_prewarm(Some("")));
        assert!(!parse_quad_prewarm(Some("0")));
        assert!(!parse_quad_prewarm(Some("true")));
        assert!(!parse_quad_prewarm(Some("11")));
        assert!(parse_quad_prewarm(Some("1")));
        assert!(parse_quad_prewarm(Some(" 1 ")));
    }

    #[test]
    fn default_workers_are_capped_by_memory_and_never_exceed_the_processors_share() {
        // 12 threads: 9 by the processors, 8 with 32 GiB (reported as 31).
        assert_eq!(default_workers_for(12, Some(31)), 9);
        assert_eq!(default_workers_for(12, Some(32)), 9);
        assert_eq!(default_workers_for(24, Some(31)), 12);
        assert_eq!(default_workers_for(12, Some(15)), 4);
        assert_eq!(default_workers_for(12, Some(23)), 6);
        assert_eq!(default_workers_for(12, Some(63)), 9);
        assert_eq!(default_workers_for(12, None), 8);
        // A large PC keeps what it had without the cap.
        assert_eq!(default_workers_for(32, Some(63)), 16);
        assert_eq!(default_workers_for(32, Some(127)), 24);
        assert_eq!(default_workers_for(64, Some(255)), 24);
        // Never fewer than 2, and memory never raises the count.
        assert_eq!(default_workers_for(1, Some(7)), 2);
        assert_eq!(default_workers_for(4, Some(127)), 3);
        // An AMD card compiles 8 at most, whatever the PC; another card is not capped.
        let on = |card, logical, ram| default_workers_for(logical, ram).min(vendor_cap(card, ram));
        assert_eq!(on(Compiler::Amd, 32, Some(127)), 8);
        assert_eq!(on(Compiler::Amd, 12, Some(15)), 4);
        assert_eq!(on(Compiler::Other, 32, Some(127)), 24);
        // An Intel card by the PC's memory, and its processors' own graphics by nothing.
        let arc = Compiler::Intel { own_memory: true };
        for (ram, most) in [(Some(15), 3), (Some(16), 3), (Some(23), 4), (Some(31), 6), (Some(127), 6), (None, 6)] {
            assert_eq!(on(arc, 32, ram).min(6), most, "{ram:?}");
            assert_eq!(on(Compiler::Intel { own_memory: false }, 32, ram), 2, "{ram:?}");
        }
    }

    #[test]
    fn the_card_compiled_for_is_known_by_its_maker_and_its_memory() {
        use crate::hwinfo::Vendor;
        assert_eq!(Compiler::of(Vendor::Nvidia, 8188), Compiler::Other);
        assert_eq!(Compiler::of(Vendor::Amd, 512), Compiler::Amd);
        assert_eq!(Compiler::of(Vendor::Intel, 4032), Compiler::Intel { own_memory: true }, "Arc A310");
        assert_eq!(Compiler::of(Vendor::Intel, 12_216), Compiler::Intel { own_memory: true }, "Arc B580");
        assert_eq!(Compiler::of(Vendor::Intel, 1024), Compiler::Intel { own_memory: false }, "Core Ultra 7 155H");
    }

    fn pending(stage: &'static str, name: &str) -> Arc<Pending> {
        let shader = Arc::new(Shader {
            stage,
            hash: name.to_owned(),
            container: Default::default(),
            translated: OnceLock::new(),
            quad: OnceLock::new(),
            unpacked: OnceLock::new(),
            quad_unpacked: OnceLock::new(),
        });
        Arc::new(Pending::new(vec![shader], None))
    }

    #[test]
    fn a_panic_in_making_ends_the_pipeline_unmade_and_wakes_its_waiter() {
        let p = pending("compute", "panics-while-made");
        let (ready, waiting) = std::sync::mpsc::channel();
        let waiter = {
            let p = p.clone();
            std::thread::spawn(move || {
                let (lock, done) = &DONE;
                let held = lock.lock().unwrap_or_else(|e| e.into_inner());
                ready.send(()).unwrap();
                let (_held, timeout) = done
                    .wait_timeout_while(held, std::time::Duration::from_secs(10), |_| p.made.get().is_none())
                    .unwrap_or_else(|e| e.into_inner());
                !timeout.timed_out() && matches!(p.made.get(), Some(None))
            })
        };
        waiting.recv().unwrap();
        let before = MAKE_PANICKED.load(Ordering::Relaxed);
        // The thread that makes it lives on past the panic.
        p.make_unwinding(|| panic!("the translator panicked"));
        assert!(MAKE_PANICKED.load(Ordering::Relaxed) > before);
        assert!(matches!(p.made.get(), Some(None)));
        assert!(waiter.join().unwrap(), "the waiter is woken and sees it unmade");
        // A pipeline made already is left as it is.
        let q = pending("compute", "made-before-the-panic");
        q.refuse();
        q.make_unwinding(|| panic!("again"));
        assert!(matches!(q.made.get(), Some(None)));
    }

    fn drained(queue: &mut Queue) -> Vec<String> {
        std::iter::from_fn(|| queue.pop(0)).map(|p| p.shaders[0].hash.clone()).collect()
    }

    #[test]
    fn queue_makes_asked_first_then_compute_then_graphics() {
        let mut queue = Queue::new();
        let [v1, c1, v2, c2] =
            [pending("vertex", "v1"), pending("compute", "c1"), pending("vertex", "v2"), pending("compute", "c2")];
        for p in [&v1, &c1, &v2, &c2] {
            assert_eq!(queue.push(p, QUEUED), Some(true));
        }
        // Queued again changes nothing; asked for, it goes ahead of all.
        assert_eq!(queue.push(&v1, QUEUED), None);
        assert_eq!(queue.push(&v2, REQUESTED), Some(false));
        assert_eq!(drained(&mut queue), ["v2", "c1", "c2", "v1"]);
        assert_eq!(v1.queue_state.load(Ordering::Relaxed), MAKING);
    }

    fn shader(stage: &'static str, name: &str) -> Arc<Shader> {
        Arc::new(Shader {
            stage,
            hash: name.to_owned(),
            container: Default::default(),
            translated: OnceLock::new(),
            quad: OnceLock::new(),
            unpacked: OnceLock::new(),
            quad_unpacked: OnceLock::new(),
        })
    }

    /// What worker `worker` pops, by its shaders' names.
    fn took(queue: &mut Queue, worker: usize) -> String {
        let p = queue.pop(worker).expect("a pipeline queued");
        p.shaders.iter().map(|s| s.hash.as_str()).collect::<Vec<_>>().join("+")
    }

    /// A worker that panics while making a pipeline lets its shaders go:
    /// the queue's `compiling` is emptied of them, and another worker takes
    /// the pipelines that waited on them.
    #[test]
    fn a_worker_that_leaves_lets_its_shaders_go() {
        let m1 = shader("mesh", "m1");
        let [pa, pb] = ["pa", "pb"].map(|n| shader("pixel", n));
        let of = |p: &Arc<Shader>| Arc::new(Pending::new(vec![m1.clone(), p.clone()], None));
        let queue: &'static Mutex<Queue> = Box::leak(Box::new(Mutex::new(Queue::new())));
        let (a, b) = (of(&pa), of(&pb));
        for p in [&a, &b] {
            queue.lock().unwrap().push(p, QUEUED);
        }
        let left = std::thread::spawn(move || {
            let _leaving = Leaving { queue, worker: 3 };
            let p = queue.lock().unwrap().pop(3).expect("a pipeline");
            assert_eq!(p.shaders[1].hash, "pa");
            panic!("a pipeline's making panicked");
        })
        .join();
        assert!(left.is_err(), "the worker panicked");
        let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
        assert!(queue.compiling.is_empty(), "no shader left compiling by a worker gone");
        assert_eq!(took(&mut queue, 0), "m1+pb");
    }

    /// The worker body declares its [`Leaving`] guard before its loop: a
    /// worker without one that panics leaves its shaders marked compiling,
    /// and the pipelines that use them are passed over.
    #[test]
    fn every_worker_holds_a_leaving_guard() {
        assert_eq!(worker_guard_before_loop(include_str!("make.rs")), Ok(()));
    }

    /// The check reads code, not comments: a guard whose line is commented
    /// out is no guard.
    #[test]
    fn a_commented_out_leaving_guard_does_not_count() {
        let source = include_str!("make.rs");
        let guard = "let _leaving = Leaving {";
        let at = source.find(guard).expect("the worker's guard");
        let commented = format!("{}// {}", &source[..at], &source[at..]);
        assert_eq!(worker_guard_before_loop(&commented), Err("the worker body declares a Leaving guard"));
    }

    /// Whether `source`'s worker body declares its [`Leaving`] guard before
    /// its loop, `//` comment lines left out; the error names what is
    /// missing.
    fn worker_guard_before_loop(source: &str) -> Result<(), &'static str> {
        let code: Vec<&str> = source.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
        let code = code.join("\n");
        let start = code.find("\nfn workers() -> bool {").ok_or("fn workers")?;
        let end = start + 1 + code[start + 1..].find("\n}").ok_or("its end")?;
        let body = &code[start..end];
        let spawn = body.find(".spawn(move ||").ok_or("the worker thread")?;
        let worker = &body[spawn..];
        let guard = worker.find("let _leaving = Leaving {").ok_or("the worker body declares a Leaving guard")?;
        let first_loop = worker.find("loop {").ok_or("the worker's loop")?;
        if guard < first_loop { Ok(()) } else { Err("the guard is declared before the worker's loop") }
    }

    #[test]
    fn graphics_lane_passes_over_a_shader_another_worker_compiles_first() {
        let [m1, m2, m3, m4] = ["m1", "m2", "m3", "m4"].map(|n| shader("mesh", n));
        let [pa, pb, pc, pd, pe, pf, pg] = ["pa", "pb", "pc", "pd", "pe", "pf", "pg"].map(|n| shader("pixel", n));
        let of = |m: &Arc<Shader>, p: &Arc<Shader>| Arc::new(Pending::new(vec![m.clone(), p.clone()], None));
        let mut queue = Queue::new();
        let [a1, a2, b1, c1] = [of(&m1, &pa), of(&m1, &pb), of(&m2, &pc), of(&m3, &pd)];
        for p in [&a1, &a2, &b1, &c1] {
            queue.push(p, QUEUED);
        }
        assert_eq!(took(&mut queue, 0), "m1+pa");
        // m1 is being compiled by worker 0: a2 waits, not compiled twice.
        assert_eq!(took(&mut queue, 1), "m2+pc");
        // One asked for by a draw goes first all the same.
        let asked = of(&m1, &pe);
        queue.push(&asked, REQUESTED);
        assert_eq!(took(&mut queue, 2), "m1+pe");
        // Worker 0 made a1: m1 is compiled, a2 is next again, in order.
        assert_eq!(took(&mut queue, 0), "m1+pb");
        assert_eq!(took(&mut queue, 1), "m3+pd");
        // With none to pass to, the front one is made anyway.
        let [e1, e2] = [of(&m4, &pf), of(&m4, &pg)];
        queue.push(&e1, QUEUED);
        queue.push(&e2, QUEUED);
        assert_eq!(took(&mut queue, 0), "m4+pf");
        assert_eq!(took(&mut queue, 1), "m4+pg");
        assert!(queue.pop(2).is_none());
        // A quad mask variant shares its base's mesh program, not its pixel one.
        let quad = Pending::quad_of(&a1);
        let [base, variant] = [a1.stage_keys().collect::<Vec<_>>(), quad.stage_keys().collect::<Vec<_>>()];
        assert_eq!(base[0], variant[0]);
        assert_ne!(base[1], variant[1]);
    }

    /// The pipelines earlier runs drew with are made ahead of those nothing drew with, three for each of these; one
    /// a title thread claimed meanwhile, or a draw asked for, is passed over wherever it lies.
    #[test]
    fn those_drawn_with_before_are_made_first_three_to_one() {
        let named = |n: &str, drawn: bool| {
            let p = pending("vertex", n);
            p.drawn.store(drawn, Ordering::Relaxed);
            p
        };
        let mut queue = Queue::new();
        let others: Vec<_> = (0..4).map(|n| named(&format!("o{n}"), false)).collect();
        let drawn: Vec<_> = (0..8).map(|n| named(&format!("d{n}"), true)).collect();
        for p in others.iter().chain(&drawn) {
            assert_eq!(queue.push(p, QUEUED), Some(true));
        }
        drawn[0].queue_state.store(MAKING, Ordering::Relaxed);
        drawn[2].queue_state.store(MAKING, Ordering::Relaxed);
        others[1].queue_state.store(MAKING, Ordering::Relaxed);
        assert_eq!(queue.push(&drawn[7], REQUESTED), Some(false));
        assert_eq!(drained(&mut queue), ["d7", "d1", "d3", "d4", "o0", "d5", "d6", "o2", "o3"]);
        assert!(!queue.has_jobs());
        // Alone, either lane is made in order; the row is not counted while no other waits.
        for p in (0..5).map(|n| named(&format!("e{n}"), true)) {
            queue.push(&p, QUEUED);
        }
        assert!(queue.has_jobs());
        assert_eq!((queue.pop(0).unwrap().shaders[0].hash.as_str(), queue.in_a_row), ("e0", 0));
        queue.push(&named("last", false), QUEUED);
        assert_eq!(drained(&mut queue), ["e1", "e2", "e3", "last", "e4"]);
    }

    /// Neither lane has a worker compile a shader another worker is compiling while the other lane has a free one.
    #[test]
    fn a_lane_with_nothing_free_gives_its_turn() {
        let [m1, m2] = ["m1", "m2"].map(|n| shader("mesh", n));
        let of = |m: &Arc<Shader>, p: &str, drawn: bool| {
            let p = Arc::new(Pending::new(vec![m.clone(), shader("pixel", p)], None));
            p.drawn.store(drawn, Ordering::Relaxed);
            p
        };
        let mut queue = Queue::new();
        for p in [of(&m1, "pa", true), of(&m1, "pb", true), of(&m2, "pc", false), of(&m1, "pd", false)] {
            queue.push(&p, QUEUED);
        }
        assert_eq!(took(&mut queue, 0), "m1+pa");
        assert_eq!(took(&mut queue, 1), "m2+pc", "m1 is being compiled");
        assert_eq!(took(&mut queue, 2), "m1+pb", "nothing free in either: the front of the lane whose turn it is");
        assert_eq!(took(&mut queue, 0), "m1+pd");
        assert!(queue.pop(0).is_none());
    }

    #[test]
    fn queue_passes_over_one_a_title_thread_claimed() {
        let mut queue = Queue::new();
        let [a, b] = [pending("compute", "a"), pending("compute", "b")];
        queue.push(&a, QUEUED);
        queue.push(&b, QUEUED);
        a.queue_state.store(MAKING, Ordering::Relaxed);
        assert_eq!(drained(&mut queue), ["b"]);
    }

    #[test]
    fn a_wait_is_said_only_when_long_and_in_play() {
        assert!(long_in_play(LONG_WAIT));
        assert!(long_in_play(Duration::from_secs(5)));
        assert!(!long_in_play(LONG_WAIT - Duration::from_millis(1)));
    }

    /// Mandy's (`make.rs`, as it was before the fork; review B F2): a draw's first ask for a pipeline puts it in the
    /// early list ([`ready`], `library::note_used`), so the next launch starts it at its creation
    /// (`library::wanted_early`), though no worker has made it yet.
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

    /// Leonida (this base, review B F2): the title's creation of a compute pipeline starts it ([`on_creation`]) when
    /// Mandy's early list holds its key, and not otherwise ([`starts_early`]).
    #[test]
    fn a_compute_creation_in_the_early_list_starts_at_once() {
        let compute = |key: &str| {
            let mut p = Pending::new(vec![super::super::shader("compute", b"early start compute stand-in")], None);
            p.key = key.to_owned();
            p
        };
        let (listed, unlisted) = ("0123456789abcdef0123456789abce01", "0123456789abcdef0123456789abce02");
        let _ = super::super::library::note_used(listed);
        assert!(starts_early(&compute(listed)), "in the early list");
        if std::env::var_os("LEONIDA_EARLY_ALL").is_none() {
            assert!(!starts_early(&compute(unlisted)), "not in it");
        }
    }

    /// Leonida (this base, review B F2): a quad mask variant made in the game is learned as one (Mandy's masked twin),
    /// with its base's state; a pipeline the title created, with its own state and as none.
    #[test]
    fn a_quad_variant_is_learned_as_one_with_its_bases_state() {
        let g = GraphicsState { sample_mask: 7, ..Default::default() };
        let shaders = vec![super::super::shader("vertex", b"learned vertex"), super::super::shader("pixel", b"learned pixel")];
        let base = Arc::new(Pending::new(shaders, Some(Arc::new(g))));
        let (state, quad) = base.learned_as();
        assert!(!quad);
        assert_eq!(state.map(|g| g.sample_mask), Some(7));
        let variant = Pending::quad_of(&base);
        assert!(variant.graphics.is_none(), "a variant has no state of its own");
        let (state, quad) = variant.learned_as();
        assert!(quad, "learned as a quad mask variant");
        assert_eq!(state.map(|g| g.sample_mask), Some(7), "with its base's state");
    }

    /// Leonida (this base, review B F2; beta's `in_play_splits_creations_from_their_blob_and_compiled`): the title's
    /// threads' makings are counted as Mandy's library says they came: 1 from their blob, 2 made without one; 0
    /// (not by name) is not counted. Each kind keeps its count, its total and its longest.
    #[test]
    fn in_play_makings_are_split_by_how_they_came() {
        let split: [[AtomicU64; 3]; 2] = [const { [const { AtomicU64::new(0) }; 3] }; 2];
        note_in_play_in(&split, 1, Duration::from_millis(5));
        note_in_play_in(&split, 2, Duration::from_millis(7));
        note_in_play_in(&split, 2, Duration::from_millis(9));
        note_in_play_in(&split, 0, Duration::from_millis(50));
        let (blob, compiled) = in_play_of(&split);
        assert_eq!(blob, InPlay { n: 1, total_ms: 5.0, longest_ms: 5.0 });
        assert_eq!(compiled, InPlay { n: 2, total_ms: 16.0, longest_ms: 9.0 });
    }

    /// Leonida (Mandy's `Pending::make_with`, `super::guard`): a pipeline `warm-bad.txt` lists (the driver's
    /// compiler ended a precompile's process on it) is never made by the game: refused before anything is
    /// described or built, and counted.
    #[test]
    fn a_pipeline_in_warm_bad_is_never_made() {
        let mut p = Pending::new(Vec::new(), None);
        p.key = "0123456789abcdef0123456789abcd01".to_owned();
        super::super::guard::bad_keys(|keys| {
            keys.insert(p.key.clone(), "exit code: 0xc0000005".to_owned())
        });
        let before = NOT_MADE_BAD.load(Ordering::Relaxed);
        p.make();
        assert!(matches!(p.made.get(), Some(None)), "no host pipeline for it");
        // (At least: the count is the whole process's, and `draw`'s test of a listed dispatch refuses one too, in
        // parallel.)
        assert!(NOT_MADE_BAD.load(Ordering::Relaxed) > before, "refused for warm-bad.txt");
        // Leonida: and known as refused for the list, so that its draws and dispatches are counted apart.
        assert!(listed_out(&p));
        assert!(!listed_out(&Pending::new(Vec::new(), None)), "a pipeline not refused");
    }

    /// Leonida (Mandy's `early_start`): the title's creation starts a pipeline only when an earlier run drew or
    /// dispatched with it, or the world's load keeps it (`LEONIDA_KEEP_WORLD_LOAD=1`); every other is made from its
    /// blob at its first draw or dispatch.
    #[test]
    fn a_creation_starts_only_what_an_earlier_run_used() {
        assert!(!starts_at_creation(false, false));
        assert!(starts_at_creation(true, false));
        assert!(starts_at_creation(false, true));
    }

    /// Leonida (Mandy's `early_start`): a pipeline no earlier run drew with is not queued by its creation: nothing
    /// is made in the background for being created. (Without the first creation's threads, [`on_creation`].)
    #[test]
    fn a_created_pipeline_no_run_used_is_not_queued() {
        let shader = Arc::new(Shader {
            stage: "vertex",
            hash: "created-never-drawn-0001".to_owned(),
            container: Default::default(),
            translated: OnceLock::new(),
            quad: OnceLock::new(),
            unpacked: OnceLock::new(),
            quad_unpacked: OnceLock::new(),
        });
        let waiting = WAITING.load(Ordering::Relaxed);
        let p = on_creation(Pending::new(vec![shader], None));
        assert_eq!(p.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        assert!(p.made.get().is_none());
        assert_eq!(WAITING.load(Ordering::Relaxed), waiting);
    }

    /// Leonida (Mandy's `early_start`): a compute pipeline no earlier run dispatched with is not queued by its
    /// creation either (one dispatched with is, `drawn_before`). (Without the first creation's threads.)
    #[test]
    fn a_created_compute_pipeline_no_run_dispatched_with_is_not_queued() {
        let shader = Arc::new(Shader {
            stage: "compute",
            hash: "created-never-dispatched-0001".to_owned(),
            container: Default::default(),
            translated: OnceLock::new(),
            quad: OnceLock::new(),
            unpacked: OnceLock::new(),
            quad_unpacked: OnceLock::new(),
        });
        let waiting = WAITING.load(Ordering::Relaxed);
        let p = on_creation(Pending::new(vec![shader], None));
        assert!(p.computes());
        assert_eq!(p.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        assert!(p.made.get().is_none());
        assert_eq!(WAITING.load(Ordering::Relaxed), waiting);
    }

    #[test]
    fn drawn_pipeline_residency_defaults_on_with_opt_out_and_commit_guard() {
        assert!(parse_keep_drawn_pipelines(None));
        assert!(parse_keep_drawn_pipelines(Some("")));
        assert!(parse_keep_drawn_pipelines(Some("1")));
        assert!(parse_keep_drawn_pipelines(Some("on")));
        assert!(!parse_keep_drawn_pipelines(Some("0")));
        assert!(!parse_keep_drawn_pipelines(Some("off")));
        assert!(!parse_keep_drawn_pipelines(Some("FALSE")));
        assert!(!parse_keep_drawn_pipelines(Some(" no ")));

        assert!(drawn_commit_headroom_low(DRAWN_LOW_COMMIT_HEADROOM_BYTES - 1));
        assert!(!drawn_commit_headroom_low(DRAWN_LOW_COMMIT_HEADROOM_BYTES));
        assert!(!drawn_commit_headroom_low(16 << 30));
    }

    #[test]
    fn the_commit_pause_ends_once_headroom_is_back_above_the_band() {
        const GIB: u64 = 1 << 30;
        // Running: pauses below 4 GiB only.
        assert!(!drawn_commit_paused(false, 5 * GIB));
        assert!(!drawn_commit_paused(false, 4 * GIB));
        assert!(drawn_commit_paused(false, 4 * GIB - 1));
        // Paused: stays paused inside the band, resumes from 6 GiB.
        assert!(drawn_commit_paused(true, 2 * GIB));
        assert!(drawn_commit_paused(true, 5 * GIB));
        assert!(drawn_commit_paused(true, 6 * GIB - 1));
        assert!(!drawn_commit_paused(true, 6 * GIB));
        assert!(!drawn_commit_paused(true, 16 * GIB));

        // upstream #2446's run: one sample at 2.6 GiB, then the page file grows.
        let mut paused = false;
        let mut seen = Vec::new();
        for headroom_mib in [9000u64, 2696, 3500, 5000, 7000, 7500, 4500, 3000] {
            paused = drawn_commit_paused(paused, headroom_mib << 20);
            seen.push(paused);
        }
        assert_eq!(seen, [false, true, true, true, false, false, false, true]);
    }

    #[test]
    fn quad_mask_variants_skip_wait_budget_while_normal_pipelines_keep_dropped_once_guard() {
        let b = Some(Duration::from_millis(8));
        // With LEONIDA_QUAD_VARIANT_WAIT=1, an unset budget keeps the default path.
        for lasting in [false, true] {
            for is_quad in [false, true] {
                for dropped_once in [false, true] {
                    assert_eq!(budgeted_wait(lasting, is_quad, dropped_once, None, true), BudgetedWait::DefaultPath);
                }
            }
        }
        // Lasting pipelines keep the default wait path.
        assert_eq!(budgeted_wait(true, false, false, b, true), BudgetedWait::DefaultPath);
        assert_eq!(budgeted_wait(true, true, false, b, true), BudgetedWait::DefaultPath);
        // Non-lasting quad_mask variants skip spending wait budget (base fallback).
        assert_eq!(budgeted_wait(false, true, false, b, true), BudgetedWait::SkipQuadVariant);
        assert_eq!(budgeted_wait(false, true, true, b, true), BudgetedWait::SkipQuadVariant);
        // Normal non-lasting pipelines spend budget once, then fall back to DefaultPath.
        assert_eq!(
            budgeted_wait(false, false, false, b, true),
            BudgetedWait::Wait(Duration::from_millis(8))
        );
        assert_eq!(budgeted_wait(false, false, true, b, true), BudgetedWait::DefaultPath);
    }

    #[test]
    fn quad_mask_variants_stay_resident_only_while_commit_headroom_holds() {
        assert!(keeps_quad_variant(true, false));
        // Low Windows commit headroom pauses their retention, as the drawn pipelines'.
        assert!(!keeps_quad_variant(true, true));
        assert!(!keeps_quad_variant(false, false));
        assert!(!keeps_quad_variant(false, true));
    }

    #[test]
    fn quad_mask_variants_are_not_waited_for_by_default() {
        let b = Some(Duration::from_millis(8));
        for budget in [None, b] {
            for dropped_once in [false, true] {
                assert_eq!(budgeted_wait(false, true, dropped_once, budget, false), BudgetedWait::SkipQuadVariant);
                // A lasting variant (a bake target) keeps the default wait.
                assert_eq!(budgeted_wait(true, true, dropped_once, budget, false), BudgetedWait::DefaultPath);
            }
        }
        // Other pipelines are unchanged by it.
        assert_eq!(budgeted_wait(false, false, false, None, false), BudgetedWait::DefaultPath);
        assert_eq!(budgeted_wait(true, false, false, None, false), BudgetedWait::DefaultPath);
        assert_eq!(
            budgeted_wait(false, false, false, b, false),
            BudgetedWait::Wait(Duration::from_millis(8))
        );
    }

    #[test]
    fn blocked_time_counts_the_whole_wait_past_the_frame_budget() {
        // A title thread making a pipeline itself does not stop at `left`:
        // the counter keeps the compile past the budget, which the clamped
        // value used for the give-back would drop.
        static SPENT: Mutex<FrameSpent> = Mutex::new((None, Duration::ZERO));
        let before = BLOCKED_US.load(Ordering::Relaxed);
        run_with_frame_budget(&SPENT, Duration::from_millis(2), 42, |left| {
            assert!(left <= Duration::from_millis(2));
            std::thread::sleep(Duration::from_millis(20));
        });
        let added = BLOCKED_US.load(Ordering::Relaxed).saturating_sub(before);
        assert!(added >= 10_000, "only {added} us of a >=20 ms wait counted");
    }

    #[test]
    fn a_thread_still_on_an_older_frame_takes_none_of_a_newer_frames_budget() {
        let budget = Duration::from_millis(500);
        let spent: Mutex<FrameSpent> = Mutex::new((None, Duration::ZERO));
        // Frame 11 waits and uses nearly nothing: all but that is given back.
        let mut ran = 0;
        run_with_frame_budget(&spent, budget, 11, |left| {
            assert_eq!(left, budget);
            ran += 1;
        });
        let after_11 = *spent.lock().unwrap();
        assert_eq!(after_11.0, Some(11));
        assert!(after_11.1 < budget);
        // A late thread of frame 10 gets no wait and leaves frame 11's
        // count as it is (it used to reset it and wait a whole budget).
        run_with_frame_budget(&spent, budget, 10, |_| ran += 1);
        assert_eq!(ran, 1, "the older frame waited");
        assert_eq!(*spent.lock().unwrap(), after_11);
        // Frame 11 goes on with what it has left, not a fresh budget.
        run_with_frame_budget(&spent, budget, 11, |left| {
            assert_eq!(left, budget - after_11.1);
            ran += 1;
        });
        assert_eq!(ran, 2);
        // A newer frame begins with a whole budget.
        run_with_frame_budget(&spent, budget, 12, |left| {
            assert_eq!(left, budget);
            ran += 1;
        });
        assert_eq!(ran, 3);
        assert_eq!(spent.lock().unwrap().0, Some(12));
    }

    #[test]
    fn a_frame_whose_budget_is_taken_gives_a_second_thread_nothing() {
        let budget = Duration::from_millis(500);
        let spent: Mutex<FrameSpent> = Mutex::new((None, Duration::ZERO));
        // While one thread waits with the whole budget, another of the same
        // frame finds none left and does not wait.
        run_with_frame_budget(&spent, budget, 7, |left| {
            assert_eq!(left, budget);
            run_with_frame_budget(&spent, budget, 7, |_| panic!("a second budget in one frame"));
        });
    }

    #[test]
    fn boost_targets_only_a_worker_making_a_pipeline_not_yet_made() {
        // No worker (queued, or a title thread makes it).
        assert_eq!(boost_target(0, false), None);
        assert_eq!(boost_target(1, false), Some(0));
        assert_eq!(boost_target(BOOSTABLE as u32, false), Some(BOOSTABLE - 1));
        // Made already: nothing to wait for.
        assert_eq!(boost_target(3, true), None);
        // Past the handles kept: left at its own priority.
        assert_eq!(boost_target(BOOSTABLE as u32 + 1, false), None);
        assert_eq!(boost_target(u32::MAX, false), None);
    }

    /// One worker's lock and mark ([`PRIORITY_LOCKS`], [`BOOSTED`]).
    fn priority_slot() -> (Mutex<()>, AtomicU8) {
        (Mutex::new(()), AtomicU8::new(BOOST_NONE))
    }

    /// Runs `f` on another thread while `lock` is held here: what it
    /// returned, or `None` if it waited for the lock (5 s).
    fn without_lock<T: Send>(lock: &Mutex<()>, f: impl FnOnce() -> T + Send) -> Option<T> {
        let held = lock.lock().unwrap();
        std::thread::scope(|s| {
            let (sent, got) = std::sync::mpsc::channel();
            s.spawn(move || {
                let _ = sent.send(f());
            });
            let got = got.recv_timeout(Duration::from_secs(5)).ok();
            drop(held);
            got
        })
    }

    #[test]
    fn boost_is_raised_once_and_only_the_worker_sets_itself_back() {
        let (lock, mark) = priority_slot();
        // Not raised, and at the priority it knows: the worker keeps it,
        // without taking its lock.
        assert_eq!(without_lock(&lock, || after_made(&lock, &mark, Some(false))), Some(Some(false)));
        let kept = without_lock(&lock, || set_own_priority(&lock, &mark, Some(false), false, |_| panic!("kept")));
        assert_eq!(kept, Some(Some(false)));
        // The first waiter raises it; later ones find it marked, and leave
        // it without taking the lock.
        let mut raises = 0;
        assert!(raise_marked(&lock, &mark, || true, || {
            raises += 1;
            true
        }));
        assert_eq!(raises, 1);
        let later = without_lock(&lock, || raise_marked(&lock, &mark, || true, || panic!("raised already")));
        assert_eq!(later, Some(false));
        // Raised: the worker does not set itself back over it...
        assert_eq!(set_own_priority(&lock, &mark, None, false, |_| panic!("raised by a waiter")), None);
        // ...until done with the pipeline: forgotten, so set again before
        // the next, and only once.
        assert_eq!(after_made(&lock, &mark, Some(false)), None);
        assert_eq!(mark.load(Ordering::SeqCst), BOOST_NONE);
        assert_eq!(after_made(&lock, &mark, Some(false)), Some(false));
        let mut set = Vec::new();
        assert_eq!(set_own_priority(&lock, &mark, None, false, |normal| set.push(normal)), Some(false));
        assert_eq!(set, [false]);
        // A raise that fails (the thread is gone) leaves it unmarked.
        assert!(!raise_marked(&lock, &mark, || true, || false));
        assert_eq!(mark.load(Ordering::SeqCst), BOOST_NONE);
    }

    /// Each place the worker's finishing can fall around a waiter's raise:
    /// the raise is made at most once (`raise` is `FnOnce`), never retried,
    /// and never left on a worker that no longer knows it is raised.
    #[test]
    fn a_raise_never_retries_or_outlasts_the_pipeline_it_was_for() {
        let id = worker_id(0);
        let still = |maker: &AtomicU32| boost_target(maker.load(Ordering::SeqCst), false) == Some(0);

        // Finished before the waiter took the lock: no raise, no mark.
        let (lock, mark) = priority_slot();
        let maker = AtomicU32::new(id);
        drop(Making::new(&maker, id));
        assert!(!raise_marked(&lock, &mark, || still(&maker), || panic!("no raise for a pipeline given up")));
        assert_eq!(mark.load(Ordering::SeqCst), BOOST_NONE);

        // Finished between the waiter's mark and its look: the worker sees
        // the mark and waits for the lock; the look sees the pipeline given
        // up, so no raise, and the mark is taken back before the worker
        // gets the lock. The worker keeps the priority it knows.
        let (lock, mark) = priority_slot();
        let maker = AtomicU32::new(id);
        let (did, after) = std::thread::scope(|s| {
            let mut worker = None;
            let did = raise_marked(
                &lock,
                &mark,
                || {
                    assert_eq!(mark.load(Ordering::SeqCst), BOOST_CHECKING, "checking before the look");
                    assert!(lock.try_lock().is_err(), "looked at under the lock");
                    drop(Making::new(&maker, id));
                    worker = Some(s.spawn(|| after_made(&lock, &mark, Some(false))));
                    still(&maker)
                },
                || panic!("no raise for a pipeline given up"),
            );
            (did, worker.unwrap().join().unwrap())
        });
        assert_eq!((did, after), (false, Some(false)));
        assert_eq!(mark.load(Ordering::SeqCst), BOOST_NONE);

        // Finished during the raise: the worker waits for the lock, then
        // clears the mark and forgets its priority, so it sets itself back
        // before its next pipeline. Raised once.
        let (lock, mark) = priority_slot();
        let maker = AtomicU32::new(id);
        let mut raises = 0;
        let (did, after) = std::thread::scope(|s| {
            let mut worker = None;
            let did = raise_marked(&lock, &mark, || still(&maker), || {
                raises += 1;
                drop(Making::new(&maker, id));
                worker = Some(s.spawn(|| after_made(&lock, &mark, Some(false))));
                true
            });
            (did, worker.unwrap().join().unwrap())
        });
        assert_eq!((did, after, raises), (true, None, 1));
        assert_eq!(mark.load(Ordering::SeqCst), BOOST_NONE);

        // The worker setting itself below normal for a pipeline while a
        // waiter raises it for that pipeline: whichever takes the lock
        // first, it ends raised and marked.
        for worker_first in [true, false] {
            let (lock, mark) = priority_slot();
            let normal = AtomicBool::new(true);
            let set = |n: bool| normal.store(n, Ordering::SeqCst);
            let raise = || {
                normal.store(true, Ordering::SeqCst);
                true
            };
            let raised = if worker_first {
                let raised = set_own_priority(&lock, &mark, None, false, set);
                assert!(raise_marked(&lock, &mark, || true, raise));
                raised
            } else {
                assert!(raise_marked(&lock, &mark, || true, raise));
                set_own_priority(&lock, &mark, None, false, set)
            };
            assert!(
                normal.load(Ordering::SeqCst) && mark.load(Ordering::SeqCst) == BOOST_RAISED,
                "worker_first={worker_first}"
            );
            // Set back after that pipeline.
            assert_eq!(after_made(&lock, &mark, raised), None);
            assert_eq!(set_own_priority(&lock, &mark, None, false, set), Some(false));
            assert!(!normal.load(Ordering::SeqCst));
        }
    }

    /// A stale waiter provisionally checking a finished pipeline must not make
    /// a concurrent live waiter (or `boost_on_pop`) skip raising the worker for
    /// its new pipeline on the lock-free fast path.
    #[test]
    fn a_stale_waiter_checking_does_not_skip_a_live_waiter() {
        let (lock, mark) = priority_slot();
        let raises = AtomicU64::new(0);
        let (in_check_tx, in_check_rx) = std::sync::mpsc::channel();
        let (live_entered_tx, live_entered_rx) = std::sync::mpsc::channel();
        let (live_done_tx, live_done_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (stale_did, live_did) = std::thread::scope(|s| {
            let (lock, mark, raises) = (&lock, &mark, &raises);
            let stale = s.spawn(move || {
                raise_marked(
                    lock,
                    mark,
                    || {
                        in_check_tx.send(()).unwrap();
                        let _ = release_rx.recv_timeout(Duration::from_secs(5));
                        false
                    },
                    || panic!("stale waiter must not raise"),
                )
            });
            in_check_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(mark.load(Ordering::SeqCst), BOOST_CHECKING);
            let live = s.spawn(move || {
                live_entered_tx.send(()).unwrap();
                let did = raise_marked(
                    lock,
                    mark,
                    || true,
                    || {
                        raises.fetch_add(1, Ordering::SeqCst);
                        true
                    },
                );
                let _ = live_done_tx.send(did);
                did
            });
            live_entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            // While `stale` holds `lock` with `mark == BOOST_CHECKING`, `live` must wait on
            // `lock` rather than returning `false` on the lock-free fast path.
            assert_eq!(
                live_done_rx.recv_timeout(Duration::from_millis(30)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout),
                "live waiter returned early while stale waiter held BOOST_CHECKING"
            );
            release_tx.send(()).unwrap();
            let live_did = live_done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(live.join().unwrap(), live_did);
            (stale.join().unwrap(), live_did)
        });
        assert!(!stale_did);
        assert!(live_did, "live waiter must raise once stale waiter rolls back");
        assert_eq!(raises.load(Ordering::SeqCst), 1);
    }

    /// A worker making pipelines one after another against a waiter that
    /// raises it all the time: while it makes one, it is marked or at the
    /// priority it knows (a raise it does not know of would be kept for
    /// good); and once nothing raises it, it is back below normal.
    #[test]
    fn raises_and_set_backs_on_one_worker_never_leave_it_raised() {
        let (lock, mark) = priority_slot();
        let maker = AtomicU32::new(0);
        let normal = AtomicBool::new(false);
        let stop = AtomicBool::new(false);
        let raises = AtomicU64::new(0);
        let started = std::sync::Barrier::new(2);
        let id = worker_id(0);
        let raised = std::thread::scope(|s| {
            let waiter = s.spawn(|| {
                started.wait();
                while !stop.load(Ordering::SeqCst) {
                    let target = || boost_target(maker.load(Ordering::SeqCst), false);
                    if target() == Some(0)
                        && raise_marked(&lock, &mark, || target() == Some(0), || {
                            normal.store(true, Ordering::SeqCst);
                            true
                        })
                    {
                        raises.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
            started.wait();
            let mut raised = None;
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut iter = 0u32;
            while iter < 20_000 || (raises.load(Ordering::Relaxed) == 0 && Instant::now() < deadline) {
                maker.store(id, Ordering::Release);
                raised = set_own_priority(&lock, &mark, raised, false, |n| normal.store(n, Ordering::SeqCst));
                {
                    let _making = Making::new(&maker, id);
                    if iter >= 20_000 && raises.load(Ordering::Relaxed) == 0 {
                        std::thread::yield_now();
                    }
                    let _held = lock.lock().unwrap();
                    assert!(
                        mark.load(Ordering::SeqCst) == BOOST_RAISED || raised == Some(normal.load(Ordering::SeqCst)),
                        "raised without the worker knowing it"
                    );
                }
                raised = after_made(&lock, &mark, raised);
                iter += 1;
            }
            stop.store(true, Ordering::SeqCst);
            waiter.join().unwrap();
            assert!(raises.load(Ordering::Relaxed) > 0, "the waiter raised it at least once");
            raised
        });
        assert_eq!(mark.load(Ordering::SeqCst), BOOST_NONE, "no mark outlasts the last pipeline");
        set_own_priority(&lock, &mark, raised, false, |n| normal.store(n, Ordering::SeqCst));
        assert!(!normal.load(Ordering::SeqCst), "back below normal");
    }

    /// A waiter that looked at the maker of the pipeline it waits for, but
    /// takes the worker's lock only after that worker finished it or gave
    /// it up to another: it leaves the worker as it is.
    #[test]
    fn a_waiter_leaves_a_worker_that_finished_or_gave_up_its_pipeline() {
        let locks = [const { Mutex::new(()) }; 4];
        let marks = [const { AtomicU8::new(BOOST_NONE) }; 4];
        for switched in [false, true] {
            let p = pending("pixel", "awaited");
            p.maker.store(worker_id(2), Ordering::Release);
            let raised = Mutex::new(Vec::new());
            let did = std::thread::scope(|s| {
                let held = locks[2].lock().unwrap();
                let waiter = s.spawn(|| {
                    boost_maker_in(&p, &locks, &marks, |i| {
                        raised.lock().unwrap().push(i);
                        true
                    })
                });
                // Time for the waiter to look and wait for the lock; one that
                // looks later finds the same and leaves worker 2 as well.
                std::thread::sleep(Duration::from_millis(20));
                if switched {
                    // Released unasked, asked for and taken by worker 3
                    // before worker 2's guard drops.
                    let _making = Making::new(&p.maker, worker_id(2));
                    p.maker.store(worker_id(3), Ordering::Release);
                } else {
                    let _ = p.made.set(None);
                    drop(Making::new(&p.maker, worker_id(2)));
                }
                drop(held);
                waiter.join().unwrap()
            });
            let raised = raised.into_inner().unwrap();
            assert_eq!(marks[2].load(Ordering::SeqCst), BOOST_NONE, "switched={switched}: worker 2 not raised");
            // A waiter that looked after the switch raises worker 3, which makes `p` now.
            assert!(raised.iter().all(|&i| switched && i == 3), "switched={switched}: {raised:?}");
            assert_eq!(did, !raised.is_empty());
            assert_eq!(p.maker.load(Ordering::Acquire), if switched { worker_id(3) } else { 0 });
            marks.iter().for_each(|m| m.store(BOOST_NONE, Ordering::SeqCst));
        }
        // Made before the first look: nothing to raise.
        let p = pending("pixel", "made");
        p.maker.store(worker_id(1), Ordering::Release);
        let _ = p.made.set(None);
        assert!(!boost_maker_in(&p, &locks, &marks, |_| panic!("made already")));
        // Past the slots: never raised.
        let past = pending("pixel", "past the slots");
        past.maker.store(worker_id(9), Ordering::Release);
        assert!(!boost_maker_in(&past, &locks, &marks, |_| panic!("no slot, no raise")));
    }

    /// A pipeline a draw asked for while it was still queued: a thread that
    /// waited for it from then (`wait_budgeted`, [`until_made`]) found no
    /// maker to raise, and might not wake again before it is made. The
    /// worker that takes it raises itself, once; the waiter then leaves it.
    #[test]
    fn a_worker_raises_itself_for_a_pipeline_asked_for_before_it_took_it() {
        let locks = [const { Mutex::new(()) }; 4];
        let boosted = [const { AtomicU8::new(BOOST_NONE) }; 4];
        let mut queue = Queue::new();
        let [asked, unasked] = [pending("pixel", "asked"), pending("vertex", "unasked")];
        // As `ready` does: the ask is marked, then the pipeline queued; a thread waits for it (`until_made`).
        asked.asked.store(7, Ordering::Relaxed);
        asked.waiters.store(1, Ordering::SeqCst);
        assert_eq!(queue.push(&unasked, QUEUED), Some(true));
        assert_eq!(queue.push(&asked, REQUESTED), Some(true));
        // A waiter now finds no maker.
        assert_eq!(boost_target(asked.maker.load(Ordering::Acquire), false), None);

        let first = queue.pop(2).unwrap();
        assert!(Arc::ptr_eq(&first, &asked));
        let mut raises = 0;
        assert!(
            boost_on_pop(&locks[2], &boosted[2], &first, false, || {
                raises += 1;
                true
            }),
            "raised at the pop"
        );
        assert_eq!(raises, 1);
        assert_eq!(boosted[2].load(Ordering::SeqCst), BOOST_RAISED);
        // The waiter's next look finds it raised already, and leaves it.
        assert_eq!(boost_target(first.maker.load(Ordering::Acquire), false), Some(2));
        assert!(!boost_maker_in(&first, &locks, &boosted, |_| panic!("raised already")));
        // Set back after it, as after a waiter's raise.
        assert_eq!(after_made(&locks[2], &boosted[2], Some(false)), None);
        assert_eq!(boosted[2].load(Ordering::SeqCst), BOOST_NONE);

        // One nothing asked for keeps the worker where it is.
        let second = queue.pop(1).unwrap();
        assert!(Arc::ptr_eq(&second, &unasked));
        assert!(!boost_on_pop(&locks[1], &boosted[1], &second, false, || panic!("not asked for")));
        assert_eq!(boosted[1].load(Ordering::SeqCst), BOOST_NONE);

        // One asked for by a draw that went without it (in play): nobody waits, the worker stays below normal.
        let skipped = pending("pixel", "skipped");
        skipped.asked.store(8, Ordering::Relaxed);
        assert_eq!(queue.push(&skipped, REQUESTED), Some(true));
        let third = queue.pop(3).unwrap();
        assert!(Arc::ptr_eq(&third, &skipped));
        assert!(!boost_on_pop(&locks[3], &boosted[3], &third, false, || panic!("nobody waits for it")));
        assert_eq!(boosted[3].load(Ordering::SeqCst), BOOST_NONE);
    }

    /// A pipeline passed over for its blob (`warming` decided while nothing had asked for it,
    /// `super::library::unless_kept`); a draw that asks before it is released makes the release refuse,
    /// and the pipeline is made, not left unmade for the draw waiting for it.
    ///
    /// Leonida (this base): beta's warm manifest went with Mandy's blobs; its cases here went with it.
    #[test]
    fn a_pipeline_passed_over_is_made_if_a_draw_asks_meanwhile() {
        let r = pending("pixel", "on disk");
        assert!(r.needs_blob_only(false));
        let made = warm_or_make(
            || {
                r.asked.store(4, Ordering::Relaxed);
                (None, true)
            },
            || r.release_if_unasked(false),
            || Some("host pipeline"),
        );
        assert_eq!(made, Some(Some("host pipeline")));
        assert!(!r.warmed.load(Ordering::Relaxed), "not released");

        // Nothing asked: released, nothing made.
        let q = pending("pixel", "on disk unasked");
        let made = warm_or_make(|| (None, true), || q.release_if_unasked(false), || -> Option<&str> {
            panic!("not made")
        });
        assert_eq!(made, None);
        assert!(q.warmed.load(Ordering::Relaxed));
        assert_eq!(q.queue_state.load(Ordering::Relaxed), NOT_QUEUED);

        // Made or refused without being passed over: as described.
        assert_eq!(warm_or_make(|| (Some(1), false), || panic!("no release"), || panic!("no remake")), Some(Some(1)));
        assert_eq!(warm_or_make(|| (None::<u8>, false), || panic!("no release"), || panic!("no remake")), Some(None));
    }

    /// One kept resident (the world's load, `LEONIDA_KEEP_WORLD_LOAD`, or any
    /// other reason) is not made only for its blob, so it is never passed over
    /// unless the commit guard clears retention.
    ///
    /// Leonida (this base): beta's warm manifest's decision went with Mandy's blobs; the rest is as it was.
    #[test]
    fn a_kept_pipeline_is_never_made_for_its_blob_alone() {
        let p = pending("pixel", "world load");
        p.world.store(true, Ordering::Relaxed);
        let kept = kept_under_commit_guard(p.world.load(Ordering::Relaxed), false);
        assert!(!p.needs_blob_only(kept));
        let under_pressure = kept_under_commit_guard(p.world.load(Ordering::Relaxed), true);
        assert!(p.needs_blob_only(under_pressure));
    }

    #[test]
    fn a_popped_pipeline_names_its_worker_until_it_is_done() {
        let mut queue = Queue::new();
        let [v, c] = [pending("vertex", "v"), pending("compute", "c")];
        for p in [&v, &c] {
            assert_eq!(queue.push(p, QUEUED), Some(true));
        }
        assert_eq!(v.maker.load(Ordering::Acquire), 0);
        let first = queue.pop(3).unwrap();
        assert!(Arc::ptr_eq(&first, &c));
        assert_eq!(c.maker.load(Ordering::Acquire), 4);
        assert_eq!(boost_target(c.maker.load(Ordering::Acquire), false), Some(3));
        {
            let _making = Making::new(&c.maker, worker_id(3));
        }
        assert_eq!(c.maker.load(Ordering::Acquire), 0);
        // Cleared on a panic out of `make` too.
        let second = queue.pop(0).unwrap();
        assert_eq!(second.maker.load(Ordering::Acquire), worker_id(0));
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _making = Making::new(&second.maker, worker_id(0));
            panic!("make failed");
        }));
        assert!(unwound.is_err());
        assert_eq!(v.maker.load(Ordering::Acquire), 0);
    }

    /// A worker that released its pipeline unasked ([`Pending::release_if_unasked`])
    /// can see it asked for, queued and taken by another worker before its
    /// own guard drops: the guard leaves the new worker's id, so a thread
    /// waiting for the pipeline raises the worker that makes it.
    #[test]
    fn a_departing_worker_clears_only_its_own_maker() {
        let mut queue = Queue::new();
        let p = pending("pixel", "released and taken again");
        assert_eq!(queue.push(&p, QUEUED), Some(true));
        let taken = queue.pop(2).unwrap();
        {
            let _making = Making::new(&taken.maker, worker_id(2));
            assert!(taken.release_if_unasked(false));
            taken.asked.store(5, Ordering::Relaxed);
            assert_eq!(queue.push(&taken, REQUESTED), Some(true));
            let again = queue.pop(5).unwrap();
            assert!(Arc::ptr_eq(&again, &taken));
        }
        assert_eq!(taken.maker.load(Ordering::Acquire), worker_id(5), "the successor's id is kept");
        assert_eq!(boost_target(taken.maker.load(Ordering::Acquire), false), Some(5));
        // The successor's own guard clears it.
        drop(Making::new(&taken.maker, worker_id(5)));
        assert_eq!(taken.maker.load(Ordering::Acquire), 0);
    }

    /// A graphics state: the depth test on or off, a depth format or none, and `targets` colour targets, all
    /// written.
    use super::state_for_a_test as state;

    /// A graphics pipeline of a vertex and a pixel shader (`pixel` its hash) with the state `g`.
    fn graphics(pixel: &str, g: GraphicsState) -> Arc<Pending> {
        Arc::new(Pending::new(vec![shader("vertex", "v"), shader("pixel", pixel)], Some(Arc::new(g))))
    }

    #[test]
    fn the_nearer_pixel_wins_with_less_or_less_equal_and_a_depth_test() {
        use windows::Win32::Graphics::Direct3D12::*;
        let of = |test: bool, func| {
            let mut g = state(test, true, 0);
            g.depth.DepthFunc = func;
            nearer_wins(&graphics("p", g))
        };
        assert!(of(true, D3D12_COMPARISON_FUNC_LESS) && of(true, D3D12_COMPARISON_FUNC_LESS_EQUAL));
        assert!(!of(true, D3D12_COMPARISON_FUNC_ALWAYS) && !of(true, D3D12_COMPARISON_FUNC_GREATER_EQUAL));
        assert!(!of(false, D3D12_COMPARISON_FUNC_LESS), "no depth test");
        assert!(!nearer_wins(&Pending::new(Vec::new(), None)), "a pipeline of no graphics state");
    }

    #[test]
    fn the_farther_pixel_wins_with_greater_or_greater_equal_and_a_depth_test() {
        use windows::Win32::Graphics::Direct3D12::*;
        let of = |test: bool, func| {
            let mut g = state(test, true, 0);
            g.depth.DepthFunc = func;
            farther_wins(&graphics("p", g))
        };
        assert!(of(true, D3D12_COMPARISON_FUNC_GREATER) && of(true, D3D12_COMPARISON_FUNC_GREATER_EQUAL));
        assert!(!of(true, D3D12_COMPARISON_FUNC_ALWAYS) && !of(true, D3D12_COMPARISON_FUNC_LESS_EQUAL));
        assert!(!of(false, D3D12_COMPARISON_FUNC_GREATER_EQUAL), "no depth test");
        assert!(!farther_wins(&Pending::new(Vec::new(), None)), "a pipeline of no graphics state");
    }

    /// Depth-tested geometry is drawn into colour targets it writes, with a depth format; a pass with no colour
    /// target or its targets masked (shadows, a depth prepass), one with no depth test (full screen,
    /// post-processing, the interface) or no depth format is not.
    #[test]
    fn depth_tested_geometry_is_only_a_depth_tested_draw_into_colour_targets() {
        assert!(state(true, true, 1).is_depth_tested_geometry());
        assert!(state(true, true, 4).is_depth_tested_geometry(), "a G-buffer");
        assert!(!state(true, true, 0).is_depth_tested_geometry(), "a shadow map or depth prepass");
        assert!(!state(false, false, 1).is_depth_tested_geometry(), "a full-screen pass");
        assert!(!state(false, true, 1).is_depth_tested_geometry(), "the depth test off");
        assert!(!state(true, false, 1).is_depth_tested_geometry(), "no depth target");
        assert!(!GraphicsState::default().is_depth_tested_geometry(), "D3D12's defaults: no target at all");
    }

    /// A target bound with its writes masked does not make a pass geometry: a depth prepass or a shadow cache
    /// pass with a colour target it never writes waits as before.
    #[test]
    fn a_masked_colour_target_is_no_colour_target() {
        let mut masked = state(true, true, 1);
        masked.blend.RenderTarget[0].RenderTargetWriteMask = 0;
        assert!(!masked.is_depth_tested_geometry(), "its one target masked");
        // Without independent blending the first target's mask is every target's.
        let mut two = state(true, true, 2);
        two.blend.RenderTarget[0].RenderTargetWriteMask = 0;
        assert!(!two.is_depth_tested_geometry());
        two.blend.IndependentBlendEnable = true.into();
        assert!(two.is_depth_tested_geometry(), "independent blending: the second target is written");
        two.blend.RenderTarget[1].RenderTargetWriteMask = 0;
        assert!(!two.is_depth_tested_geometry(), "both masked");
        // A mask past the bound targets does not count.
        let mut past = state(true, true, 1);
        past.blend.IndependentBlendEnable = true.into();
        past.blend.RenderTarget[0].RenderTargetWriteMask = 0;
        assert!(!past.is_depth_tested_geometry());
    }

    /// The first ask for such a variant waits for it, as ever: put off, its base would be drawn once, for good.
    #[test]
    fn a_variant_of_what_is_drawn_once_is_not_asked_for_later() {
        let [baked, plain] = [crate::draw::BAKE_PIXEL_SHADERS[0], "p"].map(|p| Pending::quad_of(&graphics(p, state(true, true, 1))));
        assert!(!unasked(&baked) && unasked(&plain));
    }

    /// In play, at the render size, geometry alone.
    #[test]
    fn a_draw_goes_without_its_pipeline_in_play_only_and_not_a_shadow() {
        let (geometry, shadow) = (graphics("p", state(true, true, 1)), graphics("p", state(true, true, 0)));
        assert!(goes_without(&geometry, true, || true));
        assert!(!goes_without(&geometry, false, || true), "a loading");
        assert!(!goes_without(&geometry, true, || false), "a probe, a portrait");
        assert!(!goes_without(&shadow, true, || true));
    }

    /// Geometry is not waited for in play; a shadow pass, a full-screen one, a compute pipeline, a bake (whose
    /// loss lasts) are; the quad mask variant of geometry follows its base's state.
    #[test]
    fn only_geometry_whose_loss_does_not_last_goes_without_its_pipeline() {
        let geometry = graphics("p", state(true, true, 1));
        assert!(geometry.is_async_geometry());
        assert!(!graphics("p", state(true, true, 0)).is_async_geometry(), "shadow");
        assert!(!graphics("p", state(false, false, 1)).is_async_geometry(), "full screen");
        assert!(!pending("compute", "c").is_async_geometry(), "compute");
        let bake = graphics(crate::draw::BAKE_PIXEL_SHADERS[0], state(true, true, 1));
        assert!(bake.lasting());
        assert!(!bake.is_async_geometry(), "a bake: its loss lasts");
        assert!(Pending::quad_of(&geometry).is_async_geometry(), "a quad mask variant: its base's state");
        assert!(!Pending::quad_of(&graphics("p", state(true, true, 0))).is_async_geometry());
    }

    /// Every form of a character's decorations is waited for, by its name; a program drawn each frame is not,
    /// nor the vertices of a decoration alone.
    #[test]
    fn a_character_s_decorations_are_waited_for_whichever_form_draws_them() {
        let drawn = |stage, name: &str| {
            let mut s = Arc::into_inner(shader(stage, "of no list")).expect("one owner");
            s.container = format!("DXBC..\0{name}_Wrapped\0..").into_bytes();
            Arc::new(Pending::new(vec![shader("vertex", "v"), Arc::new(s)], Some(Arc::new(state(true, true, 1)))))
        };
        let forms = (0..16).flat_map(|n| {
            [format!("PS_BakeDecorations_{n:04b}_583f45fe"), format!("PS_DecorationBlend_{n:04b}_ff00f5de")]
        });
        for form in forms.chain(["PS_BakeDecorations_0656b4af".to_owned()]) {
            let p = drawn("pixel", &form);
            assert!(p.lasting() && !p.is_async_geometry(), "{form}");
            assert!(Pending::quad_of(&p).lasting(), "{form}, its quad mask variant");
        }
        for name in ["PS_DeferredTextured_c5fd36bb", "PS_Decal_Dynamic_Forward_0123abcd", "PS_Bake"] {
            let p = drawn("pixel", name);
            assert!(!p.lasting() && p.is_async_geometry(), "{name}");
        }
        assert!(!drawn("mesh", "MSNC_VS_BakeDecorations_b1e4d949").lasting());
    }

    /// `LEONIDA_QUAD_VARIANT_WAIT=1` keeps every quad mask variant waited for, geometry or not; other
    /// pipelines do not change with it.
    #[test]
    fn a_quad_variant_waits_with_quad_variant_wait() {
        // (lasting, geometry, quad, quad_waits)
        assert!(async_geometry_of(false, true, true, false), "a geometry variant by default: not waited for");
        assert!(!async_geometry_of(false, true, true, true), "LEONIDA_QUAD_VARIANT_WAIT=1: waited for");
        assert!(async_geometry_of(false, true, false, true), "a base pipeline: unchanged by it");
        assert!(!async_geometry_of(true, true, false, false), "lasting");
        assert!(!async_geometry_of(false, false, false, false), "not geometry");
    }

    /// In play, a geometry pipeline not made is not waited for, ask after ask (nothing like `dropped_once`
    /// turns it back into a wait); while loading and with `LEONIDA_WAIT_PIPELINES=1` it is, and every other
    /// pipeline is waited for always.
    #[test]
    fn geometry_is_not_waited_for_in_play_unless_asked() {
        for _ask in 0..3 {
            assert!(!waits_in_full(true, true, false));
        }
        assert!(waits_in_full(true, false, false), "loading: unchanged");
        assert!(waits_in_full(true, true, true), "LEONIDA_WAIT_PIPELINES=1");
        for in_play in [false, true] {
            for wait_all in [false, true] {
                assert!(waits_in_full(false, in_play, wait_all), "shadow, full screen, compute, bake, off size");
            }
        }
        assert!(parse_wait_pipelines(Some("1")));
        assert!(parse_wait_pipelines(Some(" 1 ")));
        assert!(!parse_wait_pipelines(Some("0")));
        assert!(!parse_wait_pipelines(Some("on")));
        assert!(!parse_wait_pipelines(None));
        // No budget, not lasting, not a quad variant: the default path, where `waits_in_full` decides.
        assert_eq!(budgeted_wait(false, false, false, None, false), BudgetedWait::DefaultPath);
        assert_eq!(budgeted_wait(false, false, true, None, false), BudgetedWait::DefaultPath);
    }

    /// In play is a tick within the last 1.5 s: a loading screen, which does not tick, ends it; never before
    /// the first tick.
    #[test]
    fn in_play_is_a_tick_within_the_last_one_and_a_half_seconds() {
        assert!(!in_play_at(0, 10_000), "no tick yet");
        assert!(in_play_at(10_000, 10_000));
        assert!(in_play_at(10_000, 11_499), "a held frame");
        assert!(!in_play_at(10_000, 11_500), "a loading screen");
        assert!(!in_play_at(10_000, 60_000));
        assert!(in_play_at(10_000, 9_000), "a clock read before the tick's store");
    }

    /// N2: a full wait begun in play keeps the title in play however long it holds the frame (no tick comes
    /// meanwhile); without one, play ends 1.5 s after the last tick.
    #[test]
    fn a_full_wait_begun_in_play_keeps_play_until_it_ends() {
        let tick = 10_000;
        assert!(!in_play_from(tick, 0, 0, tick + 14_000), "a 14 s compile, no wait counted: play would end");
        assert!(in_play_from(tick, 0, 1, tick + 14_000), "a wait begun in play under way: still in play");
        assert!(in_play_from(0, 0, 2, 5), "counted waits alone");
        assert!(!in_play_from(0, 0, 0, 5), "no tick, no wait: not in play");
    }

    /// M1: waits one after the other on a held frame keep the title in play: wait A counted (in the tick's
    /// window) ends 2.5 s after the tick, wait B begins then on the same thread and is counted by A's grace;
    /// no new entry into play at the next tick. The grace never reaches past 30 s after the last tick.
    #[test]
    fn waits_one_after_the_other_keep_play() {
        let tick = 10_000;
        // A: begins at tick + 100, in the tick's window.
        assert!(wait_counts_for_play(tick, 0, tick + 100));
        // A ends at tick + 2_600 (ended), B begins then: counted by A's grace, though the tick is 2.6 s old.
        let a_ended = tick + 2_600;
        assert!(wait_counts_for_play(tick, a_ended, a_ended));
        assert!(in_play_from(tick, a_ended, 0, a_ended + 100), "between A and B: in play");
        // B ends at tick + 5_000; the next tick at tick + 5_100 finds play (no `entered_play`).
        let b_ended = tick + 5_000;
        assert!(in_play_at(in_play_since(tick, b_ended), tick + 5_100));
        // Waits that end more than 30 s after the last tick do not extend play any more.
        assert_eq!(in_play_since(tick, tick + 30_000), tick + 30_000);
        assert_eq!(in_play_since(tick, tick + 30_001), tick, "past the bound: the last tick");
        assert!(!wait_counts_for_play(tick, tick + 31_000, tick + 31_000), "a loading's chain of waits ends");
        // S1: a wait is counted by the tick's window or the grace only, not because other counted waits run.
        assert!(!wait_counts_for_play(tick, 0, tick + 2_000), "2 s after the tick, no counted wait ended");
        assert!(in_play_from(tick, 0, 1, tick + 2_000), "while play lasts by a wait under way");
    }

    /// The entry into play says what draws do by `LEONIDA_WAIT_PIPELINES`: with it they wait.
    #[test]
    fn the_entry_into_play_says_what_draws_do_by_the_switch() {
        let without = entered_play_said(false);
        assert!(without.contains("go without a pipeline"), "{without}");
        let with = entered_play_said(true);
        assert!(!with.contains("go without"), "{with}");
        assert!(with.contains("geometry draws wait") && with.contains("LEONIDA_WAIT_PIPELINES=1"), "{with}");
        assert!(!with.contains("  ") && !without.contains("  "), "one space between words");
    }

    /// r4 S1: waits that keep the title in play more than 5 s after its last tick are said, once a stretch
    /// without ticks; never before the first tick.
    #[test]
    fn waits_holding_play_past_five_seconds_without_a_tick_are_said_once() {
        let tick = 10_000;
        assert_eq!(held_without_tick(0, 60_000), None, "no tick yet");
        assert_eq!(held_without_tick(tick, tick + HELD_SAID_PAST_MS), None);
        assert_eq!(held_without_tick(tick, tick + HELD_SAID_PAST_MS + 1), Some(HELD_SAID_PAST_MS + 1));
        assert_eq!(held_without_tick(tick, tick - 5), None, "a clock read before the tick's store");
        let (said, count) = (AtomicU64::new(0), AtomicU64::new(0));
        assert!(held_is_said(&said, &count, tick));
        assert!(!held_is_said(&said, &count, tick), "the same stretch");
        assert!(held_is_said(&said, &count, tick + 40_000), "a stretch after a new tick");
        for n in 2..32 {
            assert!(held_is_said(&said, &count, tick + 40_000 + n));
        }
        assert!(!held_is_said(&said, &count, tick + 90_000), "32 a run at most");
    }

    /// S2: a render size must look like one for the output: its sides' ratio within 5 % of the output's, and
    /// each side a third of the output's at least; an unknown output takes any.
    #[test]
    fn the_render_size_must_look_like_one_for_the_output() {
        let size = |w: u64, h: u64| w << 32 | h;
        let output = size(3840, 2160);
        assert!(plausible_render_size(size(1920, 1088), output), "DLSS performance, on the grid");
        assert!(plausible_render_size(size(2560, 1440), output), "DLSS quality");
        assert!(plausible_render_size(size(1280, 720), output), "ultra performance: a third");
        assert!(!plausible_render_size(size(1024, 1024), output), "a probe's face: square");
        assert!(!plausible_render_size(size(512, 288), output), "the right shape, too small");
        assert!(!plausible_render_size(size(1024, 4096), output), "the shadow cascades' atlas");
        assert!(plausible_render_size(size(1024, 1024), 0), "the output not known yet");
        assert!(!plausible_render_size(0, output));
    }

    /// N1: the render size moves only when two windows agree, so a window of the shadow cascades' atlas or of
    /// the menu does not move it; a reset (entry into play) forgets every count.
    #[test]
    fn the_render_size_needs_two_windows_in_agreement() {
        let size = |w: u64, h: u64| w << 32 | h;
        let (menu, render, atlas) = (size(3840, 2160), size(1920, 1088), size(1024, 4096));
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut votes = ExtentVotes::new();
        // The menu's window, then play: one window each, no agreement yet.
        assert_eq!(votes.vote(menu, at(0)), None);
        assert_eq!(votes.vote(menu, at(2)), None, "first window ends: nothing before it");
        assert_eq!(votes.vote(render, at(2)), None);
        assert_eq!(votes.vote(render, at(4)), None, "the render size wins once, the menu before");
        assert_eq!(votes.vote(render, at(6)), Some(render), "two windows agree");
        // One window of the atlas does not move it.
        for _ in 0..10 {
            votes.vote(atlas, at(6));
        }
        assert_eq!(votes.vote(atlas, at(8)), None, "one window of the atlas");
        assert_eq!(votes.vote(render, at(10)), None, "the window after disagrees with the atlas");
        // A new entry into play forgets the window's counts, not the last winner (a loading does not change the
        // render size): the first full window of play agrees with it.
        assert_eq!(votes.vote(render, at(12)), Some(render), "render won the window before too");
        for _ in 0..10 {
            votes.vote(atlas, at(12));
        }
        votes.reset_window();
        assert_eq!(votes.vote(render, at(13)), None, "the window's atlas counts are gone");
        assert_eq!(votes.vote(render, at(15)), Some(render), "agrees with the winner kept");
        // Only geometry with its viewport over the whole target votes; a depth-only pass or a tile does not.
        assert!(votes_for_render_size(true, true));
        assert!(!votes_for_render_size(false, true), "a depth-only pass, a shadow cascade");
        assert!(!votes_for_render_size(true, false), "a tile of an atlas");
        // A viewport covers its target from its corner, nine tenths of each side at least (1080 of 1088).
        assert!(covers_target(0.0, 0.0, 1920.0, 1080.0, render));
        assert!(!covers_target(0.0, 0.0, 512.0, 512.0, atlas), "a cascade's tile");
        assert!(!covers_target(960.0, 0.0, 960.0, 1088.0, render), "not from the corner");
        assert!(!covers_target(0.0, 0.0, 1920.0, 1088.0, 0), "no target");
    }

    /// A draw goes without its pipeline only when every condition holds, the render size test (`may_skip`)
    /// last and only then.
    #[test]
    fn a_draw_skips_only_at_the_render_size() {
        assert!(skips_draw(true, true, false, || true));
        assert!(!skips_draw(true, true, false, || false), "off the render size: waited for");
        assert!(!skips_draw(true, false, false, || panic!("not asked while loading")));
        assert!(!skips_draw(false, true, false, || panic!("not asked for a shadow pass")));
        assert!(!skips_draw(true, true, true, || panic!("not asked with LEONIDA_WAIT_PIPELINES=1")));
    }

    /// From a draw's ask to its pipeline drawn: in play the draw goes without it, it is asked for, a worker
    /// past the cap takes it and makes it, and the next ask finds it and notes it shown (how long it was
    /// missing). (Made here as refused, `None`: a host pipeline needs a device.)
    #[test]
    fn a_skipped_draw_is_made_by_a_worker_and_shown_at_the_next_ask() {
        use std::sync::mpsc;
        static Q: Mutex<Queue> = Mutex::new(Queue::new());
        static AVAILABLE_T: Condvar = Condvar::new();
        static ASKED_T: Condvar = Condvar::new();
        let p = graphics("end to end", state(true, true, 1));
        assert!(p.is_async_geometry());
        // The draw's ask, in play at the render size: not waited for, asked for and dropped.
        assert!(skips_draw(p.is_async_geometry(), true, false, || true));
        p.asked.store(200, Ordering::Relaxed);
        note_skipped(&p, 200);
        // A worker past the cap (worker 5, cap 1), waiting for one asked for only: woken by the push.
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let taken = next_in(&Q, &AVAILABLE_T, &ASKED_T, Duration::from_secs(60), 5, |_| works_now(5, true, 1));
            let _ = taken.made.set(None);
            let _ = tx.send(());
        });
        std::thread::sleep(Duration::from_millis(50));
        {
            let mut q = Q.lock().unwrap();
            assert_eq!(push_and_wake(&mut q, &AVAILABLE_T, &ASKED_T, &p, REQUESTED), Some(true));
        }
        rx.recv_timeout(Duration::from_secs(5)).expect("the worker past the cap took it");
        worker.join().unwrap();
        // The next ask: made, so shown, once.
        assert!(p.made.get().is_some());
        assert_eq!(p.skips.state.load(Ordering::Acquire), SKIP_WAITING);
        let _ = ready_for(&p, || unreachable!("made: no decision"));
        assert_eq!(p.skips.state.load(Ordering::Acquire), SKIP_SHOWN);
    }

    /// A worker past the cap, waiting for one asked for with no look before a minute, is woken by the push
    /// alone: the wake on `asked` is what reaches it.
    #[test]
    fn an_asked_for_push_wakes_a_worker_past_the_cap() {
        use std::sync::mpsc;
        static Q: Mutex<Queue> = Mutex::new(Queue::new());
        static AVAILABLE_T: Condvar = Condvar::new();
        static ASKED_T: Condvar = Condvar::new();
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let taken = next_in(&Q, &AVAILABLE_T, &ASKED_T, Duration::from_secs(60), 3, |_| works_now(3, true, 1));
            let _ = tx.send(taken.shaders[0].hash.clone());
        });
        std::thread::sleep(Duration::from_millis(100));
        {
            let mut q = Q.lock().unwrap();
            assert_eq!(push_and_wake(&mut q, &AVAILABLE_T, &ASKED_T, &pending("pixel", "woken"), REQUESTED), Some(true));
        }
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).expect("woken by the push"), "woken");
        worker.join().unwrap();
    }

    /// The in-play backlog leaves the watchdog's count when asked for or made, once.
    #[test]
    fn the_backlog_is_left_once_when_asked_for_or_made() {
        let p = pending("pixel", "backlog");
        let before = BACKLOG.load(Ordering::Relaxed);
        p.backlog.store(true, Ordering::Relaxed);
        BACKLOG.fetch_add(1, Ordering::Relaxed);
        left_backlog(&p);
        left_backlog(&p);
        assert!(!p.backlog.load(Ordering::Relaxed));
        assert!(BACKLOG.load(Ordering::Relaxed) <= before, "left once");
    }

    /// M1: draws go without A, B and C (in that order); A starves first: A is taken first, ahead of B and C
    /// asked for after it and of the backlog's, then the others in the order they were asked for (not the
    /// latest first).
    #[test]
    fn a_starved_pipeline_is_taken_first_in_the_order_it_starved() {
        let queue = Mutex::new(Queue::new());
        let order = Mutex::new(VecDeque::new());
        let backlog = pending("pixel", "backlog");
        let [a, b, c] = ["A", "B", "C"].map(|n| graphics(n, state(true, true, 1)));
        {
            let mut q = queue.lock().unwrap();
            assert_eq!(q.push(&backlog, QUEUED), Some(true));
            for p in [&a, &b, &c] {
                assert_eq!(q.push(p, REQUESTED), Some(true));
            }
        }
        let t = 50_000;
        // Each skipped once, A first; then A's next ask 1 s later: starved.
        for (i, p) in [&a, &b, &c].into_iter().enumerate() {
            assert!(!on_skip(p, 10 + i as u64, t + i as u64 * 100, &queue, &order, 3, |_| panic!("not starved")));
        }
        let mut raised = 0;
        on_skip(&a, 70, t + 1_000, &queue, &order, 3, |_| {
            raised += 1;
            false
        });
        assert_eq!(raised, 1, "its maker is raised (none yet here: the one that takes it raises itself)");
        let mut q = queue.lock().unwrap();
        let drained: Vec<String> =
            std::iter::from_fn(|| q.pop(0)).map(|p| p.shaders.last().unwrap().hash.clone()).collect();
        assert_eq!(drained, ["A", "B", "C", "backlog"], "A, then the asked for in order, then the backlog");
    }

    /// S3: starved after a second of its draws going without it, whatever the frame rate; never without a
    /// skip.
    #[test]
    fn starved_after_a_second_not_a_number_of_frames() {
        assert!(!starved_by(false, 1_000, 1_000_000), "never dropped");
        assert!(!starved_by(true, 0, 1_000_000), "no time noted");
        assert!(!starved_by(true, 10_000, 10_999));
        assert!(starved_by(true, 10_000, 11_000));
        // At 144 frames a second, 30 frames (0.2 s) are not enough.
        let p = graphics("fast", state(true, true, 1));
        note_skipped_at(&p, 100, 20_000);
        assert_eq!(starving(&p, 20_208), Starving::Not, "30 frames at 144 fps");
        assert!(!p.starved.load(Ordering::SeqCst));
        let before = STARVED.load(Ordering::Relaxed);
        assert_eq!(starving(&p, 21_000), Starving::Now);
        assert!(STARVED.load(Ordering::Relaxed) > before);
        assert_eq!(starving(&p, 22_000), Starving::Already, "counted once");
        let never = pending("pixel", "never skipped");
        assert_eq!(starving(&never, u64::MAX / 2), Starving::Not);
    }

    /// S1, S4: only the oldest `cap` starved pipelines not made yet have their workers raised; one made leaves
    /// the order and the next gets its turn. A skip that does not starve raises nothing, and one that does goes
    /// into the starved lane.
    #[test]
    fn only_the_oldest_starved_up_to_the_cap_are_raised() {
        let queue = Mutex::new(Queue::new());
        let order = Mutex::new(VecDeque::new());
        let ps: Vec<Arc<Pending>> = (0..4).map(|i| graphics(&format!("s{i}"), state(true, true, 1))).collect();
        let t = 80_000;
        for (i, p) in ps.iter().enumerate() {
            queue.lock().unwrap().push(p, REQUESTED);
            assert!(!on_skip(p, i as u64, t, &queue, &order, 2, |_| panic!("not starved yet")));
        }
        // All starve, in order 0..4; with a cap of 2 only 0 and 1 are raised.
        let mut raised = Vec::new();
        for (i, p) in ps.iter().enumerate() {
            on_skip(p, 100, t + 1_000, &queue, &order, 2, |_| {
                raised.push(i);
                true
            });
        }
        assert_eq!(raised, [0, 1]);
        assert_eq!(queue.lock().unwrap().starved.len(), 4, "every starved one in the starved lane");
        // 0 is made: 2 gets its turn, 3 still not.
        let _ = ps[0].made.set(None);
        assert!(starved_turn(&ps[2], &order, 2));
        assert!(!starved_turn(&ps[3], &order, 2));
        // The worker that takes one: raised only on its turn (or with a waiter).
        let locks = [const { Mutex::new(()) }; 2];
        let marks = [const { AtomicU8::new(BOOST_NONE) }; 2];
        assert!(!boost_on_pop(&locks[0], &marks[0], &ps[3], false, || panic!("not its turn, nobody waits")));
        assert!(boost_on_pop(&locks[1], &marks[1], &ps[2], true, || true));
    }

    /// The starved order's turn is the first `cap` live entries, as a pass over the whole order found it, and
    /// is linear: each call looks at the front only (`cap` live entries and the gone ones before them, which
    /// leave), so a burst of n starved pipelines asked about at every skip costs n times the cap, not n times n.
    #[test]
    fn the_starved_turn_looks_at_the_front_only() {
        // The same answers as the whole pass (retain, then the first `cap`), entry by entry.
        let made: Vec<bool> = (0..200u32).map(|i| i % 3 == 0 || i % 7 == 0).collect();
        for cap in [0usize, 1, 2, 5, 16, 300] {
            for p in 0..200u32 {
                let mut order: VecDeque<u32> = (0..200).collect();
                let whole: Vec<u32> = order.iter().copied().filter(|&i| !made[i as usize]).take(cap).collect();
                let got = among_first(&mut order, cap, |&i| !made[i as usize], |&i| i == p);
                assert_eq!(got, whole.contains(&p), "cap {cap}, entry {p}");
                // The live order kept, in order; only gone entries left.
                assert!(order.iter().all(|&i| i >= whole.last().copied().unwrap_or(0) || !made[i as usize]));
                let live_after: Vec<u32> = order.iter().copied().filter(|&i| !made[i as usize]).collect();
                let live_before: Vec<u32> = (0..200).filter(|&i| !made[i as usize]).collect();
                assert_eq!(live_after, live_before);
            }
        }
        // Linear: 20,000 starved, each asked about 50 times while the oldest are made one by one.
        let n = 20_000usize;
        let mut order: VecDeque<usize> = (0..n).collect();
        let gone = std::cell::Cell::new(0usize);
        let looks = std::cell::Cell::new(0usize);
        let cap = 4;
        for ask in 0..n * 50 {
            let p = ask % n;
            among_first(
                &mut order,
                cap,
                |&i| {
                    looks.set(looks.get() + 1);
                    i >= gone.get()
                },
                |&i| i == p,
            );
            if ask % 50 == 49 {
                gone.set(gone.get() + 1);
            }
        }
        assert!(looks.get() <= n * 50 * cap + n, "{} looks for {} asks", looks.get(), n * 50);
        // The last one was made after the last ask: the next ask finds the order empty.
        assert!(!among_first(&mut order, cap, |&i| i >= gone.get(), |_| true));
        assert_eq!(order.len(), 0, "every one made has left");
    }

    /// The render size is the depth size most draws use; a draw at another size (a probe, a tile) is not at it,
    /// and none is while it is not known.
    #[test]
    fn the_render_size_is_the_most_drawn_depth_size() {
        let size = |w: u64, h: u64| w << 32 | h;
        let (render, probe, shadow) = (size(2560, 1440), size(256, 256), size(4096, 4096));
        assert_eq!(most_voted(&[(probe, 40), (render, 900), (shadow, 120)]), render);
        assert_eq!(most_voted(&[]), 0);
        assert_eq!(most_voted(&[(render, 5), (probe, 5)]), render, "the first of a tie");
        assert!(extent_matches(render, render));
        assert!(!extent_matches(probe, render), "a reflection probe");
        assert!(!extent_matches(render, 0), "not known yet: waited for");
        assert!(!extent_matches(0, 0));
    }

    /// A skip records the first and last frame and is said shown once a draw has the pipeline made; judged
    /// only after the window, a pipeline dropped in one frame and never drawn since is a candidate for a draw
    /// lost for good.
    #[test]
    fn skipped_pipelines_are_followed_until_shown_or_judged() {
        let p = graphics("skipped", state(true, true, 1));
        let before = ASYNC_SKIPS.load(Ordering::Relaxed);
        note_skipped(&p, 100);
        note_skipped(&p, 101);
        assert!(ASYNC_SKIPS.load(Ordering::Relaxed) >= before + 2, "each dropped ask counted");
        assert_eq!(p.skips.first.load(Ordering::Relaxed), 100);
        assert_eq!(p.skips.last.load(Ordering::Relaxed), 101);
        assert_eq!(p.skips.state.load(Ordering::Relaxed), SKIP_WAITING);
        note_shown(&p, 104);
        assert_eq!(p.skips.state.load(Ordering::Relaxed), SKIP_SHOWN);
        // Shown once only.
        note_shown(&p, 105);
        assert_eq!(p.skips.state.load(Ordering::Relaxed), SKIP_SHOWN);
        let w = SKIP_WINDOW;
        assert_eq!(judge_skipped(SKIP_SHOWN, true, 1, 1, Some(w)), Skipped::Shown);
        assert_eq!(judge_skipped(SKIP_WAITING, false, 1, 1, None), Skipped::Pending, "not made");
        assert_eq!(judge_skipped(SKIP_WAITING, true, 1, 1, Some(w / 2)), Skipped::Pending, "made just now");
        assert_eq!(judge_skipped(SKIP_WAITING, true, 7, 7, Some(w)), Skipped::OneFrameUnshown);
        assert_eq!(judge_skipped(SKIP_WAITING, true, 7, 9, Some(w)), Skipped::Unshown);
        let mut values = [9, 1, 5, 3, 7];
        assert_eq!(median_max(&mut values), (5, 9));
        assert_eq!(median_max(&mut []), (0, 0));
    }

    /// The neozz case (2.0.4, an RTX 3070): an object missing 5.5 s with nothing starved. Its pipeline was made
    /// 200 ms after the first draw went without it, and the object was not asked for again until 5.5 s later:
    /// the line now tells the two apart. Made with no time noted (before the skip was), it counts as made at once.
    #[test]
    fn made_and_redrawn_are_told_apart() {
        let p = graphics("made then out of sight", state(true, true, 1));
        note_skipped_at(&p, 1_000, 50_000);
        note_made(&p.skips, 50_200);
        // A second make (none comes, but a race) keeps the first time.
        note_made(&p.skips, 52_000);
        assert_eq!(
            shown_of(&p.skips, 1_092, 55_459),
            Shown { redrawn_frames: 92, redrawn_ms: 5_459, made_ms: 200 }
        );
        // Never starved: no draw asked for it 1 s after the first while it was not made.
        assert_eq!(starving(&p, 50_150), Starving::Not);
        // Made before its first skip was noted: no time, counted as made at the first skip.
        let raced = graphics("made as it was dropped", state(true, true, 1));
        note_made(&raced.skips, 60_000);
        assert_eq!(raced.skips.made_ms.load(Ordering::Relaxed), 0, "not noted without a skip");
        note_skipped_at(&raced, 2_000, 60_001);
        assert_eq!(shown_of(&raced.skips, 2_001, 60_050).made_ms, 0);
        // Not made, shown: never more than until shown.
        let s = Skips::new();
        s.first.store(10, Ordering::Relaxed);
        s.at_ms.store(1_000, Ordering::Relaxed);
        s.made_ms.store(9_000, Ordering::Relaxed);
        assert_eq!(shown_of(&s, 12, 2_000).made_ms, 1_000);
    }

    /// In play, a sixth of the logical processors make the pipelines no draw asks for, 1 to 3; the variable
    /// sets it, and an invalid value is told and gives the default.
    #[test]
    fn in_game_workers_are_a_sixth_of_the_processors_one_to_three() {
        for (logical, cap) in [(4, 1), (6, 1), (12, 2), (16, 2), (22, 3), (24, 3), (32, 3)] {
            assert_eq!(in_game_workers_for(logical, None), (cap, true), "{logical} logical processors");
        }
        assert_eq!(in_game_workers_for(8, None), (1, true));
        assert_eq!(in_game_workers_for(64, None), (3, true));
        assert_eq!(in_game_workers_for(22, Some("6")), (6, true));
        assert_eq!(in_game_workers_for(22, Some(" 1 ")), (1, true));
        assert_eq!(in_game_workers_for(22, Some("100")), (32, true));
        assert_eq!(in_game_workers_for(22, Some("0")), (3, false), "0: invalid, the default");
        assert_eq!(in_game_workers_for(22, Some("all")), (3, false), "not a number: invalid, the default");
        assert_eq!(in_game_workers_for(22, Some("")), (3, false));
        // Every worker while loading, the first `cap` in play.
        for worker in 0..16 {
            assert_eq!(works_now(worker, false, 3), Takes::All);
            assert_eq!(works_now(worker, true, 3), if worker < 3 { Takes::All } else { Takes::Asked });
        }
        assert!(worker_normal_priority(false), "loading: normal");
        assert!(!worker_normal_priority(true), "in play: below normal");
        // Graphics creations are queued in play only (the first start and the loadings unchanged), unless
        // turned off; compute ones never (they would be kept once made).
        assert!(queues_at_creation(true, true, false));
        assert!(!queues_at_creation(false, true, false));
        assert!(!queues_at_creation(true, false, false));
        assert!(!queues_at_creation(true, true, true), "compute");
        // The efficiency cores: in play, for a pipeline nobody asked for only.
        assert!(pins_to_slow_cores(true, false));
        assert!(!pins_to_slow_cores(true, true), "asked for: may be waited for");
        assert!(!pins_to_slow_cores(false, false), "loading");
    }

    /// In play the workers hold back while the title draws its world and no frame of it stands for a pipeline: not
    /// in the menu, which ticks and draws no world, nor in a loading screen behind it, nor once a frame has stood.
    #[test]
    fn the_workers_hold_back_only_for_a_world_that_is_drawn() {
        let now = 100_000;
        assert!(!holds_back_at(0, 0, now), "the menu: no world yet");
        assert!(holds_back_at(now - 30, 0, now), "the world");
        assert!(holds_back_at(now - WORLD_WITHIN_MS + 1, 0, now));
        assert!(!holds_back_at(now - WORLD_WITHIN_MS, 0, now), "a loading screen that ticks");
        // A pipeline from its blob holds a frame for a few ms, a compile for seconds.
        assert!(holds_back_at(now - 30, now - 20, now));
        assert!(!holds_back_at(now - 30, now - STANDS_PAST_MS, now));
        // The clock of another thread may be a little ahead.
        assert!(holds_back_at(now + 5, now + 5, now));
        // 12 logical processors, six workers, two of them under the cap (an RTX 3060 Ti's log): all six in the menu
        // and while a frame stands.
        let all = |back| (0..6).filter(|&w| works_now(w, back, 2) == Takes::All).count();
        assert_eq!([all(holds_back_at(0, 0, now)), all(holds_back_at(now, now - 6_000, now)), all(holds_back_at(now, 0, now))], [6, 6, 2]);
    }

    #[test]
    fn the_workers_set_aside_are_woken_while_the_title_leaves_room() {
        let mut freed = Freed::default();
        assert!(!freed.look(false, 40), "the world is drawn");
        assert!(freed.look(true, 40), "a frame stands");
        assert!(freed.look(true, 30));
        assert!(!freed.look(true, 0), "nothing to make");
        assert!(!freed.look(false, 5));
        assert!(freed.began.is_none());
        assert_eq!(freed.said, 0, "under a second");
        assert!((0..6).all(|_| freed.look(true, 9)));
        freed.look(false, 1);
        assert_eq!(freed.said, 1);
    }

    /// What the world's first frames wait for, by an earlier run's order, goes ahead of the compute pipelines the title
    /// created before it, and of every graphics one; what a draw asks for goes ahead of both.
    #[test]
    fn the_compute_pipelines_an_earlier_run_asked_for_first_are_made_first() {
        let compute = |hash: &str, entry: Option<u32>| {
            let mut p = Pending::new(vec![shader("compute", hash)], None);
            p.entry = entry;
            Arc::new(p)
        };
        let mut queue = Queue::new();
        queue.push(&pending("pixel", "drawn"), QUEUED);
        for (hash, place) in [("menu", None), ("third", Some(7)), ("first", Some(0)), ("second", Some(3)), ("twice", Some(3))] {
            assert_eq!(queue.push(&compute(hash, place), QUEUED), Some(true));
        }
        assert!(queue.has_jobs());
        assert!(queue.pop_asked(5).is_none(), "nobody asks for them");
        queue.push(&pending("pixel", "asked"), REQUESTED);
        assert_eq!(drained(&mut queue), ["asked", "first", "second", "third", "menu", "twice", "drawn"]);
        assert!(!queue.has_jobs());
        // One a title thread took meanwhile is passed over.
        let taken = compute("taken", Some(1));
        queue.push(&taken, QUEUED);
        taken.queue_state.store(MAKING, Ordering::Relaxed);
        queue.push(&compute("next", Some(2)), QUEUED);
        assert_eq!(drained(&mut queue), ["next"]);
    }

    /// A worker past the cap takes what a draw asks for and nothing else.
    #[test]
    fn past_the_cap_only_the_asked_for_are_popped() {
        let mut queue = Queue::new();
        let (queued, compute, asked) = (pending("pixel", "queued"), pending("compute", "c"), pending("pixel", "asked"));
        queue.push(&queued, QUEUED);
        queue.push(&compute, QUEUED);
        assert!(queue.pop_asked(5).is_none(), "nothing asked for");
        queue.push(&asked, REQUESTED);
        assert_eq!(queue.pop_asked(5).unwrap().shaders[0].hash, "asked");
        assert!(queue.pop_asked(5).is_none());
        assert_eq!(drained(&mut queue), ["c", "queued"], "the rest is left to the workers under the cap");
    }

    /// The worker under the cap is busy with a long compile no draw asked for (or dead): a pipeline a draw
    /// asks for is still taken, by a worker past the cap; a queued one it leaves.
    #[test]
    fn a_busy_worker_under_the_cap_never_holds_up_an_asked_for_pipeline() {
        use std::sync::mpsc;
        static Q: Mutex<Queue> = Mutex::new(Queue::new());
        static AVAILABLE_T: Condvar = Condvar::new();
        static ASKED_T: Condvar = Condvar::new();
        let (tx, rx) = mpsc::channel();
        // Worker 0 (under the cap of 1) is not here: busy elsewhere. Worker 1 is past it, in play.
        let w1 = std::thread::spawn(move || {
            for _ in 0..2 {
                let p = next_in(&Q, &AVAILABLE_T, &ASKED_T, Duration::from_millis(50), 1, |_| works_now(1, true, 1));
                let _ = tx.send(p.shaders[0].hash.clone());
            }
        });
        Q.lock().unwrap().push(&pending("pixel", "not asked"), QUEUED);
        AVAILABLE_T.notify_all();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "past the cap: what no draw asks for waits");
        {
            let mut q = Q.lock().unwrap();
            q.push(&pending("pixel", "asked"), REQUESTED);
            ASKED_T.notify_one();
        }
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).expect("taken past the cap"), "asked");
        // Asked for later, the queued one is taken too.
        {
            let mut q = Q.lock().unwrap();
            let again = q.queued.front().cloned().unwrap();
            again.asked.store(1, Ordering::Relaxed);
            q.push(&again, REQUESTED);
            ASKED_T.notify_one();
        }
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).expect("asked for since"), "not asked");
        w1.join().unwrap();
    }

    /// A worker the memory holds back takes nothing, asked for or not, passes the wake it took on to one that works,
    /// and goes on by itself once there is memory again.
    #[test]
    fn a_worker_held_back_by_the_memory_leaves_its_wake_to_another_and_comes_back_by_itself() {
        use std::sync::mpsc;
        static Q: Mutex<Queue> = Mutex::new(Queue::new());
        static AVAILABLE_T: Condvar = Condvar::new();
        static ASKED_T: Condvar = Condvar::new();
        static SHORT_T: AtomicBool = AtomicBool::new(false);
        let spawn = |worker: usize, tx: mpsc::Sender<(usize, String)>| {
            std::thread::spawn(move || {
                let takes = move |waiting: bool| {
                    if waiting && worker != 0 && SHORT_T.load(Ordering::SeqCst) { Takes::Nothing } else { Takes::All }
                };
                let p = next_in(&Q, &AVAILABLE_T, &ASKED_T, Duration::from_secs(60), worker, takes);
                let _ = tx.send((worker, p.shaders[0].hash.clone()));
            })
        };
        let (tx, rx) = mpsc::channel();
        let w1 = spawn(1, tx.clone());
        std::thread::sleep(Duration::from_millis(50));
        let w0 = spawn(0, tx.clone());
        std::thread::sleep(Duration::from_millis(50));
        SHORT_T.store(true, Ordering::SeqCst);
        {
            // One wake: worker 1 waited first.
            let mut q = Q.lock().unwrap();
            q.push(&pending("pixel", "first"), QUEUED);
            AVAILABLE_T.notify_one();
        }
        let (worker, name) = rx.recv_timeout(Duration::from_secs(5)).expect("the first worker takes it");
        assert_eq!((worker, name.as_str()), (0, "first"));
        w0.join().unwrap();
        push_and_wake(&mut Q.lock().unwrap(), &AVAILABLE_T, &ASKED_T, &pending("pixel", "second"), REQUESTED);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "held back, asked for or not");
        SHORT_T.store(false, Ordering::SeqCst);
        let (worker, name) = rx.recv_timeout(Duration::from_secs(5)).expect("it goes on by itself");
        assert_eq!((worker, name.as_str()), (1, "second"));
        w1.join().unwrap();
        assert!(!Q.lock().unwrap().has_jobs());
    }

    /// A wake meant for the whole queue that lands on a worker past the cap is passed on to one under it; a
    /// worker past the cap takes every pipeline again once play ends, within its look.
    #[test]
    fn workers_past_the_in_game_cap_pass_their_wake_on_and_resume_after_play() {
        use std::sync::mpsc;
        static Q: Mutex<Queue> = Mutex::new(Queue::new());
        static AVAILABLE_T: Condvar = Condvar::new();
        static ASKED_T: Condvar = Condvar::new();
        static IN_PLAY_T: AtomicBool = AtomicBool::new(false);
        let spawn = |worker: usize, tx: mpsc::Sender<(usize, String)>| {
            std::thread::spawn(move || {
                let works = move |_| works_now(worker, IN_PLAY_T.load(Ordering::SeqCst), 1);
                let p = next_in(&Q, &AVAILABLE_T, &ASKED_T, Duration::from_millis(50), worker, works);
                let _ = tx.send((worker, p.shaders[0].hash.clone()));
            })
        };
        let (tx, rx) = mpsc::channel();
        // Both wait while loading: worker 1 sleeps on the queue's condition, eligible then.
        let w1 = spawn(1, tx.clone());
        let w0 = spawn(0, tx.clone());
        std::thread::sleep(Duration::from_millis(100));
        // In play from now: the cap is 1, worker 1 is past it.
        IN_PLAY_T.store(true, Ordering::SeqCst);
        {
            let mut q = Q.lock().unwrap();
            q.push(&pending("pixel", "first"), QUEUED);
            AVAILABLE_T.notify_one();
        }
        let (worker, name) = rx.recv_timeout(Duration::from_secs(5)).expect("the queued pipeline is taken");
        assert_eq!((worker, name.as_str()), (0, "first"), "by the worker under the cap");
        w0.join().unwrap();
        Q.lock().unwrap().push(&pending("pixel", "second"), QUEUED);
        AVAILABLE_T.notify_all();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "worker 1 leaves it past the cap");
        // Play ends (a loading screen): within its look, worker 1 takes it.
        IN_PLAY_T.store(false, Ordering::SeqCst);
        let (worker, name) = rx.recv_timeout(Duration::from_secs(5)).expect("worker 1 works again");
        assert_eq!((worker, name.as_str()), (1, "second"));
        w1.join().unwrap();
    }
}

#[cfg(test)]
mod leave_out_tests {
    use super::parse_hashes;

    #[test]
    fn parses_prefixed_and_unprefixed_hashes_case_insensitively() {
        let (hashes, invalid) = parse_hashes(Some(
            " 0xC10E7D95D8266D2A, 0X43FC2AF1F70920F1, c10e7d95d8266d2a, ",
        ));
        assert_eq!(hashes, [
            "c10e7d95d8266d2a",
            "43fc2af1f70920f1",
        ]);
        assert!(invalid.is_empty());
    }

    #[test]
    fn reports_non_hash_tokens_and_ignores_empty_entries() {
        let (hashes, invalid) = parse_hashes(Some(" , all,not-a-hash,0x,1234, "));
        assert!(hashes.is_empty());
        assert_eq!(invalid, ["all", "not-a-hash", "0x", "1234"]);
        assert_eq!(parse_hashes(None), (Vec::new(), Vec::new()));
        assert_eq!(parse_hashes(Some(" , ")), (Vec::new(), Vec::new()));
    }
}
