//! Panels the layer draws over the frame it presents: the settings menu
//! (`leonida_hle::settings`) in the middle, what F3 shows ([`perf`]: the fps
//! pill or the panel) at the upper left, and the pipelines' progress
//! (`crate::pipeline`) in the middle of the top, each shown and hidden on
//! its own.
//! Drawn on the host side, at the output size, after the title's frame is
//! copied into the swap chain's buffer.
//!
//! A panel is drawn into pixels on the processor once per change of its
//! content, into an upload buffer of its own, and each present while it shows
//! blends it over the back buffer ([`blend`]; copies it where that pass cannot
//! be made), on either path a picture reaches the swap chain by
//! (`Host::present`, and frame generation's own presents). One that stays is
//! read from the card's memory ([`oncard`]). The menu is painted by a thread of
//! its own ([`painting`]) and only where its cards are: the rest of the output is
//! one colour ([`Sheet`]). `LEONIDA_PANELS_ON_CARD=0`: the menu is painted whole
//! by the thread that presents, and every panel read from the PC's memory by
//! each picture shown. Over them all come the small pictures of an online
//! session ([`sprites`]). With none shown, the present reads one flag and
//! nothing else is done; nothing runs on the recording threads.

pub mod advisor;
mod facts;
pub(crate) use facts::dll_version;
pub(crate) mod frametime;
mod oncard;
mod painting;
pub(crate) mod panel;
pub mod perf;
pub(crate) mod pill;
pub mod sprites;
pub(crate) mod trainer;

use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use leonida_menu::overlay::Painted;

/// A place a panel is drawn at, each with a panel of its own: the middle
/// of the output (the menu's, [`show_tracked`]) and its top left corner
/// ([`show_painted_in_corner`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Middle = 0,
    Corner = 1,
    /// The trainer menu (F4), against the right side ([`trainer`]).
    Right = 2,
    /// What the Lua mods draw, at the place their drawing says
    /// ([`show_mods`]).
    Mods = 3,
}

const PLACES: [Place; 4] = [Place::Middle, Place::Corner, Place::Right, Place::Mods];

/// Where the top left corner of what the mods draw goes ([`Place::Mods`]).
static MODS_AT: Mutex<(u32, u32)> = Mutex::new((0, 0));

/// Where a box `(w, h)` drawn by the mods at `at` goes in an output
/// `(width, height)`: at `at` of the title's picture, which stands in the
/// middle of the output, `squeezed` across and down ([`squeeze_of`]); moved
/// in where it would pass an edge.
fn mods_at(at: (u32, u32), (w, h): (u32, u32), (width, height): (u32, u32), squeezed: (u32, u32)) -> (u32, u32) {
    let inside = |at: u32, long: u32, by: u32, taken: u32| {
        let by = by as f32 / 4096.0;
        let at = long as f32 * (1.0 - by) / 2.0 + at as f32 * by;
        (at.round() as u32).min(long.saturating_sub(taken))
    };
    (inside(at.0, width, squeezed.0, w), inside(at.1, height, squeezed.1, h))
}

/// A place's panel: whether it shows, and the panel with its number (one
/// more at each show, over all places).
struct Slot {
    shown: AtomicBool,
    panel: Mutex<Option<(u64, Content)>>,
}

/// Paints a picture for an output `width` x `height`: its size and its
/// pixels (RGBA in display values, rows top to bottom; the alpha is how
/// solid each pixel is over the frame), or none if it does not fit.
pub type Painter = std::sync::Arc<dyn Fn(u32, u32) -> Option<(u32, u32, Vec<[u8; 4]>)> + Send + Sync>;

/// Called for a recorded picture only once its Present returned S_OK.
pub type PresentAck = std::sync::Arc<dyn Fn() + Send + Sync>;

/// A picture as large as the output that is one colour but for a rectangle: the
/// menu's cards over their tint, as straight RGBA in display values.
pub struct Sheet {
    /// The rectangle, inside the output, and its pixels, rows top to bottom.
    pub at: (u32, u32),
    pub size: (u32, u32),
    pub pixels: Vec<[u8; 4]>,
    /// The colour of all the rest.
    pub ground: [u8; 4],
}

impl Sheet {
    /// Every pixel of it for an output `w` x `h`.
    pub fn whole(&self, w: u32, h: u32) -> Vec<[u8; 4]> {
        let mut out = vec![self.ground; w as usize * h as usize];
        for (y, row) in self.pixels.chunks_exact(self.size.0.max(1) as usize).enumerate() {
            let from = (self.at.1 as usize + y) * w as usize + self.at.0 as usize;
            out[from..from + row.len()].copy_from_slice(row);
        }
        out
    }

    fn fits(&self, (w, h): (u32, u32)) -> bool {
        let inside = |at: u32, size: u32, long: u32| size > 0 && at.checked_add(size).is_some_and(|end| end <= long);
        inside(self.at.0, self.size.0, w)
            && inside(self.at.1, self.size.1, h)
            && self.pixels.len() == self.size.0 as usize * self.size.1 as usize
    }
}

/// A middle painter with the input map for the exact pixels it produced.
pub type TrackedPainter = std::sync::Arc<dyn Fn(u32, u32) -> Option<(Sheet, PresentAck)> + Send + Sync>;

/// Whether a panel that stays is read from the card's memory and the menu is
/// painted apart from the presents (`LEONIDA_PANELS_ON_CARD=0`: neither).
fn apart() -> bool {
    static APART: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        let off = std::env::var("LEONIDA_PANELS_ON_CARD").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no"));
        if off {
            tracing::info!("overlay: LEONIDA_PANELS_ON_CARD=0, the panels are painted and read as before");
        }
        !off
    });
    *APART
}

/// What a place shows: a picture painted by its owner.
#[derive(Clone)]
enum Content {
    /// Painted already, whatever the output.
    Ready(Arc<Painted>),
    Painted(Painter),
    Tracked(TrackedPainter),
}

