//! The settings menu (F1): keys, pads and the mouse on their way to it, and what it asks of this engine ([`Native`]).
//!
//! The window's thread only passes on what it hears; the panels' thread has the menu ([`Side`]), changes the settings and writes the player's files.
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::time::{Duration, Instant};

use leonida_native_input::pad::{A, B, DOWN, LEFT, LEFT_SHOULDER, PadState, RIGHT, RIGHT_SHOULDER, UP, X, Y};
use leonida_native_input::pad_bindings::{self, Action, Combo};
use leonida_native_input::{dualsense, mnk, vibration};
use leonida_native_menu::does::Pad;
use leonida_native_menu::shown::{Layout, Live};
use leonida_native_menu::{Act, Engine, Functions, Measuring, Menu, Mouse, Painter, hud::Limit, trainer};
use leonida_native_online::page::{self, Answer, Moved, Press};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{Changed, Pane, lock, picture, say};
use crate::{render, rows, settings, system};

static OPEN: AtomicBool = AtomicBool::new(false);
/// A key is waited for.
static WAITS: AtomicBool = AtomicBool::new(false);
/// Since when.
static SINCE: Mutex<Option<Instant>> = Mutex::new(None);
/// The program's own keys, a byte each: first person, the trainer, the menu, the figures.
static KEYS: AtomicU32 = AtomicU32::new(0);
/// Where the mouse is over the picture: a wheel's message has another place.
static AT: Mutex<[f32; 2]> = Mutex::new([0.0; 2]);

pub(super) fn is_open() -> bool {
    OPEN.load(Acquire)
}

pub(super) fn waits_for_key() -> bool {
    WAITS.load(Acquire)
}

/// What the menu hears of.
pub(super) enum Heard {
    /// It opens or closes.
    Turn,
    Press(Act),
    /// A key while one is waited for.
    Key(u8),
    Mouse(Mouse, [f32; 2]),
    /// An option was changed elsewhere.
    Keep(&'static str, &'static str),
    /// So was a line of the keys' file.
    KeepLine(&'static str, String),
    /// The settings were measured in the game.
    Measured(Vec<leonida_game::tune::Lever>, Result<leonida_game::tune::Verdict, leonida_game::tune::Stop>),
    /// The keyboard has this layout of Windows' (`HKL`), another one than before or not.
    Keyboard(isize),
}

fn hear(what: Heard) {
    say(Changed::Menu(what));
}

/// The keys of the program itself that do something here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum OwnKey {
    Menu,
    Figures,
    FirstPerson,
}

pub(super) fn own_key(vk: usize) -> Option<OwnKey> {
    let [first_person, _trainer, menu, figures] = KEYS.load(Relaxed).to_le_bytes();
    let is = |key: u8| key != 0 && usize::from(key) == vk;
    match () {
        () if is(menu) => Some(OwnKey::Menu),
        () if is(figures) => Some(OwnKey::Figures),
        () if is(first_person) => Some(OwnKey::FirstPerson),
        () => None,
    }
}

/// The keys of the menu, and whether each goes on while it is held.
const PRESSES: [(u8, Act, bool); 13] = [
    (0x26, Act::Up, true),
    (0x28, Act::Down, true),
    (0x25, Act::Left, true),
    (0x27, Act::Right, true),
    (0x0D, Act::Confirm, false),
    (0x1B, Act::Back, false),
    (0x09, Act::NextPage, false),
    (0x21, Act::PrevPage, false),
    (0x22, Act::NextPage, false),
    (b'Q', Act::PrevPage, false),
    (b'E', Act::NextPage, false),
    (0x20, Act::Reset, false),
    (b'F', Act::ResetPage, false),
];

/// A key went down while the menu is open (`first`: it was up before). It is the menu's, whatever it does.
pub(super) fn key(vk: u8, first: bool) -> bool {
    if let Some(&(_, act, goes_on)) = PRESSES.iter().find(|(key, ..)| *key == vk)
        && (first || goes_on)
    {
        hear(Heard::Press(act));
    }
    true
}

