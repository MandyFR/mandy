//! Leonida: smooth shapes for the mods' overlay (`crate::overlay`): lines, arcs, discs and paths written like SVG's,
//! filled or stroked with a colour or a gradient, their edges antialiased, blurred for a shadow or a glow. All on the
//! CPU, into the picture the overlay lays over the frame.
//!
//! A shape is kept as straight pieces in pixels of a 1080-line picture ([`Shape::lines`]): the curves are cut up once,
//! finely enough for an 8K picture, when the mod draws them ([`PathBuilder`]).

use crate::paint::{Canvas, Colour};

/// A place, in pixels of a 1080-line picture (y down).
pub type Point = (f32, f32);

/// How far a straight piece may be from the curve it stands for.
const TOLERANCE: f32 = 0.04;
/// The most points a shape has.
pub const MAX_POINTS: usize = 8192;
/// The most pixels (of a 1080-line picture) a shape is blurred over.
pub const MAX_BLUR: f32 = 64.0;
/// The pixels looked at for one picture's shapes at most, some tenths of a second's work: the shapes past it are not
/// painted. Room for a shape blurred over all of a 4K picture; a whole dash looks at a small part of it. (Less in this
/// crate's tests, for their time.)
pub(crate) const MOST_WORK: u64 = if cfg!(test) { 24 << 20 } else { 96 << 20 };
/// Coordinates are kept within this.
const FAR: f32 = 1e5;

/// Straight pieces end to end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub points: Vec<Point>,
    pub closed: bool,
}

/// How a shape is stroked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pen {
    pub width: f32,
    /// Round ends; else cut square at the last point. Joins are round.
    pub round: bool,
}

/// A colour at a place of a gradient (0 to 1).
pub type Stop = (f32, Colour);

/// What a shape is painted with.
#[derive(Clone, Debug, PartialEq)]
pub enum Ink {
    Flat(Colour),
    Linear { from: Point, to: Point, stops: Vec<Stop> },
    /// From the circle of radius `inner` to that of radius `outer`.
    Radial { centre: Point, inner: f32, outer: f32, stops: Vec<Stop> },
    /// Around `centre` clockwise, from the angle `from` (radians, 0 to the right).
    Conic { centre: Point, from: f32, stops: Vec<Stop> },
}

impl Ink {
    fn stops(&self) -> &[Stop] {
        match self {
            Ink::Flat(_) => &[],
            Ink::Linear { stops, .. } | Ink::Radial { stops, .. } | Ink::Conic { stops, .. } => stops,
        }
    }

    /// Whether nothing painted with it would be seen.
    fn clear(&self) -> bool {
        match self {
            Ink::Flat(c) => c[3] == 0,
            _ => self.stops().iter().all(|(_, c)| c[3] == 0),
        }
    }

    /// The ink moved with its shape.
    pub fn moved(self, by: &Move) -> Ink {
        match self {
            Ink::Flat(c) => Ink::Flat(c),
            Ink::Linear { from, to, stops } => Ink::Linear { from: by.point(from), to: by.point(to), stops },
            Ink::Radial { centre, inner, outer, stops } => {
                Ink::Radial { centre: by.point(centre), inner: inner * by.scale.abs(), outer: outer * by.scale.abs(), stops }
            }
            Ink::Conic { centre, from, stops } => Ink::Conic { centre: by.point(centre), from: from + by.turn, stops },
        }
    }
}

/// An ink ready to be read pixel by pixel.
enum Shade {
    Flat(Colour),
    /// The gradient's 256 colours, and where along it a point is.
    Ramp(Box<[Colour; 256]>, Along),
}

enum Along {
    Linear { from: Point, by: Point },
    Radial { centre: Point, inner: f32, over: f32 },
    Conic { centre: Point, from: f32 },
}

impl Shade {
    fn new(ink: &Ink) -> Shade {
        let along = match *ink {
            Ink::Flat(c) => return Shade::Flat(c),
            Ink::Linear { from, to, .. } => {
                let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                let square = (dx * dx + dy * dy).max(1e-6);
                Along::Linear { from, by: (dx / square, dy / square) }
            }
            Ink::Radial { centre, inner, outer, .. } => {
                Along::Radial { centre, inner, over: 1.0 / (outer - inner).max(1e-3) }
            }
            Ink::Conic { centre, from, .. } => Along::Conic { centre, from },
        };
        let stops = ink.stops();
        let ramp = std::array::from_fn(|i| colour_at(stops, i as f32 / 255.0));
        Shade::Ramp(Box::new(ramp), along)
    }

    /// The colour at (x, y), pixels of a 1080-line picture.
    fn at(&self, x: f32, y: f32) -> Colour {
        let (ramp, along) = match self {
            Shade::Flat(c) => return *c,
            Shade::Ramp(ramp, along) => (ramp, along),
        };
        let t = match *along {
            Along::Linear { from, by } => (x - from.0) * by.0 + (y - from.1) * by.1,
            Along::Radial { centre, inner, over } => {
                let (dx, dy) = (x - centre.0, y - centre.1);
                ((dx * dx + dy * dy).sqrt() - inner) * over
            }
            Along::Conic { centre, from } => {
                (((y - centre.1).atan2(x - centre.0) - from) / std::f32::consts::TAU).rem_euclid(1.0)
            }
        };
        // Past either end (or not a number): the end's colour.
        ramp[(t.clamp(0.0, 1.0) * 255.0 + 0.5) as usize]
    }
}

