//! The settings menu over the game: toggled with F1 (or View + Menu, or
//! LB + RB + View, on a pad), driven by a pad's
//! d-pad or left stick, A and B and the shoulders, or by the keyboard's
//! arrows, Enter, Escape, Tab and the page keys (`crate::modules::gameinput`
//! gives the buttons held at each of its polls). While it is open, and
//! until everything is let go after it closes, the title is given no pad
//! or keyboard input. Drawn by `leonida_gpu::overlay`.

use std::time::{Duration, Instant};

use leonida_game::settings::{Target, When};
use leonida_gpu::overlay;

use crate::modules::gameinput::mouse;

use super::{Pick, QUEUED, State, save, share, state};

/// The menu's actions, as bits of what is held.
pub const UP: u32 = 1;
pub const DOWN: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;
pub const CONFIRM: u32 = 0x10;
pub const BACK: u32 = 0x20;
pub const PREV_PAGE: u32 = 0x40;
pub const NEXT_PAGE: u32 = 0x80;
pub const TOGGLE: u32 = 0x100;
/// Not the menu's: F7 (or the player's key, `mouse::first_person_key`) switches the `first_person` option, menu open or
/// not.
pub const FIRST_PERSON: u32 = 0x200;
/// The row picked back to its default (X on a pad, Space).
pub const RESET: u32 = 0x400;
/// Every option of the tab back to its default, asked first (Y on a pad, F).
pub const RESET_ALL: u32 = 0x800;
/// Held: the picture without the colours' settings, to compare (LT on a pad, C).
pub const COMPARE: u32 = 0x1000;

/// Whether the last press came from a pad (the menu shows its buttons).
pub fn from_pad(pad: bool) {
    if let Some(s) = state().as_mut() {
        s.menu.look.pad = pad;
    }
}

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// How often the card "Right now" takes fresh numbers while the menu is open.
const LIVE_EVERY: Duration = Duration::from_millis(500);
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);
/// Upper bound on post-close input swallowing: long enough for
/// a slow controller close chord (e.g. holding View+Menu for ~1 s so View does
/// not leak into the title and open the map), yet short enough that a genuinely
/// stuck key or button cannot permanently lock out input devices (#1254).
pub(crate) const SWALLOW_MAX: Duration = Duration::from_secs(2);

/// Tracks every digital input held when closing the F1 menu (or finishing a
/// key rebind) so held keys/buttons are swallowed until released or
/// [`SWALLOW_MAX`] elapses. Analog stick/trigger drift or unrelated inputs
/// pressed after close cannot hold input blocked (#1254).
#[derive(Clone, Debug)]
pub(crate) struct Swallow {
    actions: u32,
    pad_buttons: u32,
    vks: Vec<u8>,
    deadline: Instant,
}

impl Swallow {
    pub(crate) fn start(actions: u32, pad_buttons: u32, raw_vks: &[u8], now: Instant) -> Self {
        Self {
            actions,
            pad_buttons,
            vks: raw_vks.to_vec(),
            deadline: now + SWALLOW_MAX,
        }
    }

    fn any_held(&self, held: u32, pad_buttons: u32, raw_vks: &[u8]) -> bool {
        (held & self.actions) != 0
            || (pad_buttons & self.pad_buttons) != 0
            || self.vks.iter().any(|vk| raw_vks.contains(vk))
    }

    pub(crate) fn active(&self, held: u32, pad_buttons: u32, raw_vks: &[u8], now: Instant) -> bool {
        if now >= self.deadline {
            return false;
        }
        self.any_held(held, pad_buttons, raw_vks)
    }
}

/// A key being waited for, for the control `control` of `mouse::CONTROLS`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rebind {
    pub(super) control: usize,
    /// Wait for the Enter/A press (or click) that asked for it to be let go,
    /// at most until then (a key that stays down leaves the key as it was).
    wait_release: Option<Instant>,
    /// Shift, Ctrl or Alt held alone: bound when let go.
    modifier: Option<u8>,
    /// When it was asked for.
    since: Instant,
}

/// The second press of a double click comes no later than this.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// Shift, Ctrl or Alt.
fn is_modifier(vk: u8) -> bool {
    matches!(vk, 0x10..=0x12 | 0xA0..=0xA5)
}

/// The modifier to keep of the keys down, `before` the one kept so far. AltGr is a Ctrl with the right Alt: the Alt is
/// the key, and stays it while the two are let go one after the other.
fn held_modifier(raw_vks: &[u8], before: Option<u8>) -> Option<u8> {
    let ctrl = |vk: u8| matches!(vk, 0x11 | 0xA2);
    let found = raw_vks.iter().copied().find(|&vk| is_modifier(vk))?;
    let alt_gr = raw_vks.contains(&0xA5) && raw_vks.iter().any(|&vk| ctrl(vk));
    Some(if alt_gr || before == Some(0xA5) && ctrl(found) { 0xA5 } else { found })
}

impl Rebind {
    /// The key among the `button` of the mouse just pressed and the keys down: a button, an ordinary key, or Shift, Ctrl
    /// or Alt alone once let go (held, it can be the start of Alt+Tab). The Windows keys are the system's.
    fn key(&self, button: Option<u8>, raw_vks: &[u8], now: Instant) -> Option<u8> {
        let ordinary = |vk: &u8| *vk != mouse::menu_key() && !is_modifier(*vk) && !matches!(vk, 0x5B | 0x5C);
        button
            .filter(|&vk| self.takes(vk, now))
            .or_else(|| raw_vks.iter().copied().find(ordinary))
            .or_else(|| self.modifier.filter(|_| !raw_vks.iter().copied().any(is_modifier)))
    }

    /// Whether the button `vk` of the mouse, pressed `now`, is the key: not the left one while it can be the second press
    /// of a double click on the row.
    fn takes(&self, vk: u8, now: Instant) -> bool {
        vk != 0x01 || now.saturating_duration_since(self.since) > DOUBLE_CLICK
    }
}

#[derive(Default)]
pub(super) struct Menu {
    open: bool,
    /// When the card "Right now" is painted again with fresh numbers, while the menu is open.
    live_due: Option<Instant>,
    /// While waiting for the key to bind.
    pub(super) rebind: Option<Rebind>,
    /// Ignore the menu's keys until what opened it (or bound a key) is let go.
    opened_with: Option<Swallow>,
    /// After the import's file dialog closed: `(started, until)` — the menu and
    /// title get no input until every key has been up for `DIALOG_RELEASE`,
    /// bounded by `started + SWALLOW_MAX` so a stuck key cannot wedge input.
    dialog_release: Option<(Instant, Instant)>,
    /// What was held at the last poll.
    held: u32,
    /// Digital gamepad button bitmask from the current poll (for targeted close swallow).
    last_pad_buttons: u32,
    /// Raw keyboard virtual keys from the current poll (for targeted close swallow).
    last_vks: Vec<u8>,
    /// The direction repeating and when it repeats next.
    repeat: Option<(u32, Instant)>,
    /// Closed, and the title ignores everything held at close until released (bounded by `SWALLOW_MAX`).
    pub(super) swallow: Option<Swallow>,
    /// A line for the next panel (a confirmation or refused change).
    pub(super) note: Option<String>,
    /// The menu's own file (style, console, see-through and the start
    /// options), as key and value; `None` until read.
    values: Option<std::collections::BTreeMap<String, String>>,
    /// The file could not be written last: `values` has what it lacks.
    unwritten: bool,
    /// The options changed here that `settings.ini` does not have yet, by their place in the state's options.
    pending: std::collections::BTreeMap<usize, Pick>,
    /// Where the cursor is.
    pub(super) look: super::look::Place,
    /// NVIDIA's shader heap, which Windows asks the player about.
    pub(super) heap: super::extra::HeapAsk,
    /// Clicks and wheel turns the window took for the cards, made at the
    /// next poll (where the keys act).
    mouse: Vec<(MouseAct, super::cards::Pointed)>,
    /// The recommended settings for this PC under review (`super::recommend`):
    /// while it is there the menu shows it and it takes every press.
    pub(super) review: Option<super::recommend::Review>,
    /// What is asked before the game ends, the menu itself being shut.
    pub(super) leaving: Option<super::leave::Leave>,
}

