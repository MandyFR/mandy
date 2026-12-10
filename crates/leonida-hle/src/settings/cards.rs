//! The settings menu as cards (`leonida_menu::settings`): the same tabs,
//! rows, values and help as the new look (`super::look`), read from its view
//! so that every text and translation stays the menu's, and given to the
//! cards' painter as a [`MenuView`]. What the look's view does not say, the
//! card's mark (at once, at the next start, or only told), is read here from
//! the row itself.
//!
//! Shown when the menu's style is `cards` ([`show`]): the cards painted by
//! the crate, centred over a tint of the game, from the next present on.

use std::sync::{Arc, Mutex};

use leonida_game::settings::When;
use leonida_menu::i18n::Lang;
use leonida_menu::settings::{
    ButtonKind, Detail, Device, Entry, Hit, Layout, Mark, MenuView, ResetKeys, Setting, Spot, Tone,
};
use leonida_menu::style::{Canvas, Rgba, Type, colour};

use super::State;
use super::look::{self, Item, Line};
use super::menu::MouseAct;

/// The mark of a row: whether its change takes effect at once, at the next
/// start, or whether it only tells (fixed elsewhere, or an action).
fn mark_of(s: &State, item: Item) -> Mark {
    match item {
        Item::Opt(o) => {
            let opt = &s.opts[o];
            if opt.env.is_some() {
                Mark::Info
            } else {
                match opt.when(s.live) {
                    When::Now | When::Reset => Mark::Live,
                    When::Start(_) => Mark::Restart,
                }
            }
        }
        Item::Start(i) => {
            if super::extra::fixed(i) {
                Mark::Info
            } else if look::start_is_live(super::extra::STARTS[i].key) {
                Mark::Live
            } else {
                Mark::Restart
            }
        }
        Item::Console if super::menu::console_fixed() => Mark::Info,
        Item::Style | Item::See | Item::Text => Mark::Live,
        Item::Heap | Item::Console | Item::KeyboardDriving => Mark::Restart,
        Item::Export | Item::Import | Item::Restart | Item::Recommend => Mark::Info,
    }
}

/// Whether a row's value is fixed this run (by the environment or the
/// command line): nothing to choose, every value dimmed. A row the look only
/// dims because it is unused with these settings stays editable.
fn fixed(s: &State, item: Item) -> bool {
    match item {
        Item::Opt(o) => s.opts[o].env.is_some(),
        Item::Start(i) => super::extra::fixed(i),
        Item::Console => super::menu::console_fixed(),
        _ => false,
    }
}

/// The tone of what a row's notes say of it: applies now, waits, or only
/// tells.
fn tone_of(mark: Mark) -> Tone {
    match mark {
        Mark::Live => Tone::Ok,
        Mark::Restart => Tone::Warn,
        Mark::Info => Tone::Info,
    }
}