/// A key went down or up while one is waited for. Shift, Ctrl and Alt count when they are let go: held, they may begin Alt+Tab.
pub(super) fn key_to_bind(vk: u8, down: bool, first: bool) {
    let modifier = matches!(vk, 0x10..=0x12);
    // AltGr is a Ctrl with the right Alt: the Alt is the key, and its Ctrl, let go first, is none.
    // SAFETY: a plain question about this thread's keys.
    let alt_gr = vk == 0x11 && unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0xA5) } < 0;
    if modifier != down && (first || !down) && !alt_gr {
        hear(Heard::Key(vk));
    }
}

/// The button of the mouse that a message presses, as the key that is waited for `since` so long. The second press of a double click on the row that asked
/// for the key is none.
fn button_to_bind(message: u32, wparam: usize, since: Duration) -> Option<u8> {
    const DOUBLE_CLICK: Duration = Duration::from_millis(500);
    const LEFT: u8 = 1;
    const RIGHT: u8 = 2;
    const MIDDLE: u8 = 4;
    const SIDES: [u8; 2] = [5, 6];
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => (since > DOUBLE_CLICK).then_some(LEFT),
        WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => Some(RIGHT),
        WM_MBUTTONDOWN => Some(MIDDLE),
        WM_XBUTTONDOWN => Some(SIDES[usize::from((wparam >> 16) as u16 == 2)]),
        _ => None,
    }
}

/// The mouse over the window, whose picture is as large as the window inside.
pub(super) fn pointer(window: HWND, message: u32, wparam: usize, lparam: isize) {
    const LEFT_DOWN: usize = 1;
    if matches!(message, WM_MOUSEMOVE | WM_LBUTTONDOWN) {
        *lock(&AT) = place(window, lparam);
    }
    let at = *lock(&AT);
    if waits_for_key() && matches!(message, WM_LBUTTONDOWN..=WM_MBUTTONDBLCLK | WM_XBUTTONDOWN..=WM_XBUTTONDBLCLK) {
        let since = lock(&SINCE).map_or(Duration::MAX, |at| at.elapsed());
        if let Some(vk) = button_to_bind(message, wparam, since) {
            hear(Heard::Key(vk));
        }
        return;
    }
    match message {
        WM_MOUSEMOVE => hear(Heard::Mouse(Mouse::Move(wparam & LEFT_DOWN != 0), at)),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => hear(Heard::Mouse(Mouse::Click, at)),
        WM_MOUSEWHEEL => {
            let notches = i32::from((wparam >> 16) as i16) / WHEEL_DELTA as i32;
            hear(Heard::Mouse(Mouse::Wheel(notches.clamp(-5, 5)), at));
        }
        _ => {}
    }
}

/// Where a message of the mouse's is in the picture.
pub(super) fn place(window: HWND, lparam: isize) -> [f32; 2] {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: a plain question about the engine's window.
    unsafe { GetClientRect(window, &mut r) };
    let [w, h] = picture().map(|n| n as f32);
    let (x, y) = (f32::from(lparam as i16), f32::from((lparam >> 16) as i16));
    [x * w / r.right.max(1) as f32, y * h / r.bottom.max(1) as f32]
}

/// How large the player wants the menu.
pub(super) fn times() -> f32 {
    f32::from_bits(SIZE.load(Relaxed))
}

/// The buttons of a pad for the menu.
const BUTTONS: [(u32, Act); 10] = [
    (UP, Act::Up),
    (DOWN, Act::Down),
    (LEFT, Act::Left),
    (RIGHT, Act::Right),
    (A, Act::Confirm),
    (B, Act::Back),
    (LEFT_SHOULDER, Act::PrevPage),
    (RIGHT_SHOULDER, Act::NextPage),
    (X, Act::Reset),
    (Y, Act::ResetPage),
];
const WAYS: u32 = UP | DOWN | LEFT | RIGHT;