impl Menu {
    /// What is `held` at this poll; what of it was not at the last one.
    pub(super) fn set_held(&mut self, held: u32) -> u32 {
        held & !std::mem::replace(&mut self.held, held)
    }

    /// The clicks and wheel turns that wait for this poll, taken.
    pub(super) fn mouse_let_go(&mut self) -> Vec<(MouseAct, super::cards::Pointed)> {
        std::mem::take(&mut self.mouse)
    }
}

/// The menu's own file as it stands: read once, then as changed.
fn values(s: &State) -> std::collections::BTreeMap<String, String> {
    s.menu.values.clone().unwrap_or_else(|| super::menu_values(&s.path))
}

/// A value of the menu's own file.
pub(super) fn value(s: &State, key: &str) -> Option<String> {
    match &s.menu.values {
        Some(v) => v.get(key).cloned(),
        None => super::menu_values(&s.path).remove(key),
    }
}

/// A value of the menu's own file set (`None`: taken out) and the file written. The file is read first: the launcher
/// changes values of it too, with the game open or not, and what was read at the start would take them back.
pub(super) fn set_value(s: &mut State, key: &str, to: Option<&str>) {
    let mut v = if s.menu.unwritten { Default::default() } else { super::menu_values(&s.path) };
    if v.is_empty() {
        v = values(s);
    }
    match to {
        Some(to) => v.insert(key.to_owned(), to.to_owned()),
        None => v.remove(key),
    };
    let text: String = v.iter().map(|(k, x)| format!("{k} = {x}\n")).collect();
    s.menu.values = Some(v);
    let saved = save(&super::menu_path(&s.path), &text);
    s.menu.unwritten = saved.is_err();
    if let Err(e) = saved {
        println!("settings       menu: menu file not written ({e})");
    }
}

/// The console chosen for the next start (true: Series S).
pub(super) fn series_s(s: &State) -> bool {
    match value(s, "console").as_deref() {
        Some("series-s") => true,
        Some("series-x") => false,
        _ => crate::console::current() == crate::console::Console::SeriesS,
    }
}

/// Whether the command line fixed the console.
pub(super) fn console_fixed() -> bool {
    super::CONSOLE_FROM_COMMAND_LINE.load(std::sync::atomic::Ordering::Relaxed)
}

/// The see-through choices of the menu's background, in percent.
pub(super) const SEES: [u8; 9] = [0, 10, 20, 30, 40, 50, 60, 70, 80];
/// Darner's: a fifth of the game shows through.
pub(super) const SEE_DEFAULT: u8 = 20;

/// How much of the game shows through the menu, in percent.
pub(super) fn see(s: &State) -> u8 {
    value(s, "see").and_then(|v| v.parse().ok()).filter(|v| SEES.contains(v)).unwrap_or(SEE_DEFAULT)
}

/// The see-through set to `to` and kept in the menu's file.
pub(super) fn set_see(s: &mut State, to: u8) {
    set_value(s, "see", Some(&to.to_string()));
}

/// The menu's sizes, in percent of the size it had so far (`leonida_menu::knobs::MENU_SCALE`, which the trainer
/// menu and the Lua mods share).
pub(super) const SIZES: [u8; 7] = [80, 90, 100, 110, 120, 130, 140];
pub(super) const SIZE_DEFAULT: u8 = 100;

/// A size kept in the menu's file, if it is one of [`SIZES`].
pub(super) fn size_of_text(text: Option<&str>) -> u8 {
    text.and_then(|v| v.trim().parse().ok()).filter(|v| SIZES.contains(v)).unwrap_or(SIZE_DEFAULT)
}

/// The menu's size, in percent.
pub(super) fn menu_size(s: &State) -> u8 {
    size_of_text(value(s, "menu_size").as_deref())
}

/// The menu's size set to `to` percent, at once and in the menu's file.
pub(super) fn set_menu_size(s: &mut State, to: u8) {
    set_value(s, "menu_size", (to != SIZE_DEFAULT).then(|| to.to_string()).as_deref());
    leonida_menu::knobs::MENU_SCALE.set(f32::from(to) / 100.0);
}

/// How solid the menu's panel is, in percent: the ground under its cards (the text and controls stay solid).
pub(super) const OPACITIES: [u8; 7] = [70, 75, 80, 85, 90, 95, 100];
/// The panel's ground so far: 242 of 255.
pub(super) const OPACITY_DEFAULT: u8 = 95;

/// The panel's opacity, in percent.
pub(super) fn menu_opacity(s: &State) -> u8 {
    value(s, "menu_opacity")
        .and_then(|v| v.trim().parse().ok())
        .filter(|v| OPACITIES.contains(v))
        .unwrap_or(OPACITY_DEFAULT)
}

/// The panel's opacity set to `to` percent and kept in the menu's file.
pub(super) fn set_menu_opacity(s: &mut State, to: u8) {
    set_value(s, "menu_opacity", (to != OPACITY_DEFAULT).then(|| to.to_string()).as_deref());
}

/// The other console for the next start.
pub(super) fn switch_console(s: &mut State) {
    let to = !series_s(s);
    set_value(s, "console", Some(if to { "series-s" } else { "series-x" }));
    println!("settings       menu: console at the next start -> {}", if to { "Series S" } else { "Series X" });
}

/// What the mouse did over the game's window, for the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAct {
    Move,
    /// A move with the left button down.
    Drag,
    Click,
    /// The wheel turned: notches, up positive.
    Wheel(i32),
}

