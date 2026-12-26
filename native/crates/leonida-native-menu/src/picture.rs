//! The pictures of the menu and of what F3 shows, as the panels lay them over the game's: painted by the usual engine's painters on the processor.
use leonida_core::i18n;
use leonida_menu::embedded::{self, Embedded};
use leonida_menu::font::FontSource;
use leonida_menu::gdi::GdiSmooth;
use leonida_menu::hud::{self, PanelData, PillData};
use leonida_menu::settings::{Entry, Layout, MenuView, ink, origin, paint_scaled, scale_for, size};
use leonida_menu::style::{Canvas, Type};

/// A picture and where it lies.
pub struct Painted {
    pub at: [u32; 2],
    pub size: [u32; 2],
    /// Row by row: blue in the lowest byte, green, red, and how much it covers. The colours are multiplied by that.
    pub texels: Vec<u32>,
    /// Where the parts of the menu are in it, for the mouse. (Of the menu only.)
    pub laid: Layout,
}

/// The strongest shade over the game behind the menu: it stays visible.
const SHADE: u32 = 160;

/// The shade over the whole of the game behind the menu when `see` percent of it are to show, as one texel of [`Painted`].
pub fn shade(see: u8) -> u32 {
    let a = SHADE * u32::from(100 - see.min(100)) / 100;
    let [r, g, b, _] = ink::RAIL.map(|c| u32::from(c) * a / 255);
    a << 24 | r << 16 | g << 8 | b
}

/// The trainer's menu as its thread has painted it, against the right side of a picture so large, at its top. It has every row twice: the one the cursor is
/// on is taken from the second. None: there is nothing of it.
pub fn trainer_picture(of: &leonida_menu::paint::Layers, [width, height]: [u32; 2]) -> Option<Painted> {
    let (w, h) = (of.width as usize, of.height as usize);
    if w == 0 || h == 0 || of.pixels.len() != 2 * 4 * w * h {
        return None;
    }
    let on = of.band_top() as usize..(of.band_top() + of.row_height) as usize;
    let mut texels = Vec::with_capacity(w * h);
    for (y, both) in of.pixels.chunks_exact(8 * w).enumerate() {
        let row = &both[if of.rows > 0 && on.contains(&y) { 4 * w } else { 0 }..][..4 * w];
        texels.extend(row.chunks_exact(4).map(|p| u32::from(p[3]) << 24 | u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2])));
    }
    let margin = |by: f32| (by * of.scale).round() as u32;
    let at = [width.saturating_sub(of.width + margin(leonida_menu::paint::LEFT)), margin(leonida_menu::paint::TOP).min(height.saturating_sub(of.height))];
    // (What passes the picture's edge would be read beside it.)
    (of.width <= width && of.height <= height).then_some(Painted { at, size: [of.width, of.height], texels, laid: Layout::default() })
}

/// The letters, kept from one picture to the next. The menu's are made anew when its size changes.
#[derive(Default)]
pub struct Painter {
    menu: Option<(f32, Type)>,
    figures: Option<Type>,
}

fn letters() -> Type {
    let source: Box<dyn FontSource + Send> = if embedded::available() { Box::new(Embedded::new(GdiSmooth)) } else { Box::new(GdiSmooth) };
    Type::new(source)
}

fn texels(c: &Canvas) -> Vec<u32> {
    c.px.chunks_exact(4).map(|p| u32::from(p[3]) << 24 | u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2])).collect()
}