static SLOTS: [Slot; 4] = [const { Slot { shown: AtomicBool::new(false), panel: Mutex::new(None) } }; 4];
/// Whether any panel shows: the one thing the present reads while none does.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// Held while a place's flag and [`SHOWN`] change together, so that one
/// place hiding does not clear [`SHOWN`] while the other is being shown.
static CHANGING: Mutex<()> = Mutex::new(());
static NUMBER: AtomicU64 = AtomicU64::new(0);

fn put_content(place: Place, panel: Content) {
    let slot = &SLOTS[place as usize];
    let number = NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
    *slot.panel.lock().unwrap_or_else(|e| e.into_inner()) = Some((number, panel));
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    slot.shown.store(true, Ordering::Release);
    SHOWN.store(true, Ordering::Release);
}

fn take_away(place: Place) {
    // (One shown while this runs has a higher number.)
    let last = NUMBER.load(Ordering::Relaxed);
    {
        let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        SLOTS[place as usize].shown.store(false, Ordering::Release);
        say_shown();
    }
    // Its memory goes with it, but for what a list still reads: a place shown again has a new number, and is drawn anew.
    if apart() {
        if place == Place::Middle {
            painting::let_go(last);
        }
        copy::let_go(place);
    }
    if place == Place::Middle {
        painting::told::close();
    }
}

/// [`SHOWN`] as the places and the sprites are now; [`CHANGING`] is held.
fn say_shown() {
    let any = SLOTS.iter().any(|s| s.shown.load(Ordering::Acquire)) || sprites::shown();
    SHOWN.store(any, Ordering::Release);
}

/// Shows an interactive picture in the middle. Rendering alone does not publish input.
pub fn show_tracked(painter: TrackedPainter) {
    put_content(Place::Middle, Content::Tracked(painter));
}

pub(crate) fn acknowledge(result: windows::core::HRESULT, ack: Option<PresentAck>) {
    if result == windows::Win32::Foundation::S_OK
        && let Some(ack) = ack
    {
        ack();
    }
}

/// Leonida: the numbers of the F1 menu: the frames a second the frame line counted last (an atomic F3's pill reads
/// too), those shown with frame generation as the pill counts them, and the card's memory in use against its budget, in MB, asked of the system as F3's
/// panel asks it. Nothing is locked; none of either before there is one.
pub fn live_figures() -> (Option<f32>, Option<(u64, u64)>) {
    let vram = crate::host::host_if_initialized()
        .and_then(|h| h.video_memory())
        .map(|[budget, used, ..]| (used >> 20, budget >> 20));
    (pill::fps_now().map(|fps| fps * perf::generation().max(1) as f32), vram)
}

/// Leonida: the frames shown for each of the title's while frame generation runs, whichever generator it is (0: off).
pub(crate) fn shown_each() -> u32 {
    perf::generation()
}

pub use pill::Limit;

/// Leonida: what holds the frame rate now, for the F1 menu; none while it was not measured, or is not clear.
pub fn limit() -> Option<Limit> {
    pill::limit()
}

/// Leonida: this run's picture preset is the PS5 Pro's, over the Series X's values: F3's panel names it as the F1 menu
/// does.
pub fn ps5_pro_preset() {
    panel::PS5_PRO.store(true, Ordering::Relaxed);
}

/// Shows no panel in the middle from the next present on.
pub fn hide() {
    take_away(Place::Middle);
}

/// Shows in the corner, from the next present on, the picture `painter` paints.
pub(crate) fn show_painted_in_corner(painter: Painter) {
    put_content(Place::Corner, Content::Painted(painter));
}

/// Shows no panel in the corner from the next present on.
pub(crate) fn hide_corner() {
    take_away(Place::Corner);
}

/// Shows against the right side, from the next present on, the picture
/// `painter` paints (the trainer menu's).
pub(crate) fn show_painted_at_right(painter: Painter) {
    put_content(Place::Right, Content::Painted(painter));
}

/// Shows nothing against the right side from the next present on.
pub(crate) fn hide_right() {
    take_away(Place::Right);
}

/// Shows, from the next present on, the picture painted for the Lua mods,
/// at the place it says.
pub(crate) fn show_mods(painted: Arc<Painted>) {
    let (x, y) = painted.origin;
    *MODS_AT.lock().unwrap_or_else(|e| e.into_inner()) = (x.max(0) as u32, y.max(0) as u32);
    put_content(Place::Mods, Content::Ready(painted));
}

/// Shows nothing of the Lua mods from the next present on.
pub(crate) fn hide_mods() {
    take_away(Place::Mods);
}

/// Where F3's picture `(w, h)` goes in an output `(width, height)`: at the
/// upper left of the title's picture, over the title's own bars where it is
/// low enough for the room there (the pill), else under them (the panel:
/// `leonida_menu::hud::corner`). The title's picture stands in the middle of
/// the output, `squeezed` across and down ([`squeeze_of`]); F3's is moved in
/// where it would pass an edge.
fn corner_at((w, h): (u32, u32), (width, height): (u32, u32), squeezed: (u32, u32)) -> (u32, u32) {
    let (x, y) = leonida_menu::hud::corner((width, height));
    let inside = |at: f32, long: u32, by: u32, taken: u32| {
        let by = by as f32 / 4096.0;
        let at = long as f32 * (1.0 - by) / 2.0 + at * by;
        (at.round() as u32).min(long.saturating_sub(taken))
    };
    let bars = inside(leonida_menu::hud::bars_top(height), height, squeezed.1, 0);
    let y = bars.checked_sub(h + 1).unwrap_or_else(|| inside(y, height, squeezed.1, h));
    (inside(x, width, squeezed.0, w), y)
}

/// Whether a panel is to be drawn.
pub(crate) fn shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

/// A panel drawn: `width` x `height` pixels, RGBA, rows top to bottom: blended
/// over the frame by their alpha where the pass for it can be made (`blend`),
/// else copied without it. Shared with who painted it, not copied to be read.
pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Arc<Vec<[u8; 4]>>,
}

/// A picture as it is laid over the frame: `outer` pixels, all of the colour
/// `ground` but for the rectangle `inner` at `inner_at`, whose pixels it has.
pub(crate) struct Drawing {
    outer: (u32, u32),
    inner_at: (u32, u32),
    inner: (u32, u32),
    ground: [u8; 4],
    pixels: Arc<Vec<[u8; 4]>>,
}

