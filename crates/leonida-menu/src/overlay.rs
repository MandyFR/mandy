//! The Lua mods' overlay: a list of texts, rectangles and smooth shapes
//! (`crate::vector`) a mod draws each frame (`crates/leonida-lua`), painted on the CPU as one picture the size of
//! the drawing's bounding box and laid over the presented frame by the
//! renderer in one blended quad (`leonida-gpu`, `host/trainer.rs`), where the
//! trainer menu is.
//!
//! Coordinates are pixels of a 1080-line picture and scale with the
//! picture's height, so a mod's layout is the same at every resolution.
//! A present pays one atomic load (`knobs::work() & LUA_DRAW`) while no mod
//! draws; the list is painted by the mod's own thread when it changes.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::app::{height, system_fonts};
use crate::font::{Atlas, Face, FontSource};
use crate::knobs;
use crate::paint::{Canvas, Colour};
use crate::style::Type;
use crate::vector::{Mask, Shape};

/// Draw commands kept per frame at most; the rest are dropped.
pub const MAX_COMMANDS: usize = 1024;
/// The picture's largest size, in pixels (an 8-bit 4K picture and a bit more).
const MAX_W: i32 = 4096;
const MAX_H: i32 = 2304;
/// Text size when a mod gives none, in pixels of a 1080-line picture.
pub const DEFAULT_SIZE: f32 = 20.0;
const MIN_SIZE: f32 = 6.0;
const MAX_SIZE: f32 = 200.0;
/// Sizes kept as glyph atlases at once.
const ATLASES: usize = 24;

/// One thing to draw. Colours are straight RGBA.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    /// `text` with its top-left corner at (`x`, `y`), `size` pixels tall (the em).
    Text {
        x: f32,
        y: f32,
        text: String,
        size: f32,
        colour: Colour,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        colour: Colour,
    },
    /// Leonida: a text placed by its middle or its end, on its baseline, in a face of its own.
    Label(Label),
    /// Leonida: a line, an arc, a path.
    Shape(Shape),
}

/// Which part of a label is at its `x`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Centre,
    Right,
}

/// Which part of a label is at its `y`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Base {
    #[default]
    Top,
    /// What the letters stand on.
    Line,
    /// Half the height of a figure.
    Middle,
}

/// A text and how it is set.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub size: f32,
    pub colour: Colour,
    pub face: Face,
    pub align: Align,
    pub base: Base,
    /// Every figure as wide as a 0, so that a number that changes stays in its place.
    pub even: bool,
}

impl Label {
    /// How far the pen goes for a character: its cell, and its own width.
    fn step(&self, atlas: &Atlas, c: char) -> Option<(i32, i32)> {
        let own = atlas.glyph(c)?.advance;
        let zero = if self.even && c.is_ascii_digit() { atlas.glyph('0') } else { None };
        Some((zero.map_or(own, |z| z.advance), own))
    }

    /// Its box on the picture, and its baseline.
    fn place(&self, atlas: &Atlas, x: i32, y: i32) -> (i32, i32, i32, i32, i32) {
        let w: i32 = self.text.chars().filter_map(|c| self.step(atlas, c)).map(|(cell, _)| cell).sum();
        let x0 = match self.align {
            Align::Left => x,
            Align::Centre => x - w / 2,
            Align::Right => x - w,
        };
        let line = match self.base {
            Base::Top => y + atlas.ascent,
            Base::Line => y,
            Base::Middle => y + atlas.glyph('0').map_or(0, |g| (g.top + 1) / 2),
        };
        (x0, line - atlas.ascent, x0 + w, line + atlas.descent, line)
    }

    fn paint(&self, canvas: &mut Canvas, atlas: &Atlas, x: i32, line: i32) {
        let mut pen = x;
        for c in self.text.chars() {
            let Some((cell, own)) = self.step(atlas, c) else { continue };
            canvas.text(atlas, pen + (cell - own) / 2, line, c.encode_utf8(&mut [0; 4]), self.colour);
            pen += cell;
        }
    }
}

/// Where a picture is and at what scale it was painted: x, y, width, height.
type Place = (i32, i32, u32, u32, f32);

/// Paints draw lists; keeps the glyph atlases of the sizes it has met.
pub struct Painter {
    fonts: Type,
    mask: Mask,
    /// The last list, and where it was painted.
    last: Vec<Cmd>,
    place: Option<Place>,
    /// The picture as it was after so many of that list's commands: a dash whose figures alone change is not painted
    /// again from its shadow up. With the work it took ([`Mask::spent`]).
    kept: Option<(usize, Vec<u8>, u64)>,
    /// The paintings in a row that could have used a later one, and the fewest commands any of them had in common with
    /// the one before it.
    later: (u32, usize),
    /// The real picture's width and height: nothing is painted past them.
    within: (i32, i32),
    /// [`Painted::squeeze`] of what it paints.
    squeeze: (u32, u32),
}