/// The mouse at (`fx`, `fy`), fractions of the window's client area (0 to
/// 1), while the menu is open: true if the menu took it
/// (the title is then not to get it). From the window's procedure: a move
/// only lights what it is over; a click or a wheel turn is made at the next
/// poll, as a key is (a change writes files, and the window must keep
/// answering).
pub fn mouse(act: MouseAct, fx: f32, fy: f32) -> bool {
    let mut guard = super::state();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    if !s.menu.open && !super::leave::takes_input(s) {
        return false;
    }
    match act {
        // (Held or not, the slider's value is given at the next poll.)
        MouseAct::Drag if super::cards::drag(s, fx, fy) => return false,
        MouseAct::Drag | MouseAct::Wheel(_) => {}
        MouseAct::Move | MouseAct::Click => s.menu.look.drag = s.menu.look.drag.take().filter(|d| d.to.is_some()),
    }
    let Some(at) = super::cards::point(fx, fy) else {
        return false;
    };
    match act {
        MouseAct::Move | MouseAct::Drag => {
            if super::cards::apply(s, act, &at).1 {
                show(s);
            }
            false
        }
        MouseAct::Click if at.off(s) => false,
        _ => {
            // Not kept while the menu answers no key either (the import's
            // file dialog and the wait after it, a rebind); a few at most.
            let busy =
                share::picking() || s.menu.dialog_release.is_some() || s.menu.rebind.is_some();
            if !busy && s.menu.mouse.len() < MOUSE_QUEUED_MAX {
                s.menu.mouse.push((act, at));
            }
            true
        }
    }
}

/// The most clicks and wheel turns kept between two polls.
const MOUSE_QUEUED_MAX: usize = 8;

/// The clicks and wheel turns taken since the last poll, and the slider the
/// mouse holds, made.
fn mouse_queued(s: &mut State) {
    let queued = std::mem::take(&mut s.menu.mouse);
    if !s.menu.open {
        return;
    }
    let mut changed = super::cards::dragged(s);
    for (act, at) in &queued {
        changed |= super::cards::apply(s, *act, at).1;
    }
    // (A click on the way out closed it.)
    if changed && s.menu.open {
        show(s);
    }
}

/// Where `pick` stands in an option's picks: the default first.
pub(super) fn index(pick: Pick) -> usize {
    pick.map_or(0, |i| i + 1)
}

pub(super) fn pick(index: usize) -> Pick {
    index.checked_sub(1)
}

/// The frame generator chosen is Intel's XeSS (`leonida_gpu::xefg`).
fn xefg_named(s: &State) -> bool {
    let xefg = f64::from(leonida_gpu::xefg::GENERATOR);
    s.opts
        .iter()
        .find(|o| o.def.target == Target::FrameGenerator)
        .and_then(|o| o.written())
        .is_some_and(|v| (v - xefg).abs() < 1e-4)
}

/// Whether option `o` offers `pick` in the menu: with XeSS frame generation
/// on a card that is not Intel's, frame generation offers off and 2x only
/// (Intel's SDK makes one frame between two there); while Streamline generates,
/// no more than it takes on this card.
pub(super) fn offered(s: &State, o: usize, pick: Pick) -> bool {
    let def = s.opts[o].def;
    let Some(i) = pick else { return true };
    if def.target != Target::FrameGeneration {
        return true;
    }
    // (Shown as what runs, and offered, where the next start has it.)
    if !within_most(def.choices[i].value, leonida_gpu::slfg::most_times())
        && !leonida_gpu::slfg::past_2x_next_start()
    {
        return false;
    }
    if !xefg_named(s) {
        return true;
    }
    offered_with_xefg(def.choices[i].value, leonida_gpu::xefg::two_times_only(leonida_gpu::xefg::host_vendor()))
}

/// Whether a frame generation choice of `value` (generated frames to each: 0
/// off, 1 for 2x, ...) is within the multiplier `most` (3: 3x; none: not known).
pub(super) fn within_most(value: f64, most: Option<u32>) -> bool {
    most.is_none_or(|most| value + 1.0 <= f64::from(most) + 1e-4)
}

/// [`offered`]'s rule for a frame generation choice of `value` (generated
/// frames to each: 0 off, 1 for 2x, ...).
fn offered_with_xefg(value: f64, two_times_only: bool) -> bool {
    !two_times_only || value <= 1.0
}

/// After the frame generator became XeSS on a card that is not Intel's: a
/// frame generation of 3x and up is brought to 2x, as the menu offers.
fn clamp_for_xefg(s: &mut State) {
    if !xefg_named(s) || !leonida_gpu::xefg::two_times_only(leonida_gpu::xefg::host_vendor()) {
        return;
    }
    let Some(o) = s.opts.iter().position(|o| o.def.target == Target::FrameGeneration && o.env.is_none()) else {
        return;
    };
    let def = s.opts[o].def;
    if let Some(i) = s.opts[o].wanted
        && !offered_with_xefg(def.choices[i].value, true)
        && let Some(two) = def.choices.iter().position(|c| (c.value - 1.0).abs() < 1e-4)
    {
        change(s, o, Some(two));
    }
}

/// The player picks a value of option `o` on its row: for frame generation,
/// that is asking for leonida's own, so a hold for OptiScaler generating by
/// itself is lifted (`leonida_gpu::dlssfg::player_chose`). An import, a preset
/// or the recommended settings do not come here.
pub(super) fn player_picked(s: &State, o: usize) {
    if s.opts[o].def.target == Target::FrameGeneration {
        leonida_gpu::dlssfg::player_chose();
    }
}

/// Whether the menu is shown (the map's mouse stays out of the way while it is).
pub fn is_open() -> bool {
    super::menu_open()
}

/// How long every key must be up after the import's file dialog closed.
const DIALOG_RELEASE: Duration = Duration::from_millis(300);

/// One poll while the menu waits for the keys to come up after the file
/// dialog: the deadline to keep waiting for, or `None` when it is over. A key
/// down (the dialog's Enter, Esc, a click) puts the deadline off again.
fn release_step(until: Instant, now: Instant, anything: bool) -> Option<Instant> {
    if anything {
        Some(now + DIALOG_RELEASE)
    } else if now >= until {
        None
    } else {
        Some(until)
    }
}

/// Bounded variant of [`release_step`]: caps the post-dialog wait at
/// `started + SWALLOW_MAX` so a stuck key cannot wedge input indefinitely.
fn release_step_bounded(started: Instant, until: Instant, now: Instant, anything: bool) -> Option<Instant> {
    let cap = started + SWALLOW_MAX;
    if now >= cap {
        return None;
    }
    release_step(until.min(cap), now, anything).map(|next| next.min(cap))
}

/// Advances the post-close swallow state when the menu is closed.
/// Returns `(block_title, expired_while_held)` and clears `swallow` once
/// released or past [`SWALLOW_MAX`].
fn post_close_step(
    swallow: &mut Option<Swallow>,
    held: u32,
    pad_buttons: u32,
    raw_vks: &[u8],
    now: Instant,
) -> (bool, bool) {
    let Some(sw) = swallow.as_ref() else {
        return (false, false);
    };
    if sw.active(held, pad_buttons, raw_vks, now) {
        return (true, false);
    }
    let expired_while_held = sw.any_held(held, pad_buttons, raw_vks);
    *swallow = None;
    (false, expired_while_held)
}

/// The picture shown without its colours' settings while that is held: the
/// key on the picture's tab, or Enter, A or the mouse on the row for it.
fn compare(s: &mut State, held: u32) {
    let shown = leonida_gpu::color::before_shown();
    if !s.menu.open {
        if shown {
            leonida_gpu::color::show_before(false);
        }
        return;
    }
    if s.menu.look.comparing && !crate::mapmouse::primary_button_down() {
        s.menu.look.comparing = false;
    }
    let free = s.menu.rebind.is_none() && s.menu.review.is_none() && s.menu.opened_with.is_none();
    let on = free && (s.menu.look.comparing || super::look::held_to_compare(s, held));
    if on != shown {
        leonida_gpu::color::show_before(on);
        show(s);
    }
}

