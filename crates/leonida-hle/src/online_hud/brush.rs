//! The pictures of an online session ([`super`]) painted on the processor, in the launcher's look:
//! a dark see-through ground, cream letters in Archivo, pink where the eye is to go.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use leonida_core::i18n::text as t;
use leonida_gpu::overlay::sprites::Picture;
use leonida_menu::font::{Atlas, Face, FontSource};
use leonida_menu::settings::ink as colour;
use leonida_menu::style::{self, Canvas, Rect, Rgba, Type};

use super::{Said, WAYS, size};

/// The dark ground under the names and messages, and under the card.
const GROUND: Rgba = [11, 8, 14, 158];
const CARD_GROUND: Rgba = [11, 8, 14, 196];

/// A picture to paint; the same one is not painted twice.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Paint {
    /// `health` in hundredths; 0 is dead.
    Name {
        name: String,
        level: usize,
        health: u8,
    },
    Mark {
        name: String,
        distance: String,
    },
    /// One of [`WAYS`].
    Arrow(usize),
    Card {
        title: String,
        ping: String,
        /// Each with what is said at its right: how far they are.
        names: Vec<(String, String)>,
        foot: String,
    },
    Message(Said),
    /// The chat line being typed.
    Draft(String),
    /// Who is where in a race, and for how long it has been on.
    Board {
        title: String,
        clock: String,
        rows: Vec<Racer>,
    },
    /// The 3-2-1 of a race.
    Big(String),
}

/// One of a race.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Racer {
    pub place: String,
    pub name: String,
    /// The way left, or the time.
    pub right: String,
    pub own: bool,
}

/// Paints the pictures, and keeps those in use.
pub(super) struct Brush {
    source: fn() -> Box<dyn FontSource + Send>,
    fonts: Type,
    scale: f32,
    made: HashMap<Paint, (Arc<Picture>, Instant)>,
    /// Letters past Latin-1 the fonts were asked for: bounded, as other players choose them.
    foreign: usize,
}

/// Pictures not used for this long are let go.
const KEEP: Duration = Duration::from_secs(12);
/// Past this many letters the fonts begin again.
const FOREIGN: usize = 4000;

impl Brush {
    /// A brush for a picture `scale` times one of 1080 lines, its letters from `source`.
    pub(super) fn new(source: fn() -> Box<dyn FontSource + Send>, scale: f32) -> Brush {
        Brush {
            source,
            fonts: Type::new(source()),
            scale,
            made: HashMap::new(),
            foreign: 0,
        }
    }

    /// The picture of `what`, painted unless it is still there.
    pub(super) fn paint(&mut self, what: Paint, now: Instant) -> Option<Arc<Picture>> {
        if let Some((picture, used)) = self.made.get_mut(&what) {
            *used = now;
            return Some(picture.clone());
        }
        let canvas = self.draw(&what);
        let picture = Picture::premultiplied(canvas.w as u32, canvas.h as u32, &canvas.px)?;
        let picture = Arc::new(picture);
        self.made.insert(what, (picture.clone(), now));
        Some(picture)
    }

    /// Lets go what was not used lately.
    pub(super) fn tidy(&mut self, now: Instant) {
        self.made
            .retain(|_, (_, used)| now.saturating_duration_since(*used) < KEEP);
        if self.foreign > FOREIGN {
            self.fonts = Type::new((self.source)());
            self.foreign = 0;
        }
    }

    /// `v` pixels of a 1080-line picture.
    fn px(&self, v: f32) -> f32 {
        v * self.scale
    }

    /// The plain and the bold face at `v` pixels, with the letters of `texts` made.
    fn faces(&mut self, texts: &[&str], v: f32) -> [&Atlas; 2] {
        for text in texts {
            self.foreign += text.chars().filter(|c| u32::from(*c) > 0xFF).count();
            self.fonts.want(text);
        }
        let px = self.px(v).round() as u32;
        self.fonts.atlases([(Face::Body, px), (Face::Bold, px)])
    }

    fn draw(&mut self, what: &Paint) -> Canvas {
        match what {
            Paint::Name {
                name,
                level,
                health,
            } => self.name(name, *level, *health),
            Paint::Mark { name, distance } => self.mark(name, distance),
            Paint::Arrow(way) => arrow(*way, self.px(size::ARROW)),
            Paint::Card {
                title,
                ping,
                names,
                foot,
            } => self.card(title, ping, names, foot),
            Paint::Message(said) => self.message(said),
            Paint::Draft(text) => self.draft(text),
            Paint::Board { title, clock, rows } => self.board(title, clock, rows),
            Paint::Big(text) => self.big(text),
        }
    }