/// The paintings in a row that have to start alike further than the picture kept before a later one takes its place: a
/// list whose changes start now here, now a little further, would else lose it every other frame.
const LATER: u32 = 16;

/// A painted list: its top-left corner on the picture, its size, and its pixels as the renderer lays them over the
/// frame (RGBA, straight colours, rows from the top).
pub struct Painted {
    pub origin: (i32, i32),
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<Vec<[u8; 4]>>,
    /// How much narrower and lower than asked they are, in 4096ths ([`set_squeeze`]).
    pub squeeze: (u32, u32),
}

/// Shown as painted.
const WHOLE: (u32, u32) = (4096, 4096);

/// The `w` by `h` pixels of `from` made `by.0` as wide and `by.1` as high, each the mean of what it covers; `None` when
/// that is the size they have.
pub fn squeezed(from: &[[u8; 4]], (w, h): (u32, u32), by: (f32, f32)) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let (w, h) = (w as usize, h as usize);
    let nw = ((w as f32 * by.0).round() as usize).clamp(1, w.max(1));
    let nh = ((h as f32 * by.1).round() as usize).clamp(1, h.max(1));
    if nw == w && nh == h {
        return None;
    }
    // Each of `to` taking the mean of the `from` it covers, along one axis.
    fn weights(from: usize, to: usize) -> Vec<Vec<(usize, f32)>> {
        let step = from as f32 / to as f32;
        (0..to)
            .map(|i| {
                let (a, b) = (i as f32 * step, (i + 1) as f32 * step);
                (a.floor() as usize..(b.ceil() as usize).min(from))
                    .map(|j| (j, ((j + 1) as f32).min(b) - (j as f32).max(a)))
                    .filter(|&(_, wt)| wt > 0.0)
                    .map(|(j, wt)| (j, wt / step))
                    .collect()
            })
            .collect()
    }
    // Down first, whole rows at a time, then across.
    let (across, down) = (weights(w, nw), weights(h, nh));
    let mut line = vec![[0f32; 4]; w];
    let mut pixels = Vec::with_capacity(nw * nh);
    for taps in &down {
        line.fill([0.0; 4]);
        for &(j, wt) in taps {
            for (sum, v) in line.as_flattened_mut().iter_mut().zip(from[j * w..][..w].as_flattened()) {
                *sum += f32::from(*v) * wt;
            }
        }
        pixels.extend(across.iter().map(|taps| {
            let mut sum = [0.5f32; 4];
            for &(j, wt) in taps {
                (0..4).for_each(|n| sum[n] += line[j][n] * wt);
            }
            sum.map(|v| v as u8)
        }));
    }
    Some((nw as u32, nh as u32, pixels))
}

/// Premultiplied pixels as straight ones, rounded down.
fn straight(px: &[[u8; 4]]) -> Vec<[u8; 4]> {
    // `v * 255 / a` as a multiplication, exact for all there is of either (a test tries them).
    static OVER: OnceLock<[u32; 256]> = OnceLock::new();
    let over = OVER.get_or_init(|| std::array::from_fn(|a| if a == 0 { 0 } else { (255 << 16) / a as u32 + 1 }));
    px.iter()
        .map(|p| {
            let by = over[usize::from(p[3])];
            let un = |v: u8| (u32::from(v) * by >> 16).min(255) as u8;
            [un(p[0]), un(p[1]), un(p[2]), p[3]]
        })
        .collect()
}

impl Painter {
    pub fn new(source: Box<dyn FontSource + Send>) -> Painter {
        Painter {
            fonts: Type::new(source),
            mask: Mask::default(),
            last: Vec::new(),
            place: None,
            kept: None,
            later: (0, usize::MAX),
            within: (MAX_W, MAX_H),
            squeeze: WHOLE,
        }
    }

    /// The size of the picture the lists are laid over (0: not known). What passes its edges is cut there: the
    /// renderer moves a painting that does not fit, or does not show it.
    pub fn within(&mut self, width: u32, height: u32) {
        let side = |v: u32, most: i32| if v == 0 { most } else { v.min(most as u32) as i32 };
        self.within = (side(width, MAX_W), side(height, MAX_H));
    }

    fn atlas(&mut self, face: Face, px: u32) -> &Atlas {
        self.fonts.make_room(ATLASES, face, px);
        self.fonts.atlas(face, px)
    }