impl Drawing {
    /// One that has all its pixels.
    fn solid(picture: Picture) -> Drawing {
        let size = (picture.width, picture.height);
        Drawing { outer: size, inner_at: (0, 0), inner: size, ground: [0; 4], pixels: picture.pixels }
    }

    /// `sheet` for an output `(w, h)`, made `by` as wide and as high ([`squeeze`]).
    fn of(sheet: Sheet, (w, h): (u32, u32), by: (f32, f32)) -> Option<Drawing> {
        if !sheet.fits((w, h)) {
            return None;
        }
        if by == (1.0, 1.0) {
            let Sheet { at, size, pixels, ground } = sheet;
            return Some(Drawing { outer: (w, h), inner_at: at, inner: size, ground, pixels: Arc::new(pixels) });
        }
        // Each pixel is then the mean of several of the whole picture, those at the cards' edges of both: made whole, and
        // what is of one colour around it left out after.
        let whole = Picture { width: w, height: h, pixels: Arc::new(sheet.whole(w, h)) };
        Some(Drawing::trimmed(squeeze(whole, by.0, by.1)))
    }

    /// `picture` without the rows and columns at its edges that have the colour of its corner alone.
    fn trimmed(picture: Picture) -> Drawing {
        let (w, h) = (picture.width as usize, picture.height as usize);
        let ground = picture.pixels[0];
        let mut found: Option<[usize; 4]> = None;
        for (y, row) in picture.pixels.chunks_exact(w).enumerate() {
            let Some(left) = row.iter().position(|p| *p != ground) else { continue };
            let right = row.iter().rposition(|p| *p != ground).unwrap_or(left);
            let [x0, x1, y0, _] = found.unwrap_or([left, right, y, y]);
            found = Some([x0.min(left), x1.max(right), y0, y]);
        }
        // (All of one colour: one pixel of it.)
        let [x0, x1, y0, y1] = found.unwrap_or([0; 4]);
        if (x0, x1, y0, y1) == (0, w - 1, 0, h - 1) {
            return Drawing::solid(picture);
        }
        let rows = picture.pixels.chunks_exact(w).skip(y0).take(y1 - y0 + 1);
        let pixels = rows.flat_map(|row| &row[x0..=x1]).copied().collect();
        Drawing {
            outer: (picture.width, picture.height),
            inner_at: (x0 as u32, y0 as u32),
            inner: ((x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32),
            ground,
            pixels: Arc::new(pixels),
        }
    }

    /// Every pixel of it.
    fn whole(&self) -> Picture {
        let pixels = if self.inner == self.outer {
            self.pixels.clone()
        } else {
            let sheet = Sheet { at: self.inner_at, size: self.inner, pixels: self.pixels.to_vec(), ground: self.ground };
            Arc::new(sheet.whole(self.outer.0, self.outer.1))
        };
        Picture { width: self.outer.0, height: self.outer.1, pixels }
    }
}

/// How a back buffer's texel is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Texel {
    Rgba8,
    Bgra8,
    Rgb10a2,
    /// Four half floats; the colours are made linear.
    Rgba16f,
}

impl Texel {
    pub(crate) fn bytes(self) -> usize {
        if self == Texel::Rgba16f { 8 } else { 4 }
    }
}

/// An f32 in [0, 1] as an IEEE half (normal values and zero only).
fn half(v: f32) -> u16 {
    if v <= 0.0 {
        return 0;
    }
    let bits = v.to_bits();
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    if exp <= 0 {
        return 0;
    }
    ((exp as u16) << 10) | ((bits >> 13) & 0x3FF) as u16
}