    /// A player's name over a thin bar of health.
    fn name(&mut self, name: &str, level: usize, health: u8) -> Canvas {
        let v = size::NAME[level.min(size::NAME.len() - 1)];
        let (pad_x, pad_y) = (self.px(v * 0.55), self.px(v * 0.30));
        let (bar, gap) = (self.px(3.0).max(2.0).round(), self.px(v * 0.24));
        let (most, least) = (self.px(v * size::NAME_W), self.px(v * 2.6));
        let [_, bold] = self.faces(&[name], v);
        let name = style::fit(bold, name, most);
        let letters = bold.measure(&name) as f32;
        let (w, line) = (letters.max(least).ceil(), bold.height() as f32);
        let mut c = canvas(w + 2.0 * pad_x, 2.0 * pad_y + line + gap + bar);
        ground(&mut c, pad_y * 1.4, GROUND);
        let ink = if health == 0 {
            colour::SUB
        } else {
            colour::TEXT
        };
        let x = pad_x + (w - letters) / 2.0;
        c.text(bold, x, style::baseline(bold, pad_y, line), &name, ink);
        let y = (c.h as f32 - pad_y - bar).round();
        c.round_rect(Rect::new(pad_x, y, w, bar), bar / 2.0, colour::OFF);
        let left = w * f32::from(health.min(100)) / 100.0;
        if left >= 1.0 {
            let ink = if health <= 25 {
                colour::PINK
            } else {
                colour::CREAM
            };
            c.round_rect(Rect::new(pad_x, y, left, bar), bar / 2.0, ink);
        }
        c
    }

    /// A player out of view, or far: the name and how far.
    fn mark(&mut self, name: &str, distance: &str) -> Canvas {
        let v = size::MARK;
        let (pad_x, pad_y, gap) = (self.px(9.0), self.px(5.0), self.px(7.0));
        let most = self.px(v * size::NAME_W);
        let [plain, bold] = self.faces(&[name, distance], v);
        let name = style::fit(bold, name, most);
        let line = bold.height() as f32;
        let (a, b) = (bold.measure(&name) as f32, plain.measure(distance) as f32);
        let mut c = canvas(2.0 * pad_x + a + gap + b, 2.0 * pad_y + line);
        ground(&mut c, pad_y * 1.4, GROUND);
        let y = style::baseline(bold, pad_y, line);
        c.text(bold, pad_x, y, &name, colour::TEXT);
        c.text(plain, pad_x + a + gap, y, distance, colour::MUTED);
        c
    }

    /// How many are there, the time a packet takes, their names and the chat's key.
    fn card(&mut self, title: &str, ping: &str, names: &[(String, String)], foot: &str) -> Canvas {
        let (pad, gap) = (self.px(14.0), self.px(9.0));
        let (head, row, small) = (self.px(18.0), self.px(21.0), self.px(16.0));
        let hair = self.px(1.0).max(1.0).round();
        let foot_h = if foot.is_empty() { 0.0 } else { gap + small };
        let height = 2.0 * pad + head + 2.0 * gap + hair + row * names.len() as f32 + foot_h;
        let mut c = canvas(self.px(size::CARD_W), height);
        ground(&mut c, self.px(10.0), CARD_GROUND);
        let (x, room) = (pad, c.w as f32 - 2.0 * pad);
        let mut texts = vec![title, ping, foot];
        texts.extend(names.iter().flat_map(|(name, right)| [name.as_str(), right.as_str()]));
        let mut y = pad;
        let [plain, bold] = self.faces(&texts, 14.5);
        let right = if ping.is_empty() {
            0.0
        } else {
            plain.measure(ping) as f32 + gap
        };
        let title = style::fit(bold, title, room - right);
        c.text(
            bold,
            x,
            style::baseline(bold, y, head),
            &title,
            colour::TEXT,
        );
        c.text_right(
            plain,
            x + room,
            style::baseline(plain, y, head),
            ping,
            colour::PINK,
        );
        y += head + gap;
        c.rect(Rect::new(x, y, room, hair), colour::LINE);
        y += hair + gap;
        for (name, right) in names {
            let taken = if right.is_empty() { 0.0 } else { plain.measure(right) as f32 + gap };
            let name = style::fit(plain, name, room - taken);
            let line = style::baseline(plain, y, row);
            c.text(plain, x, line, &name, colour::TEXT);
            c.text_right(plain, x + room, line, right, colour::PINK);
            y += row;
        }
        if !foot.is_empty() {
            let [plain, _] = self.faces(&[], 12.5);
            let foot = style::fit(plain, foot, room);
            let y = style::baseline(plain, y + gap, small);
            c.text(plain, x, y, &foot, colour::MUTED);
        }
        c
    }

