//! The title's G-buffer, watched while ray reconstruction is asked for
//! ([`super`]): its opaque deferred pass binds six colour targets and depth,
//! `[RGBA8 sRGB, RGBA8, RGBA8, RGBA8, RG16F, RGBA8]`. What the slots hold, as
//! read from the translations of that pass's pixel shaders:
//!
//! - 0: the diffuse albedo, `base * (1 - metalness)`, written sRGB.
//! - 1: smoothness in red; green, blue and alpha a 24-bit octahedral world
//!   normal, 12 bits a side.
//! - 2: the specular albedo, `sqrt(1 - sqrt(1 - F0))` per channel.
//! - 4: motion vectors; 3 and 5 hold nothing the guides need.
//!
//! Only formats and the title's resource addresses are looked at here; the
//! decode pass ([`super::decode`]) reads the texels.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use crate::object::This;

const RGBA8_UNORM: u32 = 28;
const RGBA8_UNORM_SRGB: u32 = 29;
const RG16_FLOAT: u32 = 34;
/// Colour targets of the pass.
const COLOURS: usize = 6;
/// The slot of the motion vectors.
const MOTION: usize = 4;
/// Albedo, normals with smoothness, specular.
const GUIDE_SLOTS: [usize; 3] = [0, 1, 2];
/// Frames a G-buffer seen stays good for (a menu or a load stops binding it).
const FRESH_FRAMES: u64 = 8;
/// Frames the largest G-buffer seen is kept over a smaller one of the same
/// formats bound meanwhile (a pass of its own at a lower size).
const REPLACED_AFTER: u64 = 2;

/// Whether a target set (eight colour formats, then 1 where depth is bound)
/// is the G-buffer: RGBA8 (sRGB or not) in slots 0 to 3 and 5, RG16F in
/// slot 4, nothing in 6 and 7, with depth. The title's decals draw into six
/// RGBA8 targets instead.
pub(crate) fn is_gbuffer(formats: &[u32; 9]) -> bool {
    let rgba8 = |f: u32| f == RGBA8_UNORM || f == RGBA8_UNORM_SRGB;
    (0..COLOURS).all(|s| if s == MOTION { formats[s] == RG16_FLOAT } else { rgba8(formats[s]) })
        && formats[COLOURS..8].iter().all(|&f| f == 0)
        && formats[8] != 0
}

static WATCHING: AtomicBool = AtomicBool::new(false);

pub(crate) fn watch(on: bool) {
    WATCHING.store(on, Relaxed);
}

/// Whether target binds are to be shown to [`targets_bound`] (`crate::draw`).
#[inline]
pub(crate) fn watching() -> bool {
    WATCHING.load(Relaxed)
}

struct Seen {
    slots: [usize; 3],
    albedo_srgb: bool,
    size: [u32; 2],
    frame: u64,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
/// Held by the tests that turn [`watch`] on and off.
#[cfg(test)]
pub(crate) static WATCH_TEST_LOCK: Mutex<()> = Mutex::new(());
static SMALLER_PASSED: AtomicU64 = AtomicU64::new(0);

/// Smaller G-buffer binds passed over since the last ask.
#[cfg(feature = "diagnostics")]
pub(crate) fn smaller_passed() -> u64 {
    SMALLER_PASSED.swap(0, Relaxed)
}

/// Targets were bound: `formats` as [`is_gbuffer`] takes them, `slots` the
/// title's resources in the colour slots (0 where none).
pub(crate) fn targets_bound(formats: &[u32; 9], slots: &[usize; 8]) {
    if !watching() || !is_gbuffer(formats) {
        return;
    }
    let Some(first) = crate::resource::host_resource(slots[0] as This) else {
        return;
    };
    // SAFETY: a live host texture.
    let desc = unsafe { first.GetDesc() };
    let seen = Seen {
        slots: GUIDE_SLOTS.map(|s| slots[s]),
        albedo_srgb: formats[0] == RGBA8_UNORM_SRGB,
        size: [desc.Width as u32, desc.Height],
        frame: crate::frame::current(),
    };
    let mut kept = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if kept.is_none() {
        tracing::info!(size = ?seen.size, "DLSS Ray Reconstruction: the title's G-buffer found");
    }
    if let Some(k) = kept.as_ref()
        && (seen.size[0] < k.size[0] || seen.size[1] < k.size[1])
        && seen.frame.saturating_sub(k.frame) < REPLACED_AFTER
    {
        SMALLER_PASSED.fetch_add(1, Relaxed);
        return;
    }
    for (target, &resource) in GUIDE_TARGETS.iter().zip(&seen.slots) {
        target.store(resource, Relaxed);
    }
    *kept = Some(seen);
}

/// Forgets the G-buffer seen (turned off, or the title remade its targets).
pub(crate) fn clear() {
    let mut kept = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    for target in &GUIDE_TARGETS {
        target.store(0, Relaxed);
    }
    *kept = None;
    drop(kept);
    try_again();
}

/// A G-buffer: the title's resources of its guides, and its size.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Targets {
    slots: [usize; 3],
    size: [u32; 2],
}