/// Writes `picture` into `to`, rows `pitch` bytes apart, as `texel`s.
/// The colours are display values: stored as they are in the eight- and
/// ten-bit formats (which the title's frame fills with display values),
/// made linear for the float one.
///
/// # Safety
/// `to` must be writable for `pitch * picture.height` bytes, and `pitch`
/// at least `picture.width * texel.bytes()`.
pub(crate) unsafe fn encode(picture: &Picture, texel: Texel, to: *mut u8, pitch: usize) {
    let linear = |v: u8| {
        let c = f32::from(v) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    for y in 0..picture.height as usize {
        let row = &picture.pixels[y * picture.width as usize..(y + 1) * picture.width as usize];
        // SAFETY: inside the caller's rows.
        let out = unsafe { to.add(y * pitch) };
        for (x, &[r, g, b, _]) in row.iter().enumerate() {
            // SAFETY: as above; `x` is below the width.
            unsafe {
                match texel {
                    Texel::Rgba8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([r, g, b, 255]),
                    Texel::Bgra8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([b, g, r, 255]),
                    Texel::Rgb10a2 => {
                        let ten = |v: u8| u32::from(v) * 1023 / 255;
                        let v = ten(r) | ten(g) << 10 | ten(b) << 20 | 3 << 30;
                        out.add(4 * x).cast::<u32>().write_unaligned(v);
                    }
                    Texel::Rgba16f => {
                        let v = [half(linear(r)), half(linear(g)), half(linear(b)), half(1.0)];
                        out.add(8 * x).cast::<[u16; 4]>().write_unaligned(v);
                    }
                }
            }
        }
    }
}

/// The picture to draw at `place`, with its number, unless it is the one
/// numbered `drawn`. Painted outside the place's lock, which showing takes.
fn picture(
    place: Place,
    drawn: u64,
    output: (u32, u32),
    squeeze_by: (f32, f32),
) -> Option<(u64, Drawing, Option<PresentAck>)> {
    let (number, panel) = {
        let panel = SLOTS[place as usize].panel.lock().unwrap_or_else(|e| e.into_inner());
        let (number, panel) = panel.as_ref()?;
        if *number == drawn {
            return None;
        }
        (*number, panel.clone())
    };
    let mut by = squeeze_by;
    let (width, height, pixels, ack) = match panel {
        Content::Ready(painted) => {
            // Squeezed already by who painted it, but for the first one or when the window has just changed.
            let (x, y) = painted.squeeze;
            by = (by.0 * 4096.0 / x as f32, by.1 * 4096.0 / y as f32);
            (painted.width, painted.height, painted.pixels.clone(), None)
        }
        Content::Painted(paint) => {
            let (w, h, pixels) = paint(output.0, output.1)?;
            (w, h, Arc::new(pixels), None)
        }
        Content::Tracked(paint) => {
            let start = std::time::Instant::now();
            let (sheet, ack) = paint(output.0, output.1)?;
            let pixels = sheet.fits(output).then(|| sheet.whole(output.0, output.1))?;
            painting::told::painted(false, start.elapsed(), pixels.len() as u64 * 4, output);
            (output.0, output.1, Arc::new(pixels), Some(ack))
        }
    };
    if width == 0 || height == 0 || pixels.len() != width.checked_mul(height)? as usize {
        return None;
    }
    let picture = Picture { width, height, pixels };
    Some((number, Drawing::solid(squeeze(picture, by.0, by.1)), ack))
}

/// `picture` made `fx` as wide and `fy` as high (`leonida_menu::overlay::squeezed`):
/// the window stretches the swap chain's buffer to another shape (a monitor wider than
/// 16:9), and the title's picture is drawn narrower to make up for it
/// (`planes::aspect_viewport`); so is a panel, or the window would stretch it.
fn squeeze(picture: Picture, fx: f32, fy: f32) -> Picture {
    match leonida_menu::overlay::squeezed(&picture.pixels, (picture.width, picture.height), (fx, fy)) {
        Some((width, height, pixels)) => Picture { width, height, pixels: Arc::new(pixels) },
        None => picture,
    }
}

/// How much narrower and lower than an output `width` x `height` a painted
/// picture is shown, 1.0 each when the window has the output's shape: what a
/// point of the window goes back through to fall on the picture.
pub fn painted_squeeze(width: u32, height: u32) -> (f32, f32) {
    let sq = squeeze_of(width, height);
    (sq.0 as f32 / 4096.0, sq.1 as f32 / 4096.0)
}

/// How much narrower (or lower) a panel is drawn on an output `width` x `height`, so that
/// the window's stretch gives it back its shape, in 4096ths: `(4096, 4096)` when the
/// window has the buffer's shape.
fn squeeze_of(width: u32, height: u32) -> (u32, u32) {
    match crate::planes::aspect_viewport([width, height]) {
        Some(vp) if width > 0 && height > 0 => (
            ((vp.Width / width as f32) * 4096.0).round().clamp(256.0, 4096.0) as u32,
            ((vp.Height / height as f32) * 4096.0).round().clamp(256.0, 4096.0) as u32,
        ),
        _ => (4096, 4096),
    }
}

pub(crate) use copy::record;

/// A painted picture blended over the back buffer by each pixel's alpha:
/// one triangle whose pixel shader reads the picture from a buffer, the
/// PC's or the card's (adapted from a GPL-3.0-or-later port, docs/credits.md).
mod blend {
    use std::sync::{Mutex, OnceLock};

    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::core::s;

    use crate::host::{Host, transition};

    const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=14, b0), SRV(t0)"
cbuffer Set : register(b0) { uint left; uint top; uint pitch; uint linear_light; uint wide; uint high; uint pq; float paper_white; float opacity; uint in_left; uint in_top; uint in_wide; uint in_high; uint ground; };
ByteAddressBuffer picture : register(t0);
static const float PQ_M1 = 0.1593017578125, PQ_M2 = 78.84375;
static const float PQ_C1 = 0.8359375, PQ_C2 = 18.8515625, PQ_C3 = 18.6875;
static const float3x3 BT709_TO_BT2020 = {
    0.6274039, 0.3292830, 0.0433131,
    0.0690973, 0.9195404, 0.0113623,
    0.0163914, 0.0880133, 0.8955953,
};
[RootSignature(RS)]
float4 corner(uint i : SV_VertexID) : SV_Position {
    return float4(float(i & 1) * 4.0 - 1.0, float(i >> 1) * 4.0 - 1.0, 0.0, 1.0);
}
[RootSignature(RS)]
float4 shade(float4 at : SV_Position) : SV_Target {
    // Kept inside the picture: helper lanes past its edge must not read
    // outside the buffer (a root view has no bounds check).
    int2 p = clamp(int2(at.xy) - int2(left, top), int2(0, 0), int2(wide, high) - 1) - int2(in_left, in_top);
    uint word = ground;
    [branch] if (all(p >= 0) && all(p < int2(in_wide, in_high))) {
        word = picture.Load(uint(p.y) * pitch + uint(p.x) * 4);
    }
    float4 c = float4(word & 255, (word >> 8) & 255, (word >> 16) & 255, word >> 24) / 255.0;
    if (linear_light != 0) {
        float3 lo = c.rgb / 12.92;
        float3 hi = pow((c.rgb + 0.055) / 1.055, 2.4);
        c.rgb = lerp(hi, lo, step(c.rgb, 0.04045));
    }
    if (pq != 0) {
        c.rgb = mul(BT709_TO_BT2020, pow(c.rgb, 2.2)) * (paper_white / 10000.0);
        float3 q = pow(saturate(c.rgb), PQ_M1);
        c.rgb = pow((PQ_C1 + PQ_C2 * q) / (1 + PQ_C3 * q), PQ_M2);
    }
    c.a *= opacity;
    return c;
}
"#;

    struct Pass {
        root: ID3D12RootSignature,
        vs: Vec<u8>,
        ps: Vec<u8>,
        made: Mutex<Vec<(i32, Option<ID3D12PipelineState>)>>,
    }
    // SAFETY: D3D12 objects are free-threaded.
    unsafe impl Send for Pass {}
    // SAFETY: as above.
    unsafe impl Sync for Pass {}

    fn make_pass(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let vs = crate::host::compile(SOURCE, s!("corner"), s!("vs_5_1"))?;
        let ps = crate::host::compile(SOURCE, s!("shade"), s!("ps_5_1"))?;
        // SAFETY: the root signature is inside the pixel shader.
        let root = unsafe { device.CreateRootSignature(0, &ps[..])? };
        Ok(Pass { root, vs, ps, made: Mutex::default() })
    }

    fn pass(host: &Host) -> Option<&'static Pass> {
        static PASS: OnceLock<Option<Pass>> = OnceLock::new();
        PASS.get_or_init(|| make_pass(&host.device)
            .inspect_err(|e| tracing::warn!(error = %e, "overlay: no blend pass, the menu is drawn solid"))
            .ok())
            .as_ref()
    }

    fn pipeline(device: &ID3D12Device, pass: &Pass, format: DXGI_FORMAT) -> Option<ID3D12PipelineState> {
        let mut made = pass.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, p)) = made.iter().find(|m| m.0 == format.0) {
            return p.clone();
        }
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() };
        let mut blend = D3D12_BLEND_DESC::default();
        blend.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D12_BLEND_SRC_ALPHA,
            DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ZERO,
            DestBlendAlpha: D3D12_BLEND_ONE,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            RenderTargetWriteMask: 0x7,
            ..Default::default()
        };
        let mut formats = [DXGI_FORMAT(0); 8];
        formats[0] = format;
        // SAFETY: the description points at live data and never releases its pointer.
        let p = unsafe {
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&pass.root),
                VS: code(&pass.vs[..]),
                PS: code(&pass.ps[..]),
                BlendState: blend,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: formats,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            device.CreateGraphicsPipelineState::<ID3D12PipelineState>(&desc)
        }
        .inspect_err(|e| tracing::warn!(error = %e, format = format.0, "overlay: no blend pipeline for this format"))
        .ok();
        made.push((format.0, p.clone()));
        p
    }

    fn takes(format: DXGI_FORMAT) -> bool {
        [DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT]
            .contains(&format)
    }

    /// Whether a picture can be blended over a back buffer of `format`.
    pub(super) fn ready(host: &Host, format: DXGI_FORMAT) -> bool {
        takes(format) && pass(host).is_some_and(|p| pipeline(&host.device, p, format).is_some())
    }

    /// A picture to lay over the frame: its RGBA rows, `pitch` bytes apart, its size and place,
    /// and how solid it is as a whole (0 to 1).
    pub(super) struct Quad<'a> {
        pub(super) picture: &'a ID3D12Resource,
        pub(super) pitch: u32,
        pub(super) at: (u32, u32),
        pub(super) size: (u32, u32),
        pub(super) opacity: f32,
        /// The part of it, from its own corner, that `picture` has the pixels of: its place and size.
        pub(super) part: ((u32, u32), (u32, u32)),
        /// The colour of the rest.
        pub(super) ground: [u8; 4],
    }

    impl<'a> Quad<'a> {
        /// One whose every pixel is in `picture`.
        pub(super) fn solid(picture: &'a ID3D12Resource, at: (u32, u32), size: (u32, u32), opacity: f32) -> Quad<'a> {
            Quad { picture, pitch: size.0 * 4, at, size, opacity, part: ((0, 0), size), ground: [0; 4] }
        }

        /// What the program is given.
        fn words(&self, linear: u32, pq: u32, white: u32) -> [u32; 14] {
            let (mut at, mut size, mut part) = (self.at, self.size, self.part);
            if self.ground[3] == 0 {
                // Nothing to lay around the part.
                (at, size) = ((at.0 + part.0.0, at.1 + part.0.1), part.1);
                part.0 = (0, 0);
            }
            let (w, h) = (size.0.max(1), size.1.max(1));
            let opacity = self.opacity.clamp(0.0, 1.0).to_bits();
            let ground = u32::from_le_bytes(self.ground);
            [at.0, at.1, self.pitch, linear, w, h, pq, white, opacity, part.0.0, part.0.1, part.1.0, part.1.1, ground]
        }
    }

    /// Records the pictures blended over `back` (a copy destination, left so), the later ones over the earlier: the back buffer is made a
    /// target once for them all. Those past its edges are left out.
    pub(super) fn draw_all(
        host: &Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        (width, height): (u32, u32),
        quads: &[Quad<'_>],
    ) -> bool {
        if !takes(format) {
            return false;
        }
        let linear = u32::from(format == DXGI_FORMAT_R16G16B16A16_FLOAT);
        let pq = u32::from(format == DXGI_FORMAT_R10G10B10A2_UNORM && crate::hdr::hdr_active());
        let white = crate::hdr::paper_white().to_bits();
        let quads: Vec<(&ID3D12Resource, [u32; 14])> = quads
            .iter()
            .filter(|q| q.at.0 < width && q.at.1 < height)
            .map(|q| (q.picture, q.words(linear, pq, white)))
            .collect();
        if quads.is_empty() {
            return false;
        }
        let Some(pass) = pass(host) else { return false };
        let Some(pipeline) = pipeline(&host.device, pass, format) else { return false };
        let rtv = host.rtv(0, Some(back), None);
        record_draw(list, back, rtv, pass, &pipeline, (width, height), &quads);
        true
    }

    fn record_draw(
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        rtv: D3D12_CPU_DESCRIPTOR_HANDLE,
        pass: &Pass,
        pipeline: &ID3D12PipelineState,
        (width, height): (u32, u32),
        quads: &[(&ID3D12Resource, [u32; 14])],
    ) {
        // SAFETY: an open list; live resources; the pass lives as long as the process.
        unsafe {
            list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            list.SetGraphicsRootSignature(&pass.root);
            list.SetPipelineState(pipeline);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.RSSetViewports(&[D3D12_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]);
            list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(4));
            for (picture, words) in quads {
                let (at, size) = ((words[0], words[1]), (words[4], words[5]));
                list.RSSetScissorRects(&[RECT {
                    left: at.0 as i32,
                    top: at.1 as i32,
                    right: (at.0 + size.0).min(width) as i32,
                    bottom: (at.1 + size.1).min(height) as i32,
                }]);
                list.SetGraphicsRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
                list.SetGraphicsRootShaderResourceView(1, picture.GetGPUVirtualAddress());
                list.DrawInstanced(3, 1, 0, 0);
            }
            list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST)]);
        }
    }

    /// [`draw_all`] over a target of the tests' own, 8 bits a colour; the pass and its pipeline, to keep until the list has
    /// run.
    #[cfg(test)]
    pub(super) fn draw_offscreen(
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        rtv: D3D12_CPU_DESCRIPTOR_HANDLE,
        output: (u32, u32),
        quads: &[Quad<'_>],
    ) -> (ID3D12RootSignature, ID3D12PipelineState) {
        let pass = make_pass(device).expect("compile the production overlay blend shader");
        let pso = pipeline(device, &pass, DXGI_FORMAT_R8G8B8A8_UNORM).unwrap();
        let quads: Vec<_> = quads.iter().map(|q| (q.picture, q.words(0, 0, 0))).collect();
        record_draw(list, back, rtv, &pass, &pso, output, &quads);
        (pass.root, pso)
    }
}