/// The menu's share of a poll of the input: `held` menu actions, `pad_buttons`
/// (OR of digital button bitmasks across connected pads, excluding analog
/// stick/trigger drift), and `raw_vks` (currently held keyboard virtual keys).
/// Returns true if the title is to get no input from this poll.
pub fn input_with_state(held: u32, pad_buttons: u32, raw_vks: &[u8]) -> bool {
    let mut guard = state();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    let now = Instant::now();
    s.menu.last_pad_buttons = pad_buttons;
    s.menu.last_vks.clear();
    s.menu.last_vks.extend_from_slice(raw_vks);
    compare(s, held);
    // The question before the game ends takes every key and click.
    if let Some(taken) = super::leave::poll(s, held, pad_buttons, raw_vks, now) {
        return taken;
    }
    // The numbers of the card "Right now", fresh about twice a second while the menu shows.
    if s.menu.open && s.menu.live_due.is_none_or(|due| now >= due) {
        s.menu.live_due = Some(now + LIVE_EVERY);
        super::online::follow(s);
        show(s);
    }
    // The settings import's file dialog ran on a thread of its own: take its
    // result, and give the title and the menu nothing while it is open.
    if let Some(result) = share::take_picked() {
        let note = share::finish_pick(s, result);
        s.menu.note = Some(note);
        s.menu.held = held;
        s.menu.dialog_release = Some((now, now + DIALOG_RELEASE));
        if s.menu.open {
            show(s);
        }
        return true;
    }
    if share::picking() {
        s.menu.held = held;
        return true;
    }
    if let Some((started, until)) = s.menu.dialog_release {
        let dialog_held = held != 0 || pad_buttons != 0 || !raw_vks.is_empty();
        s.menu.dialog_release = release_step_bounded(started, until, now, dialog_held).map(|next| (started, next));
        // The wait can end by the cap with a key still down: remember it as
        // held, so the next poll does not take it for a fresh press.
        s.menu.held = held;
        return true;
    }
    // While a key is waited for, the next one pressed is bound.
    if s.menu.open
        && let Some(mut rb) = s.menu.rebind
    {
        let stop = |s: &mut State| {
            s.menu.rebind = None;
            mouse::set_capturing_rebind(false);
            s.menu.opened_with = Some(Swallow::start(held, pad_buttons, raw_vks, now));
            s.menu.held = held;
        };
        let cancelled = || Some(leonida_core::i18n::text("look.key.cancelled").to_owned());
        // The menu's key (or the pad's B, which is no key) leaves it as it was.
        if held & !s.menu.held & (TOGGLE | BACK) != 0 && !raw_vks.contains(&0x1B) {
            stop(s);
            s.menu.note = cancelled();
            show(s);
            return true;
        }
        if let Some(until) = rb.wait_release {
            let _ = mouse::take_rebind_mouse_vk();
            s.menu.held = held;
            if (held & CONFIRM) == 0 && raw_vks.is_empty() {
                rb.wait_release = None;
                s.menu.rebind = Some(rb);
            } else if now >= until {
                stop(s);
                s.menu.note = cancelled();
                show(s);
            }
            return true;
        }
        let key_vk = rb.key(mouse::take_rebind_mouse_vk(), raw_vks, now);
        let alt = raw_vks.iter().any(|vk| matches!(vk, 0x12 | 0xA4 | 0xA5));
        if alt && raw_vks.contains(&0x09) {
            stop(s);
            s.menu.note = cancelled();
            show(s);
        } else if let Some(vk) = key_vk {
            stop(s);
            bind(s, rb.control, vk);
            show(s);
        } else if let Some(vk) = held_modifier(raw_vks, rb.modifier) {
            rb.modifier = Some(vk);
            s.menu.rebind = Some(rb);
        }
        s.menu.held = held;
        return true;
    }

    if s.menu.open
        && let Some(ref sw) = s.menu.opened_with
    {
        if !sw.active(held, pad_buttons, raw_vks, now) {
            s.menu.opened_with = None;
            s.menu.held = held;
        } else {
            s.menu.held = held;
            return true;
        }
    }

    // A text being typed on the Online tab takes every key and click.
    if s.menu.open
        && let Some(changed) = super::online::typing(s, held, raw_vks)
    {
        s.menu.mouse.clear();
        s.menu.held = held;
        if changed {
            show(s);
        }
        return true;
    }

    // The online chat over the game, F1 closed: its key, then what is typed. None of it is the title's.
    if !s.menu.open {
        crate::online::together::poll_key(raw_vks, super::online::chatting() || leonida_menu::typing());
    }
    if !s.menu.open
        && super::online::over_game(s, held, pad_buttons, raw_vks, now)
    {
        s.menu.held = held;
        return true;
    }

    mouse_queued(s);
    let pressed = held & !s.menu.held;
    s.menu.held = held;
    if pressed & FIRST_PERSON != 0
        && let Some(o) = s.opts.iter().position(|o| o.def.target == Target::FirstPerson)
    {
        // Its choices are off, on.
        change(s, o, Some(usize::from(!crate::firstperson::on())));
        if s.menu.open {
            show(s);
        }
    }
    if pressed & TOGGLE != 0 {
        if s.menu.open {
            close(s);
        } else {
            open(s);
        }
        return true;
    }
    if !s.menu.open {
        let snapshot = s.menu.swallow.as_ref().map(|sw| (sw.actions, sw.pad_buttons));
        let (block, expired_while_held) = post_close_step(&mut s.menu.swallow, held, pad_buttons, raw_vks, now);
        if expired_while_held && let Some((actions, sw_pad)) = snapshot {
            tracing::warn!(
                actions = held & actions,
                pad_buttons = pad_buttons & sw_pad,
                "settings menu: post-close input swallow expired after {} ms with closing input still held",
                SWALLOW_MAX.as_millis()
            );
        }
        return block;
    }
    // (Held, not pressed: [`compare`].)
    let mut act = pressed & !COMPARE;
    // LB and RB pressed in the same poll (LB + RB + View, to close it):
    // no page either way. One after the other, the second turns the first
    // back (the tabs wrap around).
    if pressed & (PREV_PAGE | NEXT_PAGE) == PREV_PAGE | NEXT_PAGE {
        act &= !(PREV_PAGE | NEXT_PAGE);
    }
    match s.menu.repeat {
        _ if pressed & DIRECTIONS != 0 => {
            let d = pressed & DIRECTIONS;
            s.menu.repeat = Some((d & d.wrapping_neg(), now + REPEAT_AFTER));
        }
        Some((d, _)) if held & d == 0 => s.menu.repeat = None,
        Some((d, at)) if now >= at => {
            act |= d;
            s.menu.repeat = Some((d, now + REPEAT_EVERY));
        }
        _ => {}
    }
    if act != 0 {
        act_on(s, act);
        if s.menu.open {
            show(s);
        }
    }
    true
}

