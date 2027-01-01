//! The settings menu as cards (`leonida_menu::settings`): the tabs, rows,
//! values and help of the menu (`super::look`, `super::choices`) given to the
//! painter as a [`MenuView`], and what the mouse does on what it painted.
//!
//! Shown by [`show`]: painted by the crate, centred over a tint of the game,
//! from the next present on.

use std::sync::{Arc, Mutex};

use leonida_gpu::overlay::{Limit, Sheet};
use leonida_menu::i18n::Lang;
use leonida_menu::settings::{ButtonKind, Control, Device, Entry, Hit, Layout, Live, MenuView, ResetKeys, Setting, Spot};
use leonida_menu::settings::ink as colour;
use leonida_menu::style::{Canvas, Rgba, Type};

use super::State;
use super::choices;
use super::look::{self, Item};
use super::menu::MouseAct;

/// The control of a row whose value is not chosen from a list.
fn control_of(s: &State, item: Item) -> Control {
    match item {
        Item::Bind(_) => Control::Key,
        Item::Fold(fold) => Control::Fold { open: look::is_open(s, fold) },
        Item::Online(row) => super::online::control(s, row),
        _ => Control::Button,
    }
}

/// A row as the painter takes it: `choosing`, the value the cursor is on while
/// one is chosen from its list (Enter takes it, back leaves it); `said`: when a change of it
/// applies, where its section's heading says so ([`look::same_for_all`]).
fn setting_of(s: &State, item: Item, choosing: Option<usize>, said: Option<look::Applies>) -> Setting {
    let label = look::label(s, item);
    let Some(c) = choices::of(s, item) else {
        let shown = look::action(s, item).unwrap_or_default();
        return Setting { label, values: vec![shown.clone()], shown, control: control_of(s, item), ..Default::default() };
    };
    if look::fixed(s, item) {
        // What the environment or the command line says, whatever the file has.
        let shown = match item {
            Item::Opt(o) => s.opts[o].env.as_ref().map_or_else(String::new, |(text, _)| text.clone()),
            Item::Start(i) => super::extra::fixed_text(i).unwrap_or_else(|| c.shown().to_owned()),
            _ => c.shown().to_owned(),
        };
        return Setting { label, shown, ..Default::default() };
    }
    let shown = match choosing.and_then(|k| c.list.get(k)) {
        Some(on) => on.name.clone(),
        None => c.shown().to_owned(),
    };
    Setting {
        label,
        shown,
        // (None where nothing is answered yet, and for a value of the player's own among names: the nearest one lit would
        // pass for it. On a slider it stands where the nearest does.)
        chosen: choosing.or(Some(c.at).filter(|at| *at < c.list.len() && (c.own.is_none() || c.control != Control::Choice))),
        control: c.control,
        changed: c.changed(),
        disabled: look::dimmed(s, item, &c),
        under: look::under(s, item, said),
        idle: look::idle(s, item).is_some() || look::not_here(s, item),
        values: c.list.into_iter().map(|x| x.name).collect(),
    }
}

/// The line over the page: what holds the frame rate, as measured, with what
/// helps. None while it is not known.
fn heading(s: &State, limit: Option<Limit>) -> Option<(String, String)> {
    let generating = s.opts.iter().any(|o| {
        o.def.key == "frame_generation"
            && o.env.as_ref().map(|e| e.1).or(o.wanted.map(|i| o.def.choices[i].value)).is_some_and(|v| v != 0.0)
    });
    let (title, advice) = match (limit?, generating) {
        (Limit::Card, false) => ("look.limit.card", "look.limit.card.advice"),
        (Limit::Card, true) => ("look.limit.card", "look.limit.card.advice_fg"),
        (Limit::Processor, false) => ("look.limit.processor", "look.limit.processor.advice"),
        (Limit::Processor, true) => ("look.limit.processor", "look.limit.processor.advice_fg"),
        (Limit::Cap, _) => ("look.limit.cap", "look.limit.cap.advice"),
        (Limit::NotMeasured, _) => ("look.limit.not_measured", "look.limit.not_measured.advice"),
    };
    let t = |key: &str| leonida_core::i18n::text(key).to_owned();
    Some((t(title), t(advice)))
}

/// The menu as cards, for the tab and row the cursor is on.
pub(super) fn menu_view(s: &State) -> MenuView {
    // What is asked before the game ends stands alone.
    if let Some(question) = super::leave::view(s) {
        return question;
    }
    // The recommended settings under review take the whole menu.
    if let Some(r) = &s.menu.review {
        return super::recommend::card_view(r, s.menu.look.pad);
    }
    let tabs = look::tabs(s);
    let v = look::view(s);
    let t = |key: &str| leonida_core::i18n::text(key).to_owned();
    let mut entries = Vec::new();
    let mut selected = None;
    let mut row = 0;
    for section in &tabs[v.tab].sections {
        // When a change of its rows applies: once in the heading where it is the same for all of them, else on each.
        let said = look::same_for_all(s, section).filter(|_| !section.title.is_empty());
        if !section.title.is_empty() {
            entries.push(Entry::Group(t(section.title), said.map_or_else(String::new, |a| t(a.key()))));
        }
        for &item in &section.items {
            let picked = row == v.picked;
            if picked {
                selected = Some(entries.len());
            }
            let choosing = v.detail.as_ref().and_then(|d| d.chosen).filter(|_| picked);
            let mut setting = setting_of(s, item, choosing, said);
            // (The dot of a value changed under a row that is shut.)
            setting.changed |= look::keeps_a_change(s, section, item);
            entries.push(Entry::Setting(setting));
            row += 1;
        }
    }
    let (fps, vram) = leonida_gpu::overlay::live_figures();
    let mut view = MenuView {
        pages: tabs.iter().map(|tab| t(tab.name)).collect(),
        page: v.tab,
        heading: heading(s, leonida_gpu::overlay::limit()),
        note: v.foot_note.map(|n| (n, false)),
        entries,
        selected,
        device: if v.pad { Device::Pad } else { Device::Keyboard },
        // The menu's own words come from the host's catalog (`set_host`).
        lang: Lang::En,
        detail: v.detail,
        hover: s.menu.look.hover,
        first: Some(s.menu.look.from).filter(|_| s.menu.look.held),
        from: s.menu.look.from,
        live: Some(Live { fps, vram }),
        opacity: Some(super::menu::menu_opacity(s)),
        // Space (the pad's X) for the row's default, F (the pad's Y) for the page's.
        reset_keys: Some(ResetKeys {
            default: if v.pad { "X".to_owned() } else { t("look.key.space") },
            page: if v.pad { "Y" } else { "F" }.to_owned(),
        }),
        ..Default::default()
    };
    if tabs[v.tab].name == super::online::TAB {
        // The page's own words over it, and none of the frame rate's: the tab is about who plays.
        let (title, text, said) = super::online::heading(s);
        view.heading = Some((title, text));
        view.heading_warn = said;
        view.live = None;
        view.aside = super::online::active(s);
        view.way_out = super::online::can_go_back(s).then(|| t("online.back"));
    }
    if v.ask_reset {
        // Reset the tab? The question over the page, yes or no (Enter or back) at its foot.
        view.heading = Some((t("look.reset.title"), t("look.reset.text")));
        view.heading_warn = false;
        view.note = None;
        view.selected = None;
        view.detail = None;
        view.buttons = vec![(t("look.reset.yes"), ButtonKind::Warn), (t("look.reset.no"), ButtonKind::Ghost)];
        view.button = Some(0);
    }
    view
}

/// Every text the cards show: the view's, and the crate's own words in the
/// host's language (`lookup`, [`leonida_menu::i18n::WORDS`]), so that the
/// fonts make their letters first ([`Type::want`]): the language row names
/// every language in its own script, whatever the menu's.
fn texts(v: &MenuView, lookup: impl Fn(&str) -> Option<&'static str>) -> Vec<&str> {
    let mut texts: Vec<&str> = Vec::new();
    texts.extend(v.pages.iter().map(String::as_str));
    texts.push(&v.lead);
    texts.extend(v.way_out.as_deref());
    texts.extend(v.heading.iter().flat_map(|(a, b)| [a.as_str(), b.as_str()]));
    texts.extend(v.note.iter().map(|n| n.0.as_str()));
    for e in &v.entries {
        match e {
            Entry::Group(text, all) => texts.extend([text.as_str(), all.as_str()]),
            Entry::Text(text) => texts.push(text),
            Entry::Setting(set) => {
                texts.extend([set.label.as_str(), set.shown.as_str()]);
                texts.extend(set.under.iter().map(|u| u.0.as_str()));
                texts.extend(set.values.iter().map(String::as_str));
            }
        }
    }
    texts.extend(v.buttons.iter().map(|b| b.0.as_str()));
    if let Some(d) = &v.detail {
        texts.extend([d.title.as_str(), d.text.as_str()]);
        texts.extend(d.choices.iter().map(String::as_str));
        texts.extend(d.facts.iter().flat_map(|(a, b)| [a.as_str(), b.as_str()]));
        texts.extend(d.status.iter().map(|x| x.0.as_str()));
    }
    if let Some(a) = &v.aside {
        texts.push(&a.title);
        texts.extend(a.facts.iter().flat_map(|(name, value, _)| [name.as_str(), value.as_str()]));
    }
    if let Some(k) = &v.reset_keys {
        texts.extend([k.default.as_str(), k.page.as_str()]);
    }
    texts.extend(leonida_menu::i18n::WORDS.iter().map(|&(key, english)| lookup(key).unwrap_or(english)));
    texts
}

/// The tint laid over the game behind the cards: the menu's rail colour, as
/// strong as the share of the game the menu hides (its see-through
/// setting) allows, at most [`TINT_MOST`].
fn tint(see: u8) -> Rgba {
    let a = u32::from(TINT_MOST) * u32::from(100 - see.min(100)) / 100;
    colour::with_alpha(colour::RAIL, a as u8)
}

/// The strongest tint: the game stays visible behind the cards.
const TINT_MOST: u8 = 160;
const _: () = assert!(TINT_MOST < 255);

/// The picture for an output `w` by `h`, in straight RGBA (what the overlay
/// blends): the `tint` everywhere and the premultiplied `cards` over it,
/// placed at `at`. Only the cards' own rectangle has pixels.
fn compose(cards: &Canvas, at: (i32, i32), w: u32, h: u32, tint: Rgba) -> Sheet {
    let ta = u32::from(tint[3]);
    let tinted = [0, 1, 2].map(|c| u32::from(tint[c]) * ta / 255);
    // Premultiplied "over", then back to straight colour.
    let over = |src: [u32; 4]| {
        let a = src[3] + ta * (255 - src[3]) / 255;
        let mut px = [0u8; 4];
        for c in 0..3 {
            let pre = src[c] + tinted[c] * (255 - src[3]) / 255;
            // (Nothing at all where both are clear.)
            px[c] = (pre * 255).checked_div(a).unwrap_or(0).min(255) as u8;
        }
        px[3] = a.min(255) as u8;
        px
    };
    let ground = over([0; 4]);
    // What of the cards is on the output.
    let span = |at: i32, size: i32, long: u32| (at.clamp(0, long as i32), at.saturating_add(size).clamp(0, long as i32));
    let ((x0, x1), (y0, y1)) = (span(at.0, cards.w, w), span(at.1, cards.h, h));
    if x0 >= x1 || y0 >= y1 {
        return Sheet { at: (0, 0), size: (1, 1), pixels: vec![ground], ground };
    }
    let mut pixels = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize);
    for y in y0..y1 {
        let row = ((y - at.1) * cards.w + x0 - at.0) as usize * 4;
        for px in cards.px[row..row + (x1 - x0) as usize * 4].chunks_exact(4) {
            pixels.push(match px {
                // Most are a card's own, solid, or the tint's alone: nothing to work out.
                [r, g, b, 255] => [*r, *g, *b, 255],
                [0, 0, 0, 0] => ground,
                px => over([0, 1, 2, 3].map(|c| u32::from(px[c]))),
            });
        }
    }
    Sheet { at: (x0 as u32, y0 as u32), size: ((x1 - x0) as u32, (y1 - y0) as u32), pixels, ground }
}

/// Where the last accepted present put the cards: their layout, its top left corner
/// on the output, the output's size and how much the overlay squeezes the
/// picture into it (to find what the mouse is over), and the tab and card
/// picked then (a click on a layout no longer shown is let go: its entries
/// would be another tab's).
pub(super) struct Laid {
    layout: Layout,
    at: (i32, i32),
    out: (u32, u32),
    squeeze: (f32, f32),
    shown: (usize, Option<usize>),
}

/// A view epoch and its output revision. Preparing a paint does not authorize
/// input. A scheduled painter captures the view epoch when it is installed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stamp(u64, u64);

#[derive(Default)]
struct Maps {
    view: Option<MenuView>,
    geometry: Option<(u32, u32, u32, u32)>,
    stamp: Stamp,
    visible: Option<Arc<Laid>>,
}

impl Maps {
    fn show(&mut self, view: &MenuView) -> u64 {
        let mut key = view.clone();
        key.hover = None;
        // The live numbers and what they say change as the game runs: not a change of what a click is on.
        key.live = None;
        if view.question {
            // Its answers stay where they are, whichever is picked.
            key.button = None;
        } else {
            key.heading = None;
            key.heading_warn = false;
        }
        if self.view.as_ref() != Some(&key) {
            self.retire();
            self.view = Some(key);
        }
        self.stamp.0
    }

    fn retire(&mut self) {
        self.stamp.0 = self.stamp.0.wrapping_add(1);
        self.view = None;
        self.geometry = None;
        self.visible = None;
    }

    fn paint(
        &mut self, epoch: u64, out: (u32, u32), squeeze: (f32, f32),
    ) -> Option<Stamp> {
        if self.stamp.0 != epoch || self.view.is_none() {
            return None;
        }
        let geometry = (out.0, out.1, squeeze.0.to_bits(), squeeze.1.to_bits());
        if self.geometry != Some(geometry) {
            self.stamp.1 = self.stamp.1.wrapping_add(1);
            self.geometry = Some(geometry);
            self.visible = None;
        }
        Some(self.stamp)
    }

    fn accept(&mut self, stamp: Stamp, map: &Arc<Laid>) {
        if self.stamp == stamp {
            self.visible = Some(Arc::clone(map));
        }
    }
}

static MAPS: std::sync::LazyLock<Mutex<Maps>> =
    std::sync::LazyLock::new(|| Mutex::new(Maps::default()));

fn maps() -> std::sync::MutexGuard<'static, Maps> {
    MAPS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn retire() {
    maps().retire();
}