#[cfg(test)]
mod hardware;

/// The drawn panels laid over the back buffer (D3D12).
mod copy {
    use std::sync::Mutex;

    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    use super::oncard::{Buffer, Keep, LEAST, OnCard};
    use super::{Drawing, PLACES, Place, SLOTS, Texel, corner_at, encode, painting, picture, squeeze_of};

    /// A drawing in an upload buffer: its pixels as RGBA to blend over the frame
    /// or, where that cannot be, all of it as a texture of the back buffer's
    /// format to copy.
    pub(super) struct Filled {
        /// None once the pixels are read from the card.
        upload: Option<ID3D12Resource>,
        footprint: D3D12_SUBRESOURCE_FOOTPRINT,
        blend: bool,
        /// The whole of it, and the part whose pixels it has ([`Drawing`]).
        outer: (u32, u32),
        inner_at: (u32, u32),
        ground: [u8; 4],
    }

    impl Filled {
        pub(super) fn bytes(&self) -> u64 {
            u64::from(self.footprint.RowPitch) * u64::from(self.footprint.Height)
        }

        #[cfg(test)]
        pub(super) fn nothing() -> Filled {
            Filled { upload: None, footprint: Default::default(), blend: true, outer: (0, 0), inner_at: (0, 0), ground: [0; 4] }
        }
    }