/// What a pad holds for the menu: its buttons, with the left stick as the cross.
pub(super) fn held(pad: &PadState) -> u32 {
    let stick = [(pad.left_y > 0.5, UP), (pad.left_y < -0.5, DOWN), (pad.left_x < -0.5, LEFT), (pad.left_x > 0.5, RIGHT)];
    stick.iter().filter(|(on, _)| *on).fold(pad.buttons, |all, (_, way)| all | way)
}

/// The presses of a pad from what it holds: each button once, a way again and again while it is held.
#[derive(Default)]
struct Pads {
    before: u32,
    again: Option<(u32, Instant)>,
}

impl Pads {
    const AFTER: Duration = Duration::from_millis(350);
    const EVERY: Duration = Duration::from_millis(90);

    fn step(&mut self, held: u32, now: Instant) -> Vec<Act> {
        let mut new = held & !std::mem::replace(&mut self.before, held);
        match self.again {
            _ if new & WAYS != 0 => self.again = Some((new & WAYS & (new & WAYS).wrapping_neg(), now + Self::AFTER)),
            Some((way, _)) if held & way == 0 => self.again = None,
            Some((way, at)) if now >= at => {
                new |= way;
                self.again = Some((way, now + Self::EVERY));
            }
            _ => {}
        }
        // (Both shoulders at once, for the combination that closes the menu, turn no page.)
        if new & (LEFT_SHOULDER | RIGHT_SHOULDER) == LEFT_SHOULDER | RIGHT_SHOULDER {
            new &= !(LEFT_SHOULDER | RIGHT_SHOULDER);
        }
        BUTTONS.iter().filter(|(button, _)| new & button != 0).map(|(_, act)| *act).collect()
    }
}

/// The menu as the panels' thread has it.
pub(super) struct Side {
    menu: Menu,
    painter: Painter,
    /// The menu as it was painted last: where, and where its parts are in it.
    laid: Option<([u32; 2], Layout)>,
    pads: Pads,
    /// It is to be painted anew.
    changed: bool,
    /// When the page of a session was last looked at ([`Side::follows`]).
    looked: Option<Instant>,
}

/// A press as the page of a session has it; none for one that turns the menu's pages.
fn press(act: Act) -> Option<Press> {
    Some(match act {
        Act::Up => Press::Up,
        Act::Down => Press::Down,
        Act::Left => Press::Left,
        Act::Right => Press::Right,
        Act::Confirm => Press::Confirm,
        Act::Back => Press::Back,
        Act::Reset => Press::Reset,
        Act::ResetPage => Press::ResetPage,
        Act::PrevPage | Act::NextPage => return None,
    })
}

impl Side {
    pub(super) fn new(folder: &Path) -> Side {
        let controls = leonida_native_input::controls_path().unwrap_or_else(|| folder.join("controls.ini"));
        let mut menu = Menu::new(folder, controls, Box::new(Native));
        // (There is no window yet to tell of its keyboard: this thread has the player's.)
        menu.has_keyboard(super::keyboard_here());
        Side { menu, painter: Painter::default(), laid: None, pads: Pads::default(), changed: false, looked: None }
    }

    /// Whether the page of a session is the one shown.
    fn on_a_session(&self) -> bool {
        page::is_in(&self.menu.view(Live::default(), None))
    }

    /// A press, which is the page's of a session while that is shown.
    fn act(&mut self, act: Act) {
        let own = press(act).filter(|_| self.on_a_session());
        match own {
            _ if leonida_native_online::typing() => {}
            Some(own) => {
                if page::press(own) == Answer::Out {
                    self.close();
                }
            }
            None => self.menu.act(act),
        }
    }

    fn opens(&mut self) {
        self.menu.open();
        page::opened();
        // (What is held now, for the combination that opened it, is no press.)
        self.pads = Pads { before: held(&leonida_native_input::pads_now()), again: None };
    }

    fn close(&mut self) {
        self.menu.close();
        page::closed();
    }

    /// The page of a session changes by itself: who comes and goes, what is typed, how far the others are. Whether it is to be painted anew.
    fn follows(&mut self, now: Instant) -> bool {
        const EVERY: Duration = Duration::from_millis(500);
        let due = self.looked.is_none_or(|at| now >= at + EVERY);
        if !self.menu.is_open() || !due && !page::has_news() {
            return false;
        }
        self.looked = Some(now);
        self.on_a_session() && (page::changed() || due)
    }