/// The point of the cards under (`fx`, `fy`), fractions of the window's
/// client area: the window stretches the output over it whole, and the
/// overlay shows the picture squeezed in the output's middle (black bars on a
/// window of another shape).
fn on_cards(laid: &Laid, fx: f32, fy: f32) -> (f32, f32) {
    let on_picture = |f: f32, out: u32, squeeze: f32| {
        let out = out as f32;
        let shown = (out * squeeze).round().max(1.0);
        (f * out - (out - shown) / 2.0) * out / shown
    };
    (
        on_picture(fx, laid.out.0, laid.squeeze.0) - laid.at.0 as f32,
        on_picture(fy, laid.out.1, laid.squeeze.1) - laid.at.1 as f32,
    )
}

/// The row of the tab shown whose card is entry `entry` of the view (its
/// headings are entries too).
fn row_of(v: &MenuView, entry: usize) -> Option<usize> {
    matches!(v.entries.get(entry), Some(Entry::Setting(_))).then(|| {
        v.entries[..entry]
            .iter()
            .filter(|e| matches!(e, Entry::Setting(_)))
            .count()
    })
}

/// The mouse over the cards, `hit` what it is on (none: elsewhere): whether
/// the menu took it, and whether the menu changed (to be shown again).
fn mouse_on(s: &mut State, act: MouseAct, hit: Option<Hit>, spot: Option<Spot>) -> (bool, bool) {
    use super::menu::{BACK, CONFIRM, LEFT, RESET, RESET_ALL, RIGHT};
    if s.menu.review.is_some() {
        let lit = matches!(act, MouseAct::Move | MouseAct::Drag) && s.menu.look.hover != spot;
        if lit {
            s.menu.look.hover = spot;
        }
        if act == MouseAct::Click && hit == Some(Hit::Close) {
            super::recommend::act_on(s, BACK);
            return (true, true);
        }
        let changed = super::recommend::mouse(s, act, hit);
        return (!matches!(act, MouseAct::Move | MouseAct::Drag), lit || changed);
    }
    match act {
        MouseAct::Move | MouseAct::Drag => {
            let changed = s.menu.look.hover != spot;
            s.menu.look.hover = spot;
            (false, changed)
        }
        MouseAct::Wheel(n) => {
            let moved = look::wheel(s, n.clamp(-5, 5));
            // What the pointer lit is another card now: lit again at the next move.
            if moved {
                s.menu.look.hover = None;
            }
            (true, moved)
        }
        MouseAct::Click => {
            // Asked whether to reset the tab: only yes and no answer (and the way out, which is no).
            if s.menu.look.ask_reset {
                let b = match hit {
                    Some(Hit::Button(b)) => b,
                    Some(Hit::Close) => 1,
                    _ => return (true, false),
                };
                look::act_on(s, if b == 0 { CONFIRM } else { BACK });
                s.menu.look.hover = None;
                return (true, true);
            }
            let tab = s.menu.look.tab;
            let entry = match hit {
                Some(Hit::Close) => {
                    if look::on_online(s) && super::online::back(s) {
                        s.menu.look.choosing = None;
                        s.menu.look.hover = None;
                        return (true, true);
                    }
                    super::menu::close(s);
                    return (true, false);
                }
                Some(Hit::Reset) => {
                    look::act_on(s, RESET);
                    return (true, true);
                }
                Some(Hit::ResetPage) => {
                    s.menu.look.choosing = None;
                    s.menu.look.hover = None;
                    look::act_on(s, RESET_ALL);
                    return (true, true);
                }
                None | Some(Hit::Button(_)) => return (hit.is_some(), false),
                Some(Hit::Tab(i)) => {
                    look::select_tab(s, i);
                    s.menu.look.hover = None;
                    return (true, true);
                }
                Some(
                    Hit::Entry(e) | Hit::Choice { entry: e, .. } | Hit::Slide { entry: e, .. } | Hit::Step { entry: e, .. },
                ) => e,
            };
            let Some(row) = row_of(&menu_view(s), entry) else {
                return (true, false);
            };
            let (was_on, was_choosing) = (s.menu.look.row.get(tab).copied(), s.menu.look.choosing);
            let item = look::rows(&look::tabs(s)[tab]).get(row).copied();
            // The button of a row that asks for a second press: a click on it is one once the row is picked (so that a
            // double click is not both).
            if matches!(item, Some(Item::Restart | Item::KeyReset | Item::LookReset | Item::OtherKeys))
                && matches!(hit, Some(Hit::Choice { .. }))
                && was_on == Some(row)
            {
                look::act_on(s, CONFIRM);
                return (true, true);
            }
            look::select(s, tab, row);
            match hit {
                // A row that does something rather than hold a value.
                Some(_)
                    if matches!(
                        item,
                        Some(Item::Bind(_) | Item::Export | Item::Import | Item::Recommend)
                    ) =>
                {
                    look::act_on(s, CONFIRM)
                }
                // Opened and shut wherever it is clicked, as the Online tab's.
                Some(_) if matches!(item, Some(Item::Fold(_))) => {
                    if let Some(Item::Fold(fold)) = item {
                        look::turn_fold(s, fold);
                    }
                }
                // Only its button: a click on the name of "Leave the session" is no yes.
                Some(on) if matches!(item, Some(Item::Online(row)) if !row.has_values()) => {
                    let wide = matches!(item, Some(Item::Online(row)) if row.is_wide());
                    if wide || matches!(on, Hit::Choice { .. }) {
                        look::act_on(s, CONFIRM);
                    }
                }
                // Its button shows the picture before its look for as long as the mouse holds it.
                Some(Hit::Choice { .. }) if item == Some(Item::Compare) => s.menu.look.comparing = true,
                // A set of keys replaces every key: a click lights it, the
                // next one (or Enter) takes it.
                Some(Hit::Choice { value, .. }) if item == Some(Item::Layout) => {
                    if was_on == Some(row) && was_choosing == Some(value) {
                        look::set_to(s, Item::Layout, value);
                    } else {
                        s.menu.look.choosing = Some(value);
                        s.menu.note = Some(leonida_core::i18n::format("look.layout.again", &[&look::confirm_key(s)]));
                    }
                }
                // Windows asks the player for a size of the shader heap: the same. (Not by a double click.)
                Some(Hit::Choice { value, .. }) if item == Some(Item::Heap) => {
                    if was_on == Some(row) && was_choosing == Some(value) && !look::just_lit(s) {
                        look::set_to(s, Item::Heap, value);
                    } else {
                        look::light_heap(s, value);
                    }
                }
                Some(Hit::Choice { value, .. } | Hit::Slide { value, .. }) => {
                    if let Some(item) = item
                        && look::values_of(s, &item).is_some_and(|(n, _)| value < n)
                    {
                        look::set_to(s, item, value);
                    }
                }
                Some(Hit::Step { step, .. }) => {
                    look::act_on(s, if step < 0 { LEFT } else { RIGHT })
                }
                _ => {}
            }
            (true, true)
        }
    }
}

/// What a point of the window is on in the cards last painted, and which
/// tab and card they showed.
#[derive(Clone)]
pub(super) struct Pointed {
    hit: Option<Hit>,
    spot: Option<Spot>,
    shown: (usize, Option<usize>),
    stamp: Stamp,
    /// The picture it is on.
    on: Option<Arc<Laid>>,
}

impl Pointed {
    /// Off the cards, on the cards the menu still shows.
    pub(super) fn off(&self, s: &State) -> bool {
        self.hit.is_none() && self.stamp == maps().stamp && self.shown == shown(s)
    }
}

/// The tab and card the menu shows now.
fn shown(s: &State) -> (usize, Option<usize>) {
    let v = menu_view(s);
    (v.page, v.selected)
}

/// What (`fx`, `fy`), fractions of the window, is on in the cards last
/// painted; none before they were.
pub(super) fn point(fx: f32, fy: f32) -> Option<Pointed> {
    let state = maps();
    let laid = state.visible.as_ref()?;
    let (x, y) = on_cards(laid, fx, fy);
    Some(Pointed {
        hit: leonida_menu::settings::hit(&laid.layout, x, y),
        spot: leonida_menu::settings::spot(&laid.layout, x, y),
        shown: laid.shown,
        stamp: state.stamp,
        on: Some(Arc::clone(laid)),
    })
}

/// The mouse's `act` at `at`: whether the menu took it, and whether it
/// changed. A click on cards no longer shown is taken and does nothing; one on
/// a slider holds it from there on ([`drag`]).
pub(super) fn apply(s: &mut State, act: MouseAct, at: &Pointed) -> (bool, bool) {
    if super::leave::takes_input(s) {
        return if at.stamp == maps().stamp { super::leave::mouse(s, act, at.hit) } else { (true, false) };
    }
    // The Online tab's rows may be others by now: what was aimed at is gone.
    if act != MouseAct::Move && look::on_online(s) && super::online::follow(s) {
        return (true, true);
    }
    if at.stamp != maps().stamp || at.shown != shown(s) {
        return (true, false);
    }
    // The second half of a double click on what opened a page is no click on that page.
    if act == MouseAct::Click && look::on_online(s) && super::online::just_turned(s) {
        return (true, false);
    }
    // Nor is the one on what a row that opened has moved, a click on the row that is there by now.
    let on_a_row = matches!(at.hit, Some(Hit::Entry(_) | Hit::Choice { .. } | Hit::Slide { .. } | Hit::Step { .. }));
    if act == MouseAct::Click && on_a_row && look::just_folded(s) {
        return (true, false);
    }
    let tab = s.menu.look.tab;
    let rows = look::tabs(s).get(tab).map(look::rows).unwrap_or_default();
    let done = mouse_on(s, act, at.hit, at.spot);
    if act == MouseAct::Click {
        if let (Some(_), Some(on)) = (at.hit, &at.on) {
            look::clicked(s, on.layout.first, tab, &rows);
        }
        s.menu.look.drag = match (at.hit, &at.on) {
            (Some(Hit::Slide { entry, .. }), Some(on)) => {
                on.layout.sliders.iter().find(|l| l.entry == entry).map(|&slide| look::Drag {
                    tab: s.menu.look.tab,
                    row: s.menu.look.row.get(s.menu.look.tab).copied().unwrap_or(0),
                    on: Arc::clone(on),
                    slide,
                    to: None,
                })
            }
            _ => None,
        };
    }
    done
}

/// The mouse moved to (`fx`, `fy`) with its button down: the slider it holds,
/// if any, is to follow at the next poll ([`dragged`]), as far beside the
/// slider as the mouse may be. Whether it holds one.
pub(super) fn drag(s: &mut State, fx: f32, fy: f32) -> bool {
    let Some(d) = &mut s.menu.look.drag else { return false };
    d.to = Some(d.slide.value_at(on_cards(&d.on, fx, fy).0));
    true
}

/// The slider the mouse holds set to where it was moved; whether it changed.
pub(super) fn dragged(s: &mut State) -> bool {
    let Some(to) = s.menu.look.drag.as_mut().and_then(|d| d.to.take()) else { return false };
    let Some(d) = s.menu.look.drag.clone() else { return false };
    let item = look::tabs(s).get(d.tab).and_then(|t| look::rows(t).get(d.row).copied());
    let Some(item) = item.filter(|_| s.menu.look.tab == d.tab) else { return false };
    // (Its values may be others by now: those the player saw are what is taken.)
    let Some((n, now)) = look::values_of(s, &item).filter(|v| v.0 == d.slide.steps) else { return false };
    if to >= n || to == now {
        return false;
    }
    look::set_to(s, item, to);
    true
}

/// The crate's fonts, kept between paintings at one scale (an atlas is made
/// once per face and size); made again when the scale changes, so that the
/// atlases of sizes no longer shown do not stay.
static FONTS: Mutex<Option<(f32, Type)>> = Mutex::new(None);

/// The cards' scale on an output `w` by `h`: the crate's, times the menus' size (`menu::SIZES`), never past the
/// output's edges.
fn menu_scale(w: u32, h: u32) -> f32 {
    scale_at(w, h, leonida_menu::knobs::MENU_SCALE.get())
}

/// How wide the cards are on an output `w` by `h`.
pub(crate) fn menu_width(w: u32, h: u32) -> f32 {
    menu_scale(w, h) * leonida_menu::settings::size::WIDTH
}

/// [`menu_scale`] for the menus' size `size` (1: as they are).
fn scale_at(w: u32, h: u32, size: f32) -> f32 {
    use leonida_menu::settings::size::{HEIGHT, WIDTH};
    let size = size.clamp(0.5, 2.0);
    (leonida_menu::settings::scale_for(w, h) * size)
        .min(w as f32 * 0.96 / WIDTH)
        .min(h as f32 * 0.96 / HEIGHT)
}

/// Where the cards' letters come from: the system's fonts until a face is built in
/// (`leonida_menu::embedded::FACE_FILE`), then that face, the system's fonts for what it lacks.
pub(crate) fn font_source() -> Box<dyn leonida_menu::font::FontSource + Send> {
    if leonida_menu::embedded::available() {
        Box::new(leonida_menu::embedded::Embedded::new(leonida_menu::gdi::GdiSmooth))
    } else {
        Box::new(leonida_menu::gdi::GdiSmooth)
    }
}

/// The menu painted for an output `w` by `h`: the cards at the crate's scale
/// for it, in the middle, over the tint.
fn paint(
    v: &MenuView, see: u8, epoch: u64, w: u32, h: u32,
) -> Option<(Sheet, leonida_gpu::overlay::PresentAck)> {
    let squeeze = leonida_gpu::overlay::painted_squeeze(w.max(1), h.max(1));
    let stamp = maps().paint(epoch, (w, h), squeeze)?;
    if w < 64 || h < 36 {
        return None;
    }
    let scale = menu_scale(w, h);
    let mut fonts = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    if fonts.as_ref().is_none_or(|(at, _)| *at != scale) {
        *fonts = Some((scale, Type::new(font_source())));
    }
    let (_, fonts) = fonts.as_mut()?;
    for text in texts(v, leonida_core::i18n::lookup) {
        fonts.want(text);
    }
    let (cards, _, layout) = leonida_menu::settings::paint_scaled(v, scale, fonts);
    let at = leonida_menu::settings::origin(w, h, (cards.w as u32, cards.h as u32));
    let laid = Arc::new(Laid { layout, at, out: (w, h), squeeze, shown: (v.page, v.selected) });
    let accepted: leonida_gpu::overlay::PresentAck = Arc::new(move || maps().accept(stamp, &laid));
    Some((compose(&cards, at, w, h, tint(see)), accepted))
}

/// How much of the game shows around the cards, in percent: the player's, and
/// all of it on the rows of the picture's look, whose colours are chosen on
/// the game as it is.
fn seen_through(s: &State) -> u8 {
    if look::on_picture_look(s) { 100 } else { super::menu::see(s) }
}