/// Every text of the view, so that the fonts have its letters first (each language is named in its own script).
fn texts(v: &MenuView) -> Vec<&str> {
    let mut all: Vec<&str> = v.pages.iter().map(String::as_str).collect();
    all.push(&v.lead);
    all.extend(v.way_out.as_deref());
    all.extend(v.heading.iter().flat_map(|(a, b)| [a.as_str(), b.as_str()]));
    all.extend(v.note.iter().map(|n| n.0.as_str()));
    for e in &v.entries {
        match e {
            Entry::Group(text, more) => all.extend([text.as_str(), more.as_str()]),
            Entry::Text(text) => all.push(text),
            Entry::Setting(set) => {
                all.extend([set.label.as_str(), set.shown.as_str()]);
                all.extend(set.under.iter().map(|u| u.0.as_str()));
                all.extend(set.values.iter().map(String::as_str));
            }
        }
    }
    all.extend(v.buttons.iter().map(|b| b.0.as_str()));
    if let Some(d) = &v.detail {
        all.extend([d.title.as_str(), d.text.as_str()]);
        all.extend(d.choices.iter().map(String::as_str));
        all.extend(d.facts.iter().flat_map(|(a, b)| [a.as_str(), b.as_str()]));
        all.extend(d.status.iter().map(|x| x.0.as_str()));
    }
    all.extend(v.aside.iter().flat_map(|a| std::iter::once(a.title.as_str()).chain(a.facts.iter().flat_map(|(name, value, _)| [name.as_str(), value.as_str()]))));
    all.extend(v.reset_keys.iter().flat_map(|k| [k.default.as_str(), k.page.as_str()]));
    all.extend(leonida_menu::i18n::WORDS.iter().map(|&(key, english)| i18n::lookup(key).unwrap_or(english)));
    all
}

impl Painter {
    /// The menu for a picture so large, in its middle; `times`: as large as the player wants it. None: there is no room for it.
    pub fn menu(&mut self, view: &MenuView, [w, h]: [u32; 2], times: f32) -> Option<Painted> {
        if w < 64 || h < 36 {
            return None;
        }
        let scale = (scale_for(w, h) * times.clamp(0.5, 2.0)).min(w as f32 * 0.96 / size::WIDTH).min(h as f32 * 0.96 / size::HEIGHT);
        if self.menu.as_ref().is_none_or(|(at, _)| *at != scale) {
            self.menu = Some((scale, letters()));
        }
        let (_, fonts) = self.menu.as_mut()?;
        texts(view).into_iter().for_each(|text| fonts.want(text));
        let (cards, _, laid) = paint_scaled(view, scale, fonts);
        let (x, y) = origin(w, h, (cards.w as u32, cards.h as u32));
        Some(Painted { at: [x as u32, y as u32], size: [cards.w as u32, cards.h as u32], texels: texels(&cards), laid })
    }

    /// The menu is closed: its letters are let go.
    pub fn closed(&mut self) {
        self.menu = None;
    }

    /// What F3 shows stands at the upper left of the game's interface: over its own bars where it is low enough for the room there (the pill), else under
    /// them (the panel).
    fn figure(&mut self, [w, h]: [u32; 2], paint: impl FnOnce(&mut Type) -> Canvas) -> Painted {
        let c = paint(self.figures.get_or_insert_with(letters));
        let (x, under) = hud::corner((w, h));
        let size = [c.w as u32, c.h as u32];
        let within = |at: f32, long: u32, whole: u32| (at.round() as u32).min(whole.saturating_sub(long));
        let over = (hud::bars_top(h).round() as u32).checked_sub(size[1] + 1);
        Painted { at: [within(x, size[0], w), over.unwrap_or_else(|| within(under, size[1], h))], size, texels: texels(&c), laid: Layout::default() }
    }

    /// F3's first size: the frame rate and what makes the picture, on a line.
    pub fn pill(&mut self, data: &PillData, picture: [u32; 2]) -> Painted {
        self.figure(picture, |fonts| hud::paint_pill(data, picture[1], i18n::text, fonts))
    }

    /// F3's second size: the panel.
    pub fn panel(&mut self, data: &PanelData, picture: [u32; 2]) -> Painted {
        self.figure(picture, |fonts| hud::paint_panel(data, picture[1], i18n::text, fonts))
    }
}