/// Opens the menu, or shows it anew where it is open.
pub(super) fn open(s: &mut State) {
    if s.menu.open {
        show(s);
        return;
    }
    s.menu.open = true;
    super::set_menu_open(true);
    // (The first press on a style is then shown at once.)
    leonida_gpu::planes::make_ready();
    s.menu.swallow = None;
    // The pad's chord and the menu's key that opened it act only once let go: LB + RB + View let go one by one is then
    // neither a page turned nor anything else. (Other buttons held then, A for a sprint or LB and RB to aim with View +
    // Menu, do not hold the menu up.)
    let keys: Vec<u8> = s.menu.last_vks.iter().copied().filter(|&vk| vk == mouse::menu_key()).collect();
    let chord = crate::modules::gameinput::opening_chord(s.menu.last_pad_buttons);
    s.menu.opened_with = Some(Swallow::start(TOGGLE, chord, &keys, Instant::now()));
    s.menu.look.hover = None;
    s.menu.mouse.clear();
    super::online::follow(s);
    show(s);
}

/// Takes the cards off the screen.
pub(super) fn take_away() {
    super::cards::retire();
    overlay::hide();
}

pub(super) fn close(s: &mut State) {
    s.menu.open = false;
    s.menu.review = None;
    s.menu.look.choosing = None;
    s.menu.look.ask_reset = false;
    s.menu.look.drag = None;
    s.menu.look.comparing = false;
    leonida_gpu::color::show_before(false);
    super::set_menu_open(false);
    s.menu.opened_with = None;
    super::online::stop_typing();
    s.menu.rebind = None;
    mouse::set_capturing_rebind(false);
    s.menu.dialog_release = None;
    s.menu.repeat = None;
    s.menu.note = None;
    s.menu.swallow = Some(Swallow::start(
        s.menu.held,
        s.menu.last_pad_buttons,
        &s.menu.last_vks,
        Instant::now(),
    ));
    take_away();
}

fn act_on(s: &mut State, act: u32) {
    if s.menu.review.is_some() {
        super::recommend::act_on(s, act);
    } else {
        super::look::act_on(s, act);
    }
}

/// Waits for the key to bind to the control `control` of `mouse::CONTROLS`.
pub(super) fn start_rebind(s: &mut State, control: usize) {
    mouse::set_capturing_rebind(true);
    s.menu.rebind = Some(Rebind {
        control,
        wait_release: Some(Instant::now() + SWALLOW_MAX),
        modifier: None,
        since: Instant::now(),
    });
    s.menu.note = Some(leonida_core::i18n::format("look.key.press", &[&super::look::back_key(s)]));
}

/// The key `vk` bound to `control`: Escape leaves it as it was, Delete
/// leaves it with none.
fn bind(s: &mut State, control: usize, vk: u8) {
    let key = mouse::CONTROLS[control].key;
    if !matches!(vk, 0x1B | 0x2E)
        && let Some(why) = mouse::refused(key, vk)
    {
        s.menu.note = Some(leonida_core::i18n::format(why, &[&mouse::key_name(vk)]));
        return;
    }
    if vk == 0x2E && mouse::always_has_a_key(key) {
        s.menu.note = Some(leonida_core::i18n::text("look.key.never_none").to_owned());
        return;
    }
    let done = match vk {
        0x1B => {
            s.menu.note = Some(leonida_core::i18n::text("look.key.cancelled").to_owned());
            return;
        }
        0x2E => mouse::clear_control(key).map(|_| ()),
        _ => mouse::rebind_control(key, vk).map(|_| ()),
    };
    s.menu.note = Some(bound_note(control, done));
}

/// What is said of a control just bound.
pub(super) fn bound_note(control: usize, done: Result<(), String>) -> String {
    let key = mouse::CONTROLS[control].key;
    let label = super::look::key_label(control);
    let now = super::look::key_text(control);
    println!("controls       menu: {key} -> {now}");
    match done {
        Ok(()) => leonida_core::i18n::format("look.key.bound", &[&label, &now]),
        Err(e) => leonida_core::i18n::format("look.key.failed", &[&label, &e]),
    }
}

/// Changes keyboard driving, at once where the title's build is known
/// (`crate::vehicle::keyboard_driving_follows`); else the note says that it
/// takes a restart.
pub(super) fn set_keyboard_driving(s: &mut State, on: bool) {
    s.menu.note = Some(match mouse::set_keyboard_driving(on) {
        Ok(p) => {
            let value = leonida_core::i18n::text(if on { "menu.choice.on" } else { "menu.choice.off" });
            let file = p.file_name().unwrap_or_default().to_string_lossy();
            let now = crate::vehicle::keyboard_driving_follows();
            let key = if now { "controls.saved.keyboard_driving_now" } else { "controls.saved.keyboard_driving" };
            let msg = leonida_core::i18n::format(key, &[&value, &file]);
            println!("controls       menu: {msg}");
            msg
        }
        Err(e) => format!("Applied live, but failed to save controls.ini ({e})."),
    });
}

/// The place of neural rendering's "on" among its choices; none for another
/// option.
pub(super) fn neural_on(def: &leonida_game::settings::Setting) -> Pick {
    (def.target == leonida_game::settings::Target::NeuralRendering)
        .then(|| def.choices.iter().position(|c| c.value == 1.0))
        .flatten()
}

/// The file's value of option `o` becomes `to`: written to the file at
/// once, and given to the title at once or at the next start.
pub(super) fn change(s: &mut State, o: usize, to: Pick) {
    change_all(s, &[(o, to)]);
}