    /// `cmds` painted for a picture whose scale against 1080 lines is
    /// `scale`; `None` when nothing is to be seen.
    pub fn paint(&mut self, cmds: &[Cmd], scale: f32) -> Option<Painted> {
        let scale = if scale.is_finite() {
            scale.clamp(0.25, 8.0)
        } else {
            1.0
        };
        let px_of = |size: f32| {
            let size = if size.is_finite() { size } else { DEFAULT_SIZE };
            (size.clamp(MIN_SIZE, MAX_SIZE) * scale).round().max(6.0) as u32
        };
        let int = |v: f32| (v * scale).round().clamp(-1e6, 1e6) as i32;
        let cmds = &cmds[..cmds.len().min(MAX_COMMANDS)];
        // The letters past Latin-1 (Cyrillic...) the atlases lack: else `?`.
        for cmd in cmds {
            if let Cmd::Text { text, .. } | Cmd::Label(Label { text, .. }) = cmd {
                self.fonts.want(text);
            }
        }
        // Boxes in picture pixels: (x0, y0, x1, y1) and a text's baseline; none for what is not seen.
        let mut boxes = Vec::with_capacity(cmds.len());
        for cmd in cmds {
            boxes.push(match cmd {
                Cmd::Text { x, y, text, size, colour } => (colour[3] != 0 && !text.is_empty()).then(|| {
                    let atlas = self.atlas(Face::Body, px_of(*size));
                    let (w, h, ascent) = (atlas.measure(text), atlas.height(), atlas.ascent);
                    let (x0, y0) = (int(*x), int(*y));
                    (x0, y0, x0 + w, y0 + h, y0 + ascent)
                }),
                Cmd::Label(l) => (l.colour[3] != 0 && !l.text.is_empty())
                    .then(|| l.place(self.atlas(l.face, px_of(l.size)), int(l.x), int(l.y))),
                Cmd::Rect { x, y, w, h, colour } => (colour[3] != 0 && *w > 0.0 && *h > 0.0).then(|| {
                    let (x0, y0) = (int(*x), int(*y));
                    (x0, y0, x0 + int(*w).max(1), y0 + int(*h).max(1), 0)
                }),
                Cmd::Shape(shape) => shape.bounds(scale).map(|(x0, y0, x1, y1)| (x0, y0, x1, y1, 0)),
            });
        }
        // The union of what is drawn, kept on the picture (no negative
        // corner) and within a side's limit.
        let (right, bottom) = self.within;
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &(a, b, c, d, _) in boxes.iter().flatten() {
            if c <= 0 || d <= 0 || a >= right || b >= bottom || c <= a || d <= b {
                continue;
            }
            x0 = x0.min(a.max(0));
            y0 = y0.min(b.max(0));
            x1 = x1.max(c.min(right));
            y1 = y1.max(d.min(bottom));
        }
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        // What this list starts with that the last one did too, painted at the same place.
        let place = Some((x0, y0, w, h, scale));
        let same = if self.place == place {
            cmds.iter().zip(&self.last).take_while(|(a, b)| a == b).count()
        } else {
            0
        };
        let (mut canvas, start, spent) = match &self.kept {
            Some((n, px, spent)) if *n <= same => (Canvas { w: w as i32, h: h as i32, px: px.clone() }, *n, *spent),
            _ => {
                self.kept = None;
                (Canvas::new(w, h), 0, 0)
            }
        };
        // Where the picture is kept for the next lists: at once when none is, else further once it has been of use.
        self.later = if self.kept.is_some() && same > start {
            (self.later.0 + 1, self.later.1.min(same))
        } else {
            (0, usize::MAX)
        };
        let keep = match self.later {
            _ if self.kept.is_none() => same,
            (LATER.., least) => {
                self.later = (0, usize::MAX);
                least
            }
            _ => 0,
        };
        self.mask.spent = spent;
        for (i, (cmd, at)) in cmds.iter().zip(&boxes).enumerate().skip(start) {
            if i == keep && i > start {
                self.kept = Some((i, canvas.px.clone(), self.mask.spent));
            }
            let Some((a, b, c, d, line)) = *at else { continue };
            match cmd {
                Cmd::Text { text, size, colour, .. } => {
                    let atlas = self.atlas(Face::Body, px_of(*size));
                    canvas.text(atlas, a - x0, line - y0, text, *colour);
                }
                Cmd::Label(l) => {
                    l.paint(&mut canvas, self.atlas(l.face, px_of(l.size)), a - x0, line - y0);
                }
                Cmd::Rect { colour, .. } => canvas.fill(a - x0, b - y0, c - x0, d - y0, *colour),
                Cmd::Shape(shape) => shape.paint(&mut canvas, (x0, y0), scale, &mut self.mask),
            }
        }
        (self.last, self.place) = (cmds.to_vec(), place);
        // (Made narrower with their opacity in them: a clear pixel darkens no edge.)
        let px = canvas.px.as_chunks().0;
        let by = (self.squeeze.0 as f32 / 4096.0, self.squeeze.1 as f32 / 4096.0);
        let (width, height, pixels) = match squeezed(px, (w, h), by) {
            Some((w, h, px)) => (w, h, straight(&px)),
            None => (w, h, straight(px)),
        };
        Some(Painted { origin: (x0, y0), width, height, pixels: Arc::new(pixels), squeeze: self.squeeze })
    }
}

/// The newest picture of the overlay and its number.
struct Current {
    version: u64,
    painted: Option<Arc<Painted>>,
}