/// What a guide's host layout says of reading it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Use {
    /// A shader reads it as it is.
    Ready,
    /// Its texels are there, in a layout shaders do not read (a target's): a barrier takes it to one.
    Move,
    /// UNDEFINED: the title let it go, and nothing says what it holds.
    Lost,
}

fn use_of(layout: u32) -> Use {
    match layout {
        UNDEFINED => Use::Lost,
        layout if crate::barriers::shader_reads(layout) => Use::Ready,
        _ => Use::Move,
    }
}

const LOST: &str = "the title lets a G-buffer guide go before the upscaler reads it";
const NOT_READABLE: &str = "a G-buffer guide is in a layout shaders do not read";

/// The G-buffer whose guides were found not to be readable where they are read, and why.
static UNREADABLE: Mutex<Option<(Targets, &'static str)>> = Mutex::new(None);

/// The guides of a G-buffer found unreadable are looked at anew: turned on again, or the title
/// made its upscaler's context (its targets are others from then on, maybe at the same addresses).
pub(crate) fn try_again() {
    *UNREADABLE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// A list submitted now read a guide of `of` in host layout `layout`. One no shader may read it
/// in: Super Resolution from the next frame on, for as long as the title has this G-buffer.
pub(crate) fn was_read(of: &Targets, layout: u32) {
    static SAID: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.contains(&layout) {
        said.push(layout);
        let undefined = layout == UNDEFINED;
        tracing::info!(
            layout = layout as i32,
            undefined,
            readable = use_of(layout) == Use::Ready,
            "DLSS Ray Reconstruction: a guide was read in this host layout (D3D12_BARRIER_LAYOUT; each said once)"
        );
    }
    drop(said);
    let why = match use_of(layout) {
        Use::Ready => return,
        Use::Lost => LOST,
        Use::Move => NOT_READABLE,
    };
    let mut unreadable = UNREADABLE.lock().unwrap_or_else(|e| e.into_inner());
    if unreadable.is_none_or(|(known, _)| known != *of) {
        *unreadable = Some((*of, why));
        tracing::warn!(
            layout = layout as i32,
            "DLSS Ray Reconstruction: {why}; DLSS Super Resolution until the title makes its targets anew"
        );
    }
}

/// Why the guides of `of` are not to be read, if they were found so.
fn unreadable(of: &Targets) -> Result<(), &'static str> {
    match *UNREADABLE.lock().unwrap_or_else(|e| e.into_inner()) {
        Some((known, why)) if known == *of => Err(why),
        _ => Ok(()),
    }
}

/// The title resources of the guide slots of the G-buffer kept (0: none),
/// read without the lock by every texture barrier entry ([`guide_slot`]).
static GUIDE_TARGETS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// The guide slot (0 albedo, 1 normals, 2 specular) title resource
/// `resource` is in, in the G-buffer kept, while binds are watched.
pub(crate) fn guide_slot(resource: usize) -> Option<usize> {
    if resource == 0 || !watching() {
        return None;
    }
    GUIDE_TARGETS.iter().position(|target| target.load(Relaxed) == resource)
}

/// The undefined layout of a texture barrier entry, and its discard flag.
const UNDEFINED: u32 = u32::MAX;
const DISCARD: u32 = 1;

/// Whether a title texture barrier entry (`layout` before and after, its
/// `flags`) that takes a guide target out of use is given to the host as
/// leaving the texture where a shader reads it (its layout, or a readable one
/// out of a target's: `crate::barriers`).
///
/// The guide decode (`super::decode`) reads these targets at the title's
/// upscaler dispatch, after the title's own passes are done with them. Where
/// the title takes one to the undefined layout before that dispatch, the
/// texture may lose what it holds (a driver may drop its compression data)
/// and ray reconstruction is guided by what is left. Kept only where nothing else can have written the memory since:
/// no discard flag, out of a defined layout, and a texture with memory of
/// its own (not in the alias pool's heap, `pooled`, nor placed over
/// another, `aliased`).
pub(crate) fn keeps_guide_layout(layout: [u32; 2], flags: u32, pooled: bool, aliased: bool) -> bool {
    layout[0] != UNDEFINED && layout[1] == UNDEFINED && flags & DISCARD == 0 && !pooled && !aliased && switch_on()
}

/// `LEONIDA_RR_GUIDE_LAYOUT`: on unless `0` (also `off`, `false`, `no`).
fn switch_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let (on, set) = crate::perf_flags::default_on("LEONIDA_RR_GUIDE_LAYOUT");
        tracing::info!(
            on,
            source = crate::perf_flags::source(set),
            "DLSS Ray Reconstruction: guide targets kept in their layout when the title lets them go (LEONIDA_RR_GUIDE_LAYOUT)"
        );
        on
    })
}