    /// A place's drawn panel, for one output, and its number. A changed one is
    /// drawn into a new buffer; the one before lives on with the lists that read
    /// it.
    struct Drawn {
        output: painting::Output,
        number: u64,
        filled: Option<Filled>,
        card: OnCard,
        /// A buffer on the card of a panel no longer shown, for the next.
        spare: Option<std::sync::Arc<Buffer>>,
        /// The presents that drew this one.
        presents: u32,
        ack: Option<super::PresentAck>,
    }

    pub(crate) struct Recorded {
        pub(crate) keep: Keep,
        pub(crate) ack: Option<super::PresentAck>,
    }

    static DRAWN: [Mutex<Option<Drawn>>; 4] = [const { Mutex::new(None) }; 4];

    /// The panel at `place` is shown no more: its buffers go once no list reads them.
    pub(super) fn let_go(place: Place) {
        let gone = DRAWN[place as usize].lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(gone);
    }

    fn texel(format: DXGI_FORMAT) -> Option<Texel> {
        Some(match format {
            DXGI_FORMAT_R8G8B8A8_UNORM => Texel::Rgba8,
            DXGI_FORMAT_B8G8R8A8_UNORM => Texel::Bgra8,
            DXGI_FORMAT_R10G10B10A2_UNORM => Texel::Rgb10a2,
            DXGI_FORMAT_R16G16B16A16_FLOAT => Texel::Rgba16f,
            _ => return None,
        })
    }

    /// Records into `list` the panels shown over `back` (in the
    /// copy-destination state, `width` x `height` of `format`), drawing a panel
    /// first if it changed. Returns the buffers it reads, which the caller keeps
    /// until the list has run; `None` if nothing was recorded.
    pub(crate) fn record(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        width: u32,
        height: u32,
    ) -> Option<Recorded> {
        texel(format)?;
        let mut recorded = Recorded { keep: Keep::default(), ack: None };
        for place in PLACES {
            if SLOTS[place as usize].shown.load(std::sync::atomic::Ordering::Acquire)
                && let Some((keep, ack)) = record_one(host, list, back, format, width, height, place)
            {
                recorded.keep.add(keep);
                if place == Place::Middle {
                    recorded.ack = ack;
                }
            }
        }
        if super::sprites::shown() {
            recorded.keep.buffers.extend(super::sprites::record(host, list, back, format, (width, height)));
        }
        (!recorded.keep.is_empty()).then_some(recorded)
    }

