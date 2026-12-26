//! The page as this engine's menu has it: [`shown`] lays it into the menu's view in the place of the row that stood there, and what is pressed or clicked on
//! it comes here ([`press`], [`mouse`]). What a press does is the usual engine's (`settings/look.rs`, `act_on`; `cards.rs`, `mouse_on`).
use std::sync::atomic::Ordering::*;

use leonida_core::i18n::text as t;
use leonida_menu::settings::{ButtonKind, Control, Detail, Device, Entry, Hit, Layout, MenuView, ResetKeys, Setting, Slide, Spot, hit, spot};

use super::online::{self, Row};
use super::{CHANGED, State, TYPES, state};

/// The page's name in the catalogue of words: the menu's tab of that name is this one.
pub const NAME: &str = "online.tab";

/// Whether a view of the menu is of this page.
pub fn is_in(view: &MenuView) -> bool {
    crate::online::enabled() && view.pages.get(view.page).is_some_and(|name| name == t(NAME))
}

/// What a key or a button asks, or an arrow beside a value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    Up,
    Down,
    Left,
    Right,
    Confirm,
    Back,
    /// The row back to its default.
    Reset,
    /// All of the page, asked first.
    ResetPage,
}

/// Whose a press or a click was.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    /// It was the page's, and the page may be another now.
    Taken,
    /// Nothing came of it.
    Nothing,
    /// The way out: the menu closes.
    Out,
    /// The menu's own: another of its tabs.
    Menus,
}

/// What the mouse does over the menu.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Moved {
    /// `true`: with its button down.
    To(bool),
    Click,
    Wheel(i32),
}

/// What the page needs besides its own source's.
#[derive(Default)]
pub(super) struct Own {
    ask_reset: bool,
    drag: Option<(Row, Slide)>,
    /// The first entry in view as the page was last clicked, and that the list stays there.
    from: usize,
    held: bool,
    pad: bool,
    /// A click opened or shut a row.
    folded: Option<std::time::Instant>,
}

/// The values of a row.
struct Values {
    names: Vec<String>,
    at: usize,
    default: Option<usize>,
    control: Control,
}

fn values(s: &State, row: Row) -> Option<Values> {
    if row.is_switch() {
        let names = ["menu.choice.off", "menu.choice.on"].map(|key| t(key).to_owned()).to_vec();
        return Some(Values { names, at: usize::from(online::switch(s, row)), default: row.default_on().map(usize::from), control: Control::Switch });
    }
    row.has_values().then(|| {
        let (names, at, default) = online::values(s, row);
        Values { names, at, default, control: online::control(s, row) }
    })
}

fn set_to(s: &mut State, row: Row, to: usize) {
    if values(s, row).is_none_or(|v| to >= v.names.len() || to == v.at) {
        return;
    }
    if row.is_switch() { online::set_switch(s, row, to != 0) } else { online::set_value(s, row, to) }
}

fn at(s: &State, rows: &[Row]) -> usize {
    s.menu.look.row[0].min(rows.len().saturating_sub(1))
}

/// Something was typed since [`changed`] was asked last: a look at one number.
pub fn has_news() -> bool {
    CHANGED.load(Acquire)
}

/// The page has something new to show, by itself or because of a key: asked a few times a second while it is shown.
pub fn changed() -> bool {
    let mut guard = state();
    let turned = guard.as_mut().is_some_and(online::follow);
    CHANGED.swap(false, AcqRel) || turned
}

/// The menu was opened, or closed.
pub fn opened() {
    if let Some(s) = state().as_mut() {
        s.menu.note = None;
        s.menu.look.hover = None;
        online::follow(s);
    }
}

pub fn closed() {
    if let Some(s) = state().as_mut() {
        online::stop_typing();
        TYPES.store(false, Release);
        s.menu.note = None;
        s.menu.look.choosing = None;
        s.own = Own { pad: s.own.pad, ..Own::default() };
    }
}

