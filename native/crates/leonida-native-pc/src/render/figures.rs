//! What the renderer knows of itself that the player's panel of figures shows (`crate::panels`, "overlay"). Asked twice a second while that is open.
use std::sync::OnceLock;
use std::sync::atomic::Ordering::Relaxed;

use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

use super::slow::{self, KINDS};
use super::{card, frames, handles, hdr, hooks, reflex, rr, upscaler};

/// Counted since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Counted {
    pub(crate) frames: u64,
    pub(crate) draws: u64,
    /// Draws left out because their pipeline was not made yet.
    pub(crate) late: u64,
    pub(crate) pipelines: u64,
    /// What may have held a frame up ([`slow::On`]), in nanoseconds of all threads.
    pub(crate) held: [u64; KINDS],
}

pub(crate) fn counted() -> Counted {
    let [draws, late, pipelines] = hooks::drawn().unwrap_or_default();
    Counted { frames: frames::so_far(), draws, late, pipelines, held: slow::sums() }
}

/// What the picture is made with.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Made {
    /// How large the engine's picture is, whatever the window's size.
    pub(crate) output: [u32; 2],
    /// The upscaler in the place of the engine's own and the size the engine draws in for it.
    pub(crate) upscaler: Option<(&'static str, [u32; 2])>,
    pub(crate) hdr: bool,
    /// 0: off, 1: on, 2: with the card at its highest clock.
    pub(crate) reflex: u8,
    pub(crate) rays: bool,
    pub(crate) reconstruction: rr::State,
}

/// The size of the engine's picture shown last (0: none yet).
static OUTPUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The engine's picture that is about to be shown is so large.
pub(super) fn shows([width, height]: [u32; 2]) {
    OUTPUT.store(u64::from(width) << 32 | u64::from(height), std::sync::atomic::Ordering::Relaxed);
}

/// Of the engine's picture; `window`: how large it is shown, which counts for it until there is one. (A picture of 2560x1440 on a screen of 1920x1080 is
/// made at its own size and brought down.)
pub(crate) fn made(window: [u32; 2]) -> Made {
    let output = match OUTPUT.load(std::sync::atomic::Ordering::Relaxed) {
        0 => window,
        size => [(size >> 32) as u32, size as u32],
    };
    Made { output, upscaler: upscaler::draws_for(output), hdr: hdr::on(), reflex: reflex::now(), rays: hooks::rays(), reconstruction: rr::state() }
}

/// More of what makes the picture, for the names the player's counter has for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Runs {
    /// DLSS has one of its newer models (L or M).
    pub(crate) newer_model: bool,
    /// How much of the picture's width and height is drawn.
    pub(crate) part: f32,
    /// How many pictures are generated to each frame, how many the player asked for, and who makes them, by its name.
    pub(crate) each: u32,
    pub(crate) asked: u32,
    pub(crate) by: &'static str,
}

pub(crate) fn runs() -> Runs {
    let (asked, who, _) = super::generate::stands();
    Runs {
        newer_model: super::dlss::preset().is_some_and(|letter| matches!(letter.as_str(), "L" | "M")),
        part: upscaler::drawn_part(),
        each: super::generate::to_a_frame(),
        asked,
        by: who.name(),
    }
}

/// What the game really runs with now, for the log: not what was asked for. (A setting that quietly became a lesser one is seen here.)
pub(super) fn runs_as() -> String {
    let made = made([0, 0]);
    let [width, height] = made.output;
    let drawn = match made.upscaler {
        Some((who, [w, h])) => {
            let preset = super::dlss::preset().filter(|_| who.contains("DLSS")).map_or(String::new(), |letter| format!(" preset {letter}"));
            format!("{who}{preset} from {w}x{h}")
        }
        None => "the game's own upscaler".into(),
    };
    let generated = match super::generate::to_a_frame() {
        0 => "none generated".to_owned(),
        n => format!("{n} generated a frame by {}", super::generate::stands().1),
    };
    let textures = crate::system::streamed_aim().map_or(String::new(), |[used, aim]| format!(", streamed {} of {} MiB aimed for", used >> 20, aim >> 20));
    format!(
        "runs as: {}, {width}x{height} by {drawn}, rays {}, ray reconstruction {:?}, {generated}, reflex {}, hdr {}{textures}, {} recording threads",
        crate::start::runs_as(),
        if made.rays { "on" } else { "OFF" },
        made.reconstruction,
        made.reflex,
        if made.hdr { "on" } else { "off" },
        crate::engine::threads::recording(),
    )
}