    /// The race: its time beside its name, then each racer's place, name and way left. This
    /// player's row is the bright one.
    fn board(&mut self, title: &str, clock: &str, rows: &[Racer]) -> Canvas {
        let (pad, gap) = (self.px(14.0), self.px(9.0));
        let (head, row) = (self.px(18.0), self.px(22.0));
        let hair = self.px(1.0).max(1.0).round();
        let place_w = self.px(18.0);
        let height = 2.0 * pad + head + 2.0 * gap + hair + row * rows.len() as f32;
        let mut c = canvas(self.px(size::CARD_W), height);
        ground(&mut c, self.px(10.0), CARD_GROUND);
        let (x, room) = (pad, c.w as f32 - 2.0 * pad);
        let mut texts = vec![title, clock];
        texts.extend(rows.iter().flat_map(|r| [r.place.as_str(), &r.name, &r.right]));
        let [plain, bold] = self.faces(&texts, 14.5);
        let taken = if clock.is_empty() { 0.0 } else { plain.measure(clock) as f32 + gap };
        let title = style::fit(bold, title, room - taken);
        let y = style::baseline(bold, pad, head);
        c.text(bold, x, y, &title, colour::TEXT);
        c.text_right(plain, x + room, y, clock, colour::PINK);
        let mut y = pad + head + gap;
        c.rect(Rect::new(x, y, room, hair), colour::LINE);
        y += hair + gap;
        for r in rows {
            let (face, ink) = if r.own { (bold, colour::TEXT) } else { (plain, colour::MUTED) };
            let line = style::baseline(face, y, row);
            let right = plain.measure(&r.right) as f32;
            let name = style::fit(face, &r.name, room - place_w - right - gap);
            c.text(plain, x, line, &r.place, if r.own { colour::PINK } else { colour::MUTED });
            c.text(face, x + place_w, line, &name, ink);
            c.text_right(plain, x + room, line, &r.right, ink);
            y += row;
        }
        c
    }

    /// A few letters, large.
    fn big(&mut self, text: &str) -> Canvas {
        let (pad_x, pad_y) = (self.px(26.0), self.px(8.0));
        let most = self.px(900.0);
        let [_, bold] = self.faces(&[text], size::BIG);
        let text = style::fit(bold, text, most);
        let (w, line) = (bold.measure(&text) as f32, bold.height() as f32);
        let mut c = canvas(w + 2.0 * pad_x, line + 2.0 * pad_y);
        ground(&mut c, pad_x * 0.6, GROUND);
        c.text(bold, pad_x, style::baseline(bold, pad_y, line), &text, colour::TEXT);
        c
    }

    fn message(&mut self, said: &Said) -> Canvas {
        match said {
            // The name is put between the words around its place, not into them.
            Said::Came(name) => self.about(t("online.hud.joined"), name),
            Said::Went(name) => self.about(t("online.hud.left"), name),
            Said::Note(text) => self.lines(None, text),
            Said::Chat { from, text } => self.lines(Some(from), text),
        }
    }

    /// `words` with `name` where they have `{0}`.
    fn about(&mut self, words: &str, name: &str) -> Canvas {
        let v = size::MESSAGE;
        let (pad_x, pad_y) = (self.px(11.0), self.px(6.0));
        let most = self.px(v * size::NAME_W);
        let [plain, bold] = self.faces(&[words, name], v);
        let (before, after) = words.split_once("{0}").unwrap_or((words, ""));
        let name = style::fit(bold, name, most);
        let runs = [
            (plain, before, colour::MUTED),
            (bold, name.as_str(), colour::TEXT),
            (plain, after, colour::MUTED),
        ];
        let line = bold.height() as f32 * 1.12;
        let wide: i32 = runs.iter().map(|(face, text, _)| face.measure(text)).sum();
        let mut c = canvas(wide as f32 + 2.0 * pad_x, 2.0 * pad_y + line);
        ground(&mut c, pad_y * 1.2, GROUND);
        let mut x = pad_x;
        for (face, text, ink) in runs {
            x = c.text(face, x, style::baseline(face, pad_y, line), text, ink);
        }
        c
    }