/// The colour at `t` of a gradient whose stops are in order.
fn colour_at(stops: &[Stop], t: f32) -> Colour {
    let Some(first) = stops.first() else { return [0; 4] };
    let next = stops.iter().position(|(at, _)| *at > t);
    match next {
        Some(0) => first.1,
        None => stops[stops.len() - 1].1,
        Some(i) => {
            let ((a, from), (b, to)) = (stops[i - 1], stops[i]);
            let part = (t - a) / (b - a).max(1e-6);
            std::array::from_fn(|c| (f32::from(from[c]) + (f32::from(to[c]) - f32::from(from[c])) * part + 0.5) as u8)
        }
    }
}

/// Where a path is put: turned, scaled, then moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    /// Radians, clockwise.
    pub turn: f32,
}

impl Default for Move {
    fn default() -> Move {
        Move { x: 0.0, y: 0.0, scale: 1.0, turn: 0.0 }
    }
}

impl Move {
    fn point(&self, (x, y): Point) -> Point {
        let (sin, cos) = self.turn.sin_cos();
        (self.x + (x * cos - y * sin) * self.scale, self.y + (x * sin + y * cos) * self.scale)
    }
}

/// A shape to paint.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub lines: Vec<Line>,
    /// `None`: filled (what the lines go round, whichever way).
    pub pen: Option<Pen>,
    pub ink: Ink,
    /// Blurred over this many pixels, as a canvas's `shadowBlur`.
    pub blur: f32,
}

impl Shape {
    /// The standard deviation of the blur, in pixels of the real picture.
    fn sigma(&self, scale: f32) -> f32 {
        if self.blur.is_finite() { self.blur.clamp(0.0, MAX_BLUR) * scale / 2.0 } else { 0.0 }
    }