    pub(super) fn is_open(&self) -> bool {
        self.menu.is_open()
    }

    pub(super) fn painter(&mut self) -> &mut Painter {
        &mut self.painter
    }

    /// A value of the menu's own file that has no row.
    pub(super) fn kept(&self, key: &str) -> Option<&str> {
        self.menu.kept(key)
    }

    pub(super) fn keep_own(&mut self, key: &str, value: Option<&str>) {
        self.menu.keep(key, value);
    }

    pub(super) fn hears(&mut self, what: Heard) {
        match what {
            Heard::Turn if self.menu.is_open() => self.close(),
            Heard::Turn => self.opens(),
            Heard::Measured(levers, end) => {
                if !self.menu.is_open() {
                    self.opens();
                }
                self.menu.measured(&levers, &end);
            }
            Heard::Keep(key, value) => self.menu.choose(key, value),
            Heard::KeepLine(line, value) => self.menu.choose_line(line, &value),
            Heard::Keyboard(layout) => self.menu.has_keyboard(layout),
            _ if !self.menu.is_open() => return,
            Heard::Press(act) => {
                self.menu.from_pad(false);
                self.act(act);
            }
            Heard::Key(vk) => self.menu.key(vk),
            Heard::Mouse(what, at) => {
                let on_a_session = self.on_a_session();
                let Some(([x, y], laid)) = &self.laid else { return };
                let (x, y) = (at[0] - *x as f32, at[1] - *y as f32);
                let mut again = true;
                if on_a_session {
                    let moved = match what {
                        Mouse::Move(down) => Moved::To(down),
                        Mouse::Click => Moved::Click,
                        Mouse::Wheel(notches) => Moved::Wheel(notches),
                    };
                    match page::mouse(moved, laid, x, y) {
                        Answer::Taken => {}
                        Answer::Nothing => again = false,
                        Answer::Menus => _ = self.menu.mouse(what, laid, x, y),
                        Answer::Out => self.close(),
                    }
                } else {
                    again = self.menu.mouse(what, laid, x, y);
                }
                if !again {
                    return;
                }
            }
        }
        self.settled();
    }

    /// What came of a file the player was asked for.
    pub(super) fn turn(&mut self) {
        let mut anew = self.menu.turn();
        if self.menu.is_open() {
            // (C, Enter, the mouse's first button. What is held is looked at, as nobody tells of it.)
            let down = |vk: u8| trainer::poll::focused() && trainer::poll::down(vk);
            let pad = leonida_native_input::pads_now();
            anew |= self.menu.held(down(b'C') || pad.left_trigger > 0.5, down(0x0D) || pad.buttons & A != 0, down(0x01));
        }
        if anew {
            self.settled();
        }
    }

    /// The presses of the pads, which nobody else reads while the menu is open.
    pub(super) fn pads(&mut self, now: Instant) {
        if !self.menu.is_open() {
            return;
        }
        for act in self.pads.step(held(&leonida_native_input::pads_now()), now) {
            self.menu.from_pad(true);
            // (A button of a pad is no key: B leaves the control as it was, and nothing else answers.)
            if self.menu.waits_for_key() {
                if act == Act::Back {
                    self.menu.no_key();
                }
            } else {
                self.act(act);
            }
            self.settled();
        }
    }

    /// Whoever asks from elsewhere knows how it stands.
    fn settled(&mut self) {
        self.changed = true;
        OPEN.store(self.menu.is_open(), Release);
        let waits = self.menu.waits_for_key();
        if waits != waits_for_key() {
            *lock(&SINCE) = waits.then(Instant::now);
            WAITS.store(waits, Release);
            mnk::set_capturing_rebind(waits);
        }
    }