static KEPT: AtomicU64 = AtomicU64::new(0);
static SAID_AT: AtomicU64 = AtomicU64::new(0);

/// A guide target's entry was kept ([`keeps_guide_layout`]): counted, and
/// said at most once a minute with the count since the last line.
pub(crate) fn guide_layout_kept(slot: usize) {
    let kept = KEPT.fetch_add(1, Relaxed) + 1;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    // From 1: 0 stands for never said.
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs() + 1;
    let last = SAID_AT.load(Relaxed);
    if said_now(last, now) && SAID_AT.compare_exchange(last, now, Relaxed, Relaxed).is_ok() {
        KEPT.fetch_sub(kept, Relaxed);
        tracing::info!(
            slot,
            kept,
            "DLSS Ray Reconstruction: the title let a guide target go before the guides were read; kept in its layout (LEONIDA_RR_GUIDE_LAYOUT=0 turns this off)"
        );
    }
}

/// Whether a line last said at second `last` (0: never) is said again at
/// second `now`: the first time, then at most once a minute.
pub(super) fn said_now(last: u64, now: u64) -> bool {
    last == 0 || now.saturating_sub(last) >= 60
}

/// Whether a G-buffer seen at frame `seen` of `size` can guide a `render`
/// frame at frame `now`.
fn usable(seen: u64, now: u64, size: [u32; 2], render: [u32; 2]) -> Result<(), &'static str> {
    if now.saturating_sub(seen) > FRESH_FRAMES {
        return Err("no G-buffer bound in the last frames");
    }
    if size[0] < render[0] || size[1] < render[1] {
        return Err("the G-buffer is smaller than the scene");
    }
    Ok(())
}

/// Whether each guide's texture covers the render rectangle.
pub(crate) fn guides_cover(sizes: [Option<[u64; 2]>; 3], render: [u32; 2]) -> bool {
    sizes.into_iter().all(|s| s.is_some_and(|[w, h]| w >= u64::from(render[0]) && h >= u64::from(render[1])))
}

/// The G-buffer targets the guides come from.
pub(crate) struct Guides {
    /// Title resources: albedo, normals with smoothness, specular.
    pub(crate) targets: [This; 3],
    /// The albedo target was bound sRGB.
    pub(crate) albedo_srgb: bool,
    of: Targets,
}

impl Guides {
    /// The barriers that take the guides to a layout the decode reads them in, and back, for a list
    /// that reads them next. By the list's own barriers where they name a guide; one they do not
    /// name is looked at when the list is submitted ([`was_read`]), and is taken as readable, as
    /// the title's other inputs of its upscaler are.
    pub(crate) fn made_readable(&self, list: &crate::host::HostList) -> Result<[Vec<crate::barriers::Texture>; 2], &'static str> {
        let (mut there, mut back) = (Vec::new(), Vec::new());
        for &target in &self.targets {
            let copy = crate::resource::host_copy(target).ok_or("a G-buffer guide has no host copy")?;
            let Some(layout) = list.layout_of_its_own(&copy) else {
                list.reads_guide(copy, self.of);
                continue;
            };
            match use_of(layout) {
                Use::Ready => {}
                Use::Lost => return Err(LOST),
                Use::Move => {
                    use crate::barriers::{ACCESS_SHADER_RESOURCE, WHOLE, around};
                    let [to, from] = around(&copy.texture, WHOLE, layout, ACCESS_SHADER_RESOURCE);
                    there.push(to);
                    back.push(from);
                    list.hold(Box::new(copy));
                }
            }
        }
        Ok([there, back])
    }
}