static CURRENT: Mutex<Current> = Mutex::new(Current {
    version: 0,
    painted: None,
});
static PAINTER: Mutex<Option<Painter>> = Mutex::new(None);
/// The list the newest picture was painted from, and for which size: an unchanged one is not painted again. No present
/// takes it: lists are compared, copied and dropped with [`CURRENT`] free.
static FROM: Mutex<Option<(Vec<Cmd>, (u32, u32, u32))>> = Mutex::new(None);

/// What the mods drew last ([`publish`]) and the renderer's own notice
/// ([`notice`]), laid over them: the overlay shows both.
struct Lists {
    mods: Vec<Cmd>,
    notice: Vec<Cmd>,
}

static LISTS: Mutex<Lists> = Mutex::new(Lists {
    mods: Vec::new(),
    notice: Vec::new(),
});

/// The width of the picture presented (0: not told yet).
static WIDTH: AtomicU32 = AtomicU32::new(0);
/// [`set_squeeze`]'s two, across in the high half.
static SQUEEZE: AtomicU32 = AtomicU32::new(4096 << 16 | 4096);

/// Told by the presenter at each present while something is drawn, with the height it tells [`crate::set_height`] at
/// all of them. (The first picture is painted without, and again at the next frame.)
pub fn set_width(width: u32) {
    if WIDTH.load(Ordering::Relaxed) != width {
        WIDTH.store(width, Ordering::Relaxed);
    }
}

/// How much narrower and lower than painted the renderer shows a picture, in 4096ths, 4096 at most: where the window
/// stretches what is presented, that gives it its shape back. Told while something is drawn, so that the mods' thread
/// does the work and not the present.
pub fn set_squeeze((across, down): (u32, u32)) {
    SQUEEZE.store(across.clamp(1, 4096) << 16 | down.clamp(1, 4096), Ordering::Relaxed);
}

/// Sets what the overlay shows from the next present on: `cmds` (an empty
/// list: nothing), with the renderer's notice ([`notice`]) over them.
/// Called by the mods' thread once a frame, and only paints when the list
/// or the picture's height changed.
pub fn publish(cmds: &[Cmd]) {
    publish_lists(cmds, height(), || system_fonts());
}

fn publish_lists(cmds: &[Cmd], height: u32, source: impl FnOnce() -> Box<dyn FontSource + Send>) {
    let mut lists = LISTS.lock().unwrap_or_else(|e| e.into_inner());
    if lists.mods != cmds {
        lists.mods = cmds.to_vec();
    }
    show(&lists, height, source);
}

/// Sets the renderer's own notice (`leonida-gpu`: a warning for the player,
/// such as Windows running low on memory), shown over what the mods draw
/// until it is set again; an empty list takes it away. Called again with
/// the same list it only paints if the picture's height changed.
pub fn notice(cmds: &[Cmd]) {
    notice_with(cmds, height(), || system_fonts());
}

fn notice_with(cmds: &[Cmd], height: u32, source: impl FnOnce() -> Box<dyn FontSource + Send>) {
    let mut lists = LISTS.lock().unwrap_or_else(|e| e.into_inner());
    if lists.notice != cmds {
        lists.notice = cmds.to_vec();
    }
    show(&lists, height, source);
}

/// Paints the mods' list and the notice as one (the notice last: on top).
fn show(lists: &Lists, height: u32, source: impl FnOnce() -> Box<dyn FontSource + Send>) {
    if lists.notice.is_empty() {
        publish_with(&lists.mods, height, source);
    } else {
        // The notice is kept whole: the mods' list gives way to it at the cap.
        let room = MAX_COMMANDS.saturating_sub(lists.notice.len());
        let mut all = lists.mods[..lists.mods.len().min(room)].to_vec();
        all.extend_from_slice(&lists.notice);
        publish_with(&all, height, source);
    }
}

fn publish_with(cmds: &[Cmd], height: u32, source: impl FnOnce() -> Box<dyn FontSource + Send>) {
    let mut from = FROM.lock().unwrap_or_else(|e| e.into_inner());
    if cmds.is_empty() {
        if from.take().is_some() {
            // (The window may take another shape before something is drawn again.)
            set_squeeze(WHOLE);
            show_picture(None);
        }
        return;
    }
    let cmds = &cmds[..cmds.len().min(MAX_COMMANDS)];
    let squeeze = SQUEEZE.load(Ordering::Relaxed);
    let size = (WIDTH.load(Ordering::Relaxed), height, squeeze);
    if from.as_ref().is_some_and(|(c, s)| c == cmds && *s == size) {
        return;
    }
    // Painted with `CURRENT` free: a present ([`frame`]) shows the picture before meanwhile, and never waits for a
    // painting. Two are not painted at once: the callers hold `LISTS`.
    let painted = {
        let mut painter = PAINTER.lock().unwrap_or_else(|e| e.into_inner());
        let painter = painter.get_or_insert_with(|| Painter::new(source()));
        painter.within(size.0, size.1);
        painter.squeeze = (squeeze >> 16, squeeze & 0xFFFF);
        painter.paint(cmds, height.max(1) as f32 / 1080.0)
    };
    *from = Some((cmds.to_vec(), size));
    show_picture(painted);
}