    /// The menu for a picture so large, if it is to be painted anew (`again`: it is in any case), with how much of the game shows around it, in percent;
    /// `Some(None)`: it is closed.
    pub(super) fn paint(&mut self, picture: [u32; 2], again: bool, (live, limit): (Live, Option<Limit>)) -> Option<Option<(Pane, u8)>> {
        let again = again | self.follows(Instant::now());
        if !std::mem::take(&mut self.changed) && !(again && self.menu.is_open()) {
            return None;
        }
        if !self.menu.is_open() {
            self.laid = None;
            self.painter.closed();
            return Some(None);
        }
        let mut view = self.menu.view(live, limit);
        if page::is_in(&view) {
            page::shown(&mut view);
        }
        let painted = self.painter.menu(&view, picture, times());
        self.laid = painted.as_ref().map(|p| (p.at, p.laid.clone()));
        Some(painted.map(|p| (p.into(), self.menu.seen_through())))
    }
}

/// How large the player wants the menu.
static SIZE: AtomicU32 = AtomicU32::new(0x3F80_0000);

/// This engine, as the menu asks for it.
struct Native;

impl Engine for Native {
    fn give(&self, key: &str, value: &str) -> Result<(), String> {
        settings::try_out(key, value)
    }

    fn own(&self, key: &str) -> Option<f64> {
        settings::own(key)
    }

    fn fixed(&self, key: &str) -> Option<(String, &'static str)> {
        settings::fixed(key)
    }

    fn row(&self, key: &str, value: &str) -> bool {
        rows::set(key, value)
    }

    fn not_here(&self, key: &str) -> Option<&'static str> {
        rows::not_here(key)
    }

    fn next_start(&self, variable: &str, value: &str) {
        crate::render::streamline::picked(variable, value);
    }

    fn pad(&self, what: Pad, value: &str) -> bool {
        let number = value.trim().parse::<f32>().ok();
        match what {
            Pad::Number(key) => dualsense::number_is(key, number),
            Pad::Word(key) => dualsense::say(key, value),
            Pad::Haptics => dualsense::set_haptics(value),
            Pad::Vibration => number.map(|part| vibration::set_strength(vibration::STRENGTH_KEY, 100.0 * part)).is_some(),
            Pad::Instead(key) => leonida_native_input::situations::press_instead(key, number),
            Pad::Extra(name) => {
                let Some(button) = pad_bindings::button_index(name) else { return false };
                pad_bindings::set(Combo { modifier: None, button }, pressed(number.unwrap_or(0.0) as usize));
                true
            }
        }
    }

    fn controls(&self, whole: &str) -> Result<(), String> {
        // (What the file says by itself counts for the two keys of a session: one the player asked for stays, whatever else it does.)
        let file = leonida_native_input::controls_path().unwrap_or_else(|| leonida_native_online::beside_settings("controls.ini"));
        let file = leonida_native_core::text::read(&file).unwrap_or_default();
        leonida_native_online::settings::keys(whole, &file);
        leonida_native_input::follow_controls(whole)
    }

    fn prompts(&self, value: &str) -> Result<(), String> {
        let mode = mnk::PromptMode::ALL.into_iter().find(|mode| mode.as_str() == value).unwrap_or_default();
        mnk::set_prompt_mode(mode).map(|_| ())
    }

    fn functions(&self, keys: Functions) {
        let keys = [keys.first_person, keys.trainer, keys.menu, keys.panel];
        KEYS.store(u32::from_le_bytes(keys), Relaxed);
        leonida_native_input::set_own_keys(&keys);
        trainer::input::set_toggle_key(keys[1]);
        leonida_native_online::settings::menu_key(keys[2]);
    }

    fn trainer(&self, on: bool) {
        trainer::set_trainer(on);
    }

    fn restart(&self, small: bool) {
        // (What this start was given as variables of the player's files is read there anew, and the console as the menu has it now.)
        let console = if small { "series-s" } else { "series-x" }.to_owned();
        system::again(vec![("LEONIDA_NATIVE_CONSOLE", console)], crate::start::said_by_the_files());
    }

    fn runs(&self, key: &str) -> Option<String> {
        match key {
            "upscaler" => render::xess::status(),
            // (Off it says so itself, which the row does already.)
            "frame_generation" | "frame_generator" => Some(render::generate::status()).filter(|_| settings::wanted(leonida_native_game::settings::Target::FrameGeneration).is_some_and(|n| n > 0.0)),
            "total_frame_rate" => render::frames::all_status(),
            "fsr_rr" => render::fsr::regeneration::status(),
            "path_tracing" => render::path_tracing::status(),
            "neural_rendering" => Some(render::neural::status()),
            "neural_level" => Some(render::neural::level_status()),
            key if key.starts_with("color_") => Some(render::filters_line()),
            _ => None,
        }
    }

    fn before(&self, on: bool) {
        render::show_before_filters(on);
    }

    fn size(&self, of: f32) {
        SIZE.store(of.to_bits(), Relaxed);
        trainer::knobs::MENU_SCALE.set(of);
    }

    fn large_card(&self) -> bool {
        // (A card of 8 GB has a little less, one of 10 has more than 9.)
        render::card_memory() > 9 << 30
    }

    fn screen(&self) -> Option<(u32, u32)> {
        system::window::first_screen().map(|[w, h]| (w, h))
    }

    fn has_dlss(&self) -> bool {
        render::has_dlss()
    }

    fn is_rx_9000(&self) -> bool {
        render::is_rx_9000()
    }

    fn keeps_the_sun_low(&self) -> bool {
        settings::keeps_the_sun_low()
    }

    fn small_console(&self) -> bool {
        system::model().ends_with('S')
    }

    fn on_mac(&self) -> bool {
        super::on_mac()
    }

    fn small_mac(&self) -> bool {
        render::limit::on_a_small_mac()
    }

    fn can_measure(&self) -> Option<Option<f64>> {
        crate::tune::can_begin()
    }

    fn measure(&self, run: Measuring) {
        crate::tune::begin(run);
    }
}

