//! DLSS Ray Reconstruction (NGX feature 13, NVIDIA's `nvngx_dlssd.dll`) in
//! place of DLSS Super Resolution: one network upscales and denoises the
//! ray-traced lighting together. Off by default; `LEONIDA_DLSS_RR=1` or the
//! settings' `dlss_rr` turn it on, and it runs only where DLSS answers the
//! title's upscaler ([`crate::dlss`]).
//!
//! What it needs beyond Super Resolution's inputs are guides of the frame's
//! surfaces: diffuse albedo, specular albedo, normals with roughness, and the
//! camera's matrices. The guides come from the title's G-buffer
//! ([`gbuffer`]), found by its targets' formats when they are bound, and are
//! turned into what NGX reads by a compute pass of ours ([`decode`]); the
//! camera comes from the camera record frame generation reads
//! ([`crate::dlssfg::title_view`]). A frame without one of them is
//! upscaled by Super Resolution, and a failed creation or evaluation turns
//! ray reconstruction off for the run (said once).
//!
//! The title's own reflection and shadow denoisers keep running: with them
//! off, car windows showed red reflection artefacts and the card's time grew.
//! Nothing of the title's shaders or pipelines changes.
//!
//! With `LEONIDA_RR_HIT_DISTANCE` ([`hit`], on by default) how far the reflections' rays went,
//! which the title holds for a moment, is copied and given to NGX (`DLSSD.SpecularHitDistance`), and
//! with `LEONIDA_RR_SPECULAR_MOTION` ([`motion`], on by default) so are the motion vectors of what
//! the reflections show, made of it.
//! With `LEONIDA_RR_WATER` ([`water`], on by default) the title's
//! water, drawn after its G-buffer, has its own surface in the guides.
//! With `LEONIDA_RR_RAW_REFLECTIONS` ([`raw`], off by default) the title's reflections come as their
//! rays gave them, and ray reconstruction alone cleans them.

pub(crate) mod check;
pub(crate) mod decode;
pub(crate) mod gbuffer;
pub(crate) mod hit;
pub(crate) mod motion;
mod pool;
pub mod raw;
#[cfg(test)]
pub(crate) mod software;
pub(crate) mod water;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

pub(crate) use decode::{Decoded, record};

/// Asked for: [`UNSET`] until the settings say ([`ask`]), then 0 or 1.
static ASKED: AtomicU32 = AtomicU32::new(UNSET);
const UNSET: u32 = u32::MAX;

/// A creation or evaluation failed: Super Resolution for the rest of the run.
static BROKEN: AtomicBool = AtomicBool::new(false);
/// Why the last frame asked for ray reconstruction got Super Resolution
/// (`None`: it got ray reconstruction).
static FELL_BACK: Mutex<Option<&'static str>> = Mutex::new(None);
/// Whether "active" was said since ray reconstruction was last asked for
/// or fell back: the first frame may already reconstruct, which changes
/// nothing in [`FELL_BACK`].
static SAID_ACTIVE: AtomicBool = AtomicBool::new(false);
/// The number the next upscale of the title's gets: what is recorded now is recorded ahead of it. It
/// counts the title's own calls, on the thread that makes them, and not its presents, which another
/// thread makes, or a generated frame adds to.
static NEXT_UPSCALE: AtomicU64 = AtomicU64::new(1);
/// Upscales what was copied ahead of one stays good for behind it.
const FRESH_UPSCALES: u64 = 4;

/// [`NEXT_UPSCALE`].
fn next_upscale() -> u64 {
    NEXT_UPSCALE.load(Relaxed)
}

/// The title calls for an upscale: its number.
pub(crate) fn begin_upscale() -> u64 {
    NEXT_UPSCALE.fetch_add(1, Relaxed)
}

/// The title makes its targets anew (its frame reset, before a change of size or of upscaler).
pub(crate) fn rebuilt() {
    hit::rebuilt();
    gbuffer::release();
}

/// Evaluations of ray reconstruction since the last report.
static RECONSTRUCTED: AtomicU64 = AtomicU64::new(0);

/// `0|off|false|no` and `1|on|true|yes`; anything else keeps `default`.
fn switch(value: Option<&str>, default: bool) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => true,
        _ => default,
    }
}

/// On or off from the next frame (the settings menu; `LEONIDA_DLSS_RR` wins
/// over the settings file there).
pub fn ask(on: bool) {
    let was = ASKED.swap(u32::from(on), Relaxed);
    if was != u32::from(on) {
        changed(on);
    }
}

fn changed(on: bool) {
    gbuffer::watch(on);
    hit::arm(on);
    motion::arm(on);
    water::arm(on);
    if on {
        decode::prepare();
    } else {
        gbuffer::clear();
        *FELL_BACK.lock().unwrap_or_else(|e| e.into_inner()) = None;
        SAID_ACTIVE.store(false, Relaxed);
    }
    tracing::info!(on, "DLSS Ray Reconstruction: {}", if on { "asked for" } else { "off" });
}

/// As the settings say; before they do, `LEONIDA_DLSS_RR=1`.
pub fn asked() -> bool {
    match ASKED.load(Relaxed) {
        UNSET => {
            let on = switch(std::env::var("LEONIDA_DLSS_RR").ok().as_deref(), false);
            if ASKED.compare_exchange(UNSET, u32::from(on), Relaxed, Relaxed).is_ok() && on {
                changed(true);
            }
            ASKED.load(Relaxed) == 1
        }
        v => v == 1,
    }
}