/// Shows the menu as it stands as cards, from the next present on. False if
/// there is nothing to show.
pub(super) fn show(s: &State) -> bool {
    if s.opts.is_empty() && s.menu.leaving.is_none() {
        return false;
    }
    // The crate's own words follow the host's language (the first call sets it).
    leonida_menu::i18n::set_host(leonida_core::i18n::lookup);
    let v = menu_view(s);
    let see = seen_through(s);
    let epoch = maps().show(&v);
    leonida_gpu::overlay::show_tracked(Arc::new(move |w, h| paint(&v, see, epoch, w, h)));
    true
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{Opt, State, extra, file, menu};
    use super::*;
    use leonida_game::settings::{Page, SETTINGS};

    pub(in crate::settings) fn state(env_key: Option<&str>) -> State {
        let opts = SETTINGS
            .iter()
            .map(|def| Opt {
                def,
                wanted: None,
                running: None,
                queued: None,
                title: None,
                env: (Some(def.key) == env_key).then(|| ("fixed".to_owned(), 1.0)),
                auto: None,
                preset: None,
                own: None,
            })
            .collect();
        State {
            // A folder that is not there: the menu's file is neither read
            // nor written (a value set stays in memory).
            path: std::env::temp_dir()
                .join("leonida-cards-tests-no-folder")
                .join("settings.ini"),
            file: file::File::parse(""),
            opts,
            menu: menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        }
    }

    fn cards(v: &MenuView) -> Vec<&Setting> {
        v.entries
            .iter()
            .filter_map(|e| match e {
                Entry::Setting(c) => Some(c),
                _ => None,
            })
            .collect()
    }

    /// The menu brought to the tab that has the option `key`, whatever keeps it out of sight; the option.
    fn go_to(s: &mut State, key: &str) -> usize {
        let o = s.opts.iter().position(|o| o.def.key == key).expect("the option");
        look::open_all(s);
        let has = |t: &look::Tab| look::rows(t).contains(&Item::Opt(o));
        let tab = look::tabs(s).iter().position(has).expect("its tab");
        let row = look::rows(&look::tabs(s)[tab]).iter().position(|&i| i == Item::Opt(o)).unwrap();
        // (The row picked, so that it is in view.)
        look::select(s, tab, row);
        o
    }

    /// The card of the option `o` on the tab shown.
    fn card_of(s: &State, o: usize) -> Setting {
        let label = menu::setting_label(s.opts[o].def);
        cards(&menu_view(s)).into_iter().find(|c| c.label == label).expect("its card").clone()
    }

    #[test]
    fn every_option_is_a_card_once_across_the_tabs() {
        let mut s = state(None);
        look::open_all(&mut s);
        let n = look::tabs(&s).len();
        let mut labels: Vec<String> = Vec::new();
        for tab in 0..n {
            s.menu.look.tab = tab;
            let v = menu_view(&s);
            assert_eq!(v.page, tab);
            assert_eq!(v.pages.len(), n);
            // (The Online tab's pages are too short for one.)
            let online = look::tabs(&s)[tab].name == super::super::online::TAB;
            assert_eq!(matches!(v.entries.first(), Some(Entry::Group(..))), !online, "tab {tab} opens on a heading");
            labels.extend(cards(&v).iter().map(|c| c.label.clone()));
        }
        for def in SETTINGS
            .iter()
            .filter(|d| matches!(d.page, Page::Picture | Page::Untested) && d.key != look::IN_CONSOLE_ROW && d.key != "sync_interval")
        {
            let label = menu::setting_label(def);
            let times = labels.iter().filter(|l| **l == label).count();
            // (One is for a card of more than 8 GB, which the PC the tests run on has or not.)
            let there = def.key != "sharp_at_speed" || super::super::large_card();
            assert_eq!(times, usize::from(there), "{}: {times} cards", def.key);
        }
    }

    #[test]
    fn a_card_shows_the_value_chosen_and_the_dot_of_a_changed_one() {
        let mut s = state(None);
        let o = go_to(&mut s, "motion_blur");
        s.opts[o].title = Some(1.0);
        let card = card_of(&s, o);
        assert_eq!((card.control, card.chosen, card.changed), (Control::Switch, Some(1), false), "the title's own");
        assert_eq!(card.shown, leonida_core::i18n::text("menu.choice.on"));
        s.opts[o].wanted = Some(0);
        let card = card_of(&s, o);
        assert_eq!((card.chosen, card.changed), (Some(0), true));
        // Back to the default: the button of the detail, by its key.
        let row = look::rows(&look::tabs(&s)[s.menu.look.tab]).iter().position(|&i| i == Item::Opt(o)).unwrap();
        let tab = s.menu.look.tab;
        look::select(&mut s, tab, row);
        assert!(menu_view(&s).detail.unwrap().reset);
        look::act_on(&mut s, menu::RESET);
        assert_eq!(s.opts[o].wanted, None);
        assert!(!menu_view(&s).detail.unwrap().reset);
    }

    #[test]
    fn an_option_the_environment_fixes_only_tells() {
        let mut s = state(Some("resolution"));
        let o = go_to(&mut s, "resolution");
        let card = card_of(&s, o);
        assert_eq!((card.control, card.shown.as_str(), card.changed), (Control::Info, "fixed", false));
        let free = go_to(&mut s, "gamma");
        assert_ne!(card_of(&s, free).control, Control::Info);
    }

    #[test]
    fn the_picked_card_carries_the_help_and_the_detail() {
        let mut s = state(None);
        go_to(&mut s, "upscaler");
        let v = menu_view(&s);
        let at = v.selected.expect("a card is picked");
        let Some(Entry::Setting(card)) = v.entries.get(at) else {
            panic!("the picked entry is a card")
        };
        let detail = v.detail.as_ref().expect("the detail panel");
        assert_eq!(detail.title, card.label);
        assert!(!detail.text.is_empty(), "what it does");
        let facts: Vec<&str> = detail.facts.iter().map(|f| f.0.as_str()).collect();
        for key in ["look.fact.applies", "look.fact.default"] {
            assert!(facts.contains(&leonida_core::i18n::text(key)), "{key}");
        }
        assert!(detail.choices.is_empty(), "its values only while one is picked from them");
    }

    #[test]
    fn every_card_is_paired_with_its_own_row() {
        let mut s = state(Some("resolution"));
        look::open_all(&mut s);
        for tab in 0..look::tabs(&s).len() {
            s.menu.look.tab = tab;
            let v = menu_view(&s);
            let rows = look::rows(&look::tabs(&s)[tab]);
            let cards = cards(&v);
            assert_eq!(cards.len(), rows.len(), "tab {tab}");
            for (card, &item) in cards.iter().zip(&rows) {
                assert_eq!(card.label, look::label(&s, item), "tab {tab}");
                // Only told: what is set elsewhere, and what a guest sees of the host's rules.
                let told = matches!(item, Item::Online(row) if row.is_told());
                assert_eq!(card.control == Control::Info, look::fixed(&s, item) || told, "tab {tab}: {}", card.label);
            }
        }
    }

    #[test]
    fn a_row_unused_with_these_settings_stays_editable() {
        // Without an upscaler the upscaler's mode is quieter and says why, but it can
        // still be chosen ahead.
        let mut s = state(None);
        let o = go_to(&mut s, "upscaler_mode");
        assert!(!card_of(&s, o).idle, "DLSS is there");
        let upscaler = s.opts.iter().position(|o| o.def.key == "upscaler").unwrap();
        s.opts[upscaler].wanted = Some(0);
        let card = card_of(&s, o);
        let why = leonida_core::i18n::text("look.res.needs_upscaler").to_owned();
        assert!(card.idle && card.disabled.is_empty(), "not locked");
        assert_eq!(card.under.map(|u| u.0), Some(why.clone()));
        let said: Vec<String> = menu_view(&s).detail.unwrap().status.into_iter().map(|x| x.0).collect();
        // And the card says where the size is chosen then: a page and a row there are.
        let place = ["look.tab.advanced", "setting.scaling_mode.label"].map(leonida_core::i18n::text);
        assert!(said.contains(&why) && said.iter().any(|t| place.iter().all(|p| t.contains(p))), "{said:?}");
        let was = look::values_of(&s, &Item::Opt(o));
        look::act_on(&mut s, menu::LEFT);
        assert_ne!(look::values_of(&s, &Item::Opt(o)), was);
    }

    /// A row that does nothing while another is off says which one, in every language its row has, and is itself again
    /// once that one is on.
    #[test]
    fn a_row_that_waits_for_another_names_it() {
        let mut s = state(None);
        look::open_all(&mut s);
        for (row, other, on) in [
            ("frame_generator", "frame_generation", 1),
            ("frame_warp_reach", "frame_warp", 1),
            ("color_tint", "color_tint_strength", 3),
            ("color_light_tint", "color_split", 3),
            ("neural_skin", "neural_rendering", 1),
        ] {
            let other = s.opts.iter().position(|o| o.def.key == other).unwrap();
            let o = go_to(&mut s, row);
            let name = menu::setting_label(s.opts[other].def);
            let card = card_of(&s, o);
            assert!(card.idle && card.under.clone().is_some_and(|u| u.0.contains(&name)), "{row}: {card:?}");
            s.opts[other].wanted = Some(on);
            assert!(!card_of(&s, o).idle, "{row}");
        }
        // What is not known is not claimed: the game's own motion blur, before it said what it has.
        let blur = s.opts.iter().position(|o| o.def.key == "motion_blur").unwrap();
        let strength = go_to(&mut s, "motion_blur_scale");
        assert!(!card_of(&s, strength).idle);
        s.opts[blur].title = Some(0.0);
        assert!(card_of(&s, strength).idle);
        // DLSS's own rows, with another upscaler.
        let model = Item::Start(super::super::extra::start("dlss_preset").unwrap());
        assert_eq!(look::idle(&s, model), None);
        let upscaler = s.opts.iter().position(|o| o.def.key == "upscaler").unwrap();
        s.opts[upscaler].wanted = Some(2);
        assert!(look::idle(&s, model).is_some_and(|why| why.contains("DLSS")));
    }

    #[test]
    fn the_fonts_are_asked_for_every_text_the_cards_show() {
        let mut s = state(None);
        go_to(&mut s, "language");
        let v = menu_view(&s);
        let all = texts(&v, |k| (k == "cards.close").then_some("\u{417}\u{430}\u{43a}\u{440}\u{44b}\u{442}\u{44c}"));
        for card in cards(&v) {
            assert!(all.contains(&card.label.as_str()));
            assert!(card.values.iter().all(|x| all.contains(&x.as_str())));
        }
        let detail = v.detail.as_ref().unwrap();
        assert!(detail.facts.iter().all(|(a, b)| all.contains(&a.as_str()) && all.contains(&b.as_str())));
        assert!(all.contains(&"\u{417}\u{430}\u{43a}\u{440}\u{44b}\u{442}\u{44c}"), "the crate's words in the host's language");
        assert!(all.contains(&"Change"), "English when the host lacks one");
        assert!(all.iter().any(|t| t.contains('\u{4e2d}')), "the language row's own names");
    }

    #[test]
    fn the_cards_show_the_value_being_chosen_before_it_is_taken() {
        let mut s = state(None);
        let tabs = look::tabs(&s);
        let has = |t: &look::Tab| look::rows(t).iter().position(|&i| i == Item::See);
        let (tab, row) = tabs
            .iter()
            .enumerate()
            .find_map(|(i, t)| has(t).map(|row| (i, row)))
            .expect("the see-through row");
        s.menu.look.tab = tab;
        for _ in 0..row {
            look::act_on(&mut s, menu::DOWN);
        }
        let was = menu::SEES
            .iter()
            .position(|&v| v == menu::see(&s))
            .expect("a choice");
        look::act_on(&mut s, menu::CONFIRM);
        look::act_on(&mut s, menu::DOWN);
        let v = menu_view(&s);
        let at = v.selected.expect("the see-through card");
        let Entry::Setting(card) = &v.entries[at] else {
            panic!("a card")
        };
        assert_eq!(card.chosen, Some(was + 1));
        assert_eq!(v.detail.as_ref().and_then(|d| d.chosen), Some(was + 1));
        assert_eq!(menu::see(&s), menu::SEES[was], "not taken yet");
        look::act_on(&mut s, menu::CONFIRM);
        assert_eq!(menu::see(&s), menu::SEES[was + 1]);
    }

    #[test]
    fn the_cards_ask_before_a_tab_is_reset() {
        let mut s = state(None);
        look::act_on(&mut s, menu::RESET_ALL);
        let v = menu_view(&s);
        let (question, _) = v.heading.clone().expect("the question");
        assert_eq!(question, leonida_core::i18n::text("look.reset.title"));
        assert_eq!(v.buttons.len(), 2, "yes and no");
        assert_eq!(v.button, Some(0), "what Enter does is lit");
        assert!(v.selected.is_none() && v.detail.is_none());
        look::act_on(&mut s, menu::BACK);
        let v = menu_view(&s);
        assert!(v.buttons.is_empty() && v.selected.is_some());
    }

    #[test]
    fn the_cards_name_the_new_looks_reset_keys() {
        let mut s = state(None);
        let keys = menu_view(&s).reset_keys.expect("our keys");
        assert_eq!((keys.default.as_str(), keys.page.as_str()), (leonida_core::i18n::text("look.key.space"), "F"));
        s.menu.look.pad = true;
        let keys = menu_view(&s).reset_keys.expect("our buttons");
        assert_eq!((keys.default.as_str(), keys.page.as_str()), ("X", "Y"));
    }

    #[test]
    fn the_tint_follows_the_see_through_and_keeps_the_game_visible() {
        assert_eq!(tint(0)[3], TINT_MOST);
        assert!(tint(80)[3] < tint(20)[3]);
        assert_eq!(tint(100)[3], 0);
    }

    #[test]
    fn the_cards_go_in_the_middle_over_the_tint_in_straight_colour() {
        let mut cards = Canvas::new(2, 1);
        // An opaque white pixel, and a half-covering red one (premultiplied).
        cards
            .px
            .copy_from_slice(&[255, 255, 255, 255, 128, 0, 0, 128]);
        let t = [0, 0, 255, 100];
        let sheet = compose(&cards, (1, 0), 4, 1, t);
        assert_eq!((sheet.at, sheet.size, sheet.ground), ((1, 0), (2, 1), t), "nothing to send but the cards");
        let out = sheet.whole(4, 1);
        assert_eq!(out[0], t, "the tint alone, as it is");
        assert_eq!(
            out[1],
            [255, 255, 255, 255],
            "an opaque card hides the tint"
        );
        assert_eq!(out[3], t);
        let [r, g, b, a] = out[2];
        assert_eq!(u32::from(a), 128 + 100 * 127 / 255);
        assert!(
            r > 180 && g == 0 && b > 0 && b < 100,
            "red over a little blue: {:?}",
            out[2]
        );
    }

    /// The picture is, to the last bit, the one that was made of every pixel of the output.
    #[test]
    fn the_cards_rectangle_and_one_colour_are_the_whole_picture() {
        fn every_pixel(cards: &Canvas, at: (i32, i32), w: i32, h: i32, tint: Rgba) -> Vec<[u8; 4]> {
            let ta = u32::from(tint[3]);
            let over = |src: [u32; 4]| {
                let a = src[3] + ta * (255 - src[3]) / 255;
                let colour = |c: usize| {
                    let pre = src[c] + u32::from(tint[c]) * ta / 255 * (255 - src[3]) / 255;
                    (pre * 255).checked_div(a).unwrap_or(0).min(255) as u8
                };
                [colour(0), colour(1), colour(2), a.min(255) as u8]
            };
            (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w - at.0, i / w - at.1);
                    if !(0..cards.w).contains(&x) || !(0..cards.h).contains(&y) {
                        return over([0; 4]);
                    }
                    let i = ((y * cards.w + x) * 4) as usize;
                    over([0, 1, 2, 3].map(|c| u32::from(cards.px[i + c])))
                })
                .collect()
        }
        let mut cards = Canvas::new(37, 23);
        let mut seed = 7u32;
        for px in cards.px.chunks_exact_mut(4) {
            let mut any = || {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16) as u8
            };
            let a = match any() % 4 {
                0 => 0,
                1 => 255,
                _ => any(),
            };
            let mut colour = || (u32::from(any()) * u32::from(a) / 255) as u8;
            px.copy_from_slice(&[colour(), colour(), colour(), a]);
        }
        for see in [0, 40, 100] {
            for at in [(9, 4), (-5, -3), (50, 30), (400, 0)] {
                let t = tint(see);
                assert_eq!(compose(&cards, at, 64, 36, t).whole(64, 36), every_pixel(&cards, at, 64, 36, t), "{see} {at:?}");
            }
        }
    }

    /// The entry of the view that is the card of row `row` of the tab shown.
    fn entry_of(v: &MenuView, row: usize) -> usize {
        v.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e, Entry::Setting(_)))
            .nth(row)
            .map(|(i, _)| i)
            .expect("the row's card")
    }

    fn picked_row(s: &State) -> usize {
        let v = menu_view(s);
        row_of(&v, v.selected.expect("a card is picked")).expect("the picked entry is a card")
    }

    /// A tab and row whose value is chosen here among at least three.
    fn chosen_row(s: &mut State) -> (usize, usize, Item) {
        for tab in 0..look::tabs(s).len() {
            for (row, item) in look::rows(&look::tabs(s)[tab]).into_iter().enumerate() {
                if matches!(item, Item::Opt(_))
                    && look::values_of(s, &item).is_some_and(|(n, _)| n >= 3)
                {
                    s.menu.look.tab = tab;
                    return (tab, row, item);
                }
            }
        }
        panic!("no option with three values")
    }

    #[test]
    fn row_of_counts_the_cards_and_not_the_headings() {
        let s = state(None);
        let v = menu_view(&s);
        assert_eq!(row_of(&v, 0), None, "a heading has no row");
        assert_eq!(row_of(&v, v.entries.len()), None, "past the end");
        for row in 0..cards(&v).len() {
            assert_eq!(row_of(&v, entry_of(&v, row)), Some(row));
        }
    }

    #[test]
    fn every_card_has_as_many_values_as_its_row() {
        // A click on a choice gives its index among the card's values, set
        // as the row counts them.
        let mut s = state(Some("resolution"));
        look::open_all(&mut s);
        for tab in 0..look::tabs(&s).len() {
            s.menu.look.tab = tab;
            let v = menu_view(&s);
            for (card, item) in cards(&v).into_iter().zip(look::rows(&look::tabs(&s)[tab])) {
                if let Some((n, _)) = look::values_of(&s, &item) {
                    assert_eq!(card.values.len(), n, "tab {tab}: {}", card.label);
                }
            }
        }
    }

    #[test]
    fn a_click_on_a_tab_brings_it_up_on_the_row_left_there() {
        let mut s = state(None);
        assert!(look::tabs(&s).len() > 1);
        let v = menu_view(&s);
        assert_eq!(
            mouse_on(
                &mut s,
                MouseAct::Click,
                Some(Hit::Entry(entry_of(&v, 2))),
                None
            ),
            (true, true)
        );
        assert_eq!(
            mouse_on(&mut s, MouseAct::Click, Some(Hit::Tab(1)), None),
            (true, true)
        );
        assert_eq!(s.menu.look.tab, 1);
        assert_eq!(picked_row(&s), 0);
        mouse_on(&mut s, MouseAct::Click, Some(Hit::Tab(0)), None);
        assert_eq!((s.menu.look.tab, picked_row(&s)), (0, 2));
    }

    #[test]
    fn a_click_on_a_card_picks_its_row_and_leaves_its_value() {
        let mut s = state(None);
        let (tab, row, item) = chosen_row(&mut s);
        let before = look::values_of(&s, &item);
        let e = entry_of(&menu_view(&s), row);
        assert_eq!(
            mouse_on(&mut s, MouseAct::Click, Some(Hit::Entry(e)), None),
            (true, true)
        );
        assert_eq!((s.menu.look.tab, picked_row(&s)), (tab, row));
        assert_eq!(look::values_of(&s, &item), before);
    }

    #[test]
    fn a_click_on_a_choice_sets_that_value() {
        let mut s = state(None);
        let (_, row, item) = chosen_row(&mut s);
        let e = entry_of(&menu_view(&s), row);
        let (n, _) = look::values_of(&s, &item).expect("values");
        mouse_on(
            &mut s,
            MouseAct::Click,
            Some(Hit::Choice { entry: e, value: 2 }),
            None,
        );
        assert_eq!(look::values_of(&s, &item), Some((n, 2)));
        assert_eq!(picked_row(&s), row);
        // A value past the row's is left alone.
        mouse_on(
            &mut s,
            MouseAct::Click,
            Some(Hit::Choice { entry: e, value: n }),
            None,
        );
        assert_eq!(look::values_of(&s, &item), Some((n, 2)));
    }

    #[test]
    fn a_click_on_an_arrow_steps_the_value_its_way() {
        let mut s = state(None);
        let (_, row, item) = chosen_row(&mut s);
        let e = entry_of(&menu_view(&s), row);
        let (n, now) = look::values_of(&s, &item).expect("values");
        mouse_on(
            &mut s,
            MouseAct::Click,
            Some(Hit::Step { entry: e, step: 1 }),
            None,
        );
        assert!(now + 1 < n, "not at the end of its values");
        assert_eq!(look::values_of(&s, &item), Some((n, now + 1)));
        mouse_on(
            &mut s,
            MouseAct::Click,
            Some(Hit::Step { entry: e, step: -1 }),
            None,
        );
        assert_eq!(look::values_of(&s, &item), Some((n, now)));
    }

    #[test]
    fn the_wheel_moves_the_cursor_a_row_a_notch_and_stops_at_the_ends() {
        let mut s = state(None);
        let rows = look::rows(&look::tabs(&s)[0]).len();
        assert!(rows > 3);
        assert_eq!(picked_row(&s), 0);
        assert_eq!(
            mouse_on(&mut s, MouseAct::Wheel(1), None, None),
            (true, false),
            "the top"
        );
        assert_eq!(picked_row(&s), 0);
        assert_eq!(
            mouse_on(&mut s, MouseAct::Wheel(-2), None, None),
            (true, true)
        );
        assert_eq!(picked_row(&s), 2);
        assert_eq!(
            mouse_on(&mut s, MouseAct::Wheel(1), None, None),
            (true, true)
        );
        assert_eq!(picked_row(&s), 1);
        assert_eq!(
            mouse_on(&mut s, MouseAct::Wheel(0), None, None),
            (true, false)
        );
        for _ in 0..rows {
            mouse_on(&mut s, MouseAct::Wheel(-5), None, None);
        }
        assert_eq!(picked_row(&s), rows - 1, "the bottom, not round to the top");
    }

    #[test]
    fn the_wheel_moves_through_a_list_being_chosen_from() {
        let mut s = state(None);
        let (tab, row, item) = chosen_row(&mut s);
        look::select(&mut s, tab, row);
        let (n, now) = look::values_of(&s, &item).expect("values");
        look::act_on(&mut s, menu::CONFIRM);
        assert_eq!(s.menu.look.choosing, Some(now), "Enter opened the list");
        mouse_on(&mut s, MouseAct::Wheel(-1), None, None);
        assert_eq!(s.menu.look.choosing, Some((now + 1).min(n - 1)));
        assert_eq!(picked_row(&s), row, "the row stays");
        mouse_on(&mut s, MouseAct::Wheel(5), None, None);
        assert_eq!(s.menu.look.choosing, Some(0));
        assert_eq!(
            look::values_of(&s, &item),
            Some((n, now)),
            "not taken before Enter"
        );
    }

    #[test]
    fn a_wheel_turn_or_a_new_tab_puts_out_the_light() {
        let mut s = state(None);
        mouse_on(&mut s, MouseAct::Move, None, Some(Spot::Entry(1)));
        mouse_on(&mut s, MouseAct::Wheel(-1), None, None);
        assert_eq!(menu_view(&s).hover, None);
        mouse_on(&mut s, MouseAct::Move, None, Some(Spot::Entry(1)));
        mouse_on(&mut s, MouseAct::Click, Some(Hit::Tab(1)), None);
        assert_eq!(menu_view(&s).hover, None);
    }

    #[test]
    fn a_move_lights_what_it_is_over_and_lets_the_title_have_it() {
        let mut s = state(None);
        let spot = Some(Spot::Entry(1));
        assert_eq!(mouse_on(&mut s, MouseAct::Move, None, spot), (false, true));
        assert_eq!(menu_view(&s).hover, spot);
        assert_eq!(
            mouse_on(&mut s, MouseAct::Move, None, spot),
            (false, false),
            "not shown again"
        );
        assert_eq!(mouse_on(&mut s, MouseAct::Move, None, None), (false, true));
        assert_eq!(menu_view(&s).hover, None);
    }

    #[test]
    fn a_click_off_the_cards_is_the_titles() {
        let mut s = state(None);
        assert_eq!(
            mouse_on(&mut s, MouseAct::Click, None, None),
            (false, false)
        );
    }

    #[test]
    fn asked_to_reset_only_the_buttons_answer() {
        let mut s = state(None);
        let (_, _, item) = chosen_row(&mut s);
        let was = look::values_of(&s, &item).map(|v| v.1);
        look::set_to(&mut s, item, 2);
        assert_ne!(was, Some(2));
        look::act_on(&mut s, menu::RESET_ALL);
        assert!(look::view(&s).ask_reset);
        let v = menu_view(&s);
        let on_card = Some(Hit::Entry(entry_of(&v, 1)));
        assert_eq!(
            mouse_on(&mut s, MouseAct::Click, on_card, None),
            (true, false)
        );
        assert_eq!(
            mouse_on(&mut s, MouseAct::Click, Some(Hit::Tab(1)), None),
            (true, false)
        );
        assert_eq!(
            mouse_on(&mut s, MouseAct::Wheel(-1), None, None),
            (true, false)
        );
        assert!(look::view(&s).ask_reset);
        assert_eq!(
            mouse_on(&mut s, MouseAct::Click, Some(Hit::Button(1)), None),
            (true, true)
        );
        assert!(!look::view(&s).ask_reset, "no: asked no more");
        assert_eq!(look::values_of(&s, &item).map(|v| v.1), Some(2), "no: kept");
        look::act_on(&mut s, menu::RESET_ALL);
        assert_eq!(
            mouse_on(&mut s, MouseAct::Click, Some(Hit::Button(0)), None),
            (true, true)
        );
        assert!(!look::view(&s).ask_reset, "yes: asked no more");
        assert_eq!(
            look::values_of(&s, &item).map(|v| v.1),
            was,
            "yes: back to the default"
        );
    }

    #[test]
    fn a_click_on_cards_no_longer_shown_is_let_go() {
        let _one = super::super::test_menu_lock();
        let mut s = state(None);
        let now = shown(&s);
        let v = menu_view(&s);
        let on = |shown| Pointed {
            hit: Some(Hit::Entry(entry_of(&v, 2))),
            spot: None,
            shown,
            stamp: maps().stamp,
            on: None,
        };
        let before = picked_row(&s);
        let gone = on((now.0 + 1, now.1));
        assert_eq!(
            apply(&mut s, MouseAct::Click, &gone),
            (true, false),
            "taken, nothing done"
        );
        assert_eq!(picked_row(&s), before);
        assert!(
            !Pointed { hit: None, ..gone }.off(&s),
            "a click off old cards is taken too"
        );
        assert!(
            Pointed {
                hit: None,
                ..on(now)
            }
            .off(&s)
        );
        assert_eq!(apply(&mut s, MouseAct::Click, &on(now)), (true, true));
        assert_eq!(picked_row(&s), 2);
    }

    #[test]
    fn publishing_a_stale_or_resized_paint_leaves_the_map_retired() {
        let _one = super::super::test_menu_lock();
        let mut maps = Maps::default();
        let mut view = MenuView::default();
        let epoch = maps.show(&view);
        let stamp = maps.paint(epoch, (640, 360), (1.0, 1.0)).unwrap();
        let laid = Arc::new(Laid {
            layout: Layout::default(), at: (0, 0), out: (640, 360), squeeze: (1.0, 1.0),
            shown: (0, None),
        });
        assert!(maps.visible.is_none(), "painting alone must not publish the map");
        maps.accept(stamp, &laid);
        assert!(maps.visible.is_some());
        view.hover = Some(Spot::Tab(0));
        assert_eq!(maps.show(&view), epoch, "hover does not retire the same map");

        let resized = maps.paint(epoch, (800, 600), (1.0, 1.0)).unwrap();
        maps.accept(stamp, &laid);
        assert!(maps.visible.is_none(), "the previous output cannot authorize input");
        maps.accept(resized, &laid);
        assert!(maps.visible.is_some());

        view.page = 1;
        assert_ne!(maps.show(&view), epoch);
        assert!(maps.paint(epoch, (800, 600), (1.0, 1.0)).is_none());
        maps.accept(resized, &laid);
        assert!(maps.visible.is_none(), "an old callback cannot republish another tab");
    }

    #[test]
    fn the_window_point_goes_back_through_the_overlays_squeeze() {
        // A 1000 x 500 output on a wider window: the picture is shown half as
        // wide in its middle, from 250 to 750.
        let laid = Laid {
            layout: Layout::default(),
            at: (100, 50),
            out: (1000, 500),
            squeeze: (0.5, 1.0),
            shown: (0, None),
        };
        assert_eq!(on_cards(&laid, 0.25, 0.0), (-100.0, -50.0));
        assert_eq!(on_cards(&laid, 0.5, 0.5), (400.0, 200.0));
        assert_eq!(on_cards(&laid, 0.75, 1.0), (900.0, 450.0));
    }

    #[test]
    fn a_point_of_the_window_falls_on_the_cards_from_their_corner() {
        let laid = Laid {
            layout: Layout::default(),
            at: (100, 50),
            out: (1000, 500),
            squeeze: (1.0, 1.0),
            shown: (0, None),
        };
        assert_eq!(on_cards(&laid, 0.5, 0.5), (400.0, 200.0));
        assert_eq!(on_cards(&laid, 0.0, 0.0), (-100.0, -50.0));
    }

    /// The picture of the tab shown, laid out for a 1920 x 1080 output as the player sees it.
    fn seen(s: &State) -> Arc<Laid> {
        seen_on(s, (1920, 1080))
    }

    fn seen_on(s: &State, (w, h): (u32, u32)) -> Arc<Laid> {
        let v = menu_view(s);
        let mut fonts = Type::new(Box::new(leonida_menu::font::Dots));
        let (cards, _, layout) = leonida_menu::settings::paint_scaled(&v, scale_at(w, h, 1.0), &mut fonts);
        let at = leonida_menu::settings::origin(w, h, (cards.w as u32, cards.h as u32));
        Arc::new(Laid { layout, at, out: (w, h), squeeze: (1.0, 1.0), shown: (v.page, v.selected) })
    }

    /// The window's point (as fractions) that is (`x`, `y`) of the cards of `laid`.
    fn window_point(laid: &Laid, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = laid.out;
        ((x + laid.at.0 as f32) / w as f32, (y + laid.at.1 as f32) / h as f32)
    }

    #[test]
    fn a_slider_follows_the_mouse_until_it_lets_go() {
        let _one = super::super::test_menu_lock();
        let mut s = state(None);
        let o = go_to(&mut s, "color_contrast");
        let laid = seen(&s);
        let v = menu_view(&s);
        let label = menu::setting_label(s.opts[o].def);
        let entry = v.entries.iter().position(|e| matches!(e, Entry::Setting(c) if c.label == label)).unwrap();
        let slide = *laid.layout.sliders.iter().find(|l| l.entry == entry).expect("a slider");
        let y = (slide.track.y0 + slide.track.y1) / 2.0;
        // Pressed at three quarters: that value, and the slider is held.
        let x = slide.track.x0 + slide.track.w() * 0.7;
        let hit = leonida_menu::settings::hit(&laid.layout, x, y);
        assert_eq!(hit, Some(Hit::Slide { entry, value: 7 }));
        let at = Pointed { hit, spot: None, shown: shown(&s), stamp: maps().stamp, on: Some(Arc::clone(&laid)) };
        assert_eq!(apply(&mut s, MouseAct::Click, &at), (true, true));
        assert_eq!(card_of(&s, o).shown, choices::percent(1.2));
        // Moved far to the left, and off the slider's line: its lowest value, at the next poll.
        let (fx, fy) = window_point(&laid, slide.track.x0 - 300.0, y + 200.0);
        assert!(drag(&mut s, fx, fy));
        assert_eq!(card_of(&s, o).shown, choices::percent(1.2), "not before the poll");
        assert!(dragged(&mut s));
        assert_eq!(card_of(&s, o).shown, choices::percent(0.5));
        assert!(!dragged(&mut s), "nothing new to take");
        // Let go: a move is only a move.
        s.menu.look.drag = None;
        assert!(!drag(&mut s, fx, fy) && !dragged(&mut s));
    }

    /// A click where the pointer is, on what the player sees.
    fn click(s: &mut State, laid: &Arc<Laid>, hit: Hit) -> (bool, bool) {
        let at = Pointed { hit: Some(hit), spot: None, shown: shown(s), stamp: maps().stamp, on: Some(Arc::clone(laid)) };
        apply(s, MouseAct::Click, &at)
    }

    /// Whichever row in view is clicked, the list does not move: the same row is under the pointer for the next click,
    /// and an arrow clicked twice works its own row twice. The keys go on from there.
    #[test]
    fn a_click_leaves_the_list_where_it_is() {
        let _one = super::super::test_menu_lock();
        let mut s = state(None);
        let seen = |s: &State| seen_on(s, (1280, 720));
        for tab in 0..look::tabs(&s).len() {
            let rows = look::rows(&look::tabs(&s)[tab]);
            // From the top, and from a list the keys have scrolled.
            for from in [0, rows.len() * 2 / 3] {
                look::select(&mut s, tab, 0);
                (s.menu.look.from, s.menu.look.held) = (0, false);
                look::select(&mut s, tab, from);
                let laid = seen(&s);
                for &(entry, _) in &laid.layout.cards {
                    let row = row_of(&menu_view(&s), entry).expect("a row");
                    let item = rows[row];
                    if matches!(item, Item::Bind(_) | Item::Export | Item::Import | Item::Recommend | Item::Online(_) | Item::Fold(_)) {
                        continue;
                    }
                    assert_eq!(click(&mut s, &laid, Hit::Entry(entry)), (true, true), "{item:?}");
                    let after = seen(&s);
                    assert_eq!((picked_row(&s), &after.layout.cards), (row, &laid.layout.cards), "{item:?}");
                    // Its arrow, twice. (Of the title's own values: the others are the process's, and other tests' too.)
                    let own = matches!(item, Item::Opt(o) if s.opts[o].def.page == Page::Untested);
                    if own && laid.layout.steps.iter().any(|step| step.0 == entry) {
                        for step in [1, 1, -1, -1] {
                            click(&mut s, &after, Hit::Step { entry, step });
                        }
                        assert_eq!((picked_row(&s), &seen(&s).layout.cards), (row, &laid.layout.cards), "{item:?}");
                    }
                }
                // The next key moves the list by a row at most.
                if let Some(&(last, _)) = laid.layout.cards.last()
                    && !look::on_online(&s)
                {
                    let row = row_of(&menu_view(&s), last).unwrap();
                    look::select(&mut s, tab, row);
                    look::clicked(&mut s, laid.layout.first, tab, &rows);
                    look::act_on(&mut s, menu::UP);
                    let (was, now) = (laid.layout.first, seen(&s).layout.first);
                    assert!(now >= was && now <= was + 2, "{was} {now}");
                }
            }
        }
        // Another page begins at its top.
        look::select(&mut s, 1, 0);
        assert_eq!((s.menu.look.from, s.menu.look.held), (0, false));
    }

    /// A row that opens stays in view with what it opens, and the second half of a double click on it does nothing.
    #[test]
    fn a_double_click_on_a_row_that_opens_opens_it() {
        let _one = super::super::test_menu_lock();
        let mut s = state(None);
        let seen = |s: &State| seen_on(s, (1280, 720));
        let tabs = look::tabs(&s);
        for (tab, row) in tabs.iter().enumerate().flat_map(|(tab, t)| {
            let rows = look::rows(t).into_iter().enumerate();
            rows.filter(|(_, i)| matches!(i, Item::Fold(_))).map(move |(row, _)| (tab, row)).collect::<Vec<_>>()
        }) {
            look::select(&mut s, tab, row);
            s.menu.look.folded = None;
            let laid = seen(&s);
            let entry = menu_view(&s).selected.unwrap();
            let long = look::rows(&look::tabs(&s)[tab]).len();
            click(&mut s, &laid, Hit::Entry(entry));
            let open = look::rows(&look::tabs(&s)[tab]).len();
            assert!(open > long);
            let now = seen(&s);
            assert!(now.layout.first <= entry && now.layout.last > entry + 2, "{entry}: {}..{}", now.layout.first, now.layout.last);
            // Wherever the pointer is by now.
            for other in [entry, now.layout.cards[0].0] {
                s.menu.look.folded = Some(std::time::Instant::now());
                assert_eq!(click(&mut s, &now, Hit::Entry(other)), (true, false));
            }
            assert_eq!((look::rows(&look::tabs(&s)[tab]).len(), picked_row(&s)), (open, row));
            // A click later on shuts it.
            s.menu.look.folded = None;
            let on = seen(&s);
            click(&mut s, &on, Hit::Entry(entry));
            assert_eq!(look::rows(&look::tabs(&s)[tab]).len(), long);
        }
    }

    #[test]
    fn a_click_on_a_switch_takes_its_other_state() {
        let mut s = state(None);
        let o = go_to(&mut s, "motion_blur");
        s.opts[o].title = Some(0.0);
        assert_eq!((card_of(&s, o).control, card_of(&s, o).chosen), (Control::Switch, Some(0)));
        for on in [1, 0] {
            let laid = seen(&s);
            let v = menu_view(&s);
            let label = menu::setting_label(s.opts[o].def);
            let entry = v.entries.iter().position(|e| matches!(e, Entry::Setting(c) if c.label == label)).unwrap();
            let &(_, value, _) = laid.layout.choices.iter().find(|(e, ..)| *e == entry).expect("the switch");
            assert_eq!(value, on);
            mouse_on(&mut s, MouseAct::Click, Some(Hit::Choice { entry, value }), None);
            assert_eq!(card_of(&s, o).chosen, Some(on));
        }
    }

    #[test]
    fn values_stop_at_their_ends_and_the_console_row_has_three() {
        let mut s = state(None);
        s.menu.look.tab = look::tabs(&s).iter().position(|t| look::rows(t).contains(&Item::Console)).unwrap();
        let row = look::rows(&look::tabs(&s)[s.menu.look.tab]).iter().position(|&i| i == Item::Console).unwrap();
        let tab = s.menu.look.tab;
        look::select(&mut s, tab, row);
        let pro = s.opts.iter().position(|o| o.def.key == look::IN_CONSOLE_ROW).unwrap();
        for (press, now, pro_on) in [
            (menu::LEFT, 0, None),
            (menu::LEFT, 0, None),
            (menu::LEFT, 0, None),
            (menu::RIGHT, 1, None),
            (menu::RIGHT, 2, Some(0)),
            (menu::RIGHT, 2, Some(0)),
            (menu::LEFT, 1, None),
        ] {
            look::act_on(&mut s, press);
            assert_eq!((look::console_now(&s), s.opts[pro].wanted), (now, pro_on));
        }
    }

    #[test]
    fn what_waits_for_the_next_start_is_said_once_with_its_number() {
        let mut s = state(None);
        assert_eq!(look::waiting(&s), usize::from(mouse_waits()), "nothing was changed");
        let before = look::waiting(&s);
        let o = go_to(&mut s, "resolution");
        s.opts[o].wanted = Some(0);
        let budget = super::super::extra::start("stream_budget").unwrap();
        look::set_to(&mut s, Item::Start(budget), 2);
        assert_eq!(look::waiting(&s), before + 2);
        let note = menu_view(&s).note.expect("a line at the foot").0;
        assert!(note.contains(&(before + 2).to_string()), "{note}");
        // Set back to what this run has: nothing waits for it any more.
        look::set_to(&mut s, Item::Start(budget), 0);
        assert_eq!(look::waiting(&s), before + 1);
    }

    /// Every value says when a change of it applies, once: in its section's heading where all of its rows are alike, else
    /// under its name, and as the card on the right says it.
    #[test]
    fn every_value_says_when_a_change_applies() {
        let mut s = state(None);
        s.live = true;
        look::open_all(&mut s);
        let word = |key: &str| leonida_core::i18n::text(key).to_owned();
        let (now, next) = (word("look.fact.now"), word("look.fact.next_start"));
        let (mut in_headings, mut on_rows) = (0, 0);
        for tab in 0..look::tabs(&s).len() {
            if look::tabs(&s)[tab].name == super::super::online::TAB {
                continue;
            }
            for row in 0..look::rows(&look::tabs(&s)[tab]).len() {
                look::select(&mut s, tab, row);
                let v = menu_view(&s);
                let at = v.selected.expect("its entry");
                let heading = v.entries[..at].iter().rev().find_map(|e| match e {
                    Entry::Group(_, all) => Some(all.clone()),
                    _ => None,
                });
                let Entry::Setting(card) = &v.entries[at] else { panic!("no card") };
                let item = look::rows(&look::tabs(&s)[tab])[row];
                let applies = word("look.fact.applies");
                let told = v.detail.expect("its card").facts.into_iter().find(|f| f.0 == applies).map(|f| f.1);
                let under = card.under.as_ref().map(|u| u.0.clone());
                if card.idle {
                    // (What it waits for stands there; when it applies is in the heading or on the card.)
                    let why = look::idle(&s, item).unwrap_or_else(|| word("look.idle.card"));
                    assert_eq!(under, Some(why), "{item:?}");
                    assert!(told.is_some(), "{item:?}");
                    continue;
                }
                if under.as_ref().is_some_and(|u| *u != now && *u != next) {
                    // (Keyboard driving, whose state is the process's.)
                    assert!(item == Item::KeyboardDriving && mouse_waits(), "{item:?}");
                    continue;
                }
                let heading = heading.filter(|h| !h.is_empty());
                assert!(under.is_none() || heading.is_none(), "{item:?} says it twice");
                in_headings += usize::from(heading.is_some());
                on_rows += usize::from(under.is_some());
                // (A button, such as the one that starts the game again, says nothing of its own.)
                if told.is_some() {
                    assert_eq!(under.or(heading), told, "{item:?}");
                } else {
                    assert_eq!(under, None, "{item:?}");
                }
            }
        }
        assert!(in_headings > 50 && on_rows > 10, "{in_headings} {on_rows}");
    }

    /// A value that waits says what the game runs with now, on its row, until it is back or the game starts again.
    #[test]
    fn a_row_that_waits_says_what_runs_now() {
        let mut s = state(None);
        s.live = true;
        let o = go_to(&mut s, "resolution");
        let runs = |now: &str| leonida_core::i18n::format("look.under.waits", &[&now]);
        s.opts[o].auto = Some(leonida_game::settings::size(2560, 1440));
        let chosen = s.opts[o].def.choices.iter().position(|c| c.text == "1920x1080");
        s.opts[o].wanted = chosen;
        assert_eq!(card_of(&s, o).under, Some((runs("2560 \u{d7} 1440"), leonida_menu::settings::Tone::Warn)));
        s.opts[o].running = chosen;
        assert_ne!(card_of(&s, o).under.map(|u| u.1), Some(leonida_menu::settings::Tone::Warn));
        // One the layer reads at its start, whatever changed it.
        let budget = super::super::extra::start("stream_budget").unwrap();
        super::super::extra::set(&mut s, budget, 2);
        let row = |s: &State| look::under(s, Item::Start(budget), None).unwrap();
        assert_eq!(row(&s).0, runs(leonida_core::i18n::text("menu.choice.auto")));
        super::super::extra::set(&mut s, budget, 0);
        assert_eq!(row(&s).0, leonida_core::i18n::text("look.fact.next_start"));
    }

    /// A budget too low for the card is not offered; one that is set all the same is shown, with the way on and back. And
    /// one written by hand is what the row says the game runs with.
    #[test]
    fn a_budget_too_low_for_the_card_is_not_offered() {
        use super::super::{choices, extra};
        let mut s = state(None);
        let budget = extra::start("stream_budget").unwrap();
        let names = |s: &State, least: u64| -> Vec<String> {
            choices::of_start_from(s, budget, least).list.into_iter().map(|c| c.name).collect()
        };
        let auto = leonida_core::i18n::text("menu.choice.auto");
        assert_eq!(names(&s, 0).len(), 6, "no run: all of them");
        // A 24 GB card has the title's own 6236 MB, an 8 GB card 4000.
        assert_eq!(names(&s, extra::enough_of(6236)), [auto, "5000 MB", "6000 MB"]);
        assert_eq!(names(&s, extra::enough_of(4000)), [auto, "3000 MB", "4000 MB", "5000 MB", "6000 MB"]);
        extra::set(&mut s, budget, 1);
        assert_eq!(extra::asked_mb(&s, budget), Some(2000));
        let set = choices::of_start_from(&s, budget, 4677);
        assert_eq!((set.shown(), set.list[set.at].name.as_str(), set.changed()), ("2000 MB", "5000 MB", true));
        // By hand, before the menu was opened: shown as it is, and no other value lit in its place.
        s.menu.look.started_with.clear();
        menu::set_value(&mut s, "stream_budget", Some("2500"));
        let card = setting_of(&s, Item::Start(budget), None, None);
        assert_eq!((card.shown.as_str(), card.chosen, card.control), ("2500 MB", None, Control::Choice));
        assert_eq!(setting_of(&s, Item::Start(budget), Some(1), None).chosen, Some(1), "while one is picked");
        menu::set_value(&mut s, "stream_budget", Some("2500"));
        extra::set(&mut s, budget, 0);
        let under = look::under(&s, Item::Start(budget), None).unwrap().0;
        assert_eq!(under, leonida_core::i18n::format("look.under.waits", &[&"2500 MB"]));
        assert_eq!(extra::asked_mb(&s, budget), None);
    }

    /// What takes the running game a moment is said as the value is picked, and only then.
    #[test]
    fn a_change_that_takes_a_moment_says_so_once() {
        let mut s = state(None);
        s.live = true;
        let pick = |s: &mut State, key: &str, to: usize| {
            let o = go_to(s, key);
            look::set_to(s, Item::Opt(o), to);
            s.menu.note.clone()
        };
        let said = |key: &str| Some(leonida_core::i18n::text(key).to_owned());
        assert_eq!(pick(&mut s, "texture_detail", 0), said("look.moment.textures"));
        assert_eq!(pick(&mut s, "object_detail_distance", 1), said("look.moment.distance"));
        assert_eq!(pick(&mut s, "motion_blur", 1), said("look.moment.remade"), "by the title's frame reset");
        assert_eq!(pick(&mut s, "color_contrast", 1), None, "seen at once");
        assert_eq!(pick(&mut s, "depth_of_field", 0), None, "nothing happens before the next start");
        let o = go_to(&mut s, "texture_detail");
        assert_eq!(s.menu.note, None, "gone with the next step");
        look::act_on(&mut s, menu::RESET);
        assert_eq!((s.opts[o].wanted, s.menu.note.clone()), (None, said("look.moment.textures")));
        look::act_on(&mut s, menu::RESET);
        assert_eq!(s.menu.note, None, "it was at its default");
    }

    /// Whether keyboard driving already differs from the run's (its state is the process's, not the test's).
    fn mouse_waits() -> bool {
        crate::modules::gameinput::mouse::keyboard_driving_wanted() != crate::vehicle::keyboard_driving()
    }

    #[test]
    fn the_tab_and_the_row_are_found_again_when_the_menu_opens_again() {
        let mut s = state(None);
        look::select(&mut s, 3, 2);
        super::super::menu::close(&mut s);
        assert_eq!((s.menu.look.tab, picked_row(&s)), (3, 2));
    }

    #[test]
    fn the_reset_button_of_the_page_asks_first() {
        let mut s = state(None);
        assert_eq!(mouse_on(&mut s, MouseAct::Click, Some(Hit::ResetPage), None), (true, true));
        assert!(s.menu.look.ask_reset);
        // The way out says no.
        mouse_on(&mut s, MouseAct::Click, Some(Hit::Close), None);
        assert!(!s.menu.look.ask_reset);
    }

    /// The Online tab with the mouse: a button works its row, a click on the row's name only picks it (the fold opens
    /// wherever it is clicked), a segment takes its value, and the way out goes back before it closes.
    #[test]
    fn the_online_tabs_buttons_are_clicked_and_its_names_are_not() {
        let _one = super::super::test_menu_lock();
        use super::super::online::{self, Row, tests as pretend};
        let mut s = state(None);
        let click = |s: &mut State, hit: Hit| {
            pretend::a_while_later(s);
            mouse_on(s, MouseAct::Click, Some(hit), None);
        };
        // (No headings there: a row's entry is its place.)
        let at = |s: &State, row: Row| online::shown_rows(s).iter().position(|r| *r == row).expect("the row");
        pretend::before_a_session(&mut s);
        let entry = at(&s, Row::New);
        click(&mut s, Hit::Entry(entry));
        assert_eq!((picked_row(&s), online::can_go_back(&s)), (entry, false), "its name");
        click(&mut s, Hit::Choice { entry, value: 0 });
        assert!(online::can_go_back(&s), "its button");
        assert_eq!(menu_view(&s).way_out.as_deref(), Some(leonida_core::i18n::text("online.back")));
        let short = online::shown_rows(&s).len();
        let fold = at(&s, Row::More);
        click(&mut s, Hit::Entry(fold));
        assert!(online::shown_rows(&s).len() > short);
        let entry = at(&s, Row::Players);
        click(&mut s, Hit::Slide { entry, value: 0 });
        assert_eq!(cards(&menu_view(&s))[entry].shown, "2");
        click(&mut s, Hit::Reset);
        assert_eq!(cards(&menu_view(&s))[entry].shown, "8");
        click(&mut s, Hit::Close);
        assert!(!online::can_go_back(&s) && menu_view(&s).way_out.is_none(), "back, not out");
        assert_eq!(picked_row(&s), at(&s, Row::New));
        // In a session: a click beside the button leaves nothing.
        pretend::as_a_guest(&mut s);
        let entry = at(&s, Row::Leave);
        click(&mut s, Hit::Entry(entry));
        assert_eq!((picked_row(&s), s.menu.note.clone()), (entry, None));
        click(&mut s, Hit::Choice { entry, value: 0 });
        assert_eq!(s.menu.note.as_deref(), Some(leonida_core::i18n::text("online.done.left")));
    }

    #[test]
    fn a_double_click_on_restart_only_arms_it() {
        let mut s = state(None);
        s.menu.look.tab = look::tabs(&s).iter().position(|t| look::rows(t).contains(&Item::Restart)).unwrap();
        let row = look::rows(&look::tabs(&s)[s.menu.look.tab]).iter().position(|&i| i == Item::Restart).unwrap();
        let entry = entry_of(&menu_view(&s), row);
        let click = Some(Hit::Choice { entry, value: 0 });
        mouse_on(&mut s, MouseAct::Click, click, None);
        assert_eq!(s.menu.note, None, "the first click picks the row");
        mouse_on(&mut s, MouseAct::Click, click, None);
        assert_eq!(s.menu.note.as_deref(), Some(leonida_core::i18n::text("look.restart.again")));
    }

    /// The shader heap's row picked, with what counts the times Windows is asked, which the player refuses.
    fn on_the_heap() -> (State, usize, Arc<Mutex<Vec<u32>>>) {
        let mut s = state(None);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let count = Arc::clone(&asked);
        s.menu.heap.answers = Some(Arc::new(move |mb| {
            count.lock().unwrap().push(mb);
            extra::Answer::Refused
        }));
        let tab = look::tabs(&s).iter().position(|t| look::rows(t).contains(&Item::Heap)).unwrap();
        let row = look::rows(&look::tabs(&s)[tab]).iter().position(|&i| i == Item::Heap).unwrap();
        look::select(&mut s, tab, row);
        let entry = entry_of(&menu_view(&s), row);
        (s, entry, asked)
    }

    /// Until the player has answered Windows.
    fn answered(s: &State) -> extra::HeapTold {
        for _ in 0..600 {
            if s.menu.heap.told().waiting.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        s.menu.heap.told()
    }

    /// Windows is asked for a size of the shader heap by Enter on one that is lit, and by nothing else: not by going from
    /// one to the other, nor by the row's default or the page's.
    #[test]
    fn going_over_the_shader_heaps_sizes_asks_windows_nothing() {
        use super::super::menu::{BACK, CONFIRM, DOWN, LEFT, RESET, RESET_ALL, RIGHT, UP};
        let (mut s, _, asked) = on_the_heap();
        let at = |s: &State| (s.menu.look.tab, s.menu.look.row[s.menu.look.tab]);
        let place = at(&s);
        let sizes = look::values_of(&s, &Item::Heap).unwrap().0;
        for act in [RIGHT, RIGHT, LEFT, LEFT, LEFT, UP, DOWN, RIGHT, BACK, LEFT, RIGHT, BACK, RESET, RESET_ALL, CONFIRM, CONFIRM, RIGHT] {
            look::act_on(&mut s, act);
            assert_eq!(at(&s), place, "{act:#x}");
        }
        for notches in [1, -1, -1, 1] {
            look::wheel(&mut s, notches);
        }
        assert!(s.menu.look.choosing.is_some_and(|k| k < sizes));
        look::act_on(&mut s, BACK);
        assert!(s.menu.look.choosing.is_none());
        assert_eq!((answered(&s), asked.lock().unwrap().len()), (extra::HeapTold::default(), 0));
        // Lit, it says what comes and of which size; the one the driver has says nothing.
        let name = |mb: u32| leonida_core::i18n::format("look.heap.again", &[&format!("{mb} MB")]);
        look::act_on(&mut s, RIGHT);
        assert_eq!(s.menu.note, Some(name(1024)));
        look::act_on(&mut s, RIGHT);
        assert_eq!(s.menu.note, Some(name(2048)));
        look::act_on(&mut s, RIGHT);
        assert_eq!((s.menu.look.choosing, &s.menu.note), (Some(0), &None), "Auto");
        look::act_on(&mut s, LEFT);
        look::act_on(&mut s, CONFIRM);
        assert_eq!(answered(&s).last, Some(extra::Answer::Refused));
        assert_eq!(*asked.lock().unwrap(), [2048]);
        assert_eq!(s.menu.look.choosing, None);
    }

    /// A click on a size lights it, a double click no more than that; the next one asks Windows.
    #[test]
    fn a_double_click_on_a_shader_heaps_size_only_lights_it() {
        let _one = super::super::test_menu_lock();
        let (mut s, entry, asked) = on_the_heap();
        let click = |s: &mut State, value: usize| {
            mouse_on(s, MouseAct::Click, Some(Hit::Choice { entry, value }), None);
        };
        click(&mut s, 0);
        assert_eq!((s.menu.look.choosing, s.menu.note.clone()), (None, None), "the one it has");
        click(&mut s, 2);
        click(&mut s, 2);
        assert_eq!((s.menu.look.choosing, asked.lock().unwrap().len()), (Some(2), 0));
        assert_eq!(s.menu.note, Some(leonida_core::i18n::format("look.heap.again", &[&"2048 MB"])));
        s.menu.look.lit = None;
        click(&mut s, 1);
        s.menu.look.lit = None;
        assert_eq!((s.menu.look.choosing, asked.lock().unwrap().len()), (Some(1), 0), "another");
        click(&mut s, 1);
        assert_eq!(answered(&s).last, Some(extra::Answer::Refused));
        assert_eq!(*asked.lock().unwrap(), [1024]);
    }

    /// How the asking stands is under the row's name and in the card: that Windows asks, then that nothing has changed, or
    /// that it waits for the next start as any other value does.
    #[test]
    fn the_shader_heaps_row_says_what_became_of_the_asking() {
        use extra::{Answer, HeapTold};
        let t = |key: &str| leonida_core::i18n::text(key).to_owned();
        let (mut s, entry, _) = on_the_heap();
        let waiting = look::waiting(&s);
        let seen = |s: &State| {
            let v = menu_view(s);
            let Entry::Setting(row) = &v.entries[entry] else { panic!("a row") };
            let card: Vec<String> = v.detail.as_ref().unwrap().status.iter().map(|(text, _)| text.clone()).collect();
            (row.under.as_ref().map(|u| u.0.clone()), row.shown.clone(), card)
        };
        let auto = t("menu.choice.auto");
        for (told, words, shown) in [
            (HeapTold { waiting: Some(2048), ..Default::default() }, t("look.heap.asking"), &auto),
            (HeapTold { last: Some(Answer::Refused), ..Default::default() }, t("look.heap.refused"), &auto),
            (HeapTold { last: Some(Answer::Failed), ..Default::default() }, t("look.heap.failed"), &auto),
            (HeapTold { set: Some(1024), waiting: Some(2048), last: None }, t("look.heap.asking"), &"1024 MB".to_owned()),
            (HeapTold { set: Some(1024), waiting: None, last: Some(Answer::Refused) }, t("look.heap.refused"), &"1024 MB".to_owned()),
        ] {
            s.menu.heap.tell(told);
            let (under, value, card) = seen(&s);
            assert_eq!((under.as_ref(), &value), (Some(&words), shown), "{told:?}");
            assert!(card.contains(&words), "{told:?}: {card:?}");
            assert_eq!(card.contains(&t("look.heap.asking.where")), told.waiting.is_some());
            assert_eq!(card.contains(&t("look.heap.admin")), told.waiting.is_none());
        }
        // Set: the words of what waits, and counted with it at the foot.
        assert_eq!(look::waiting(&s), waiting + 1);
        s.menu.heap.tell(HeapTold { set: Some(2048), waiting: None, last: Some(Answer::Set) });
        let (under, value, card) = seen(&s);
        assert_eq!((under, value.as_str()), (Some(t(look::Applies::NextStart.key())), "2048 MB"));
        assert!(card.contains(&t("look.status.waits")));
        // A size lit anew: what became of the last one is over.
        s.menu.heap.tell(HeapTold { last: Some(Answer::Refused), ..Default::default() });
        look::light_heap(&mut s, 1);
        assert_eq!(s.menu.heap.told(), HeapTold::default());
    }

    /// The names of all the pages side by side in every language, with the letters the player sees: none is left off the
    /// strip, whichever is shown.
    #[test]
    fn every_page_has_its_place_on_the_strip_in_every_language() {
        let mut s = state(None);
        look::open_all(&mut s);
        let mut fonts = Type::new(font_source());
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        for file in std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()) {
            let all = std::fs::read_to_string(&file).unwrap();
            let line = |key: &str| {
                let at = all.find(&format!("\"{key}\": \"")).unwrap_or_else(|| panic!("{file:?}: {key}")) + key.len() + 5;
                all[at..at + all[at..].find("\",").unwrap()].to_owned()
            };
            let pages: Vec<String> = look::tabs(&s).iter().map(|t| line(t.name)).collect();
            let way_out = Some(line("cards.close"));
            for text in pages.iter().chain(&way_out) {
                fonts.want(text);
            }
            for (w, h) in [(1280, 720), (1920, 1080), (3840, 2160), (1024, 768)] {
                for page in [0, pages.len() - 1] {
                    let v = MenuView { pages: pages.clone(), page, way_out: way_out.clone(), ..Default::default() };
                    let (_, _, layout) = leonida_menu::settings::paint_scaled(&v, scale_at(w, h, 1.0), &mut fonts);
                    assert!(layout.tabs.iter().all(|r| r.w() > 0.0), "{file:?} {w}x{h}: {pages:?}");
                }
            }
        }
    }

    #[test]
    fn the_menu_stays_in_the_picture_at_every_size() {
        use leonida_menu::settings::size::{HEIGHT, WIDTH};
        for (w, h) in [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160), (1024, 768), (3440, 1440)] {
            for size in menu::SIZES {
                let scale = scale_at(w, h, f32::from(size) / 100.0);
                assert!(scale * WIDTH <= w as f32 && scale * HEIGHT <= h as f32, "{w}x{h} at {size} %");
            }
        }
    }

    /// A picture behind the menu for the previews: a dusk-like gradient with a few soft bands, so that the tint
    /// and the panel's see-through show (no game picture is used).
    fn backdrop(w: u32, h: u32) -> Vec<[u8; 3]> {
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
                let band = ((fx * 9.0 + fy * 4.0).sin() * 0.5 + 0.5) * 30.0;
                let r = 40.0 + 120.0 * (1.0 - fy) * fx + band;
                let g = 50.0 + 60.0 * fy + band * 0.6;
                let b = 90.0 + 80.0 * (1.0 - fx) + band * 0.3;
                px.push([r.min(255.0) as u8, g.min(255.0) as u8, b.min(255.0) as u8]);
            }
        }
        px
    }

    /// The menu of `s` as it stands, painted for an output `w` by `h` at the menus' size `size` and written as a PNG
    /// to `path`. Its numbers are samples: no game runs here.
    fn write_preview(s: &State, out: (u32, u32), size: f32, path: &std::path::Path) {
        write_view(s, |_| (), out, size, path);
    }

    /// [`write_preview`] of the view as `with` leaves it.
    fn write_view(s: &State, with: impl Fn(&mut MenuView), (w, h): (u32, u32), size: f32, path: &std::path::Path) {
        let mut v = menu_view(s);
        with(&mut v);
        if v.live.is_some() {
            v.live = Some(Live { fps: Some(62.0), vram: Some((5_870, 7_680)) });
        }
        if v.heading.is_none() {
            v.heading = heading(s, Some(Limit::Card));
        }
        let mut fonts = Type::new(font_source());
        for text in texts(&v, leonida_core::i18n::lookup) {
            fonts.want(text);
        }
        let (cards, _, _) = leonida_menu::settings::paint_scaled(&v, scale_at(w, h, size), &mut fonts);
        let at = leonida_menu::settings::origin(w, h, (cards.w as u32, cards.h as u32));
        let over = compose(&cards, at, w, h, tint(seen_through(s))).whole(w, h);
        let back = backdrop(w, h);
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for (o, b) in over.iter().zip(&back) {
            let a = u32::from(o[3]);
            for c in 0..3 {
                rgb.push(((u32::from(o[c]) * a + u32::from(b[c]) * (255 - a)) / 255) as u8);
            }
        }
        let png = leonida_menu::png::encode(w, h, 3, (w * 3) as usize, &rgb);
        std::fs::write(path, png).expect("the preview is written");
    }

    /// Writes what is asked and told before the game ends, in every language, as PNGs into the folder `LEONIDA_F1_SHOTS`
    /// names: `cargo test -p leonida-hle --lib leave_previews -- --ignored`, alone (it changes the language).
    #[test]
    #[ignore = "writes PNG previews of the question before the game ends: set LEONIDA_F1_SHOTS to a folder"]
    fn leave_previews() {
        let Some(dir) = std::env::var_os("LEONIDA_F1_SHOTS").map(std::path::PathBuf::from) else {
            return;
        };
        std::fs::create_dir_all(&dir).expect("the folder");
        leonida_menu::i18n::set_host(leonida_core::i18n::lookup);
        for (tag, _) in leonida_core::i18n::languages() {
            leonida_core::i18n::set_language(Some(tag));
            let mut s = state(None);
            for n in 0..super::super::leave::preview(&mut s, 0) {
                super::super::leave::preview(&mut s, n);
                s.menu.look.pad = n == 1;
                write_preview(&s, (1280, 720), 1.0, &dir.join(format!("leave-{tag}-{n}.png")));
            }
        }
        leonida_core::i18n::set_language(Some("en"));
    }

    /// Writes the Online tab's pages, before a session and in one, as its host, as a guest and as a guest asked into a
    /// story, in every language, as PNGs into the folder `LEONIDA_F1_SHOTS` names:
    /// `cargo test -p leonida-hle --lib online_previews -- --ignored`, alone (it changes the language).
    /// `LEONIDA_F1_SHOTS_LANGS=fr,de` for some of them.
    #[test]
    #[ignore = "writes PNG previews of the Online tab: set LEONIDA_F1_SHOTS to a folder"]
    fn online_previews() {
        let Some(dir) = std::env::var_os("LEONIDA_F1_SHOTS").map(std::path::PathBuf::from) else {
            return;
        };
        let langs = std::env::var("LEONIDA_F1_SHOTS_LANGS")
            .unwrap_or_else(|_| "fr,en,de,es,it,pl,pt-BR,ru,tr,zh-CN,zh-TW".to_owned());
        std::fs::create_dir_all(&dir).expect("the folder");
        leonida_menu::i18n::set_host(leonida_core::i18n::lookup);
        for lang in langs.split(',') {
            leonida_core::i18n::set_language(Some(lang));
            super::super::online::tests::in_each_state(&mut state(None), |s, name| {
                write_preview(s, (1920, 1080), 1.0, &dir.join(format!("{lang}-{name}.png")));
            });
        }
    }

    /// Writes the rows of the picture's look, with a style taken, its list, the one made by hand and the last rows, in
    /// every language, as PNGs into the folder `LEONIDA_F1_SHOTS` names:
    /// `cargo test -p leonida-hle --lib look_previews -- --ignored`, alone (it changes the language).
    #[test]
    #[ignore = "writes PNG previews of the picture's look: set LEONIDA_F1_SHOTS to a folder"]
    fn look_previews() {
        let Some(dir) = std::env::var_os("LEONIDA_F1_SHOTS").map(std::path::PathBuf::from) else {
            return;
        };
        std::fs::create_dir_all(&dir).expect("the folder");
        leonida_menu::i18n::set_host(leonida_core::i18n::lookup);
        for (lang, _) in leonida_core::i18n::languages() {
            leonida_core::i18n::set_language(Some(lang));
            let mut s = state(None);
            let tab = look::tabs(&s).iter().position(|t| look::rows(t).contains(&Item::Look)).expect("their tab");
            let rows = look::rows(&look::tabs(&s)[tab]);
            let row = |item: Item| rows.iter().position(|&i| i == item).expect("its row");
            let shot = |s: &State, name: &str| {
                write_preview(s, (1920, 1080), 1.0, &dir.join(format!("{lang}-{name}.png")));
            };
            super::super::looks::take(&mut s, 2);
            look::select(&mut s, tab, row(Item::Look));
            shot(&s, "look");
            look::act_on(&mut s, menu::CONFIRM);
            shot(&s, "look-list");
            look::act_on(&mut s, menu::BACK);
            let grain = s.opts.iter().position(|o| o.def.key == "color_grain").expect("the grain");
            menu::change(&mut s, grain, Some(3));
            shot(&s, "look-custom");
            super::super::looks::take(&mut s, 5);
            look::act_on(&mut s, menu::CONFIRM);
            shot(&s, "look-list-own");
            look::act_on(&mut s, menu::BACK);
            look::select(&mut s, tab, row(Item::Compare));
            shot(&s, "compare");
            look::select(&mut s, tab, row(Item::LookReset));
            shot(&s, "look-reset");
        }
    }

    /// The menu with sample values where the title's own would be read from a run, and a few changes so that their dots
    /// show.
    fn sampled() -> State {
        let mut s = state(None);
        for o in &mut s.opts {
            let n = o.def.choices.len();
            o.title = match o.def.key {
                "frame_rate" => Some(60.0),
                "gamma" => Some(15.0),
                "water_quality" | "volumetrics_quality" => Some(4.0),
                _ => Some(o.def.choices[if n == 2 { 1 } else { n / 2 }].value),
            };
            if o.def.key == "resolution" {
                o.auto = Some(leonida_game::settings::size(2560, 1440));
            }
        }
        for (key, value) in [("upscaler_mode", 2), ("motion_blur", 0), ("directional_shadow_quality", 3), ("color_contrast", 6)] {
            let o = s.opts.iter().position(|o| o.def.key == key).unwrap();
            (s.opts[o].wanted, s.opts[o].running) = (Some(value), Some(value));
        }
        s
    }

    /// Writes every tab of the menu in French, the function keys, the last one with one of its rows open, a value being
    /// picked, the question before a reset, the menu at 140 % and on a 1280 x 720 output, and two tabs in English, Russian
    /// and Chinese, as PNGs into the folder `LEONIDA_F1_SHOTS` names (with a prefix from `LEONIDA_F1_SHOTS_TAG`):
    /// `cargo test -p leonida-hle --lib f1_previews -- --ignored`.
    #[test]
    #[ignore = "writes PNG previews of the menu: set LEONIDA_F1_SHOTS to a folder"]
    fn f1_previews() {
        let Some(dir) = std::env::var_os("LEONIDA_F1_SHOTS") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        let tag = std::env::var("LEONIDA_F1_SHOTS_TAG").unwrap_or_else(|_| "f1".to_owned());
        std::fs::create_dir_all(&dir).expect("the folder");
        leonida_menu::i18n::set_host(leonida_core::i18n::lookup);
        let mut s = sampled();
        let full = (1920, 1080);
        let file = |name: &str| dir.join(format!("{tag}-{name}.png"));
        let tabs = look::tabs(&s).len();
        leonida_core::i18n::set_language(Some("fr"));
        for tab in 0..tabs {
            let name = look::tabs(&s)[tab].name.trim_start_matches("look.tab.");
            look::select(&mut s, tab, 1);
            write_preview(&s, full, 1.0, &file(name));
        }
        // The keys tab's function keys, with one's words.
        let keys = look::tabs(&s).iter().position(|t| t.name == "look.tab.keys").unwrap();
        let row = look::rows(&look::tabs(&s)[keys]).iter().rposition(|i| look::label(&s, *i) == leonida_core::i18n::text("look.key.trainer_key"));
        look::select(&mut s, keys, row.unwrap());
        write_preview(&s, full, 1.0, &file("keys-2"));
        // Further down the last tab, and its last row opened.
        let foot = look::rows(&look::tabs(&s)[tabs - 1]).len() - 1;
        look::select(&mut s, tabs - 1, foot);
        write_preview(&s, full, 1.0, &file("advanced-2"));
        look::act_on(&mut s, menu::CONFIRM);
        write_preview(&s, full, 1.0, &file("advanced-3"));
        look::select(&mut s, 0, 1);
        look::act_on(&mut s, menu::CONFIRM);
        write_preview(&s, full, 1.0, &file("picking"));
        look::act_on(&mut s, menu::BACK);
        look::act_on(&mut s, menu::RESET_ALL);
        write_preview(&s, full, 1.0, &file("reset"));
        look::act_on(&mut s, menu::BACK);
        write_preview(&s, full, 1.4, &file("size-140"));
        write_preview(&s, (1280, 720), 1.0, &file("720p"));
        s.menu.look.pad = true;
        write_preview(&s, full, 1.0, &file("pad"));
        s.menu.look.pad = false;
        for lang in ["en", "ru", "de", "zh-CN"] {
            leonida_core::i18n::set_language(Some(lang));
            look::select(&mut s, 0, 1);
            write_preview(&s, full, 1.0, &file(&format!("{lang}-picture")));
            look::select(&mut s, 1, 3);
            write_preview(&s, full, 1.0, &file(&format!("{lang}-quality")));
        }
    }

    /// Writes every page of the menu but the Online one, a screenful after the other (with `LEONIDA_F1_SHOTS_OPEN` set, the
    /// rows that open others open), as the player sees them in the
    /// running game, in French and English, on a 1920 x 1080 and a 1280 x 720 output, with the mouse and with the pad, as
    /// PNGs into the folder `LEONIDA_F1_SHOTS` names (with a prefix from `LEONIDA_F1_SHOTS_TAG`):
    /// `cargo test -p leonida-hle --lib page_previews -- --ignored`, alone (it changes the language).
    /// `LEONIDA_F1_SHOTS_LANGS=ru,de` for other languages.
    #[test]
    #[ignore = "writes PNG previews of every page: set LEONIDA_F1_SHOTS to a folder"]
    fn page_previews() {
        let Some(dir) = std::env::var_os("LEONIDA_F1_SHOTS").map(std::path::PathBuf::from) else {
            return;
        };
        let tag = std::env::var("LEONIDA_F1_SHOTS_TAG").unwrap_or_else(|_| "page".to_owned());
        let langs = std::env::var("LEONIDA_F1_SHOTS_LANGS").unwrap_or_else(|_| "fr,en".to_owned());
        std::fs::create_dir_all(&dir).expect("the folder");
        leonida_menu::i18n::set_host(leonida_core::i18n::lookup);
        // (Never called here: only whether there is one is asked.)
        leonida_gpu::dlss::reset_hooked(1);
        leonida_gpu::dlss::render_thread_hooked();
        leonida_gpu::cardmem::texture_drop_placed();
        for lang in langs.split(',') {
            leonida_core::i18n::set_language(Some(lang));
            let mut s = sampled();
            s.live = true;
            if std::env::var_os("LEONIDA_F1_SHOTS_OPEN").is_some() {
                look::open_all(&mut s);
            }
            for tab in 0..look::tabs(&s).len() {
                let name = look::tabs(&s)[tab].name;
                if name == super::super::online::TAB {
                    continue;
                }
                let name = name.trim_start_matches("look.tab.");
                for (out, high) in [((1920, 1080), "1080"), ((1280, 720), "720")] {
                    let mut fonts = Type::new(Box::new(leonida_menu::font::Dots));
                    let (mut row, mut n) = (0, 1);
                    while row < look::rows(&look::tabs(&s)[tab]).len() {
                        look::select(&mut s, tab, row);
                        // The screenful that begins with the row (and its heading), as the wheel shows it.
                        let mut v = menu_view(&s);
                        let at = v.selected.expect("its entry");
                        let heading = at > 0 && matches!(v.entries[at - 1], Entry::Group(..));
                        let first = Some(at - usize::from(heading));
                        v.first = first;
                        let scale = scale_at(out.0, out.1, 1.0);
                        let (_, _, layout) = leonida_menu::settings::paint_scaled(&v, scale, &mut fonts);
                        for (pad, with) in [(false, "mouse"), (true, "pad")] {
                            // (With the pad, the first screenful: its keys are what differs.)
                            if pad && n > 1 {
                                continue;
                            }
                            s.menu.look.pad = pad;
                            let path = dir.join(format!("{tag}-{lang}-{high}-{with}-{name}-{n}.png"));
                            write_view(&s, |v| v.first = first, out, 1.0, &path);
                        }
                        s.menu.look.pad = false;
                        row = layout.cards.iter().filter_map(|(e, _)| row_of(&v, *e)).max().unwrap_or(row) + 1;
                        n += 1;
                    }
                }
            }
        }
    }

    /// What the menu says at its foot, but for the errors of Windows and the names of files and keys.
    fn notes(s: &State) -> Vec<String> {
        use leonida_core::i18n::format;
        let plain = [
            "look.console.cli", "look.heap.asking", "look.idle.card", "look.key.cancelled", "look.key.function_only",
            "look.key.never_none", "look.moment.distance", "look.moment.remade", "look.moment.textures",
            "look.preset.performance.applied", "look.preset.performance.fixed", "look.preset.performance.no_backup",
            "look.preset.performance.restored", "look.restart.again", "look.restart.failed", "look.start.fixed",
            "look.style_reset.again", "look.style_reset.done", "share.cancelled", "share.choose", "share.dialog_busy",
        ];
        let mut out: Vec<String> = plain.iter().map(|key| leonida_core::i18n::text(key).to_owned()).collect();
        out.push(format("look.heap.again", &[&"2048 MB"]));
        out.push(format("look.key.press", &[&look::back_key(s)]));
        out.push(format("look.key.taken", &[&"F10"]));
        out.push(format("look.key_reset.again", &[&look::confirm_key(s)]));
        out.push(format("look.layout.again", &[&look::confirm_key(s)]));
        out.push(format("look.other_keys.again", &[&37, &look::confirm_key(s)]));
        out.push(format("look.other_keys.done", &[&37, &"controls.before-import.ini"]));
        out.push(format("look.other_keys.none", &[&"bindings.ini"]));
        out.push(format("look.waiting.many", &[&12]));
        out.push(format("menu.note.fixed_by_env", &[&"LEONIDA_FRAME_GENERATION"]));
        out.push(format("recommend.applied", &[&12]));
        out.push(format("share.imported", &[&120, &12, &3]));
        out
    }

    /// With a pad in hand its buttons are named, by the card and at the foot; with the keyboard, its keys.
    #[test]
    fn the_words_name_the_buttons_of_the_pad_in_hand() {
        let mut s = state(None);
        let tab = look::tabs(&s).iter().position(|t| look::rows(t).contains(&Item::KeyReset)).unwrap();
        let rows = look::rows(&look::tabs(&s)[tab]);
        let reset = rows.iter().position(|i| *i == Item::KeyReset).unwrap();
        let key = |s: &State| rows.iter().position(|i| matches!(i, Item::Bind(_)) && look::label(s, *i) == t("look.key.jump")).unwrap();
        fn t(key: &str) -> &'static str {
            leonida_core::i18n::lookup(key).unwrap()
        }
        for (pad, enter, esc) in [(false, t("look.key.enter"), t("look.key.escape")), (true, "A", "B")] {
            s.menu.look.pad = pad;
            let row = key(&s);
            look::select(&mut s, tab, row);
            assert_eq!(look::view(&s).detail.unwrap().text, leonida_core::i18n::format("look.key.about", &[&enter]));
            menu::start_rebind(&mut s, 0);
            assert_eq!(s.menu.note, Some(leonida_core::i18n::format("look.key.press", &[&esc])));
            s.menu.rebind = None;
            look::select(&mut s, tab, reset);
            look::act_on(&mut s, menu::CONFIRM);
            assert_eq!(s.menu.note, Some(leonida_core::i18n::format("look.key_reset.again", &[&enter])));
        }
        crate::modules::gameinput::mouse::set_capturing_rebind(false);
    }

    /// The keys of another port's file are told before they are taken: where they are, how many, what this side has none of.
    #[test]
    fn keys_found_are_told_before_they_are_taken() {
        let mut s = state(None);
        let tab = look::tabs(&s).iter().position(|t| look::rows(t).contains(&Item::OtherKeys)).unwrap();
        let row = look::rows(&look::tabs(&s)[tab]).iter().position(|i| *i == Item::OtherKeys).unwrap();
        look::select(&mut s, tab, row);
        let said = |s: &State| look::view(s).detail.unwrap().status.into_iter().map(|(text, _)| text).collect::<Vec<_>>();
        assert_eq!(said(&s), Vec::<String>::new());
        s.menu.look.other_keys = Some(look::found_keys());
        let format = leonida_core::i18n::format;
        assert_eq!(
            said(&s),
            [
                format("look.other_keys.found", &[&r"C:\Games\Another port of the game\bindings.ini"]),
                // The four that move, and the ten an action has by itself in such a file.
                format("look.other_keys.keys", &[&14]),
                format(
                    "look.other_keys.left",
                    &[&"Sprint, QuickThrow, SwitchShoulder, Dive, VehicleAim, LookUp, LookDown, LookLeft (+2)"],
                ),
                format("look.other_keys.unread", &[&1]),
            ]
        );
    }

    /// Every heading, name, quiet word and sentence of the menu is whole in every language, none cut to its room, with every
    /// row open and the values that make rows idle: `cargo test -p leonida-hle --lib every_text_is_whole -- --ignored`,
    /// alone (it changes the language).
    #[test]
    #[ignore = "changes the language: alone"]
    fn every_text_is_whole_in_every_language() {
        use leonida_menu::font::Face;
        use leonida_menu::settings::size;
        leonida_menu::i18n::set_host(leonida_core::i18n::lookup);
        let mut cut: Vec<String> = Vec::new();
        for (lang, _) in leonida_core::i18n::languages() {
            leonida_core::i18n::set_language(Some(lang));
            let mut s = sampled();
            s.live = true;
            look::open_all(&mut s);
            s.menu.look.other_keys = Some(look::found_keys());
            let scale = scale_at(1920, 1080, 1.0);
            let px = |v: f32| (v * scale).round() as u32;
            let mut fonts = Type::new(font_source());
            // (The shader heap's once more for each way the asking stands.)
            let heap = look::tabs(&s).iter().position(|t| look::rows(t).contains(&Item::Heap)).unwrap();
            let stands = [
                extra::HeapTold { waiting: Some(2048), ..Default::default() },
                extra::HeapTold { last: Some(extra::Answer::Refused), ..Default::default() },
                extra::HeapTold { last: Some(extra::Answer::Failed), ..Default::default() },
            ];
            let tabs = (0..look::tabs(&s).len()).map(|tab| (tab, extra::HeapTold::default()));
            for (tab, told) in tabs.chain(stands.map(|told| (heap, told))).collect::<Vec<_>>() {
                s.menu.heap.tell(told);
                if look::tabs(&s)[tab].name == super::super::online::TAB {
                    continue;
                }
                let rows = look::rows(&look::tabs(&s)[tab]).len();
                let mut row = 0;
                while row < rows {
                    look::select(&mut s, tab, row);
                    let mut v = menu_view(&s);
                    v.first = v.selected.map(|at| at.saturating_sub(1));
                    for text in texts(&v, leonida_core::i18n::lookup) {
                        fonts.want(text);
                    }
                    let (_, _, layout) = leonida_menu::settings::paint_scaled(&v, scale, &mut fonts);
                    let [label, hint, hint_on] = fonts.atlases([
                        (Face::Bold, px(size::LABEL_PX)),
                        (Face::Body, px(size::HINT_PX)),
                        (Face::Bold, px(size::HINT_PX)),
                    ]);
                    let mut say = |what: &str, text: &str| cut.push(format!("{lang} {what}: {text}"));
                    for &(at, card) in &layout.cards {
                        let (left, right) = (card.x0 + size::ROW_PAD * scale, card.x1 - size::ROW_PAD * scale);
                        let Entry::Setting(setting) = &v.entries[at] else { panic!("no card") };
                        // Where its control starts.
                        let choices = layout.choices.iter().filter(|c| c.0 == at).map(|c| c.2.x0);
                        let steps = layout.steps.iter().filter(|c| c.0 == at).map(|c| c.2.x0);
                        let sliders = layout.sliders.iter().filter(|l| l.entry == at).map(|l| l.track.x0 - 8.0 * scale);
                        let shown = matches!(setting.control, Control::Key | Control::Info);
                        let key = shown.then_some(right - size::FIELD_W * scale);
                        let control = choices.chain(steps).chain(sliders).chain(key).fold(right - 16.0 * scale, f32::min);
                        let room = control - 18.0 * scale - left;
                        if label.measure(&setting.label) as f32 > room - 17.0 * scale {
                            say("name", &setting.label);
                        }
                        if let Some((under, _)) = &setting.under
                            && hint.measure(under) as f32 > room
                        {
                            say("under a name", under);
                        }
                        if let Some(Entry::Group(name, all)) = at.checked_sub(1).map(|i| &v.entries[i])
                            && left + (hint_on.measure(name) + hint.measure(all)) as f32 + 12.0 * scale > right
                        {
                            say("heading", name);
                        }
                    }
                    row = layout.cards.iter().filter_map(|(e, _)| row_of(&v, *e)).max().expect("rows in view") + 1;
                }
                // What the card on the right says of each of them, and the lines it has for it.
                let mut said: Vec<(String, f32, usize)> = Vec::new();
                let wide = (size::DETAIL - 2.0 * size::CARD_PAD) * scale;
                for row in 0..rows {
                    look::select(&mut s, tab, row);
                    let detail = look::view(&s).detail.expect("its card");
                    said.push((detail.text, wide, 8));
                    said.extend(detail.status.into_iter().map(|(text, _)| (text, wide - 14.0 * scale, 5)));
                }
                said.iter().for_each(|(text, ..)| fonts.want(text));
                let hint = fonts.atlas(Face::Body, px(size::HINT_PX));
                let long = said.into_iter().filter(|(text, wide, most)| leonida_menu::style::wrap(hint, text, *wide).len() > *most);
                cut.extend(long.map(|(text, ..)| format!("{lang} card: {text}")));
            }
            // What the foot says, beside its keys (or the pad's buttons) and its button.
            s.menu.heap.tell(extra::HeapTold::default());
            for pad in [false, true] {
                s.menu.look.pad = pad;
                let (v, notes) = (menu_view(&s), notes(&s));
                for text in texts(&v, leonida_core::i18n::lookup).into_iter().chain(notes.iter().map(String::as_str)) {
                    fonts.want(text);
                }
                let (_, foot, _) = leonida_menu::settings::paint_scaled(&v, scale, &mut fonts);
                let hint = fonts.atlas(Face::Body, px(size::HINT_PX));
                let room = foot.buttons_left - foot.hints_end - 20.0 * scale;
                let long = notes.into_iter().filter(|note| hint.measure(note) as f32 > room);
                cut.extend(long.map(|note| format!("{lang} foot{}: {note}", if pad { ", pad" } else { "" })));
            }
        }
        cut.sort_unstable();
        cut.dedup();
        assert!(cut.is_empty(), "{}", cut.join("\n"));
    }

    /// Writes the tabs that say when a change applies, as they are while the game runs on a card whose upscaler can change
    /// in play, then after a change of each sort, as PNGs into the folder `LEONIDA_F1_SHOTS` names (with a prefix from
    /// `LEONIDA_F1_SHOTS_TAG`): `cargo test -p leonida-hle --lib live_previews -- --ignored`, alone (what it says of the
    /// upscaler is the process's). `LEONIDA_F1_SHOTS_LANGS=fr,de` for some of the languages.
    #[test]
    #[ignore = "writes PNG previews of when settings apply: set LEONIDA_F1_SHOTS to a folder"]
    fn live_previews() {
        let Some(dir) = std::env::var_os("LEONIDA_F1_SHOTS").map(std::path::PathBuf::from) else {
            return;
        };
        let tag = std::env::var("LEONIDA_F1_SHOTS_TAG").unwrap_or_else(|_| "live".to_owned());
        let langs = std::env::var("LEONIDA_F1_SHOTS_LANGS").unwrap_or_else(|_| "fr".to_owned());
        std::fs::create_dir_all(&dir).expect("the folder");
        leonida_menu::i18n::set_host(leonida_core::i18n::lookup);
        // (Never called here: only whether there is one is asked.)
        leonida_gpu::dlss::reset_hooked(1);
        leonida_gpu::dlss::render_thread_hooked();
        leonida_gpu::cardmem::texture_drop_placed();
        for lang in langs.split(',') {
            leonida_core::i18n::set_language(Some(lang));
            let mut s = sampled();
            s.live = true;
            let shot = |s: &State, name: &str| {
                write_preview(s, (1920, 1080), 1.0, &dir.join(format!("{tag}-{lang}-{name}.png")));
            };
            for (key, name) in [
                ("upscaler_mode", "picture"), ("texture_detail", "quality"), ("water_quality", "quality-2"),
                ("resolution", "display"), ("frame_generator", "frames"),
            ] {
                go_to(&mut s, key);
                shot(&s, name);
            }
            // The memory's rows, with the budget one player had set.
            super::super::menu::set_value(&mut s, "stream_budget", Some("2000"));
            let budget = Item::Start(super::super::extra::start("stream_budget").unwrap());
            let tab = look::tabs(&s).iter().position(|t| look::rows(t).contains(&budget)).unwrap();
            look::select(&mut s, tab, 0);
            // (On a 24 GB card, which has the title's own.)
            super::super::extra::A_CARDS.store(6236, std::sync::atomic::Ordering::Relaxed);
            shot(&s, "budget");
            super::super::extra::A_CARDS.store(0, std::sync::atomic::Ordering::Relaxed);
            super::super::menu::set_value(&mut s, "stream_budget", None);
            // The shader heap, on that row: a size lit with a pad in hand, then how the asking stands.
            s.menu.look.pad = true;
            look::act_on(&mut s, menu::RIGHT);
            shot(&s, "heap-lit");
            look::act_on(&mut s, menu::BACK);
            s.menu.look.pad = false;
            for (told, name) in [
                (extra::HeapTold { waiting: Some(1024), ..Default::default() }, "heap-asking"),
                (extra::HeapTold { last: Some(extra::Answer::Refused), ..Default::default() }, "heap-refused"),
                (extra::HeapTold { set: Some(1024), ..Default::default() }, "heap-set"),
            ] {
                s.menu.heap.tell(told);
                shot(&s, name);
            }
            s.menu.heap.tell(extra::HeapTold::default());
            for (key, to, name) in [
                ("upscaler_mode", 4, "changed-mode"), ("texture_detail", 0, "changed-textures"),
                ("object_detail_distance", 5, "changed-distance"), ("depth_of_field", 0, "changed-waits"),
                ("resolution", 2, "changed-size"),
            ] {
                let o = go_to(&mut s, key);
                look::set_to(&mut s, Item::Opt(o), to);
                shot(&s, name);
            }
        }
    }
}