/// [`change`] of several options, the file written once.
pub(super) fn change_all(s: &mut State, to: &[(usize, Pick)]) {
    // (The option, its new pick, and what it was, for the log.)
    let mut changed: Vec<(usize, Pick, String)> = Vec::new();
    for &(o, to) in to {
        let opt = &mut s.opts[o];
        // (An import or a preset may ask for more than holds the option.)
        let to = opt.within_hold(to, super::Free::now());
        if opt.wanted == to {
            continue;
        }
        // Neural rendering is not turned on where it cannot run. (Why is a long story, which its card tells: the foot
        // has room for a short one.)
        if to.is_some() && neural_on(opt.def) == to && leonida_gpu::dlssnr::missing().is_some() {
            s.menu.note = Some(leonida_core::i18n::text("look.idle.card").to_owned());
            continue;
        }
        changed.push((o, to, opt.text(opt.wanted)));
        opt.wanted = to;
        s.menu.pending.insert(o, to);
    }
    if changed.is_empty() {
        return;
    }
    // The file is read just before it is written: the launcher and the player write it too, with the game open. Only
    // what was changed here goes in, and waits while the file cannot be read or written.
    let read = match super::read_text(&s.path) {
        Ok(text) => {
            s.file = super::file::File::parse(&text);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    let written = read.and_then(|()| {
        for (&o, &to) in &s.menu.pending {
            let def = s.opts[o].def;
            s.file.set(def.key, to.map_or("default", |i| def.choices[i].text), def.page);
        }
        save(&s.path, &s.file.text())
    });
    if written.is_ok() {
        s.menu.pending.clear();
    }
    let saved = match written {
        Ok(()) => format!("written to {}", s.path.display()),
        Err(e) => format!("not written to {} ({e})", s.path.display()),
    };
    for (o, to, was) in changed {
        let opt = &mut s.opts[o];
        let def = opt.def;
        let when = match opt.when(s.live) {
            w @ (When::Now | When::Reset) if !def.target.in_block() => {
                opt.running = to;
                super::ours(def.target, to.map(|i| def.choices[i].value));
                if w == When::Now {
                    "at once, by the layer"
                } else {
                    "at the title's frame reset, which the layer asks for"
                }
                .to_owned()
            }
            w @ (When::Now | When::Reset) => {
                opt.queued = Some(to);
                QUEUED.store(true, std::sync::atomic::Ordering::Release);
                if w == When::Now {
                    "at once"
                } else {
                    "at once, by the title's frame reset"
                }
                .to_owned()
            }
            When::Start(why) => format!("at the next start ({why})"),
        };
        leonida_gpu::outside::note(format!("a setting changed: {}", def.key));
        println!(
            "settings       menu: {} {} -> {}, {when}; {saved}",
            def.key,
            was,
            opt.text(to)
        );
        if def.target == Target::FrameGenerator {
            clamp_for_xefg(s);
        }
        if def.target == Target::Upscaler {
            super::level_bias_anew(&mut s.opts);
        }
    }
}

/// What opens the trainer menu, for the texts that name it: its key, or the pad's buttons where it has none.
pub(crate) fn trainer_key_text() -> String {
    leonida_menu::input::toggle_name().unwrap_or_else(|| "LB + RB + Menu".to_owned())
}

/// `text` with [`trainer_key_text`] where it names it (`{0}`), and this menu's own key (`{1}`).
pub(super) fn naming_trainer(text: &str) -> String {
    text.replace("{0}", &trainer_key_text()).replace("{1}", &mouse::key_name(mouse::menu_key()))
}

pub(super) fn setting_label(def: &leonida_game::settings::Setting) -> String {
    let key = format!("setting.{}.label", def.key);
    naming_trainer(leonida_core::i18n::lookup(&key).unwrap_or(def.label))
}

pub(super) fn setting_about(def: &leonida_game::settings::Setting) -> String {
    if def.key == "first_person"
        && let Some(key) = leonida_menu::input::function_name(mouse::first_person_key())
    {
        return leonida_core::i18n::format("setting.first_person.about_key", &[&key]);
    }
    let key = format!("setting.{}.about", def.key);
    naming_trainer(leonida_core::i18n::lookup(&key).unwrap_or(def.about))
}

/// The menu as it stands, shown from the next present (the review of the
/// recommended settings too, while it is up).
pub(super) fn show(s: &State) {
    if !super::cards::show(s) {
        take_away();
    }
}

#[cfg(test)]
mod function_key_tests {
    /// F1, F3, F4 and F7 can be other keys: no text names one of them, those that did have the place of the key.
    #[test]
    fn no_text_names_a_function_key_that_can_be_changed() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let mut languages = 0;
        for file in std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()) {
            let text = std::fs::read_to_string(&file).unwrap();
            languages += 1;
            for line in text.lines().filter(|line| line.contains("F4") || line.contains("F7")) {
                panic!("{file:?}: {line}");
            }
            // (Those of the keys' own rows say which there are, F1 to F12.)
            let which = ["look.key.function_about", "look.key.function_only", "look.key.menu_key_about"];
            for line in text.lines().filter(|line| !which.iter().any(|key| line.contains(&format!("\"{key}\"")))) {
                let names = |key: &str| line.split(key).skip(1).any(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()));
                assert!(!names("F1") && !names("F3"), "{file:?}: {line}");
            }
            let named = [
                "setting.trainer.label", "setting.trainer.about", "look.menu_size.about", "online.share.about",
                "setting.first_person.about_key", "look.key.taken",
            ];
            for key in named {
                let line = text.lines().find(|line| line.contains(&format!("\"{key}\""))).unwrap_or_else(|| panic!("{file:?}: {key}"));
                assert_eq!(line.matches("{0}").count(), 1, "{file:?}: {line}");
            }
        }
        assert_eq!(languages, 11);
    }

    #[test]
    fn a_text_has_the_key_that_is_set() {
        let trainer = leonida_game::settings::SETTINGS.iter().find(|s| s.key == "trainer").unwrap();
        // (F4: the tests' keyboard is as it came.)
        let (label, about) = (super::setting_label(trainer), super::setting_about(trainer));
        assert!(label.contains("F4") && about.contains("F4"), "{label}: {about}");
        let view = leonida_game::settings::SETTINGS.iter().find(|s| s.key == "first_person").unwrap();
        assert!(super::setting_about(view).contains("F7"));
        assert_eq!(super::naming_trainer("{0}, {1}"), "F4, F1");
    }
}

#[cfg(test)]
mod xefg_tests {
    use super::{offered_with_xefg, within_most};

    /// Streamline on an RTX 40 without the unlocker takes 2x: no 3x is offered
    /// or shown as running.
    #[test]
    fn no_more_is_offered_than_streamline_takes() {
        let within = |most| [0.0, 1.0, 2.0, 3.0, 5.0].map(|v| within_most(v, most));
        assert_eq!(within(Some(2)), [true, true, false, false, false]);
        assert_eq!(within(Some(4)), [true, true, true, true, false]);
        assert_eq!(within(None), [true; 5]);
    }

    /// XeSS frame generation off Intel cards: off and 2x offered, 3x and up
    /// not; on Intel cards, all of them.
    #[test]
    fn xefg_offers_two_times_only_off_intel_cards() {
        let values = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
        let offered: Vec<bool> = values.iter().map(|&v| offered_with_xefg(v, true)).collect();
        assert_eq!(offered, [true, true, false, false, false, false]);
        assert!(values.iter().all(|&v| offered_with_xefg(v, false)));
    }
}

#[cfg(test)]
mod release_tests {
    use super::*;

    #[test]
    fn keys_still_down_after_the_dialog_keep_the_menu_waiting() {
        let t0 = Instant::now();
        let until = t0 + DIALOG_RELEASE;
        // Enter still down: the wait starts over from now.
        let later = t0 + DIALOG_RELEASE * 2;
        assert_eq!(release_step(until, later, true), Some(later + DIALOG_RELEASE));
        // Nothing down but the time is not up (focus may not be back yet).
        assert_eq!(release_step(until, t0 + Duration::from_millis(10), false), Some(until));
        // Up for the whole time: over.
        assert_eq!(release_step(until, until, false), None);
        // Bounded variant stops extending once SWALLOW_MAX elapses even if a key stays stuck.
        assert_eq!(
            release_step_bounded(t0, until, t0 + SWALLOW_MAX - Duration::from_millis(50), true),
            Some(t0 + SWALLOW_MAX)
        );
        assert_eq!(release_step_bounded(t0, until, t0 + SWALLOW_MAX, true), None);
    }
}

#[cfg(test)]
mod swallow_tests {
    use super::*;