/// What a button presses that has the number `n` in the menu: the pad's buttons in the order of its lists; 0: what it does by itself.
fn pressed(n: usize) -> Action {
    use leonida_native_input::pad::{LEFT_STICK, MENU, RIGHT_STICK, VIEW};
    const TRIGGERS: [u32; 2] = [leonida_native_input::hotkeys::LT, leonida_native_input::hotkeys::RT];
    const ORDER: [u32; 16] =
        [A, B, X, Y, LEFT_SHOULDER, RIGHT_SHOULDER, TRIGGERS[0], TRIGGERS[1], LEFT_STICK, RIGHT_STICK, UP, DOWN, LEFT, RIGHT, MENU, VIEW];
    n.checked_sub(1).and_then(|i| ORDER.get(i)).map_or(Action::Title, |&button| Action::Pad(button))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Streamline picked in F1 gets another try, however often it ended early.
    #[test]
    fn streamline_picked_here_is_tried_again() {
        let counted = crate::render::streamline::tests::Counted::new(2, 2);
        Native.next_start("LEONIDA_NATIVE_FG_BACKEND", "streamline");
        assert_eq!(counted.kept(), (0, 0));
    }

    /// The window is told of another layout of its keyboard, and asks for it as it gets the focus.
    #[test]
    fn the_window_says_which_keyboard_it_has() {
        assert_eq!(super::super::layout_told(WM_INPUTLANGCHANGE, 0x0409_0409), Some(0x0409_0409));
        assert_eq!(super::super::layout_told(WM_SETFOCUS, 7), Some(super::super::keyboard_here()));
        assert_eq!([WM_KILLFOCUS, WM_KEYDOWN, WM_INPUTLANGCHANGEREQUEST].map(|m| super::super::layout_told(m, 7)), [None; 3]);
    }

    /// Either click is a key while one is waited for, like the other buttons, but for the second press of a double click on the row that asked for it.
    #[test]
    fn a_button_of_the_mouse_is_a_key_while_one_is_waited_for() {
        let long = Duration::from_secs(2);
        let x = |button: usize| button << 16;
        for (message, wparam, vk) in [(WM_LBUTTONDOWN, 1, 1), (WM_RBUTTONDOWN, 2, 2), (WM_RBUTTONDBLCLK, 2, 2), (WM_MBUTTONDOWN, 0, 4), (WM_XBUTTONDOWN, x(1), 5), (WM_XBUTTONDOWN, x(2), 6)] {
            assert_eq!(button_to_bind(message, wparam, long), Some(vk), "{message:#x}");
        }
        for message in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK] {
            assert_eq!(button_to_bind(message, 1, Duration::from_millis(150)), None, "{message:#x}");
        }
        assert_eq!(button_to_bind(WM_RBUTTONDOWN, 2, Duration::ZERO), Some(2));
        for message in [WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_LBUTTONUP, WM_RBUTTONUP] {
            assert_eq!(button_to_bind(message, 0, long), None, "{message:#x}");
        }
    }

    #[test]
    fn a_way_goes_on_while_it_is_held_and_a_button_does_not() {
        let (mut pads, t) = (Pads::default(), Instant::now());
        let ms = |n: u64| t + Duration::from_millis(n);
        assert_eq!(pads.step(DOWN | A, t), [Act::Down, Act::Confirm]);
        assert!(pads.step(DOWN | A, ms(300)).is_empty());
        assert_eq!(pads.step(DOWN | A, ms(360)), [Act::Down]);
        assert!(pads.step(DOWN | A, ms(400)).is_empty());
        assert_eq!(pads.step(DOWN, ms(460)), [Act::Down]);
        assert!(pads.step(0, ms(470)).is_empty() && pads.step(0, ms(900)).is_empty());
        // The combination that closes the menu turns no page on its way.
        assert!(pads.step(LEFT_SHOULDER | RIGHT_SHOULDER, ms(1000)).is_empty());
        assert_eq!(pads.step(RIGHT_SHOULDER, ms(1010)), []);
        let stick = PadState { left_y: -0.9, ..PadState::default() };
        assert_eq!(held(&stick), DOWN);
    }

    #[test]
    fn an_edges_button_presses_the_one_the_menu_names() {
        assert_eq!([0, 1, 5, 11, 16, 17].map(pressed), [Action::Title, Action::Pad(A), Action::Pad(LEFT_SHOULDER), Action::Pad(UP), Action::Pad(leonida_native_input::pad::VIEW), Action::Title]);
    }

    /// Every row that is not grey has an effect here: this engine knows each setting it is, takes each of its values, and knows each option of the pads and
    /// each row by its name.
    #[test]
    fn every_live_row_is_taken_by_this_engine() {
        for (key, value) in leonida_native_menu::does::every_word() {
            match key {
                leonida_native_menu::does::Goes::Setting(key) => {
                    assert!(settings::knows(key, value), "{key} = {value}");
                    assert!(!settings::nobody_hears(key), "{key}: nothing here hears of it");
                }
                leonida_native_menu::does::Goes::Row(key) => assert!(matches!(rows::about(key).map(|r| r.does), Some(rows::Does::Now(values)) if values.contains(&value)), "{key} = {value}"),
                leonida_native_menu::does::Goes::Pad(Pad::Word(key)) => assert!(dualsense::knows(key, value), "{key} = {value}"),
                leonida_native_menu::does::Goes::Pad(Pad::Number(key)) => assert!(dualsense::is(key) && (value.is_empty() || value.parse::<f32>().is_ok()), "{key} = {value}"),
                leonida_native_menu::does::Goes::Pad(Pad::Extra(name)) => assert!(pad_bindings::button_index(name).is_some(), "{name}"),
                leonida_native_menu::does::Goes::Pad(Pad::Instead(key)) => {
                    assert!(leonida_native_input::situations::is(key) && value.parse::<u8>().is_ok_and(|n| (1..=16).contains(&n)), "{key} = {value}");
                }
                leonida_native_menu::does::Goes::Pad(Pad::Vibration) => assert!(value.parse::<f32>().is_ok(), "{value}"),
                leonida_native_menu::does::Goes::Pad(Pad::Haptics) => assert!(matches!(value, "auto" | "0" | "1"), "{value}"),
            }
        }
    }
}