    /// `text` on three lines at most, after who said it.
    fn lines(&mut self, from: Option<&str>, text: &str) -> Canvas {
        let v = size::MESSAGE;
        let (pad_x, pad_y, gap) = (self.px(11.0), self.px(6.0), self.px(7.0));
        let room = self.px(size::MESSAGE_W) - 2.0 * pad_x;
        let most = self.px(v * size::NAME_W);
        let [plain, bold] = self.faces(&[from.unwrap_or(""), text], v);
        let from = from.map(|from| style::fit(bold, from, most));
        let indent = from
            .as_ref()
            .map_or(0.0, |from| bold.measure(from) as f32 + gap);
        let lines = style::wrap_at_most(plain, text, room - indent, 3);
        let line = bold.height() as f32 * 1.12;
        let wide = lines
            .iter()
            .map(|l| plain.measure(l) as f32)
            .fold(0.0, f32::max);
        let mut c = canvas(
            indent + wide + 2.0 * pad_x,
            2.0 * pad_y + line * lines.len().max(1) as f32,
        );
        ground(&mut c, pad_y * 1.2, GROUND);
        if let Some(from) = from {
            let y = style::baseline(bold, pad_y, line);
            c.text(bold, pad_x, y, &from, colour::PINK);
        }
        for (i, text) in lines.iter().enumerate() {
            let y = style::baseline(plain, pad_y + line * i as f32, line);
            c.text(plain, pad_x + indent, y, text, colour::TEXT);
        }
        c
    }

    /// The line being typed: its end where it is longer than the box, and the keys under it.
    fn draft(&mut self, text: &str) -> Canvas {
        let v = size::MESSAGE;
        let (pad_x, pad_y, radius) = (self.px(11.0), self.px(8.0), self.px(8.0));
        let (width, small) = (self.px(size::MESSAGE_W), self.px(17.0));
        let room = width - 2.0 * pad_x;
        let caret = self.px(1.5).max(1.0).round();
        let edge = self.px(1.0).max(1.0).round();
        let (words, keys) = (t("online.hud.write"), t("online.typing"));
        let [plain, _] = self.faces(&[text, words, keys], v);
        let line = plain.height() as f32 * 1.2;
        let mut c = canvas(width, 2.0 * pad_y + line + small);
        ground(&mut c, radius, CARD_GROUND);
        let all = Rect::new(0.0, 0.0, c.w as f32, c.h as f32);
        c.outline(all, radius, edge, colour::with_alpha(colour::PINK, 170));
        let y = style::baseline(plain, pad_y, line);
        let shown = tail(plain, text, room - 3.0 * caret);
        let end = c.text(plain, pad_x, y, shown, colour::TEXT);
        let bar = Rect::new(end + caret, pad_y + line * 0.14, caret, line * 0.72);
        c.rect(bar, colour::PINK);
        if text.is_empty() {
            let words = style::fit(plain, words, room - 6.0 * caret);
            c.text(plain, pad_x + 5.0 * caret, y, &words, colour::SUB);
        }
        let [plain, _] = self.faces(&[], 12.5);
        let keys = style::fit(plain, keys, room);
        let y = style::baseline(plain, pad_y + line, small);
        c.text(plain, pad_x, y, &keys, colour::MUTED);
        c
    }
}

/// The end of `text` that fits `width`.
pub(super) fn tail<'a>(atlas: &Atlas, text: &'a str, width: f32) -> &'a str {
    let mut shown = text;
    while !shown.is_empty() && atlas.measure(shown) as f32 > width {
        let mut rest = shown.chars();
        rest.next();
        shown = rest.as_str();
    }
    shown
}

fn canvas(w: f32, h: f32) -> Canvas {
    Canvas::new(
        (w.ceil() as u32).clamp(1, 4096),
        (h.ceil() as u32).clamp(1, 2048),
    )
}

fn ground(c: &mut Canvas, radius: f32, colour: Rgba) {
    let all = Rect::new(0.0, 0.0, c.w as f32, c.h as f32);
    c.round_rect(all, radius, colour);
}

/// The pink arrow of [`WAYS`] that points `way`, in a box `side` pixels wide.
fn arrow(way: usize, side: f32) -> Canvas {
    let mut c = canvas(side, side);
    let (sin, cos) = (way as f32 / WAYS as f32 * std::f32::consts::TAU).sin_cos();
    let half = side / 2.0;
    let inside = |x: f32, y: f32| {
        // Along the arrow and across it: the middle at 0, its point near 1.
        let (dx, dy) = ((x - half) / half, (y - half) / half);
        let (along, across) = (dx * cos + dy * sin, (dy * cos - dx * sin).abs());
        // A head with a notch at its back.
        across <= (0.95 - along) * 0.52 && along >= -0.35 - across * 0.45
    };
    for y in 0..c.h {
        for x in 0..c.w {
            let at = |i: i32| (i as f32 + 0.5) / 4.0;
            let hits = (0..16)
                .filter(|i| inside(x as f32 + at(i % 4), y as f32 + at(i / 4)))
                .count();
            c.blend(x, y, colour::PINK, (hits * 255 / 16) as u8);
        }
    }
    c
}