    #[test]
    fn post_close_step_clears_swallow_on_release_and_reports_expiry_when_stuck() {
        let t0 = Instant::now();
        let mut sw = Some(Swallow::start(TOGGLE, 0x3, &[0x79], t0));
        // Held immediately after close: blocks title and keeps swallow armed.
        assert_eq!(post_close_step(&mut sw, TOGGLE, 0x3, &[0x79], t0 + Duration::from_millis(50)), (true, false));
        assert!(sw.is_some());
        // Released cleanly: unblocks title, clears swallow, no expiry warning.
        assert_eq!(post_close_step(&mut sw, 0, 0, &[], t0 + Duration::from_millis(80)), (false, false));
        assert!(sw.is_none());
        // Subsequent polls with no swallow stay unblocked.
        assert_eq!(post_close_step(&mut sw, 0, 0, &[b'W'], t0 + Duration::from_millis(100)), (false, false));

        // Stuck key hitting SWALLOW_MAX: unblocks title, clears swallow, signals expiry.
        let mut stuck = Some(Swallow::start(TOGGLE, 0, &[0x79], t0));
        assert_eq!(post_close_step(&mut stuck, TOGGLE, 0, &[0x79], t0 + SWALLOW_MAX), (false, true));
        assert!(stuck.is_none());
    }

    #[test]
    fn closing_swallow_ignores_unrelated_keys_and_analog_drift() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_millis(20);
        // Closed via Esc (0x1B) or gamepad B (bit 0x8):
        let sw = Swallow::start(BACK, 0x8, &[0x1B], t0);
        assert!(sw.active(BACK, 0x8, &[0x1B], t1));
        assert!(sw.active(0, 0x8, &[], t1));
        assert!(sw.active(0, 0, &[0x1B], t1));
        // Once closing inputs are released, unrelated movement keys, other
        // buttons, or analog stick drift (which does not set pad_buttons)
        // must not keep input blocked (#1254).
        assert!(!sw.active(0, 0, &[b'W'], t1));
        assert!(!sw.active(0, 0x4, &[], t1));
        assert!(!sw.active(0, 0, &[], t1));
    }

    #[test]
    fn closing_swallow_holds_controller_chord_until_both_buttons_release() {
        const VIEW: u32 = 0x2;
        const MENU: u32 = 0x1;
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_millis(20);
        let sw = Swallow::start(TOGGLE, VIEW | MENU, &[], t0);
        // Releasing View while Menu is still held keeps swallowing Menu so Pause does not leak.
        assert!(sw.active(0, MENU, &[], t1));
        // Once both buttons release, input resumes immediately.
        assert!(!sw.active(0, 0, &[], t1));
    }

    #[test]
    fn closing_swallow_keeps_slow_one_second_chord_swallowed_until_release_or_cap() {
        const VIEW: u32 = 0x2;
        const MENU: u32 = 0x1;
        let t0 = Instant::now();
        let sw = Swallow::start(TOGGLE, VIEW | MENU, &[], t0);
        let at_1s = t0 + Duration::from_secs(1);
        // Holding View+Menu for ~1 s (or releasing Menu first while View is
        // still held) must remain swallowed so View does not leak and open the
        // world map right after closing F1.
        assert!(sw.active(TOGGLE, VIEW | MENU, &[], at_1s));
        assert!(sw.active(0, VIEW, &[], at_1s));
        // Releasing the chord resumes title input immediately.
        assert!(!sw.active(0, 0, &[], at_1s + Duration::from_millis(50)));
        // If the chord stays held through the 2 s safety cap, input resumes at the cap.
        assert!(!sw.active(TOGGLE, VIEW | MENU, &[], t0 + SWALLOW_MAX));
    }

    #[test]
    fn closing_swallow_expires_at_deadline_even_if_key_stays_stuck() {
        let t0 = Instant::now();
        let sw = Swallow::start(TOGGLE, 0, &[0x79], t0);
        assert!(sw.active(TOGGLE, 0, &[0x79], t0 + Duration::from_secs(1)));
        assert!(!sw.active(TOGGLE, 0, &[0x79], t0 + SWALLOW_MAX));
    }
}

#[cfg(test)]
mod dialog_cap_tests {
    use super::*;

    /// The tests here install the one state: one at a time.

    fn install(menu: Menu) {
        *super::super::state() = Some(super::super::State {
            path: std::path::PathBuf::new(),
            file: super::super::file::File::parse(""),
            opts: vec![],
            menu,
            manager: None,
            live: false,
            applied: false,
        });
    }

    fn take_state() -> super::super::State {
        let s = super::super::state().take().expect("the installed state");
        super::super::set_menu_open(false);
        s
    }

    /// The wait after the dialog ends at its cap while a key is still down:
    /// that key was never released, so the polls after it must not read it as
    /// a new press.
    #[test]
    fn a_key_still_held_when_the_dialog_wait_hits_its_cap_does_not_fire() {
        let _one = super::super::test_menu_lock();
        for (action, vks) in [(TOGGLE, &[0x79u8][..]), (CONFIRM, &[0x0Du8][..])] {
            let mut menu = Menu::default();
            let now = Instant::now();
            let started = now - SWALLOW_MAX - Duration::from_millis(1);
            menu.dialog_release = Some((started, now));
            menu.held = action;
            install(menu);
            // Past the cap on the first poll, the key down through both.
            input_with_state(action, 0, vks);
            input_with_state(action, 0, vks);
            let s = take_state();
            assert_eq!(s.menu.held, action, "a held key was forgotten");
            assert!(!s.menu.open, "a held key opened the menu: {action:#x}");
            assert!(s.menu.dialog_release.is_none());
        }
    }

    /// The left click is a key like another one while a key is waited for, but not the one that asked for it, nor the
    /// second of a double click on the row.
    #[test]
    fn the_click_that_asks_for_a_key_is_not_that_key() {
        let mut rb = Rebind { control: 0, wait_release: None, modifier: None, since: Instant::now() };
        let at = |ms: u64| rb.since + Duration::from_millis(ms);
        assert!(!rb.takes(0x01, at(150)), "the second of a double click");
        assert!(rb.takes(0x01, at(600)));
        for vk in [0x02, 0x04, 0x05, b'W'] {
            assert!(rb.takes(vk, at(10)), "{vk:#x}");
        }
        // So with the keys that are down.
        assert_eq!(rb.key(Some(0x01), &[], at(150)), None, "the wait goes on");
        assert_eq!(rb.key(Some(0x01), &[], at(600)), Some(0x01));
        assert_eq!(rb.key(Some(0x01), &[b'K'], at(150)), Some(b'K'));
        assert_eq!(rb.key(None, &[0xA0, 0x5B], at(600)), None, "Shift while it is held, and the system's key");
        rb.modifier = Some(0xA0);
        assert_eq!((rb.key(None, &[0xA0], at(600)), rb.key(None, &[], at(600))), (None, Some(0xA0)));
        // AltGr is the right Alt, whichever of its two keys is let go first.
        assert_eq!(held_modifier(&[0xA2, 0xA5], None), Some(0xA5));
        assert_eq!(held_modifier(&[0xA2], Some(0xA5)), Some(0xA5));
        assert_eq!(held_modifier(&[0xA2], None), Some(0xA2));
    }