/// Puts `painted` (none: nothing) in the place of the newest picture, for the next present.
fn show_picture(painted: Option<Painted>) {
    let painted = painted.map(Arc::new);
    let before = {
        let mut now = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        now.version += 1;
        knobs::set_work(knobs::LUA_DRAW, painted.is_some());
        std::mem::replace(&mut now.painted, painted)
    };
    // Some megabytes to give back: not while a present may wait.
    drop(before);
}

/// What a present draws for the mods, while `knobs::work()` says [`knobs::LUA_DRAW`]: the newest picture and its
/// number, another whenever the picture is.
pub fn frame() -> Option<(u64, Arc<Painted>)> {
    let now = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    Some((now.version, now.painted.clone()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Dots;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Cmd {
        Cmd::Rect {
            x,
            y,
            w,
            h,
            colour: [255, 0, 0, 255],
        }
    }

    fn pixel(p: &Painted, x: u32, y: u32) -> [u8; 4] {
        p.pixels[(y * p.width + x) as usize]
    }

    #[test]
    fn letters_the_atlas_lacks_are_made_once() {
        let source = crate::font::Asked::default();
        let mut painter = Painter::new(Box::new(source.clone()));
        let text = [Cmd::Text {
            x: 0.0,
            y: 0.0,
            text: "Игра F1".into(),
            size: 20.0,
            colour: [255; 4],
        }];
        for _ in 0..2 {
            let p = painter.paint(&text, 1.0).unwrap();
            // Four letters of 20 pixels, not four `?` of 12; a space, F and 1 of the dot font.
            assert_eq!(p.width, 4 * 20 + 3 * 12);
        }
        assert_eq!(*source.0.lock().unwrap(), "Иагр");
    }

    #[test]
    fn a_rectangle_is_painted_at_its_place_and_scaled_with_the_picture() {
        let mut painter = Painter::new(Box::new(Dots));
        let p = painter.paint(&[rect(10.0, 20.0, 30.0, 8.0)], 1.0).unwrap();
        assert_eq!(
            (p.origin, p.width, p.height),
            ((10, 20), 30, 8)
        );
        assert_eq!(pixel(&p, 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&p, 29, 7), [255, 0, 0, 255]);
        let p = painter.paint(&[rect(10.0, 20.0, 30.0, 8.0)], 2.0).unwrap();
        assert_eq!(
            (p.origin, p.width, p.height),
            ((20, 40), 60, 16)
        );
    }

    #[test]
    fn text_lands_inside_its_box_and_the_box_is_the_union() {
        let mut painter = Painter::new(Box::new(Dots));
        let text = Cmd::Text {
            x: 100.0,
            y: 50.0,
            text: "AB".into(),
            size: 20.0,
            colour: [255, 255, 255, 255],
        };
        let p = painter.paint(std::slice::from_ref(&text), 1.0).unwrap();
        assert_eq!(p.origin, (100, 50));
        // Two 20-pixel dot letters, 12 wide each.
        assert_eq!((p.width, p.height), (24, 20));
        assert!(
            (0..p.height).any(|y| (0..p.width).any(|x| pixel(&p, x, y)[3] != 0)),
            "some of the letters are drawn"
        );
        let both = painter
            .paint(&[text, rect(0.0, 0.0, 10.0, 10.0)], 1.0)
            .unwrap();
        assert_eq!(both.origin, (0, 0));
        assert_eq!((both.width, both.height), (124, 70));
    }

    fn label(text: &str, align: Align, base: Base, even: bool) -> Cmd {
        Cmd::Label(Label {
            x: 100.0,
            y: 50.0,
            text: text.into(),
            size: 20.0,
            colour: [255; 4],
            face: Face::Body,
            align,
            base,
            even,
        })
    }

    #[test]
    fn a_label_is_placed_by_its_middle_or_its_end_and_on_its_line() {
        let mut painter = Painter::new(Box::new(Dots));
        // Two dot letters: 24 by 20, 16 above the line and 4 below, a figure 14 tall.
        for (align, base, origin) in [
            (Align::Left, Base::Top, (100, 50)),
            (Align::Centre, Base::Line, (88, 34)),
            (Align::Right, Base::Middle, (76, 41)),
        ] {
            let p = painter.paint(&[label("AB", align, base, false)], 1.0).unwrap();
            assert_eq!((p.origin, p.width, p.height), (origin, 24, 20), "{align:?} {base:?}");
        }
        // The same pixels as a plain text's.
        let plain = Cmd::Text { x: 100.0, y: 50.0, text: "A1".into(), size: 20.0, colour: [255; 4] };
        let plain = painter.paint(&[plain], 1.0).unwrap().pixels;
        for even in [false, true] {
            assert_eq!(painter.paint(&[label("A1", Align::Left, Base::Top, even)], 1.0).unwrap().pixels, plain);
        }
    }

    #[test]
    fn what_a_list_starts_with_is_painted_once_and_the_picture_is_the_same() {
        let line = |d: &str, colour| {
            Cmd::Shape(Shape {
                lines: crate::vector::PathBuilder::default().read(d).unwrap(),
                pen: Some(crate::vector::Pen { width: 3.0, round: true }),
                ink: crate::vector::Ink::Flat(colour),
                blur: 0.0,
            })
        };
        let back = [rect(0.0, 0.0, 120.0, 80.0), line("M10 10L100 60", [0, 255, 0, 128])];
        let list = |i: u32| {
            let mut all = back.to_vec();
            all.push(line(&format!("M10 40H{}", 20 + i), [255; 4]));
            all.push(label(&i.to_string(), Align::Centre, Base::Line, true));
            all
        };
        let mut painter = Painter::new(Box::new(Dots));
        for i in [1, 2, 3, 30, 3, 3] {
            let kept = painter.paint(&list(i), 1.0).unwrap();
            let fresh = Painter::new(Box::new(Dots)).paint(&list(i), 1.0).unwrap();
            assert_eq!(kept.origin, fresh.origin);
            assert!(kept.pixels == fresh.pixels, "{i}");
        }
        assert_eq!(painter.kept.as_ref().map(|(n, ..)| *n), Some(2));
        // Another start, another place or another scale: nothing of what was kept.
        let mut other = list(4);
        other[0] = rect(0.0, 0.0, 121.0, 80.0);
        for (cmds, scale) in [(other, 1.0), (list(4), 1.5), (list(4), 1.0)] {
            let kept = painter.paint(&cmds, scale).unwrap();
            let fresh = Painter::new(Box::new(Dots)).paint(&cmds, scale).unwrap();
            assert!(kept.pixels == fresh.pixels, "{scale}");
        }
    }

    #[test]
    fn a_list_whose_changes_start_here_and_there_keeps_the_same_start() {
        // Its first eight commands stay, then one that changes every other time, then one that always does: as the
        // speedometer's first lines, whose colours turn by less than a step.
        let list = |i: u32| {
            let mut all = vec![rect(0.0, 0.0, 200.0, 100.0); 8];
            all.push(rect(0.0, 0.0, 10.0 + (i / 2) as f32, 5.0));
            all.push(rect(0.0, 10.0, 10.0 + i as f32, 5.0));
            all
        };
        let mut painter = Painter::new(Box::new(Dots));
        let kept = |p: &Painter| p.kept.as_ref().map(|(n, ..)| *n);
        let mut lost = 0;
        for i in 0..40 {
            let before = kept(&painter);
            let p = painter.paint(&list(i), 1.0).unwrap();
            assert!(p.pixels == Painter::new(Box::new(Dots)).paint(&list(i), 1.0).unwrap().pixels, "{i}");
            lost += u32::from(before.is_some_and(|n| kept(&painter).is_none_or(|now| now < n)));
        }
        assert_eq!((lost, kept(&painter)), (1, Some(8)));
        // The one before the last stays from now on: after a while, not at once, it is kept too.
        for i in 0..=LATER {
            assert!(i > LATER / 2 || kept(&painter) == Some(8), "{i}");
            let mut same = list(39 + i);
            same[8] = rect(0.0, 0.0, 29.0, 5.0);
            painter.paint(&same, 1.0).unwrap();
        }
        assert_eq!(kept(&painter), Some(9));
    }

    #[test]
    fn premultiplied_pixels_come_out_straight_as_a_division_says() {
        for a in 0..=255u8 {
            for v in 0..=a {
                let by = u32::from(v) * 255;
                let expected = by.checked_div(u32::from(a)).unwrap_or(0) as u8;
                assert_eq!(straight(&[[v, 0, a, a]]), [[expected, 0, if a == 0 { 0 } else { 255 }, a]], "{v} of {a}");
            }
        }
        // A glow whose colour is rounded past its opacity.
        assert_eq!(straight(&[[4, 0, 0, 3]]), [[255, 0, 0, 3]]);
    }

    #[test]
    fn a_picture_is_made_narrower_or_lower_by_the_mean_of_its_pixels() {
        let row = |v: [u8; 4]| v.map(|v| [v, 0, 255, v]);
        let from = [row([0, 100, 200, 60]), row([40, 80, 120, 160])].concat();
        assert_eq!(squeezed(&from, (4, 2), (1.0, 1.0)), None);
        assert_eq!(squeezed(&from, (4, 2), (0.5, 1.0)), Some((2, 2, [50, 130, 60, 140].map(|v| [v, 0, 255, v]).to_vec())));
        assert_eq!(squeezed(&from, (4, 2), (1.0, 0.5)), Some((4, 1, row([20, 90, 160, 110]).to_vec())));
        // A light picture beside nothing keeps its colour, half as solid.
        let mut painter = Painter::new(Box::new(Dots));
        painter.squeeze = (2048, 4096);
        let p = painter.paint(&[rect(0.0, 0.0, 1.0, 1.0), rect(3.0, 0.0, 1.0, 1.0)], 1.0).unwrap();
        assert_eq!((p.width, p.height, p.squeeze), (2, 1, (2048, 4096)));
        assert_eq!(*p.pixels, [[255, 0, 0, 128]; 2]);
        // Never to nothing, and never larger.
        assert_eq!(squeezed(&from, (4, 2), (0.01, 0.01)).unwrap().2.len(), 1);
        assert_eq!(squeezed(&from, (4, 2), (3.0, 1.5)), None);
    }

    #[test]
    fn nothing_visible_gives_nothing() {
        let mut painter = Painter::new(Box::new(Dots));
        assert!(painter.paint(&[], 1.0).is_none());
        assert!(painter.paint(&[rect(0.0, 0.0, 0.0, 5.0)], 1.0).is_none());
        let clear = Cmd::Rect {
            x: 0.0,
            y: 0.0,
            w: 5.0,
            h: 5.0,
            colour: [1, 2, 3, 0],
        };
        assert!(painter.paint(&[clear], 1.0).is_none());
        // Off the picture on the left or the top: clipped to nothing.
        assert!(painter.paint(&[rect(-20.0, 0.0, 10.0, 5.0)], 1.0).is_none());
        // Partly off: what is on it.
        let p = painter.paint(&[rect(-5.0, -5.0, 10.0, 10.0)], 1.0).unwrap();
        assert_eq!((p.origin, p.width, p.height), ((0, 0), 5, 5));
    }

    #[test]
    fn what_passes_the_pictures_edges_is_cut_there() {
        use crate::vector::{Ink, Line};
        let mut painter = Painter::new(Box::new(Dots));
        // A shadow under a box near the bottom, and something at the top: as high as the picture, not higher.
        let square = vec![(1800.0, 1000.0), (1900.0, 1000.0), (1900.0, 1060.0), (1800.0, 1060.0)];
        let lines = vec![Line { points: square, closed: true }];
        let shadow = Cmd::Shape(Shape { lines, pen: None, ink: Ink::Flat([0, 0, 0, 255]), blur: 48.0 });
        let cmds = [shadow, rect(100.0, 0.0, 10.0, 10.0)];
        for (width, height) in [(1920, 1080), (3840, 2160), (1280, 720)] {
            painter.within(width, height);
            let p = painter.paint(&cmds, height as f32 / 1080.0).unwrap();
            let right = p.origin.0 as u32 + p.width;
            assert_eq!((right, p.origin.1, p.height), (width, 0, height));
        }
        painter.within(0, 0);
        assert!(painter.paint(&cmds, 1.0).unwrap().height > 1080);
    }

    #[test]
    fn a_picture_of_too_much_work_is_given_up_and_its_texts_stay() {
        use crate::vector::{Ink, Line, Pen};
        let zigzag = (0..4000).map(|i| (if i % 2 == 0 { 0.0 } else { 1920.0 }, 540.0)).collect();
        let lines = vec![Line { points: zigzag, closed: false }];
        let huge = Shape { lines, pen: Some(Pen { width: 5000.0, round: true }), ink: Ink::Flat([255; 4]), blur: 64.0 };
        let mut cmds = vec![Cmd::Shape(huge); 200];
        cmds.push(rect(0.0, 0.0, 4.0, 4.0));
        let mut painter = Painter::new(Box::new(Dots));
        painter.within(1920, 1080);
        // The same picture with a start kept from the one before (its last command alone changes) as without.
        for i in 0..3 {
            cmds[200] = rect(0.0, 0.0, 4.0 + i as f32, 4.0);
            let p = painter.paint(&cmds, 1.0).unwrap();
            assert_eq!((p.pixels[0], *p.pixels.last().unwrap()), ([255, 0, 0, 255], [0; 4]));
            assert!(painter.mask.spent > crate::vector::MOST_WORK);
        }
        assert_eq!(painter.kept.as_ref().map(|(n, ..)| *n), Some(200));
    }

    #[test]
    fn nonsense_numbers_do_not_panic() {
        let mut painter = Painter::new(Box::new(Dots));
        let odd = [
            rect(f32::NAN, 0.0, 5.0, 5.0),
            rect(0.0, f32::INFINITY, 5.0, 5.0),
            rect(0.0, 0.0, f32::INFINITY, 5.0),
            Cmd::Text {
                x: 1e30,
                y: 0.0,
                text: "x".into(),
                size: f32::NAN,
                colour: [255; 4],
            },
        ];
        let _ = painter.paint(&odd, f32::NAN);
        let _ = painter.paint(&odd, 1.0);
    }

    #[test]
    fn publishing_sets_the_work_bit_and_an_unchanged_list_is_not_painted_again() {
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        publish_with(&[], 1080, || Box::new(Dots));
        assert_eq!(knobs::work() & knobs::LUA_DRAW, 0);
        assert!(frame().is_none());
        let cmds = [rect(4.0, 4.0, 40.0, 10.0)];
        publish_with(&cmds, 1080, || Box::new(Dots));
        assert_eq!(knobs::work() & knobs::LUA_DRAW, knobs::LUA_DRAW);
        let (first, painted) = frame().unwrap();
        assert_eq!(painted.origin, (4, 4));
        publish_with(&cmds, 1080, || Box::new(Dots));
        assert_eq!(frame().unwrap().0, first);
        publish_with(&cmds, 540, || Box::new(Dots));
        let (second, painted) = frame().unwrap();
        assert!(second > first);
        assert_eq!((painted.width, painted.height, painted.squeeze), (20, 5, WHOLE));
        // The window takes another shape: painted again, for it.
        set_squeeze((4096, 2458));
        publish_with(&cmds, 540, || Box::new(Dots));
        let (_, painted) = frame().unwrap();
        assert_eq!((painted.width, painted.height, painted.squeeze), (20, 3, (4096, 2458)));
        publish_with(&[], 1080, || Box::new(Dots));
        assert_eq!(SQUEEZE.load(Ordering::Relaxed), 4096 << 16 | 4096);
        assert_eq!(knobs::work() & knobs::LUA_DRAW, 0);
        assert!(frame().is_none());
    }

    #[test]
    fn a_present_is_given_the_picture_before_while_a_painting_is_under_way() {
        /// A font that says it was asked and waits to be told to go on: a painting that lasts.
        struct Slow(std::sync::mpsc::Sender<()>, Mutex<std::sync::mpsc::Receiver<()>>);
        impl FontSource for Slow {
            fn atlas(&self, face: Face, px: u32) -> Atlas {
                if px == 40 {
                    self.0.send(()).unwrap();
                    self.1.lock().unwrap().recv().unwrap();
                }
                Dots.atlas(face, px)
            }
        }
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        publish_with(&[], 1080, || Box::new(Dots));
        let (asked, begun) = std::sync::mpsc::channel();
        let (go, told) = std::sync::mpsc::channel();
        *PAINTER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Painter::new(Box::new(Slow(asked, Mutex::new(told)))));
        publish_with(&[rect(0.0, 0.0, 10.0, 10.0)], 1080, || Box::new(Dots));
        let (before, _) = frame().unwrap();
        let text = Cmd::Text { x: 0.0, y: 0.0, text: "A".into(), size: 40.0, colour: [255; 4] };
        std::thread::scope(|all| {
            let painting = all.spawn(|| publish_with(&[text], 1080, || Box::new(Dots)));
            begun.recv().unwrap();
            let (version, shown) = frame().unwrap();
            assert_eq!((version, shown.width), (before, 10));
            assert_eq!(knobs::work() & knobs::LUA_DRAW, knobs::LUA_DRAW);
            go.send(()).unwrap();
            painting.join().unwrap();
        });
        assert_eq!(frame().unwrap().0, before + 1);
        publish_with(&[], 1080, || Box::new(Dots));
        *PAINTER.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    #[test]
    fn the_notice_shows_alone_and_over_the_mods_and_outlives_their_lists() {
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        publish_lists(&[], 1080, || Box::new(Dots));
        notice_with(&[], 1080, || Box::new(Dots));
        assert!(frame().is_none());
        // No mod draws: the notice alone.
        let warn = [rect(100.0, 10.0, 50.0, 10.0)];
        notice_with(&warn, 1080, || Box::new(Dots));
        assert_eq!(knobs::work() & knobs::LUA_DRAW, knobs::LUA_DRAW);
        let (version, alone) = frame().unwrap();
        assert_eq!((alone.origin, alone.width), ((100, 10), 50));
        // Set again unchanged: not painted again.
        notice_with(&warn, 1080, || Box::new(Dots));
        assert_eq!(frame().unwrap().0, version);
        // A mod draws: both, in one picture.
        publish_lists(&[rect(0.0, 0.0, 10.0, 10.0)], 1080, || Box::new(Dots));
        let (_, both) = frame().unwrap();
        assert_eq!((both.origin, both.width, both.height), ((0, 0), 150, 20));
        // The mod stops drawing: the notice stays.
        publish_lists(&[], 1080, || Box::new(Dots));
        assert_eq!(frame().unwrap().1.origin, (100, 10));
        // The notice is taken away: nothing, and the work bit is down.
        notice_with(&[], 1080, || Box::new(Dots));
        assert!(frame().is_none());
        assert_eq!(knobs::work() & knobs::LUA_DRAW, 0);
    }

    #[test]
    fn a_full_mod_list_gives_way_to_the_notice() {
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mods = vec![rect(0.0, 0.0, 1.0, 1.0); MAX_COMMANDS];
        publish_lists(&mods, 1080, || Box::new(Dots));
        notice_with(&[rect(500.0, 500.0, 10.0, 10.0)], 1080, || Box::new(Dots));
        let (_, f) = frame().unwrap();
        assert_eq!((f.width, f.height), (510, 510));
        publish_lists(&[], 1080, || Box::new(Dots));
        notice_with(&[], 1080, || Box::new(Dots));
        assert!(frame().is_none());
    }
}