/// Whether a dispatch should try ray reconstruction: asked for, the card
/// and its driver have it ([`crate::dlss`]), and nothing failed.
pub(crate) fn wanted() -> bool {
    asked() && crate::dlss::rr_capable() && !BROKEN.load(Relaxed)
}

/// A creation or evaluation failed: said once, Super Resolution from now on.
pub(crate) fn broke(why: &str, detail: impl std::fmt::Display) {
    if !BROKEN.swap(true, Relaxed) {
        gbuffer::watch(false);
        gbuffer::clear();
        hit::arm(false);
        motion::arm(false);
        water::arm(false);
        tracing::warn!("DLSS Ray Reconstruction failed ({why}{detail}); DLSS Super Resolution for the rest of the run");
    }
}

/// Frames that asked for ray reconstruction and got Super Resolution, since the last line that
/// counts them and since the last report.
static FELL: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Counts such a frame; said at most once a minute, the first one with its reason alone
/// ([`fell_back`]).
fn count_fallen(why: &'static str) {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    static SAID_AT: AtomicU64 = AtomicU64::new(1);
    FELL[1].fetch_add(1, Relaxed);
    let fallen = FELL[0].fetch_add(1, Relaxed) + 1;
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs() + 1;
    let last = SAID_AT.load(Relaxed);
    if gbuffer::said_now(last, now) && SAID_AT.compare_exchange(last, now, Relaxed, Relaxed).is_ok() {
        FELL[0].fetch_sub(fallen, Relaxed);
        tracing::info!(
            frames = fallen,
            "DLSS Ray Reconstruction: asked for, and these frames had Super Resolution since the last such line \
             (the last one: {why})"
        );
    }
}

/// What the last dispatch that asked for ray reconstruction got: said
/// when it changes.
pub(crate) fn fell_back(why: Option<&'static str>) {
    let was = std::mem::replace(&mut *FELL_BACK.lock().unwrap_or_else(|e| e.into_inner()), why);
    match why {
        Some(why) => {
            count_fallen(why);
            raw::fell_back(why);
            SAID_ACTIVE.store(false, Relaxed);
            if was != Some(why) {
                tracing::info!("DLSS Ray Reconstruction: Super Resolution this frame ({why})");
            }
        }
        None => {
            if !SAID_ACTIVE.swap(true, Relaxed) {
                tracing::info!("DLSS Ray Reconstruction: active");
            }
        }
    }
}

/// Ray reconstruction does not answer any more (another upscaler, turned off, broken): the
/// textures of its guides, of its hit distance and of the water go, to be made again by the next frame it has.
/// Costs two free locks where nothing is held.
pub(crate) fn idle() {
    decode::release();
    gbuffer::release();
    hit::idle();
    motion::idle();
    water::idle();
    raw::idle();
}

pub(crate) fn evaluated() {
    RECONSTRUCTED.fetch_add(1, Relaxed);
    raw::answered(true);
}

/// The guide targets and the title's camera for upscale `now` of a `render`-sized frame, or why not.
pub(crate) fn inputs(
    render: [u32; 2],
    planes: [f32; 2],
    fov: f32,
    depth_inverted: bool,
    now: u64,
) -> Result<(gbuffer::Guides, crate::dlssfg::View), &'static str> {
    if decode::failed() {
        broke("the guide decode pass was not made", "");
        return Err("the guide decode pass was not made");
    }
    if !decode::ready() {
        return Err("the guide decode pass is not made yet");
    }
    let guides = gbuffer::guides(render, now)?;
    let camera = crate::dlssfg::title_view(planes, fov, depth_inverted).ok_or("no camera record matches the frame")?;
    Ok((guides, camera))
}

/// For the F3 display: none while it is not asked for, else whether the last frame had it.
pub(crate) fn runs() -> Option<bool> {
    asked().then(|| {
        wanted()
            && crate::dlss::upscaler() == crate::dlss::DLSS
            && FELL_BACK.lock().unwrap_or_else(|e| e.into_inner()).is_none()
    })
}

/// For the settings menu.
pub fn status() -> String {
    if !asked() {
        return String::new();
    }
    if let Some(why) = crate::dlss::rr_missing() {
        return format!("Not available: {why}. DLSS Super Resolution runs.");
    }
    if BROKEN.load(Relaxed) {
        return "Failed earlier in this run: DLSS Super Resolution runs.".to_owned();
    }
    if crate::dlss::upscaler() != crate::dlss::DLSS {
        return "Runs only with DLSS as the upscaler.".to_owned();
    }
    match *FELL_BACK.lock().unwrap_or_else(|e| e.into_inner()) {
        Some(why) => format!("DLSS Super Resolution this frame ({why})."),
        None => "DLSS Ray Reconstruction answers.".to_owned(),
    }
}

/// The report's line, every few seconds while it is asked for.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    let n = RECONSTRUCTED.swap(0, Relaxed);
    if asked() {
        let (with_hit, without_hit) = hit::take_counts();
        tracing::info!(
            reconstructed = n,
            super_resolution_instead = FELL[1].swap(0, Relaxed),
            with_hit_distance = with_hit,
            without_hit_distance = without_hit,
            broken = BROKEN.load(Relaxed),
            smaller_gbuffers_passed = gbuffer::smaller_passed(),
            "DLSS Ray Reconstruction"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::switch;

    #[test]
    fn the_switch_is_off_unless_asked() {
        assert!(!switch(None, false));
        for on in ["1", "on", " ON ", "true", "yes"] {
            assert!(switch(Some(on), false), "{on:?}");
        }
        for off in ["0", "off", "false", "no", "", "maybe"] {
            assert!(!switch(Some(off), false), "{off:?}");
        }
    }
}