    /// The box it is painted in at `scale` (x0, y0, x1, y1, in pixels of the real picture); `None` when nothing of it
    /// is to be seen.
    pub(crate) fn bounds(&self, scale: f32) -> Option<(i32, i32, i32, i32)> {
        if self.ink.clear() {
            return None;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in self.lines.iter().flat_map(|l| &l.points) {
            if !(x.abs() <= FAR && y.abs() <= FAR) {
                return None;
            }
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        if x1 < x0 {
            return None;
        }
        let half = match self.pen {
            Some(pen) if pen.width > 0.0 && pen.width <= FAR => pen.width * scale / 2.0 + 0.5,
            Some(_) => return None,
            None if x1 > x0 && y1 > y0 => 0.0,
            None => return None,
        };
        let out = half + (self.sigma(scale) * 3.0).ceil();
        Some((
            (x0 * scale - out).floor() as i32,
            (y0 * scale - out).floor() as i32,
            (x1 * scale + out).ceil() as i32,
            (y1 * scale + out).ceil() as i32,
        ))
    }

    /// Painted at `scale` on `canvas`, whose corner is at `origin` of the real picture.
    pub(crate) fn paint(&self, canvas: &mut Canvas, origin: (i32, i32), scale: f32, mask: &mut Mask) {
        let Some((x0, y0, x1, y1)) = self.bounds(scale) else { return };
        // Only what is on the canvas.
        let (x0, y0) = (x0.max(origin.0), y0.max(origin.1));
        let (x1, y1) = (x1.min(origin.0 + canvas.w), y1.min(origin.1 + canvas.h));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        if !mask.reset((x1 - x0) as usize, (y1 - y0) as usize) {
            return;
        }
        let place = |(x, y): Point| (x * scale - x0 as f32, y * scale - y0 as f32);
        match self.pen {
            None => {
                for line in &self.lines {
                    let points = &line.points;
                    // Filled, a line is closed whether it says so or not.
                    for (i, &a) in points.iter().enumerate() {
                        mask.edge(place(a), place(points[(i + 1) % points.len()]));
                    }
                }
                mask.fill();
            }
            Some(pen) => {
                let half = pen.width * scale / 2.0;
                // An end is cut square over all that is in the mask: each line then has it for itself.
                let apart = !pen.round && self.lines.len() > 1;
                for line in &self.lines {
                    let points = &line.points;
                    // A line that goes nowhere is a dot under a round pen, and nothing under a square one.
                    if !pen.round && points.iter().all(|p| *p == points[0]) {
                        continue;
                    }
                    for pair in points.windows(2) {
                        mask.stroke(place(pair[0]), place(pair[1]), half);
                    }
                    match points[..] {
                        [only] => mask.stroke(place(only), place(only), half),
                        [first, .., last] if line.closed => mask.stroke(place(last), place(first), half),
                        [first, .., last] if !pen.round => {
                            let inwards = |end: Point, next: Point| {
                                let (dx, dy) = (next.0 - end.0, next.1 - end.1);
                                let len = dx.hypot(dy).max(1e-6);
                                (dx / len, dy / len)
                            };
                            mask.cut(place(first), inwards(first, points[1]), half);
                            mask.cut(place(last), inwards(last, points[points.len() - 2]), half);
                        }
                        _ => {}
                    }
                    if apart {
                        mask.set_aside();
                    }
                }
                if apart {
                    mask.take_back();
                }
            }
        }
        let sigma = self.sigma(scale);
        if sigma >= 0.5 {
            mask.blur(sigma);
        }
        if mask.spent > MOST_WORK {
            return;
        }
        let shade = Shade::new(&self.ink);
        for (y, &(lo, hi)) in mask.spans.iter().enumerate() {
            let row = &mask.cover[y * mask.stride..][..mask.w];
            let at = (((y0 - origin.1) as usize + y) * canvas.w as usize + (x0 - origin.0) as usize) * 4;
            for (x, &cover) in row.iter().enumerate().take(hi).skip(lo) {
                if cover <= 0.002 {
                    continue;
                }
                let px = (x0 as f32 + x as f32 + 0.5) / scale;
                let py = (y0 as f32 + y as f32 + 0.5) / scale;
                over(&mut canvas.px[at + x * 4..][..4], shade.at(px, py), cover);
            }
        }
    }
}

/// Lays `colour` over a premultiplied pixel, with coverage `cover` (0 to 1).
fn over(pixel: &mut [u8], colour: Colour, cover: f32) {
    let a = f32::from(colour[3]) / 255.0 * cover.min(1.0);
    let keep = 1.0 - a;
    for (c, value) in [colour[0], colour[1], colour[2], 255].into_iter().enumerate() {
        pixel[c] = (f32::from(value) * a + f32::from(pixel[c]) * keep + 0.5) as u8;
    }
}

/// How much of each pixel a shape covers, over the shape's box; kept from one shape to the next for its memory.
#[derive(Default)]
pub(crate) struct Mask {
    w: usize,
    h: usize,
    /// Two more than `w`: [`Mask::edge`] writes past the last pixel.
    stride: usize,
    cover: Vec<f32>,
    /// In each row, the pixels touched: from, to (past the last).
    spans: Vec<(usize, usize)>,
    /// What the lines of a shape painted before this one cover ([`Mask::set_aside`]).
    aside: Vec<f32>,
    /// The pixels looked at for this picture so far, [`MOST_WORK`] at most.
    pub(crate) spent: u64,
}

impl Mask {
    /// Counts `pixels` more; false once the picture has had its share of work.
    fn spend(&mut self, pixels: usize) -> bool {
        self.spent = self.spent.saturating_add(pixels as u64);
        self.spent <= MOST_WORK
    }

    /// Ready for a shape in a box of `w` by `h`; false: no work left for it.
    fn reset(&mut self, w: usize, h: usize) -> bool {
        if !self.spend(w * h) {
            return false;
        }
        self.aside.clear();
        (self.w, self.h, self.stride) = (w, h, w + 2);
        self.cover.clear();
        self.cover.resize(self.stride * h, 0.0);
        self.spans.clear();
        self.spans.resize(h, (usize::MAX, 0));
        true
    }

    /// Puts what is covered so far aside, and clears the mask for the shape's next line.
    fn set_aside(&mut self) {
        let touched: usize = self.spans.iter().map(|&(lo, hi)| hi.saturating_sub(lo)).sum();
        if !self.spend(self.h + touched) {
            return;
        }
        self.aside.resize(self.cover.len(), 0.0);
        for (y, &(lo, hi)) in self.spans.iter().enumerate() {
            let cells = y * self.stride + lo.min(hi)..y * self.stride + hi;
            for (kept, cell) in self.aside[cells.clone()].iter_mut().zip(&mut self.cover[cells]) {
                *kept = kept.max(std::mem::take(cell));
            }
        }
    }

    /// The mask is all that was put aside.
    fn take_back(&mut self) {
        if self.aside.len() == self.cover.len() {
            std::mem::swap(&mut self.aside, &mut self.cover);
        }
    }

    fn touch(&mut self, y: usize, lo: usize, hi: usize) {
        let span = &mut self.spans[y];
        *span = (span.0.min(lo), span.1.max(hi));
    }

    /// The rows from `y0` to `y1` that are in the mask.
    fn rows(&self, y0: f32, y1: f32) -> std::ops::Range<usize> {
        let h = self.h as f32;
        y0.floor().clamp(0.0, h) as usize..y1.ceil().clamp(0.0, h) as usize
    }

    /// One edge of a filled shape: in each row it crosses, the signed area to its right, as differences from pixel to
    /// pixel that [`Mask::fill`] adds up.
    fn edge(&mut self, a: Point, b: Point) {
        if a.1 == b.1 {
            return;
        }
        let (way, top, bottom) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
        let slope = (bottom.0 - top.0) / (bottom.1 - top.1);
        let w = self.w as f32;
        let rows = self.rows(top.1, bottom.1);
        if !self.spend(rows.len()) {
            return;
        }
        for y in rows {
            let (from, to) = (top.1.max(y as f32), bottom.1.min(y as f32 + 1.0));
            if to <= from {
                continue;
            }
            // Beyond a side of the mask, the edge is on that side.
            let x_at = |y: f32| (top.0 + (y - top.1) * slope).clamp(0.0, w);
            let (xa, xb) = (x_at(from), x_at(to));
            let (x0, x1) = (xa.min(xb), xa.max(xb));
            let area = (to - from) * way;
            let first = x0.floor();
            let i = first as usize;
            let last = x1.ceil() as usize;
            self.spent += (last - i) as u64;
            self.touch(y, i, last + 1);
            let row = &mut self.cover[y * self.stride..][..self.stride];
            if last <= i + 1 {
                let right = (x0 + x1) / 2.0 - first;
                row[i] += area * (1.0 - right);
                row[i + 1] += area * right;
                continue;
            }
            // Over several pixels: how much of each is right of the edge, less what the pixel before it had.
            let per = 1.0 / (x1 - x0);
            let right_of = |x: f32| {
                // The integral of the share of the edge left of a place, up to `x`.
                let d = (x.min(x1) - x0).max(0.0);
                d * d * per / 2.0 + (x - x1).max(0.0)
            };
            let (mut before, mut covered) = (right_of(first), 0.0);
            for (x, cell) in row.iter_mut().enumerate().take(last + 1).skip(i) {
                let upto = right_of(x as f32 + 1.0);
                let now = upto - before;
                *cell += area * (now - covered);
                (before, covered) = (upto, now);
            }
        }
    }

    /// Adds up the edges.
    fn fill(&mut self) {
        for (y, &(lo, _)) in self.spans.iter().enumerate() {
            let row = &mut self.cover[y * self.stride..][..self.stride];
            let mut sum = 0.0f32;
            for cell in row.iter_mut().skip(lo) {
                sum += *cell;
                *cell = sum.abs().min(1.0);
            }
        }
    }

    /// A straight piece of a stroke, `half` its width, both ends round: the most of this and what is there.
    fn stroke(&mut self, a: Point, b: Point, half: f32) {
        let reach = half + 0.5;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        let (ux, uy) = if len > 1e-4 { (dx / len, dy / len) } else { (1.0, 0.0) };
        let w = self.w as f32;
        for y in self.rows(a.1.min(b.1) - reach, a.1.max(b.1) + reach) {
            if self.spent > MOST_WORK {
                return;
            }
            let cy = y as f32 + 0.5;
            // The part of the piece within reach of this row.
            let (t0, t1) = if dy.abs() > 1e-4 {
                let (p, q) = ((cy - reach - a.1) / dy, (cy + reach - a.1) / dy);
                (p.min(q).clamp(0.0, 1.0), p.max(q).clamp(0.0, 1.0))
            } else {
                (0.0, 1.0)
            };
            let (p, q) = (a.0 + dx * t0, a.0 + dx * t1);
            let lo = (p.min(q) - reach).floor().clamp(0.0, w) as usize;
            let hi = (p.max(q) + reach).ceil().clamp(0.0, w) as usize;
            self.spent += 1 + hi.saturating_sub(lo) as u64;
            if hi <= lo {
                continue;
            }
            self.touch(y, lo, hi);
            let row = &mut self.cover[y * self.stride..][..self.stride];
            for (x, cell) in row.iter_mut().enumerate().take(hi).skip(lo) {
                let (px, py) = (x as f32 + 0.5 - a.0, cy - a.1);
                let along = px * ux + py * uy;
                let across = px * uy - py * ux;
                let beyond = (-along).max(along - len).max(0.0);
                let far = (across * across + beyond * beyond).sqrt();
                *cell = cell.max((reach - far).min(1.0));
            }
        }
    }

    /// Cuts a stroke's end square: around `end`, only what is on the side of `inwards` stays.
    fn cut(&mut self, end: Point, inwards: Point, half: f32) {
        let reach = half + 1.0;
        let w = self.w as f32;
        let lo = (end.0 - reach).floor().clamp(0.0, w) as usize;
        let hi = (end.0 + reach).ceil().clamp(0.0, w) as usize;
        let rows = self.rows(end.1 - reach, end.1 + reach);
        if !self.spend(rows.len() * hi.saturating_sub(lo)) {
            return;
        }
        for y in rows {
            let row = &mut self.cover[y * self.stride..][..self.stride];
            for (x, cell) in row.iter_mut().enumerate().take(hi).skip(lo) {
                let (dx, dy) = (x as f32 + 0.5 - end.0, y as f32 + 0.5 - end.1);
                if dx * dx + dy * dy <= reach * reach {
                    *cell *= (dx * inwards.0 + dy * inwards.1 + 0.5).clamp(0.0, 1.0);
                }
            }
        }
    }

    /// Three box blurs each way: near a Gaussian of deviation `sigma`.
    fn blur(&mut self, sigma: f32) {
        // Three means each way, the columns out of order in memory.
        if !self.spend(self.w * self.h * 8) {
            return;
        }
        // Three boxes of `2 r + 1` pixels have the variance r (r + 1).
        let r = (((sigma * sigma + 0.25).sqrt() - 0.5).round() as usize).max(1);
        let mut line = Vec::new();
        for y in 0..self.h {
            let row = &mut self.cover[y * self.stride..][..self.w];
            line.clear();
            line.extend_from_slice(row);
            smear(&mut line, r);
            row.copy_from_slice(&line);
        }
        for x in 0..self.w {
            line.clear();
            line.extend((0..self.h).map(|y| self.cover[y * self.stride + x]));
            smear(&mut line, r);
            for (y, v) in line.iter().enumerate() {
                self.cover[y * self.stride + x] = *v;
            }
        }
        self.spans.fill((0, self.w));
    }
}

/// Three running means over `2 r + 1` values, nothing beyond the ends.
fn smear(line: &mut [f32], r: usize) {
    let mut from = vec![0.0f32; line.len()];
    for _ in 0..3 {
        from.copy_from_slice(line);
        let mut sum: f32 = from.iter().take(r).sum();
        for (i, mean) in line.iter_mut().enumerate() {
            sum += from.get(i + r).copied().unwrap_or(0.0);
            if i > r {
                sum -= from[i - r - 1];
            }
            *mean = (sum / (2 * r + 1) as f32).max(0.0);
        }
    }
}

/// Builds a shape's lines, cutting curves into straight pieces.
#[derive(Debug, Default)]
pub struct PathBuilder {
    lines: Vec<Line>,
    by: Move,
    count: usize,
}

impl PathBuilder {
    pub fn new(by: Move) -> PathBuilder {
        PathBuilder { by, ..PathBuilder::default() }
    }

    pub fn move_to(&mut self, p: Point) {
        self.lines.push(Line { points: Vec::new(), closed: false });
        self.line_to(p);
    }

    pub fn line_to(&mut self, p: Point) {
        self.count += 1;
        if self.count > MAX_POINTS {
            return;
        }
        let p = self.by.point(p);
        match self.lines.last_mut() {
            Some(line) => line.points.push(p),
            None => self.lines.push(Line { points: vec![p], closed: false }),
        }
    }

    /// A cubic curve from `from` (where the line is) to `to`.
    fn cubic(&mut self, from: Point, a: Point, b: Point, to: Point) {
        let bend = |p: Point, q: Point, r: Point| (p.0 - 2.0 * q.0 + r.0).hypot(p.1 - 2.0 * q.1 + r.1);
        let most = bend(from, a, b).max(bend(a, b, to)) * self.by.scale.abs();
        let pieces = (0.75 * most / TOLERANCE).sqrt().ceil().clamp(1.0, 256.0) as usize;
        for i in 1..=pieces {
            let t = i as f32 / pieces as f32;
            let s = 1.0 - t;
            let k = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
            self.line_to((
                k[0] * from.0 + k[1] * a.0 + k[2] * b.0 + k[3] * to.0,
                k[0] * from.1 + k[1] * a.1 + k[2] * b.1 + k[3] * to.1,
            ));
        }
    }

    /// An arc of the circle of radius `r` around `centre`, from one angle to the other (radians, clockwise from the
    /// right; a turn at most), as a line of its own.
    pub fn arc(&mut self, centre: Point, r: f32, from: f32, to: f32) {
        use std::f32::consts::TAU;
        let sweep = (to - from).clamp(-TAU, TAU);
        let whole = sweep.abs() >= TAU - 1e-4;
        let big = (r * self.by.scale).abs().max(TOLERANCE);
        let step = 2.0 * (1.0 - TOLERANCE / big).clamp(-1.0, 1.0).acos();
        let pieces = (sweep.abs() / step.max(1e-3)).ceil().clamp(1.0, 2048.0) as usize;
        self.lines.push(Line { points: Vec::new(), closed: whole });
        for i in 0..=pieces - usize::from(whole) {
            let at = from + sweep * i as f32 / pieces as f32;
            self.line_to((centre.0 + r * at.cos(), centre.1 + r * at.sin()));
        }
    }

    pub fn finish(self) -> Result<Vec<Line>, String> {
        if self.count > MAX_POINTS {
            return Err(format!("a shape of more than {MAX_POINTS} points"));
        }
        Ok(self.lines)
    }

    /// Reads a path written like SVG's `d`: M, L, H, V, C, S, Q, T and Z, the small letters from where the pen is.
    pub fn read(mut self, d: &str) -> Result<Vec<Line>, String> {
        let mut rest = Reader { text: d.as_bytes(), at: 0 };
        let (mut pen, mut start) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
        // The last curve's second handle, for S and T, and whether it was a cubic one.
        let mut handle: Option<(Point, bool)> = None;
        let mut command = None;
        let mut closed = false;
        loop {
            match rest.command() {
                Some(c) => command = Some(c),
                None if rest.done() => break,
                // Numbers with no letter: the same again, a move's followers being lines.
                None => {
                    command = match command {
                        Some(b'M') => Some(b'L'),
                        Some(b'm') => Some(b'l'),
                        Some(b'Z' | b'z') | None => return Err(rest.wrong("a letter")),
                        same => same,
                    }
                }
            }
            let c = command.unwrap_or(b'M');
            let base = if c.is_ascii_lowercase() { pen } else { (0.0, 0.0) };
            // A line drawn after Z starts where the closed one did.
            if closed && !matches!(c, b'M' | b'm' | b'Z' | b'z') {
                self.move_to(start);
            }
            closed = false;
            let mut last = None;
            match c.to_ascii_uppercase() {
                b'M' => {
                    pen = rest.point(base)?;
                    start = pen;
                    self.move_to(pen);
                }
                b'L' => {
                    pen = rest.point(base)?;
                    self.line_to(pen);
                }
                b'H' => {
                    pen.0 = base.0 + rest.number()?;
                    self.line_to(pen);
                }
                b'V' => {
                    pen.1 = base.1 + rest.number()?;
                    self.line_to(pen);
                }
                k @ (b'C' | b'S') => {
                    let a = match handle {
                        _ if k == b'C' => rest.point(base)?,
                        Some((h, true)) => (2.0 * pen.0 - h.0, 2.0 * pen.1 - h.1),
                        _ => pen,
                    };
                    let b = rest.point(base)?;
                    let to = rest.point(base)?;
                    self.cubic(pen, a, b, to);
                    (pen, last) = (to, Some((b, true)));
                }
                k @ (b'Q' | b'T') => {
                    let q = match handle {
                        _ if k == b'Q' => rest.point(base)?,
                        Some((h, false)) => (2.0 * pen.0 - h.0, 2.0 * pen.1 - h.1),
                        _ => pen,
                    };
                    let to = rest.point(base)?;
                    let third = |p: Point| (p.0 + (q.0 - p.0) * 2.0 / 3.0, p.1 + (q.1 - p.1) * 2.0 / 3.0);
                    self.cubic(pen, third(pen), third(to), to);
                    (pen, last) = (to, Some((q, false)));
                }
                b'Z' => {
                    if let Some(line) = self.lines.last_mut() {
                        line.closed = true;
                    }
                    pen = start;
                    closed = true;
                }
                _ => return Err(format!("`{}` is not a letter of a path (M L H V C S Q T Z)", char::from(c))),
            }
            handle = last;
        }
        self.finish()
    }
}

/// Reads a path's letters and numbers.
struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn skip(&mut self) {
        while self.text.get(self.at).is_some_and(|b| b.is_ascii_whitespace() || *b == b',') {
            self.at += 1;
        }
    }

    fn done(&mut self) -> bool {
        self.skip();
        self.at >= self.text.len()
    }

    fn command(&mut self) -> Option<u8> {
        self.skip();
        let b = *self.text.get(self.at)?;
        b.is_ascii_alphabetic().then(|| {
            self.at += 1;
            b
        })
    }

    fn wrong(&self, wanted: &str) -> String {
        format!("the path wants {wanted} at character {}", self.at + 1)
    }

    /// A number: as in SVG, `1.5.5` is two and `1-2` too, and `1e-05` is one (how Lua writes a small one).
    fn number(&mut self) -> Result<f32, String> {
        self.skip();
        let start = self.at;
        let mut dot = false;
        while let Some(&b) = self.text.get(self.at) {
            match b {
                b'0'..=b'9' => {}
                b'-' | b'+' if self.at == start => {}
                b'.' if !dot => dot = true,
                _ => break,
            }
            self.at += 1;
        }
        // An exponent only with its figures: no letter of a path is an E.
        if matches!(self.text.get(self.at), Some(b'e' | b'E')) && self.at > start {
            let sign = usize::from(matches!(self.text.get(self.at + 1), Some(b'-' | b'+')));
            let figures = self.text[self.at + 1..].iter().skip(sign).take_while(|b| b.is_ascii_digit()).count();
            if figures > 0 {
                self.at += 1 + sign + figures;
            }
        }
        let number = std::str::from_utf8(&self.text[start..self.at]).ok().and_then(|t| t.parse().ok());
        number.ok_or_else(|| {
            self.at = start;
            self.wrong("a number")
        })
    }

    fn point(&mut self, base: Point) -> Result<Point, String> {
        Ok((base.0 + self.number()?, base.1 + self.number()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{PI, TAU};

    const RED: Colour = [255, 0, 0, 255];

    fn path(d: &str) -> Vec<Line> {
        PathBuilder::default().read(d).unwrap()
    }

    fn shape(d: &str, pen: Option<Pen>) -> Shape {
        Shape { lines: path(d), pen, ink: Ink::Flat(RED), blur: 0.0 }
    }

    /// `s` on a canvas of `w` by `h`: the coverage of each pixel, 0 to 255.
    fn painted(s: &Shape, w: u32, h: u32, scale: f32) -> Canvas {
        let mut canvas = Canvas::new(w, h);
        s.paint(&mut canvas, (0, 0), scale, &mut Mask::default());
        canvas
    }

    fn alpha(c: &Canvas, x: i32, y: i32) -> u8 {
        c.px[((y * c.w + x) * 4 + 3) as usize]
    }

    #[test]
    fn a_square_end_cuts_its_own_line_alone() {
        // A T: the end of its foot is in the middle of its bar, which stays whole.
        let pen = Some(Pen { width: 4.0, round: false });
        let bar = painted(&shape("M2 10H38", pen), 40, 40, 1.0);
        let t = painted(&shape("M2 10H38M20 10V36", pen), 40, 40, 1.0);
        for y in 8..12 {
            for x in 0..40 {
                assert_eq!(alpha(&t, x, y), alpha(&bar, x, y), "{x} {y}");
            }
        }
        assert_eq!((alpha(&t, 20, 30), alpha(&t, 20, 38), alpha(&t, 26, 30)), (255, 0, 0));
    }

    /// The area covered, in pixels.
    fn area(c: &Canvas) -> f32 {
        c.px.chunks_exact(4).map(|p| f32::from(p[3]) / 255.0).sum()
    }

    fn arc(centre: Point, r: f32, from: f32, to: f32) -> Vec<Line> {
        let mut path = PathBuilder::default();
        path.arc(centre, r, from, to);
        path.finish().unwrap()
    }

    #[test]
    fn a_filled_path_covers_its_area_whichever_way_it_is_drawn() {
        for d in ["M2 3h10v5h-10z", "M2 3v5h10v-5z"] {
            let c = painted(&shape(d, None), 20, 20, 1.0);
            assert_eq!((alpha(&c, 2, 3), alpha(&c, 11, 7)), (255, 255), "{d}");
            assert_eq!((alpha(&c, 1, 3), alpha(&c, 12, 7), alpha(&c, 5, 8)), (0, 0, 0), "{d}");
        }
        // Half a pixel, on either side.
        let c = painted(&shape("M2.5 3h10v5h-10z", None), 20, 20, 1.0);
        assert!((127..=128).contains(&alpha(&c, 2, 4)) && (127..=128).contains(&alpha(&c, 12, 4)));
        // Slopes, steep and flat, at a scale.
        for d in ["M1 1L17 4L6 18z", "M1 1L18 2L18 3z", "M3 1L4 1L9 19z"] {
            let s = shape(d, None);
            let p = &s.lines[0].points;
            let cross = |a: Point, b: Point| a.0 * b.1 - a.1 * b.0;
            let real = (cross(p[0], p[1]) + cross(p[1], p[2]) + cross(p[2], p[0])).abs() / 2.0;
            assert!((area(&painted(&s, 20, 20, 1.0)) - real).abs() < 0.2, "{d}");
            assert!((area(&painted(&s, 60, 60, 3.0)) - real * 9.0).abs() < 1.0, "{d}");
        }
    }

    #[test]
    fn a_stroke_is_as_wide_as_its_pen_and_its_ends_are_square_or_round() {
        let pen = |round| Some(Pen { width: 4.0, round });
        let square = painted(&shape("M5 10H15", pen(false)), 20, 20, 1.0);
        assert!((area(&square) - 40.0).abs() < 0.5, "{}", area(&square));
        assert_eq!((alpha(&square, 4, 10), alpha(&square, 5, 10), alpha(&square, 14, 8)), (0, 255, 255));
        let round = painted(&shape("M5 10H15", pen(true)), 20, 20, 1.0);
        assert!((area(&round) - 40.0 - PI * 4.0).abs() < 1.0, "{}", area(&round));
        // A closed line has no ends; an arc's area is its length times the pen.
        let ring = |from, to, round| Shape {
            lines: arc((25.0, 25.0), 20.0, from, to),
            pen: pen(round),
            ink: Ink::Flat(RED),
            blur: 0.0,
        };
        for (s, length) in [(ring(0.0, TAU, false), TAU), (ring(0.5, 3.5, false), 3.0)] {
            let real = length * 20.0 * 4.0;
            assert!((area(&painted(&s, 50, 50, 1.0)) - real).abs() < real * 0.02, "{length}");
        }
        // A line that goes nowhere: a dot, unless its ends are square; a place the pen is only taken to too.
        for d in ["M10 10h0", "M10 10", "M10 10h0z"] {
            let dot = painted(&shape(d, Some(Pen { width: 8.0, round: true })), 20, 20, 1.0);
            assert!((area(&dot) - PI * 16.0).abs() < 1.0, "{d}");
            assert_eq!(area(&painted(&shape(d, Some(Pen { width: 8.0, round: false })), 20, 20, 1.0)), 0.0, "{d}");
        }
    }

    #[test]
    fn paths_are_read_as_svg_does() {
        // Relative and absolute, numbers run together, a letter for several.
        assert_eq!(path("M10.5.5l1-2 3 4")[0].points, [(10.5, 0.5), (11.5, -1.5), (14.5, 2.5)]);
        assert_eq!(path("M1e1-2.5E-1l1e-05 1e+1")[0].points, [(10.0, -0.25), (10.00001, 9.75)]);
        assert_eq!(path("m1 1 2 0v3H0z"), [Line { points: vec![(1.0, 1.0), (3.0, 1.0), (3.0, 4.0), (0.0, 4.0)], closed: true }]);
        // After Z, from the closed line's start.
        let two = path("M5 5h2v2zl1 1");
        assert_eq!((two.len(), &two[1].points[..]), (2, &[(5.0, 5.0), (6.0, 6.0)][..]));
        // Curves end where they say and stay near themselves.
        let curve = path("M0 0C0 10 20 10 20 0s20-10 20 0q5 5 10 0t10 0");
        assert_eq!(*curve[0].points.last().unwrap(), (60.0, 0.0));
        assert!(curve[0].points.iter().any(|p| (p.1 - 7.5).abs() < 0.05), "the first curve's top");
        assert!(curve[0].points.iter().any(|p| (p.1 + 7.5).abs() < 0.2), "S goes on the other way");
        for bad in ["10 10", "M1", "M1 1A2 2 0 0 0 3 3", "M1 1z4 4", "M1 1L2 x", "M1 1e", "M1 e5"] {
            assert!(PathBuilder::default().read(bad).is_err(), "{bad}");
        }
        let long = format!("M0 0{}", "h1".repeat(MAX_POINTS));
        assert!(PathBuilder::default().read(&long).is_err());
    }

    #[test]
    fn a_path_is_turned_scaled_then_moved_with_its_ink() {
        let by = Move { x: 100.0, y: 50.0, scale: 2.0, turn: PI / 2.0 };
        let p = PathBuilder::new(by).read("M10 0").unwrap()[0].points[0];
        assert!((p.0 - 100.0).abs() < 1e-3 && (p.1 - 70.0).abs() < 1e-3, "{p:?}");
        let Ink::Radial { centre, inner, outer, .. } =
            (Ink::Radial { centre: (0.0, 10.0), inner: 1.0, outer: 5.0, stops: vec![] }).moved(&by)
        else {
            panic!()
        };
        assert!((centre.0 - 80.0).abs() < 1e-3 && (centre.1 - 50.0).abs() < 1e-3, "{centre:?}");
        assert_eq!((inner, outer), (2.0, 10.0));
    }

    #[test]
    fn gradients_go_from_one_colour_to_the_other() {
        let stops = vec![(0.0, [0, 0, 0, 255]), (1.0, [200, 100, 0, 255])];
        let at = |ink: Ink, x, y| Shade::new(&ink).at(x, y);
        let line = Ink::Linear { from: (10.0, 0.0), to: (30.0, 0.0), stops: stops.clone() };
        assert_eq!(at(line.clone(), 0.0, 5.0), [0, 0, 0, 255]);
        assert_eq!(at(line.clone(), 99.0, 5.0), [200, 100, 0, 255]);
        assert!((99..=101).contains(&at(line, 20.0, 9.0)[0]));
        let round = Ink::Radial { centre: (0.0, 0.0), inner: 10.0, outer: 20.0, stops: stops.clone() };
        assert_eq!((at(round.clone(), 3.0, 0.0)[0], at(round.clone(), 0.0, 25.0)[0]), (0, 200));
        assert!((99..=101).contains(&at(round, -15.0, 0.0)[0]));
        let around = Ink::Conic { centre: (0.0, 0.0), from: 0.0, stops };
        // Clockwise on a picture whose y goes down.
        assert!((49..=51).contains(&at(around.clone(), 0.0, 9.0)[0]));
        assert!((149..=151).contains(&at(around, 0.0, -9.0)[0]));
        assert_eq!(colour_at(&[], 0.5), [0; 4]);
    }

    #[test]
    fn a_blur_spreads_and_keeps_what_there_was() {
        let sharp = shape("M30 30h20v20h-20z", None);
        let soft = Shape { blur: 8.0, ..sharp.clone() };
        let (a, b) = (painted(&sharp, 80, 80, 1.0), painted(&soft, 80, 80, 1.0));
        assert!((area(&a) - area(&b)).abs() < 4.0, "{} {}", area(&a), area(&b));
        assert!(alpha(&b, 27, 40) > 20 && alpha(&b, 31, 40) < 200);
        let bounds = soft.bounds(1.0).unwrap();
        assert!(bounds.0 <= 30 - 12 && bounds.2 >= 50 + 12, "{bounds:?}");
    }

    #[test]
    fn a_shape_off_the_canvas_or_of_nonsense_is_left_out() {
        // Across a corner of the canvas: only what is on it.
        let c = painted(&shape("M-10 -10h15v15h-15z", None), 20, 20, 1.0);
        assert!((area(&c) - 25.0).abs() < 0.01);
        let c = painted(&shape("M-50 5H50", Some(Pen { width: 2.0, round: true })), 20, 20, 1.0);
        assert!((area(&c) - 40.0).abs() < 0.5);
        for (x, width) in [(f32::NAN, 1.0), (1.0, f32::NAN), (f32::INFINITY, 1.0), (1.0, 0.0), (1e9, 1.0)] {
            let s = Shape {
                lines: vec![Line { points: vec![(x, 1.0), (5.0, 5.0)], closed: false }],
                pen: Some(Pen { width, round: false }),
                ink: Ink::Flat(RED),
                blur: 0.0,
            };
            assert_eq!(s.bounds(1.0), None, "{x} {width}");
        }
        assert_eq!(Shape { ink: Ink::Flat([255, 0, 0, 0]), ..shape("M1 1h5v5z", None) }.bounds(1.0), None);
        assert_eq!(Shape { lines: vec![], pen: None, ink: Ink::Flat(RED), blur: 0.0 }.bounds(1.0), None);
    }
}