fn setting(s: &State, row: Row, choosing: Option<usize>) -> Setting {
    let label = online::label(s, row);
    let Some(v) = values(s, row) else {
        let shown = online::shown(s, row);
        return Setting { label, values: vec![shown.clone()], shown, control: online::control(s, row), ..Default::default() };
    };
    Setting {
        label,
        shown: choosing.and_then(|k| v.names.get(k)).or_else(|| v.names.get(v.at)).cloned().unwrap_or_default(),
        chosen: choosing.or(Some(v.at).filter(|at| *at < v.names.len())),
        control: v.control,
        changed: v.default.is_some_and(|d| d != v.at),
        disabled: dimmed(row),
        values: v.names,
        ..Default::default()
    }
}

fn dimmed(row: Row) -> Vec<bool> {
    let out = online::dimmed(row);
    if out.contains(&true) { out } else { Vec::new() }
}

fn detail(s: &State, row: Row) -> Detail {
    let v = values(s, row);
    let choosing = s.menu.look.choosing.filter(|_| v.is_some());
    Detail {
        title: online::label(s, row),
        text: online::about(s, row),
        facts: Vec::new(),
        status: online::notes(s, row),
        choices: v.as_ref().filter(|_| choosing.is_some()).map_or_else(Vec::new, |v| v.names.clone()),
        chosen: choosing,
        disabled: dimmed(row),
        reset: v.is_some_and(|v| v.default.is_some_and(|d| d != v.at)),
    }
}

/// The page in the place of what the menu's view has on it. (The tabs, how solid the menu is and which device was used last stay the menu's.)
pub fn shown(view: &mut MenuView) {
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    online::follow(s);
    let rows = online::shown_rows(s);
    if rows.is_empty() {
        return;
    }
    let on = at(s, &rows);
    s.own.pad = view.device == Device::Pad;
    let choosing = s.menu.look.choosing;
    view.entries = rows.iter().enumerate().map(|(i, &row)| Entry::Setting(setting(s, row, choosing.filter(|_| i == on)))).collect();
    view.selected = Some(on);
    view.detail = Some(detail(s, rows[on]));
    let (title, text, said) = online::heading(s);
    (view.heading, view.heading_warn) = (Some((title, text)), said);
    view.note = s.menu.note.clone().map(|note| (note, false));
    // (The page is about who plays: nothing of how the game runs is on it.)
    view.live = None;
    view.aside = online::active(s);
    view.way_out = online::can_go_back(s).then(|| t("online.back").to_owned());
    view.hover = s.menu.look.hover;
    view.from = s.own.from;
    view.first = Some(s.own.from).filter(|_| s.own.held);
    if view.reset_keys.is_none() {
        view.reset_keys = Some(ResetKeys { default: t("look.key.space").to_owned(), page: "F".to_owned() });
    }
    (view.buttons, view.button) = (Vec::new(), None);
    if s.own.ask_reset {
        view.heading = Some((t("look.reset.title").to_owned(), t("look.reset.text").to_owned()));
        view.heading_warn = false;
        (view.note, view.selected, view.detail) = (None, None, None);
        view.buttons = vec![(t("look.reset.yes").to_owned(), ButtonKind::Warn), (t("look.reset.no").to_owned(), ButtonKind::Ghost)];
        view.button = Some(0);
    }
}

/// Every text of the page that a view has beside what every page has: a painter that has to have the letters first asks for these too.
pub fn texts(view: &MenuView) -> Vec<&str> {
    let aside = view.aside.iter().flat_map(|a| std::iter::once(a.title.as_str()).chain(a.facts.iter().flat_map(|(name, value, _)| [name.as_str(), value.as_str()])));
    view.way_out.as_deref().into_iter().chain(aside).collect()
}

/// A press of a key or of a pad's button.
pub fn press(what: Press) -> Answer {
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return Answer::Nothing };
    // (All keys are the text's while one is typed.)
    if super::typing() {
        return Answer::Nothing;
    }
    pressed(s, what)
}