/// The guides for a `render`-sized frame, or why there are none.
pub(crate) fn guides(render: [u32; 2]) -> Result<Guides, &'static str> {
    let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.as_ref().ok_or("no G-buffer bound yet")?;
    usable(seen.frame, crate::frame::current(), seen.size, render)?;
    let targets = seen.slots.map(|s| s as This);
    // The title may have let a target go since it was seen.
    if targets.iter().any(|&t| !crate::resource::is_resource(t)) {
        return Err("a G-buffer target is gone");
    }
    let of = Targets { slots: seen.slots, size: seen.size };
    unreadable(&of)?;
    Ok(Guides { targets, albedo_srgb: seen.albedo_srgb, of })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gbuffer_is_found_by_its_formats() {
        let mut f = [29, 28, 28, 28, 34, 28, 0, 0, 1];
        assert!(is_gbuffer(&f));
        f[0] = 28;
        assert!(is_gbuffer(&f));
        // No depth, a seventh target, motion vectors elsewhere, no RG16F, the lit scene: not it.
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 0, 0, 0]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 28, 0, 1]));
        assert!(!is_gbuffer(&[28, 28, 28, 28, 28, 34, 0, 0, 1]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 28, 28, 0, 0, 1]));
        assert!(!is_gbuffer(&[10, 42, 0, 0, 0, 0, 0, 0, 1]));
    }

    #[test]
    fn a_gbuffer_guides_while_fresh_and_large_enough() {
        assert!(usable(100, 100, [1707, 960], [1707, 960]).is_ok());
        assert!(usable(100, 100 + FRESH_FRAMES, [2560, 1440], [1707, 960]).is_ok());
        assert!(usable(100, 101 + FRESH_FRAMES, [2560, 1440], [1707, 960]).is_err());
        assert!(usable(100, 100, [1280, 720], [1707, 960]).is_err());
    }

    #[test]
    fn only_a_guide_with_memory_of_its_own_keeps_its_layout_when_let_go() {
        let undefined = u32::MAX;
        // Shader resource or render target, to the undefined layout: kept.
        assert!(keeps_guide_layout([6, undefined], 0, false, false));
        assert!(keeps_guide_layout([2, undefined], 0, false, false));
        // With the discard flag, in the alias pool, placed over another: not.
        assert!(!keeps_guide_layout([6, undefined], 1, false, false));
        assert!(!keeps_guide_layout([6, undefined], 0, true, false));
        assert!(!keeps_guide_layout([6, undefined], 0, false, true));
        // Out of the undefined layout, or to a defined one: not.
        assert!(!keeps_guide_layout([undefined, undefined], 0, false, false));
        assert!(!keeps_guide_layout([undefined, 2], 0, false, false));
        assert!(!keeps_guide_layout([2, 6], 0, false, false));
    }

    #[test]
    fn each_layout_of_a_guide_is_read_moved_or_left() {
        // COMMON, GENERIC_READ, SHADER_RESOURCE and the direct queue's of these.
        for layout in [0, 1, 6, 18, 19, 21] {
            assert_eq!(use_of(layout), Use::Ready, "{layout}");
        }
        // Targets, unordered access, copies and resolves: their texels are there.
        for layout in [2, 3, 7, 8, 9, 10] {
            assert_eq!(use_of(layout), Use::Move, "{layout}");
        }
        assert_eq!(use_of(UNDEFINED), Use::Lost);
    }

    #[test]
    fn a_gbuffer_read_undefined_guides_no_more_until_the_title_makes_another() {
        let _held = WATCH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        try_again();
        let of = Targets { slots: [0x10, 0x20, 0x30], size: [2560, 1440] };
        was_read(&of, 6);
        assert_eq!(unreadable(&of), Ok(()), "readable");
        was_read(&of, UNDEFINED);
        assert_eq!(unreadable(&of), Err(LOST));
        // Its first reason stays, and a readable guide of the same G-buffer does not clear it.
        was_read(&of, 2);
        was_read(&of, 6);
        assert_eq!(unreadable(&of), Err(LOST));
        // Another G-buffer, or this one behind a new context of the upscaler: tried.
        assert_eq!(unreadable(&Targets { size: [1920, 1080], ..of }), Ok(()));
        try_again();
        assert_eq!(unreadable(&of), Ok(()));
        was_read(&of, 2);
        assert_eq!(unreadable(&of), Err(NOT_READABLE));
        try_again();
    }

    #[test]
    fn guide_slots_follow_the_gbuffer_kept_while_watched() {
        let _held = WATCH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for (target, resource) in GUIDE_TARGETS.iter().zip([0x1000, 0x2000, 0x3000]) {
            target.store(resource, Relaxed);
        }
        watch(false);
        assert_eq!(guide_slot(0x2000), None, "not watched: no guide");
        watch(true);
        assert_eq!(guide_slot(0x1000), Some(0));
        assert_eq!(guide_slot(0x3000), Some(2));
        assert_eq!(guide_slot(0x4000), None);
        assert_eq!(guide_slot(0), None);
        clear();
        assert_eq!(guide_slot(0x1000), None, "cleared: no guide");
        watch(false);
    }

    #[test]
    fn the_kept_line_is_said_first_then_once_a_minute() {
        assert!(said_now(0, 1));
        assert!(!said_now(10, 69));
        assert!(said_now(10, 70));
        assert!(!said_now(70, 70));
    }

    #[test]
    fn every_guide_covers_both_sides() {
        let render = [2560, 1440];
        let full = Some([2560, 1440]);
        assert!(guides_cover([full; 3], render));
        assert!(!guides_cover([full, Some([2559, 1440]), full], render));
        assert!(!guides_cover([full, full, Some([2560, 1439])], render));
        assert!(!guides_cover([full, full, None], render));
    }
}