    /// `drawing` in an upload buffer, for a back buffer of `format`.
    pub(super) fn fill(host: &crate::host::Host, format: DXGI_FORMAT, drawing: &Drawing) -> Option<Filled> {
        let footprint = |format, (width, height), pitch: u64| D3D12_SUBRESOURCE_FOOTPRINT {
            Format: format, Width: width, Height: height, Depth: 1, RowPitch: pitch as u32,
        };
        if super::blend::ready(host, format) {
            let pitch = u64::from(drawing.inner.0) * 4;
            let (resource, data) = host.upload_buffer(crate::hostmem::Pool::Upload, pitch * u64::from(drawing.inner.1))?;
            // SAFETY: the new buffer, mapped, holds the drawing's rows; nothing reads it yet.
            unsafe { std::ptr::copy_nonoverlapping(drawing.pixels.as_ptr().cast::<u8>(), data, drawing.pixels.len() * 4) };
            return Some(Filled {
                upload: Some(resource),
                footprint: footprint(DXGI_FORMAT_R8G8B8A8_UNORM, drawing.inner, pitch),
                blend: true,
                outer: drawing.outer,
                inner_at: drawing.inner_at,
                ground: drawing.ground,
            });
        }
        let texel = texel(format)?;
        let picture = drawing.whole();
        let pitch = (picture.width as u64 * texel.bytes() as u64).next_multiple_of(u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT));
        let (resource, data) = host.upload_buffer(crate::hostmem::Pool::Upload, pitch * u64::from(picture.height))?;
        // SAFETY: the new buffer, mapped, is `pitch` bytes a row for the
        // picture's rows, and nothing reads it yet.
        unsafe { encode(&picture, texel, data, pitch as usize) };
        Some(Filled {
            upload: Some(resource),
            footprint: footprint(format, (picture.width, picture.height), pitch),
            blend: false,
            outer: drawing.outer,
            inner_at: (0, 0),
            ground: [0; 4],
        })
    }

    /// [`record`] for the panel at `place`.
    #[allow(clippy::too_many_arguments)]
    fn record_one(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        width: u32,
        height: u32,
        place: Place,
    ) -> Option<(Keep, Option<super::PresentAck>)> {
        let mut drawn = DRAWN[place as usize].lock().unwrap_or_else(|e| e.into_inner());
        // (Hidden since the caller looked, and its buffers let go: nothing would let go of new ones.)
        if !SLOTS[place as usize].shown.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
        let sq = squeeze_of(width, height);
        if place == Place::Mods {
            leonida_menu::overlay::set_squeeze(sq);
        }
        let output = (width, height, format.0, sq);
        if drawn.as_ref().is_some_and(|d| d.output != output) {
            *drawn = None;
        }
        let d = drawn.get_or_insert_with(|| Drawn {
            output, number: 0, filled: None, card: OnCard::default(), spare: None, presents: 0, ack: None,
        });
        let new = if place == Place::Middle && painting::here() {
            painting::newest(d.number, output).map(|made| (made.number, made.filled, Some(made.ack)))
        } else {
            let by = (sq.0 as f32 / 4096.0, sq.1 as f32 / 4096.0);
            match picture(place, d.number, (width, height), by) {
                Some((number, drawing, ack)) => Some((number, fill(host, format, &drawing)?, ack)),
                None => None,
            }
        };
        if let Some((number, filled, ack)) = new {
            if let Some(buffer) = d.card.leave() {
                d.spare = Some(buffer);
            }
            (d.number, d.filled, d.ack, d.presents) = (number, Some(filled), ack, 0);
        }
        let filled = d.filled.as_mut()?;
        let (w, h) = filled.outer;
        if w > width || h > height {
            return None;
        }
        let at = match place {
            Place::Middle => ((width - w) / 2, (height - h) / 2),
            Place::Corner => corner_at((w, h), (width, height), sq),
            Place::Right => super::trainer::place(super::trainer::scale(height), (w, h), (width, height)),
            Place::Mods => super::mods_at(*super::MODS_AT.lock().unwrap_or_else(|e| e.into_inner()), (w, h), (width, height), sq),
        };
        let mut keep = Keep::default();
        if !filled.blend {
            let buffer = filled.upload.as_ref()?;
            copied(list, back, buffer, filled.footprint, at);
            keep.buffers.push(buffer.clone());
            return Some((keep, d.ack.clone()));
        }
        let bytes = filled.bytes();
        if super::apart() && bytes >= LEAST {
            d.card.settle();
            if d.card.there().is_some() {
                filled.upload = None;
            } else if d.presents > 0
                && matches!(d.card, OnCard::Not)
                && let Some(upload) = &filled.upload
            {
                d.card.send(&host.device, list, upload, bytes, &mut d.spare, &mut keep);
            }
        }
        d.presents = d.presents.saturating_add(1);
        let on_card = d.card.there();
        let quad = super::blend::Quad {
            picture: match on_card {
                Some(buffer) => buffer.resource(),
                None => filled.upload.as_ref()?,
            },
            pitch: filled.footprint.RowPitch,
            at,
            size: filled.outer,
            opacity: 1.0,
            part: (filled.inner_at, (filled.footprint.Width, filled.footprint.Height)),
            ground: filled.ground,
        };
        if !super::blend::draw_all(host, list, back, format, (width, height), &[quad]) {
            // (What was sent to the card is on the list all the same.)
            return (!keep.is_empty()).then_some((keep, None));
        }
        if place == Place::Middle {
            painting::told::read(on_card.is_some(), bytes);
        }
        match on_card {
            Some(buffer) => keep.card.push(buffer.clone()),
            None => keep.buffers.extend(filled.upload.clone()),
        }
        Some((keep, d.ack.clone()))
    }

    /// Records the copy of `buffer`, laid out as `footprint` says, into `back` at `at`.
    fn copied(
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        buffer: &ID3D12Resource,
        footprint: D3D12_SUBRESOURCE_FOOTPRINT,
        at: (u32, u32),
    ) {
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: footprint },
            },
        };
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(back) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        // SAFETY: an open list; the back buffer is a copy destination and
        // holds the footprint at `at`; the caller keeps the buffer until
        // the list has run.
        unsafe { list.CopyTextureRegion(&to, at.0, at.1, 0, &from, None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_mods_painted_is_shown_without_a_copy_of_it() {
        let pixels = Arc::new(vec![[9, 8, 7, 128]; 6]);
        let painted = |squeeze| Arc::new(Painted { origin: (40, 30), width: 3, height: 2, pixels: pixels.clone(), squeeze });
        show_mods(painted((4096, 4096)));
        assert_eq!(*MODS_AT.lock().unwrap(), (40, 30));
        let (number, drawing, ack) = picture(Place::Mods, 0, (1920, 1080), (1.0, 1.0)).unwrap();
        assert!(Arc::ptr_eq(&drawing.pixels, &pixels) && ack.is_none());
        assert!(super::picture(Place::Mods, number, (1920, 1080), (1.0, 1.0)).is_none(), "drawn once");
        // The window stretches the buffer across: narrower, in pixels of its own.
        let (_, narrow, _) = super::picture(Place::Mods, 0, (1920, 1080), (2.0 / 3.0, 1.0)).unwrap();
        assert_eq!((narrow.outer, narrow.inner, narrow.pixels.as_slice()), ((2, 2), (2, 2), &[[9, 8, 7, 128]; 4][..]));
        // Painted for that window: as it is.
        show_mods(painted((3072, 4096)));
        let (_, drawing, _) = super::picture(Place::Mods, 0, (1920, 1080), (0.75, 1.0)).unwrap();
        assert!(Arc::ptr_eq(&drawing.pixels, &pixels));
        hide_mods();
    }

    fn a_sheet() -> Sheet {
        let pixels = (0..12u8).map(|i| [i, 200 - i, 3 * i, 90 + i]).collect();
        Sheet { at: (5, 2), size: (4, 3), pixels, ground: [1, 2, 3, 40] }
    }

    #[test]
    fn a_sheet_is_the_whole_picture_with_less_to_send() {
        let whole = a_sheet().whole(16, 9);
        let ground = whole.iter().filter(|p| **p == [1, 2, 3, 40]).count();
        assert_eq!((whole.len(), ground, whole[2 * 16 + 5], whole[4 * 16 + 8]), (144, 132, [0, 200, 0, 90], [11, 189, 33, 101]));
        let drawing = Drawing::of(a_sheet(), (16, 9), (1.0, 1.0)).unwrap();
        assert_eq!((drawing.outer, drawing.inner_at, drawing.pixels.len()), ((16, 9), (5, 2), 12));
        assert_eq!(*drawing.whole().pixels, whole);
        // One that does not lie in the output, or has other pixels than it says, is none.
        assert!(Drawing::of(a_sheet(), (8, 9), (1.0, 1.0)).is_none());
        assert!(Drawing::of(Sheet { size: (4, 4), ..a_sheet() }, (16, 9), (1.0, 1.0)).is_none());
    }

    #[test]
    fn a_squeezed_sheet_is_the_squeezed_whole_picture() {
        for by in [(0.75, 1.0), (1.0, 0.6), (0.31, 0.83)] {
            let whole = Picture { width: 16, height: 9, pixels: Arc::new(a_sheet().whole(16, 9)) };
            let whole = squeeze(whole, by.0, by.1);
            let drawing = Drawing::of(a_sheet(), (16, 9), by).unwrap();
            assert_eq!(drawing.outer, (whole.width, whole.height));
            assert!(drawing.pixels.len() < whole.pixels.len(), "{by:?}");
            assert_eq!(drawing.whole().pixels, whole.pixels, "{by:?}");
        }
        // Nothing but one colour.
        let plain = Picture { width: 3, height: 2, pixels: Arc::new(vec![[7; 4]; 6]) };
        let drawing = Drawing::trimmed(plain);
        assert_eq!((drawing.outer, drawing.inner, drawing.whole().pixels.len()), ((3, 2), (1, 1), 6));
    }

    #[test]
    fn a_picture_copied_without_blending_leaves_its_alpha_out() {
        let picture = Picture { width: 1, height: 2, pixels: Arc::new(vec![[1, 2, 3, 0], [4, 5, 6, 77]]) };
        let encoded = |texel| {
            let mut out = [0u8; 16];
            // SAFETY: two rows of eight bytes at most.
            unsafe { encode(&picture, texel, out.as_mut_ptr(), 8) };
            out
        };
        assert_eq!(encoded(Texel::Rgba8), [1, 2, 3, 255, 0, 0, 0, 0, 4, 5, 6, 255, 0, 0, 0, 0]);
        assert_eq!(encoded(Texel::Bgra8), [3, 2, 1, 255, 0, 0, 0, 0, 6, 5, 4, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn what_the_mods_draw_stands_where_they_said_moved_in_at_the_edges() {
        // The autopilot's banner: 600 x 120 at the top of a 4K output, in its middle.
        let whole = (4096, 4096);
        assert_eq!(super::mods_at((1620, 24), (600, 120), (3840, 2160), whole), (1620, 24));
        // Past the right and bottom edges it moves in; larger than the output it stands at 0.
        assert_eq!(super::mods_at((3500, 2100), (600, 120), (3840, 2160), whole), (3240, 2040));
        assert_eq!(super::mods_at((10, 10), (4000, 120), (3840, 2160), whole), (0, 10));
        // The title's picture between bars over and under it (a 16:10 window) or at its sides (an ultrawide one): the
        // same place of that picture, not of the bars.
        assert_eq!(super::mods_at((3000, 2060), (700, 90), (3840, 2160), (4096, 3686)), (3000, 1962));
        assert_eq!(super::mods_at((3140, 1800), (520, 300), (3840, 2160), (3048, 4096)), (2828, 1800));
    }

    #[test]
    fn f3s_picture_stands_under_the_titles_bars_wherever_its_picture_is() {
        let whole = (4096, 4096);
        assert_eq!(super::corner_at((300, 100), (1920, 1080), whole), (33, 117));
        // The title's picture between bars at the sides (an ultrawide window), then over and under it (a 16:10 one).
        assert_eq!(super::corner_at((300, 100), (2560, 1440), (3048, 4096)), (327 + 33, 156));
        assert_eq!(super::corner_at((300, 100), (1920, 1080), (4096, 3686)), (33, 54 + 105));
        // The pill is low enough to stand over the bars: 22 lines in 1080, 29 in 1440, 44 in 2160.
        assert_eq!(super::corner_at((148, 22), (1920, 1080), whole), (33, 0));
        assert_eq!(super::corner_at((200, 29), (2560, 1440), whole), (44, 1));
        assert_eq!(super::corner_at((300, 44), (3840, 2160), whole), (66, 2));
        assert_eq!(super::corner_at((148, 24), (1920, 1200), (4096, 3686)), (33, 58));
        // Too tall for the room there (a small window, where its letters stay legible): under them.
        assert_eq!(super::corner_at((118, 18), (1280, 720), whole), (22, 78));
        // At the edge where it does not fit.
        assert_eq!(super::corner_at((1900, 1070), (1920, 1080), whole), (20, 10));
        assert_eq!(super::corner_at((2000, 1200), (1920, 1080), whole), (0, 0));
    }

}

#[cfg(test)]
mod acknowledgement_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows::Win32::Foundation::{E_FAIL, S_FALSE, S_OK};

    #[test]
    fn only_a_successful_visible_present_publishes_the_recorded_map() {
        let hits = Arc::new(AtomicUsize::new(0));
        let ack: PresentAck = {
            let hits = hits.clone();
            Arc::new(move || { hits.fetch_add(1, Ordering::Relaxed); })
        };
        acknowledge(E_FAIL, Some(ack.clone()));
        acknowledge(S_FALSE, Some(ack.clone()));
        assert_eq!(hits.load(Ordering::Relaxed), 0);
        acknowledge(S_OK, Some(ack));
        assert_eq!(hits.load(Ordering::Relaxed), 1);
    }
}