/// Enter on a row that holds no value. (Three of them begin a text: the keys are its own from now on, until a look at them finds that it is over.)
fn run(s: &mut State, row: Row) {
    online::run(s, row);
    if matches!(row, Row::Name | Row::Join | Row::Say) {
        TYPES.store(true, Release);
    }
}

fn pressed(s: &mut State, what: Press) -> Answer {
    // (The rows it was made on are gone, or not read yet.)
    if online::follow(s) || what == Press::Confirm && online::just_turned(s) {
        return Answer::Taken;
    }
    let rows = online::shown_rows(s);
    let on = at(s, &rows);
    s.own.held = false;
    s.menu.note = None;
    if s.own.ask_reset {
        if what == Press::Confirm {
            online::reset(s);
        }
        s.own.ask_reset &= !matches!(what, Press::Confirm | Press::Back);
        return Answer::Taken;
    }
    let Some(&row) = rows.get(on) else { return Answer::Nothing };
    if let Some(k) = s.menu.look.choosing {
        let Some(n) = values(s, row).map(|v| v.names.len()).filter(|n| *n > 0) else {
            s.menu.look.choosing = None;
            return Answer::Taken;
        };
        match what {
            // (They stand side by side, so by the arrows that way too.)
            Press::Up | Press::Left => s.menu.look.choosing = Some((k + n - 1) % n),
            Press::Down | Press::Right => s.menu.look.choosing = Some((k + 1) % n),
            Press::Confirm => {
                s.menu.look.choosing = None;
                set_to(s, row, k);
            }
            Press::Back => s.menu.look.choosing = None,
            Press::Reset | Press::ResetPage => {}
        }
        return Answer::Taken;
    }
    let enter = what == Press::Confirm;
    let back = what == Press::Left;
    match what {
        Press::Up => s.menu.look.row[0] = (on + rows.len() - 1) % rows.len(),
        Press::Down => s.menu.look.row[0] = (on + 1) % rows.len(),
        Press::ResetPage => s.own.ask_reset = true,
        Press::Back => return if online::back(s) { Answer::Taken } else { Answer::Out },
        // An answer is lit first, yes unless the arrow asks for no; Enter takes it.
        _ if row == Row::Story => {
            if what != Press::Reset {
                s.menu.look.choosing = Some(usize::from(what == Press::Right));
            }
        }
        Press::Left | Press::Right if matches!(row, Row::More | Row::Friends) => online::unfold(s, row, !back),
        _ => match values(s, row) {
            None if enter => run(s, row),
            None => {}
            Some(v) if what == Press::Reset => {
                if let Some(default) = v.default {
                    set_to(s, row, default);
                }
            }
            Some(v) if enter && v.names.len() > 2 => s.menu.look.choosing = Some(v.at),
            Some(v) => {
                let (n, out) = (v.names.len(), dimmed(row));
                let open = |to: &usize| !out.get(*to).copied().unwrap_or(false);
                let to = if n == 2 && (enter || v.control == Control::Switch) {
                    Some(1 - v.at.min(1))
                } else if back {
                    (0..v.at).rev().find(open)
                } else {
                    (v.at + 1..n).find(open)
                };
                if let Some(to) = to {
                    set_to(s, row, to);
                }
            }
        },
    }
    Answer::Taken
}

/// A second click this soon after one that opened a row is the second half of a double click.
const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(350);

/// The mouse at a point of the menu as it was painted last, `laid`.
pub fn mouse(what: Moved, laid: &Layout, x: f32, y: f32) -> Answer {
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return Answer::Nothing };
    if super::typing() {
        return Answer::Nothing;
    }
    moved(s, what, laid, x, y)
}