    /// While Windows asks the player for the shader heap (as long as they like, its window perhaps behind the game's), the
    /// menu answers every key: nothing waits for the answer, and one question is asked at a time. The menu shut, the title
    /// has its keys.
    #[test]
    fn the_menu_answers_while_windows_waits_for_the_player() {
        use super::super::extra::{Answer, HeapTold};
        use super::super::look::{self, Item};
        use std::sync::{Arc, Mutex, mpsc};
        let _one = super::super::test_menu_lock();
        // Windows: says what it was asked for, and answers when told to, or after a while on this thread's behalf.
        const PATIENCE: Duration = Duration::from_secs(3);
        let (asked, was_asked) = mpsc::channel::<u32>();
        let (answer, answers) = mpsc::channel::<Answer>();
        let answers = Mutex::new(answers);
        let mut menu = Menu { open: true, ..Menu::default() };
        menu.heap.answers = Some(Arc::new(move |mb| {
            let _ = asked.send(mb);
            answers.lock().unwrap().recv_timeout(PATIENCE).unwrap_or(Answer::Failed)
        }));
        install(menu);
        let told = || super::super::state().as_ref().unwrap().menu.heap.told();
        let place = || {
            let guard = super::super::state();
            let look = &guard.as_ref().unwrap().menu.look;
            (look.tab, look.row[look.tab], look.choosing)
        };
        let press = |action: u32| {
            let from = Instant::now();
            let title_has_none = input_with_state(action, 0, &[]);
            input_with_state(0, 0, &[]);
            assert!(from.elapsed() < PATIENCE / 3, "a key waited {:?}", from.elapsed());
            title_has_none
        };
        {
            let mut guard = super::super::state();
            let s = guard.as_mut().unwrap();
            let tab = look::tabs(s).iter().position(|t| look::rows(t).contains(&Item::Heap)).unwrap();
            let row = look::rows(&look::tabs(s)[tab]).iter().position(|i| *i == Item::Heap).unwrap();
            look::select(s, tab, row);
        }
        let (tab, row, _) = place();
        // The first press says what is to come; the second does it.
        press(CONFIRM);
        assert!(was_asked.try_recv().is_err(), "asked at the first press");
        press(CONFIRM);
        assert_eq!(was_asked.recv_timeout(PATIENCE), Ok(1024));
        assert_eq!(told(), HeapTold { set: None, waiting: Some(1024), last: None });
        // The menu goes on, and asks for nothing more.
        press(DOWN);
        assert_eq!(place(), (tab, row + 1, None));
        press(UP);
        for _ in 0..2 {
            press(CONFIRM);
            press(RIGHT);
        }
        assert_eq!(place(), (tab, row, None));
        press(TOGGLE);
        assert!(!is_open() && !super::super::state().as_ref().unwrap().menu.open);
        assert!(!input_with_state(0, 0, &[]), "the title has its keys");
        assert!(was_asked.try_recv().is_err(), "two at once");
        // The player says yes: said by the row, whenever that is.
        answer.send(Answer::Set).unwrap();
        let until = Instant::now() + PATIENCE;
        while told().waiting.is_some() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(told(), HeapTold { set: Some(1024), waiting: None, last: Some(Answer::Set) });
        take_state();
    }

    /// Opened with LB + RB + View (a pad's chord), View and LB let go
    /// first: RB still down is not the next tab, until all are let go.
    #[test]
    fn what_opened_the_menu_acts_only_once_let_go() {
        let _one = super::super::test_menu_lock();
        const LB: u32 = 0x400;
        const RB: u32 = 0x800;
        const VIEW: u32 = 0x2;
        const MENU: u32 = 0x1;
        const BUMPERS_VIEW: u32 = LB | RB | VIEW;
        install(Menu::default());
        input_with_state(TOGGLE | PREV_PAGE | NEXT_PAGE, BUMPERS_VIEW, &[]);
        input_with_state(NEXT_PAGE, RB, &[]);
        input_with_state(NEXT_PAGE, RB, &[]);
        let s = take_state();
        assert!(s.menu.open, "opened");
        assert_eq!(s.menu.look.tab, 0, "RB let go last turned no page");
        assert!(s.menu.opened_with.is_some(), "RB still down");
        // All let go, then RB again: the next tab.
        install(s.menu);
        input_with_state(0, 0, &[]);
        input_with_state(NEXT_PAGE, RB, &[]);
        let s = take_state();
        assert!(s.menu.opened_with.is_none());
        assert_eq!(s.menu.look.tab, 1, "a fresh RB turns the page");
        // F1 that opened it: Enter pressed while F1 is still down waits too.
        install(Menu::default());
        input_with_state(TOGGLE, 0, &[0x70]);
        input_with_state(TOGGLE | CONFIRM, 0, &[0x70, 0x0D]);
        let s = take_state();
        assert!(s.menu.open && s.menu.opened_with.is_some());
        // A held for a sprint while the chord opens it: once the chord is
        // let go, the menu answers though A is still down.
        install(Menu::default());
        input_with_state(TOGGLE | CONFIRM, VIEW | MENU | 0x4, &[]);
        input_with_state(CONFIRM, 0x4, &[]);
        let s = take_state();
        assert!(
            s.menu.open && s.menu.opened_with.is_none(),
            "A does not hold it up"
        );
        // LB held (to aim) while View + Menu opens it: once View and Menu
        // are let go, LB still down holds nothing up and is no press, and a
        // fresh LB turns the page back.
        install(Menu::default());
        input_with_state(TOGGLE | PREV_PAGE, LB | VIEW | MENU, &[]);
        input_with_state(PREV_PAGE, LB, &[]);
        let s = take_state();
        assert!(s.menu.open && s.menu.opened_with.is_none(), "LB does not hold it up");
        assert_eq!(s.menu.look.tab, 0, "held from before: no page");
        install(s.menu);
        input_with_state(NEXT_PAGE, RB, &[]);
        input_with_state(0, 0, &[]);
        input_with_state(PREV_PAGE, LB, &[]);
        let s = take_state();
        assert_eq!(s.menu.look.tab, 0, "RB, then a fresh LB: there and back");
        // LB + RB + View to close it: LB and RB in the same poll turn no
        // page; one after the other, back where it was.
        install(s.menu);
        input_with_state(0, 0, &[]);
        input_with_state(PREV_PAGE | NEXT_PAGE, LB | RB, &[]);
        let s = take_state();
        assert_eq!(s.menu.look.tab, 0, "LB and RB together: no page");
        install(s.menu);
        input_with_state(0, 0, &[]);
        input_with_state(PREV_PAGE, LB, &[]);
        input_with_state(PREV_PAGE | NEXT_PAGE, LB | RB, &[]);
        let s = take_state();
        assert_eq!(s.menu.look.tab, 0, "LB, then RB: back where it was");
    }

    /// RB with the d-pad, in game: the title's (players reported it switches
    /// the character). The menu stays closed and the title gets the poll.
    #[test]
    fn rb_with_the_d_pad_in_game_is_the_titles() {
        let _one = super::super::test_menu_lock();
        const RB: u32 = 0x800;
        install(Menu::default());
        for (held, dpad) in [(RIGHT, 0x200), (LEFT, 0x100)] {
            assert!(!input_with_state(NEXT_PAGE | held, RB | dpad, &[]), "the title gets it");
            assert!(!input_with_state(0, 0, &[]));
        }
        let s = take_state();
        assert!(!s.menu.open, "no menu");
    }
}