/// The detail panel's lines from the look's notes: the part before a tab
/// says how the row stands (in the row's tone), the part after it is plain
/// help.
fn status_of(notes: &[String], tone: Tone) -> Vec<(String, Tone)> {
    notes
        .iter()
        .flat_map(|n| {
            let (head, rest) = n.split_once('\t').unwrap_or((n.as_str(), ""));
            let head = head.trim();
            let rest = rest.trim();
            [(head, tone), (rest, Tone::Info)]
                .into_iter()
                .filter(|(t, _)| !t.is_empty())
                .map(|(t, tone)| (t.to_owned(), tone))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The menu as cards, for the tab and row the cursor is on.
pub(super) fn menu_view(s: &State) -> MenuView {
    // The recommended settings under review take the whole menu.
    if let Some(r) = &s.menu.review {
        return super::recommend::card_view(r, s.menu.look.pad);
    }
    let tabs = look::tabs(s);
    let v = look::view(s);
    let tab = v.tab.min(tabs.len().saturating_sub(1));
    let items = look::rows(&tabs[tab]);
    let mut sections = tabs[tab].sections.iter();
    let mut items = items.into_iter();
    let mut entries = Vec::with_capacity(v.lines.len());
    let mut picked_item = None;
    for line in &v.lines {
        match line {
            Line::Heading(_) => {
                // The section's own title, not the look's upper-cased one.
                let title = sections
                    .next()
                    .map_or("", |sec| leonida_core::i18n::text(sec.title));
                entries.push(Entry::Group(title.to_owned()));
            }
            Line::Row {
                label,
                value,
                values,
                pending,
                ..
            } => {
                let item = items.next();
                if entries.len() == v.picked {
                    picked_item = item;
                }
                let mark = item.map_or(Mark::Info, |i| mark_of(s, i));
                // While a value is chosen from the list, the card shows the
                // one the cursor is on (Enter takes it, back leaves it).
                let choosing = v.choosing.filter(|_| entries.len() == v.picked);
                let chosen = choosing.or_else(|| values.iter().position(|x| x == value));
                // An option's first value is its default (the game's or ours).
                let default =
                    matches!(item, Some(Item::Opt(o)) if s.opts[o].env.is_none()).then_some(0);
                entries.push(Entry::Setting(Setting {
                    label: label.clone(),
                    help: String::new(),
                    values: values.clone(),
                    chosen,
                    shown: value.clone(),
                    mark,
                    changed: *pending,
                    disabled: if item.is_some_and(|i| fixed(s, i)) {
                        vec![true; values.len()]
                    } else {
                        Vec::new()
                    },
                    impact: None,
                    default,
                }));
            }
        }
    }
    // The help stands in the detail panel only (a card's own help would
    // change its height as the cursor moves).
    let selected = matches!(entries.get(v.picked), Some(Entry::Setting(_))).then_some(v.picked);
    let detail = selected.and_then(|at| match &entries[at] {
        Entry::Setting(card) => Some(Detail {
            title: card.label.clone(),
            text: v.help_text.clone(),
            choices: v.options.iter().map(|(name, _)| name.clone()).collect(),
            chosen: v
                .choosing
                .or_else(|| v.options.iter().position(|(_, on)| *on)),
            disabled: if picked_item.is_some_and(|i| fixed(s, i)) {
                vec![true; v.options.len()]
            } else {
                Vec::new()
            },
            default: card.default,
            status: status_of(&v.notes, tone_of(card.mark)),
        }),
        Entry::Group(_) => None,
    });
    // Reset the tab? The question, and yes or no (Enter or back) picked by keys.
    let (note, selected, buttons, button, detail) = if v.ask_reset {
        let question = format!("{} {}", v.words.reset_title, v.words.reset_text);
        let buttons = vec![
            (v.words.yes.clone(), ButtonKind::Warn),
            (v.words.no.clone(), ButtonKind::Ghost),
        ];
        (Some((question, false)), None, buttons, Some(1), None)
    } else {
        let note = v.foot_note.clone().map(|n| (n, false));
        (note, selected, Vec::new(), None, detail)
    };
    MenuView {
        pages: tabs
            .iter()
            .map(|t| leonida_core::i18n::text(t.name).to_owned())
            .collect(),
        page: tab,
        lead: String::new(),
        note,
        entries,
        selected,
        buttons,
        button,
        device: if v.pad { Device::Pad } else { Device::Keyboard },
        // The menu's own words come from the host's catalog (`set_host`).
        lang: Lang::En,
        detail,
        hover: s.menu.look.hover,
        first: None,
        summary: Vec::new(),
        pending: None,
        // The new look's keys: Space (the pad's X) for the row's default, F
        // (the pad's Y) for the page's reset.
        reset_keys: Some(ResetKeys {
            default: (
                if v.pad { "X" } else { "Space" }.to_owned(),
                leonida_core::i18n::text("look.foot.reset_default").to_owned(),
            ),
            page: (
                if v.pad { "Y" } else { "F" }.to_owned(),
                leonida_core::i18n::text("look.foot.reset_all").to_owned(),
            ),
        }),
    }
}

/// Every text the cards show: the view's, and the crate's own words in the
/// host's language (`lookup`, [`leonida_menu::i18n::WORDS`]), so that the
/// fonts make their letters first ([`Type::want`]): the language row names
/// every language in its own script, whatever the menu's.
fn texts(v: &MenuView, lookup: impl Fn(&str) -> Option<&'static str>) -> Vec<&str> {
    let mut texts: Vec<&str> = Vec::new();
    texts.extend(v.pages.iter().map(String::as_str));
    texts.push(&v.lead);
    texts.extend(v.note.iter().map(|n| n.0.as_str()));
    for e in &v.entries {
        match e {
            Entry::Group(title) => texts.push(title),
            Entry::Setting(set) => {
                texts.extend([set.label.as_str(), set.help.as_str(), set.shown.as_str()]);
                texts.extend(set.values.iter().map(String::as_str));
            }
        }
    }
    texts.extend(v.buttons.iter().map(|b| b.0.as_str()));
    if let Some(d) = &v.detail {
        texts.extend([d.title.as_str(), d.text.as_str()]);
        texts.extend(d.choices.iter().map(String::as_str));
        texts.extend(d.status.iter().map(|x| x.0.as_str()));
    }
    texts.extend(v.summary.iter().map(|x| x.0.as_str()));
    texts.extend(v.pending.iter().map(|x| x.0.as_str()));
    if let Some(k) = &v.reset_keys {
        texts.extend([k.default.1.as_str(), k.page.1.as_str()]);
    }
    texts.extend(
        leonida_menu::i18n::WORDS
            .iter()
            .map(|&(key, english)| lookup(key).unwrap_or(english)),
    );
    texts
}

/// The tint laid over the game behind the cards: the menu's rail colour, as
/// strong as the share of the game the new look hides (its see-through
/// setting) allows, at most [`TINT_MOST`].
fn tint(see: u8) -> Rgba {
    let a = u32::from(TINT_MOST) * u32::from(100 - see.min(100)) / 100;
    colour::with_alpha(colour::RAIL, a as u8)
}

/// The strongest tint: the game stays visible behind the cards.
const TINT_MOST: u8 = 160;
const _: () = assert!(TINT_MOST < 255);

/// The whole picture, `w` by `h`, in straight RGBA (what the overlay
/// blends): the `tint` everywhere and the premultiplied `cards` over it,
/// placed at `at`.
fn compose(cards: &Canvas, at: (i32, i32), w: u32, h: u32, tint: Rgba) -> Vec<[u8; 4]> {
    let ta = u32::from(tint[3]);
    let ground = [0, 1, 2].map(|c| u32::from(tint[c]) * ta / 255);
    // Premultiplied "over", then back to straight colour.
    let over = |src: [u32; 4]| {
        let a = src[3] + ta * (255 - src[3]) / 255;
        let mut px = [0u8; 4];
        for c in 0..3 {
            let pre = src[c] + ground[c] * (255 - src[3]) / 255;
            // (Nothing at all where both are clear.)
            px[c] = (pre * 255).checked_div(a).unwrap_or(0).min(255) as u8;
        }
        px[3] = a.min(255) as u8;
        px
    };
    // The tint alone everywhere, then the cards' own pixels over it.
    let (w, h) = (w as i32, h as i32);
    let mut out = vec![over([0; 4]); (w * h) as usize];
    for cy in 0..cards.h {
        let y = cy + at.1;
        if !(0..h).contains(&y) {
            continue;
        }
        for cx in 0..cards.w {
            let x = cx + at.0;
            if !(0..w).contains(&x) {
                continue;
            }
            let i = ((cy * cards.w + cx) * 4) as usize;
            out[(y * w + x) as usize] = over([0, 1, 2, 3].map(|c| u32::from(cards.px[i + c])));
        }
    }
    out
}

/// Where the last accepted present put the cards: their layout, its top left corner
/// on the output, the output's size and how much the overlay squeezes the
/// picture into it (to find what the mouse is over), and the tab and card
/// picked then (a click on a layout no longer shown is let go: its entries
/// would be another tab's).
struct Laid {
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
    use super::menu::{BACK, CONFIRM, LEFT, RIGHT};
    if s.menu.review.is_some() {
        let lit = act == MouseAct::Move && s.menu.look.hover != spot;
        if lit {
            s.menu.look.hover = spot;
        }
        let changed = super::recommend::mouse(s, act, hit);
        return (act != MouseAct::Move, lit || changed);
    }
    match act {
        MouseAct::Move => {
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
            // Asked whether to reset the tab: only yes and no answer.
            if look::view(s).ask_reset {
                let Some(Hit::Button(b)) = hit else {
                    return (true, false);
                };
                look::act_on(s, if b == 0 { CONFIRM } else { BACK });
                s.menu.look.hover = None;
                return (true, true);
            }
            let tab = s.menu.look.tab;
            let entry = match hit {
                None | Some(Hit::Button(_)) => return (hit.is_some(), false),
                Some(Hit::Tab(i)) => {
                    look::select_tab(s, i);
                    s.menu.look.hover = None;
                    return (true, true);
                }
                Some(Hit::Entry(e) | Hit::Choice { entry: e, .. } | Hit::Step { entry: e, .. }) => {
                    e
                }
            };
            let Some(row) = row_of(&menu_view(s), entry) else {
                return (true, false);
            };
            look::select(s, tab, row);
            match hit {
                Some(Hit::Choice { value, .. }) => {
                    let item = look::rows(&look::tabs(s)[tab]).get(row).copied();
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pointed {
    hit: Option<Hit>,
    spot: Option<Spot>,
    shown: (usize, Option<usize>),
    stamp: Stamp,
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
    })
}

/// The mouse's `act` at `at`: whether the menu took it, and whether it
/// changed. A click on cards no longer shown is taken and does nothing.
pub(super) fn apply(s: &mut State, act: MouseAct, at: &Pointed) -> (bool, bool) {
    if at.stamp != maps().stamp || at.shown != shown(s) {
        return (true, false);
    }
    mouse_on(s, act, at.hit, at.spot)
}

/// The crate's fonts, kept between paintings at one scale (an atlas is made
/// once per face and size); made again when the scale changes, so that the
/// atlases of sizes no longer shown do not stay.
static FONTS: Mutex<Option<(f32, Type)>> = Mutex::new(None);

/// The menu painted for an output `w` by `h`: the cards at the crate's scale
/// for it, in the middle, over the tint.
fn paint(
    v: &MenuView, see: u8, epoch: u64, w: u32, h: u32,
) -> Option<(u32, u32, Vec<[u8; 4]>, leonida_gpu::overlay::PresentAck)> {
    let squeeze = leonida_gpu::overlay::painted_squeeze(w.max(1), h.max(1));
    let stamp = maps().paint(epoch, (w, h), squeeze)?;
    if w < 64 || h < 36 {
        return None;
    }
    let scale = leonida_menu::settings::scale_for(w, h);
    let mut fonts = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    if fonts.as_ref().is_none_or(|(at, _)| *at != scale) {
        *fonts = Some((scale, Type::new(Box::new(leonida_menu::gdi::GdiSmooth))));
    }
    let (_, fonts) = fonts.as_mut()?;
    for text in texts(v, leonida_core::i18n::lookup) {
        fonts.want(text);
    }
    let (cards, _, layout) = leonida_menu::settings::paint_scaled(v, scale, fonts);
    let at = leonida_menu::settings::origin(w, h, (cards.w as u32, cards.h as u32));
    let laid = Arc::new(Laid { layout, at, out: (w, h), squeeze, shown: (v.page, v.selected) });
    let accepted: leonida_gpu::overlay::PresentAck = Arc::new(move || maps().accept(stamp, &laid));
    Some((w, h, compose(&cards, at, w, h, tint(see)), accepted))
}

/// Shows the menu as it stands as cards, from the next present on. False if
/// there is nothing to show (the caller shows the classic panel).
pub(super) fn show(s: &State) -> bool {
    if s.opts.is_empty() {
        return false;
    }
    // The crate's own words follow the host's language (the first call sets it).
    leonida_menu::i18n::set_host(leonida_core::i18n::lookup);
    let v = menu_view(s);
    let see = super::menu::see(s);
    let epoch = maps().show(&v);
    leonida_gpu::overlay::show_tracked(Arc::new(move |w, h| paint(&v, see, epoch, w, h)));
    true
}

#[cfg(test)]
mod tests {
    use super::super::{Opt, State, file, menu};
    use super::*;
    use leonida_game::settings::{Page, SETTINGS};

    fn state(env_key: Option<&str>) -> State {
        let opts = SETTINGS
            .iter()
            .map(|def| Opt {
                def,
                wanted: None,
                running: None,
                queued: None,
                title: None,
                env: (Some(def.key) == env_key).then(|| ("fixed".to_owned(), 1.0)),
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
                Entry::Group(_) => None,
            })
            .collect()
    }

    #[test]
    fn every_option_is_a_card_once_across_the_tabs() {
        let mut s = state(None);
        let n = look::tabs(&s).len();
        let mut labels: Vec<String> = Vec::new();
        for tab in 0..n {
            s.menu.look.tab = tab;
            let v = menu_view(&s);
            assert_eq!(v.page, tab);
            assert_eq!(v.pages.len(), n);
            assert!(
                matches!(v.entries.first(), Some(Entry::Group(_))),
                "tab {tab} opens on a heading"
            );
            labels.extend(cards(&v).iter().map(|c| c.label.clone()));
        }
        for def in SETTINGS
            .iter()
            .filter(|d| matches!(d.page, Page::Picture | Page::Untested))
        {
            let label = menu::setting_label(def);
            let times = labels.iter().filter(|l| *l == label).count();
            assert_eq!(times, 1, "{}: {times} cards", def.key);
        }
    }

    #[test]
    fn a_card_shows_the_value_chosen_and_the_default_first() {
        let mut s = state(None);
        let o = s
            .opts
            .iter()
            .position(|o| o.def.key == "motion_blur")
            .expect("motion_blur");
        s.opts[o].wanted = Some(1);
        let at = look::tabs(&s)
            .iter()
            .position(|t| look::rows(t).contains(&Item::Opt(o)))
            .expect("its tab");
        s.menu.look.tab = at;
        let v = menu_view(&s);
        let label = menu::setting_label(s.opts[o].def);
        let card = cards(&v)
            .into_iter()
            .find(|c| c.label == label)
            .expect("its card");
        assert_eq!(
            card.chosen,
            Some(2),
            "values: the default, then the choices"
        );
        assert_eq!(card.values.len(), s.opts[o].def.choices.len() + 1);
        assert_eq!(card.default, Some(0));
        assert_eq!(card.shown, card.values[2]);
    }

    #[test]
    fn an_option_the_environment_fixes_only_tells() {
        let s = state(Some("resolution"));
        let o = s
            .opts
            .iter()
            .position(|o| o.def.key == "resolution")
            .expect("resolution");
        assert_eq!(mark_of(&s, Item::Opt(o)), Mark::Info);
        let free = s
            .opts
            .iter()
            .position(|o| o.def.key == "gamma")
            .expect("gamma");
        assert_ne!(mark_of(&s, Item::Opt(free)), Mark::Info);
        let v = menu_view(&s);
        let label = menu::setting_label(s.opts[o].def);
        let card = cards(&v)
            .into_iter()
            .find(|c| c.label == label)
            .expect("resolution is on the first tab");
        assert_eq!(card.mark, Mark::Info);
        assert_eq!(
            card.default, None,
            "a fixed value has no default to go back to"
        );
        assert!(card.disabled.iter().all(|&d| d), "dimmed");
    }

    #[test]
    fn the_picked_card_carries_the_help_and_the_detail() {
        let s = state(None);
        let v = menu_view(&s);
        let at = v.selected.expect("a card is picked");
        let Some(Entry::Setting(card)) = v.entries.get(at) else {
            panic!("the picked entry is a card")
        };
        let detail = v.detail.as_ref().expect("the detail panel");
        assert_eq!(detail.title, card.label);
        assert!(!detail.text.is_empty(), "the help is in the detail panel");
        assert!(
            cards(&v).iter().all(|c| c.help.is_empty()),
            "and not on the cards (their height would follow the cursor)"
        );
    }

    #[test]
    fn every_card_is_paired_with_its_own_row() {
        let mut s = state(Some("resolution"));
        for tab in 0..look::tabs(&s).len() {
            s.menu.look.tab = tab;
            let v = menu_view(&s);
            let rows = look::rows(&look::tabs(&s)[tab]);
            let cards = cards(&v);
            assert_eq!(cards.len(), rows.len(), "tab {tab}");
            for (card, &item) in cards.iter().zip(&rows) {
                assert_eq!(card.mark, mark_of(&s, item), "tab {tab}: {}", card.label);
                let default = matches!(item, Item::Opt(o) if s.opts[o].env.is_none()).then_some(0);
                assert_eq!(card.default, default, "tab {tab}: {}", card.label);
                if let Item::Opt(o) = item {
                    assert_eq!(card.label, menu::setting_label(s.opts[o].def), "tab {tab}");
                }
            }
        }
    }

    #[test]
    fn a_row_unused_with_these_settings_stays_editable() {
        // Without an upscaler the look dims the upscaler's mode, but it can
        // still be chosen ahead.
        let mut s = state(None);
        let o = s
            .opts
            .iter()
            .position(|o| o.def.key == "upscaler_mode")
            .expect("upscaler_mode");
        let at = look::tabs(&s)
            .iter()
            .position(|t| look::rows(t).contains(&Item::Opt(o)))
            .expect("its tab");
        s.menu.look.tab = at;
        let v = menu_view(&s);
        let label = menu::setting_label(s.opts[o].def);
        let card = cards(&v)
            .into_iter()
            .find(|c| c.label == label)
            .expect("its card");
        assert!(card.disabled.is_empty(), "not locked");
    }

    #[test]
    fn notes_split_into_status_lines() {
        let lines = status_of(
            &[
                "At the next start\tRuns now: 1080p".to_owned(),
                "\tplain help".to_owned(),
            ],
            Tone::Warn,
        );
        assert_eq!(
            lines,
            vec![
                ("At the next start".to_owned(), Tone::Warn),
                ("Runs now: 1080p".to_owned(), Tone::Info),
                ("plain help".to_owned(), Tone::Info),
            ]
        );
    }

    #[test]
    fn the_style_is_kept_by_name_and_cards_is_the_third() {
        assert_eq!(
            menu::Style::ALL.map(menu::Style::name),
            ["new", "cards", "classic"]
        );
        for st in menu::Style::ALL {
            assert_eq!(menu::Style::named(&st.name().to_uppercase()), Some(st));
            assert_eq!(menu::Style::ALL[st.index()], st);
        }
        assert_eq!(menu::Style::named("blur"), None);
        // The menu's file beside a settings file of a folder of its own.
        let dir = std::env::temp_dir().join(format!("leonida-cards-style-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("folder");
        let mut s = state(None);
        s.path = dir.join("settings.ini");
        assert_eq!(
            menu::style(&s),
            menu::Style::Classic,
            "no file: the classic panel"
        );
        menu::set_style(&mut s, menu::Style::Cards);
        assert_eq!(menu::style(&s), menu::Style::Cards);
        assert!(!menu::classic(&s), "the cards take the new look's keys");
        let mut again = state(None);
        again.path = s.path.clone();
        assert_eq!(menu::style(&again), menu::Style::Cards, "kept in its file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_fonts_are_asked_for_every_text_the_cards_show() {
        let s = state(None);
        let v = menu_view(&s);
        let all = texts(&v, |k| (k == "cards.live").then_some("Сразу"));
        assert!(all.contains(&v.lead.as_str()));
        let Some(Entry::Setting(first)) = v.entries.iter().find(|e| matches!(e, Entry::Setting(_)))
        else {
            panic!("a card")
        };
        assert!(all.contains(&first.label.as_str()));
        assert!(first.values.iter().all(|x| all.contains(&x.as_str())));
        assert!(
            all.contains(&"Сразу"),
            "the crate's words in the host's language"
        );
        assert!(all.contains(&"Close"), "English when the host lacks one");
        assert!(
            all.iter().any(|t| t.contains('中')),
            "the language row's own names"
        );
    }

    /// The cursor put on the style row, with `act` (the new look's keys).
    fn on_style_row(s: &mut State) {
        let tabs = look::tabs(s);
        let tab = tabs
            .iter()
            .position(|t| look::rows(t).contains(&Item::Style))
            .expect("a tab with the style row");
        let row = look::rows(&tabs[tab])
            .iter()
            .position(|&i| i == Item::Style)
            .expect("the style row");
        s.menu.look.tab = tab;
        for _ in 0..row {
            look::act_on(s, menu::DOWN);
        }
        assert_eq!(s.menu.look.tab, tab);
    }

    #[test]
    fn the_style_row_steps_through_the_three_and_resets_to_the_new_look() {
        let mut s = state(None);
        on_style_row(&mut s);
        let mut steps = Vec::new();
        for act in [
            menu::RIGHT,
            menu::RIGHT,
            menu::RIGHT,
            menu::LEFT,
            menu::RESET,
        ] {
            look::act_on(&mut s, act);
            steps.push(menu::style(&s));
        }
        use menu::Style::*;
        assert_eq!(steps, [New, Cards, Classic, Cards, New]);
    }

    #[test]
    fn the_cards_show_the_value_being_chosen_before_it_is_taken() {
        let mut s = state(None);
        on_style_row(&mut s);
        look::act_on(&mut s, menu::CONFIRM);
        look::act_on(&mut s, menu::DOWN);
        // From classic (the third) the list's cursor wraps to the new look.
        let v = menu_view(&s);
        let at = v.selected.expect("the style card");
        let Entry::Setting(card) = &v.entries[at] else {
            panic!("a card")
        };
        assert_eq!(card.chosen, Some(0));
        assert_eq!(v.detail.as_ref().and_then(|d| d.chosen), Some(0));
        assert_eq!(menu::style(&s), menu::Style::Classic, "not taken yet");
        look::act_on(&mut s, menu::CONFIRM);
        assert_eq!(menu::style(&s), menu::Style::New);
    }

    #[test]
    fn the_cards_ask_before_a_tab_is_reset() {
        let mut s = state(None);
        look::act_on(&mut s, menu::RESET_ALL);
        let v = menu_view(&s);
        let (question, _) = v.note.clone().expect("the question");
        assert!(question.contains(look::view(&s).words.reset_title.as_str()));
        assert_eq!(v.buttons.len(), 2, "yes and no");
        assert_eq!(v.button, Some(1), "no picked");
        assert!(v.selected.is_none() && v.detail.is_none());
        look::act_on(&mut s, menu::BACK);
        let v = menu_view(&s);
        assert!(v.buttons.is_empty() && v.selected.is_some());
    }

    #[test]
    fn the_cards_name_the_new_looks_reset_keys() {
        let mut s = state(None);
        let keys = menu_view(&s).reset_keys.expect("our keys");
        assert_eq!(
            (keys.default.0.as_str(), keys.page.0.as_str()),
            ("Space", "F")
        );
        assert_eq!(keys.page.1, leonida_core::i18n::text("look.foot.reset_all"));
        s.menu.look.pad = true;
        let keys = menu_view(&s).reset_keys.expect("our buttons");
        assert_eq!((keys.default.0.as_str(), keys.page.0.as_str()), ("X", "Y"));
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
        let out = compose(&cards, (1, 0), 4, 1, t);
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
        assert_eq!(look::values_of(&s, &item), Some((n, (now + 1) % n)));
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
        look::set_to(&mut s, item, 2);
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
            Some(0),
            "yes: back to the default"
        );
    }

    #[test]
    fn a_click_on_cards_no_longer_shown_is_let_go() {
        let mut s = state(None);
        let now = shown(&s);
        let v = menu_view(&s);
        let on = |shown| Pointed {
            hit: Some(Hit::Entry(entry_of(&v, 2))),
            spot: None,
            shown,
            stamp: maps().stamp,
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
}