fn moved(s: &mut State, what: Moved, laid: &Layout, x: f32, y: f32) -> Answer {
    let said = |yes: bool| if yes { Answer::Taken } else { Answer::Nothing };
    match what {
        Moved::To(true) if s.own.drag.is_some() => {
            let Some((row, slide)) = s.own.drag else { return Answer::Nothing };
            let to = slide.value_at(x);
            let moves = values(s, row).is_some_and(|v| v.names.len() == slide.steps && v.at != to);
            if moves {
                set_to(s, row, to);
            }
            said(moves)
        }
        Moved::To(_) => {
            s.own.drag = None;
            let on = spot(laid, x, y);
            said(std::mem::replace(&mut s.menu.look.hover, on) != on)
        }
        Moved::Wheel(notches) => {
            online::follow(s);
            let rows = online::shown_rows(s);
            if s.own.ask_reset || rows.is_empty() {
                return Answer::Nothing;
            }
            s.own.held = false;
            s.menu.look.hover = None;
            let step = |from: usize, len: usize| (from as i64 - i64::from(notches)).clamp(0, len as i64 - 1) as usize;
            let on = at(s, &rows);
            if let Some(k) = s.menu.look.choosing {
                let n = values(s, rows[on]).map_or(1, |v| v.names.len().max(1));
                s.menu.look.choosing = Some(step(k, n));
            } else {
                s.menu.look.row[0] = step(on, rows.len());
            }
            s.menu.note = None;
            Answer::Taken
        }
        Moved::Click => {
            s.own.drag = None;
            // (The rows may be others by now: what was aimed at is gone. And the second half of a double click on what opened a page is none on it.)
            if online::follow(s) {
                return Answer::Taken;
            }
            match hit(laid, x, y) {
                None => Answer::Nothing,
                Some(Hit::Tab(_)) => {
                    s.menu.look.choosing = None;
                    s.menu.look.hover = None;
                    s.menu.note = None;
                    s.own.ask_reset = false;
                    Answer::Menus
                }
                Some(_) if online::just_turned(s) => Answer::Nothing,
                Some(on) => clicked(s, on, laid),
            }
        }
    }
}

fn clicked(s: &mut State, on: Hit, laid: &Layout) -> Answer {
    if s.own.ask_reset {
        return match on {
            Hit::Button(0) => pressed(s, Press::Confirm),
            Hit::Button(_) | Hit::Close => pressed(s, Press::Back),
            _ => Answer::Nothing,
        };
    }
    let entry = match on {
        Hit::Close => {
            s.menu.look.choosing = None;
            s.menu.look.hover = None;
            return if online::back(s) { Answer::Taken } else { Answer::Out };
        }
        Hit::Reset => return pressed(s, Press::Reset),
        Hit::ResetPage => {
            s.menu.look.choosing = None;
            s.menu.look.hover = None;
            return pressed(s, Press::ResetPage);
        }
        Hit::Button(_) | Hit::Tab(_) => return Answer::Nothing,
        Hit::Entry(e) | Hit::Choice { entry: e, .. } | Hit::Slide { entry: e, .. } | Hit::Step { entry: e, .. } => e,
    };
    if s.own.folded.is_some_and(|at| at.elapsed() < DOUBLE_CLICK) {
        return Answer::Nothing;
    }
    let was = online::shown_rows(s);
    let Some(&row) = was.get(entry) else { return Answer::Nothing };
    s.menu.look.row[0] = entry;
    s.menu.note = None;
    s.menu.look.choosing = None;
    match on {
        // Only its button: a click on the name of "Leave the session" is no yes.
        _ if !row.has_values() => {
            if row.is_wide() || matches!(on, Hit::Choice { .. }) {
                run(s, row);
            }
        }
        Hit::Choice { value, .. } => set_to(s, row, value),
        Hit::Slide { value, .. } => {
            s.own.drag = laid.sliders.iter().find(|slide| slide.entry == entry).map(|slide| (row, *slide));
            set_to(s, row, value);
        }
        Hit::Step { step, .. } => _ = pressed(s, if step < 0 { Press::Left } else { Press::Right }),
        _ => {}
    }
    // The list stays where it is: what the pointer is on does not go away under it.
    let now = online::shown_rows(s);
    let same = now == was;
    if same || now.get(..=entry) == was.get(..=entry) {
        (s.own.from, s.own.held) = (laid.first, same);
        if !same {
            s.own.folded = Some(std::time::Instant::now());
        }
    } else {
        s.own.from = 0;
    }
    Answer::Taken
}