/// Where the card's memory is, for the log: said while the game has more than Windows gives it.
pub(super) fn over_budget() -> Option<String> {
    let [used, room] = card::memory_used().filter(|[used, room]| used > room)?;
    let k = kept();
    let mib = |bytes: u64| bytes >> 20;
    Some(format!(
        "OVER THE CARD'S BUDGET by {} MiB: textures of files {} (and {} kept for later, {} free in their heaps), what is drawn into {}, buffers {}, all the rest {}",
        mib(used - room),
        mib(k.files),
        mib(k.later),
        mib(k.free),
        mib(k.drawn),
        mib(k.buffers),
        mib(k.rest(used))
    ))
}

/// Bytes of the card's memory by what they are for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Kept {
    /// Textures of the game's files that something has; those nothing has any more, which make room for whatever needs it; and what is free in the
    /// heaps they lie in.
    pub(crate) files: u64,
    pub(crate) later: u64,
    pub(crate) free: u64,
    /// Textures the engine makes itself, most of them to draw into.
    pub(crate) drawn: u64,
    /// The title's memory that the card reads: buffers, and the frames' data.
    pub(crate) buffers: u64,
}

impl Kept {
    /// What none of these are, of `used` bytes in all: structures for rays, pipelines, the pictures of the window, and what the driver, an upscaler and
    /// whoever makes pictures between the game's take for themselves. Nobody says how much each of them is.
    fn rest(&self, used: u64) -> u64 {
        used.saturating_sub(self.files + self.later + self.free + self.drawn + self.buffers)
    }
}

/// [`Kept::rest`], as things stand.
pub(super) fn rest() -> Option<u64> {
    Some(kept().rest(card::memory_used()?[0]))
}

pub(crate) fn kept() -> Kept {
    let ((all, free), later) = handles::files().map_or(((0, 0), 0), |files| (files.memory(), files.kept_for_later()));
    let later = later.min(all - free);
    let [drawn, buffers] = hooks::kept().unwrap_or_default();
    Kept { files: all - free - later, later, free, drawn, buffers }
}

/// Bytes of the card's that structures for rays have, and what they are built in.
pub(crate) fn for_rays() -> u64 {
    super::ours::has(super::ours::Kind::Rays)
}

fn adapter() -> Option<&'static IDXGIAdapter3> {
    static ADAPTER: OnceLock<Option<IDXGIAdapter3>> = OnceLock::new();
    let device = &card::get()?.device;
    let find = || {
        // SAFETY: plain creations and questions.
        unsafe { CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?.EnumAdapterByLuid(device.GetAdapterLuid()).ok() }
    };
    ADAPTER.get_or_init(find).as_ref()
}

/// What the game has, and what Windows gives it: of the card's own memory, and of the PC's that the card reads.
pub(crate) fn memory() -> Option<[[u64; 2]; 2]> {
    let of = |kind| {
        let mut said = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: a plain question, with room for the answer.
        unsafe { adapter()?.QueryVideoMemoryInfo(0, kind, &mut said) }.ok()?;
        Some([said.CurrentUsage, said.Budget])
    };
    Some([of(DXGI_MEMORY_SEGMENT_GROUP_LOCAL)?, of(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)?])
}

/// The card's name as Windows has it.
pub(crate) fn card_name() -> Option<String> {
    // SAFETY: a plain question.
    let said = unsafe { adapter()?.GetDesc1() }.ok()?;
    Some(String::from_utf16_lossy(said.Description.split(|&c| c == 0).next()?))
}

/// Windows' version of the card's driver.
pub(crate) fn driver() -> Option<u64> {
    // SAFETY: a plain question.
    unsafe { adapter()?.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok().map(|v| v as u64)
}

/// The card's maker, its number and its board's.
pub(crate) fn card_ids() -> Option<(u32, u32, u32)> {
    // SAFETY: a plain question.
    let said = unsafe { adapter()?.GetDesc1() }.ok()?;
    Some((said.VendorId, said.DeviceId, said.SubSysId))
}

/// [`hooks::kept`] and [`hooks::drawn`] of a renderer.
impl super::recorder::Renderer {
    pub(super) fn drawn(&self) -> [u64; 3] {
        [self.counts.draws.load(Relaxed), self.programs.late(), self.programs.made()]
    }

    pub(super) fn bytes_kept(&self) -> [u64; 2] {
        [self.textures.bytes_there(), self.space.bytes_on_card()]
    }
}
