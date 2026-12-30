//! What lies over the picture (`docs/PC_RENDER.md`, "Panels"): Mandy's settings menu (F1: [`f1`]), how the game runs (F3: [`f3`]), the trainer (F4:
//! [`trainer`]) and words for the player. The first three are the usual engine's own (`leonida-native-menu`), and their keys are those of the player's `controls.ini`.
//!
//! A thread of its own has them. It paints a panel anew when something on it has changed. The renderer asks with every picture what lies over it: a look
//! at one number as long as nothing does.
mod f1;
mod f3;
mod figures;
mod leave;
mod load;
mod mods;
mod notice;
mod page;
mod paint;
mod pc;
pub(crate) mod session;
mod specs;
mod trainer;
pub(crate) mod waiting;

pub(crate) use pc::{on_mac, on_wine, windows_build};

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use leonida_native_input::Asked;
use leonida_native_menu::shade;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{WM_INPUTLANGCHANGE, WM_KEYDOWN, WM_KEYUP, WM_SETFOCUS, WM_SYSKEYDOWN, WM_SYSKEYUP};

use crate::{screenshot, settings, system};
use notice::Notices;
pub(crate) use notice::{brief, holds, lasting as lasting_notice, show as notice};
use page::Page;

/// A panel as it lies over a picture.
pub(crate) struct Pane {
    /// Its upper left corner in the picture.
    pub(crate) at: [u32; 2],
    pub(crate) size: [u32; 2],
    /// Row by row: blue in the lowest byte, green, red, and how much it covers. The colours are multiplied by that. One alone is all of the panel.
    /// Shared by the panels that show the same picture elsewhere: the renderer sends it to the card once.
    pub(crate) texels: Arc<Vec<u32>>,
    /// How solid all of it is, 1: as it was painted.
    pub(crate) solid: f32,
}

impl Pane {
    fn new(at: [u32; 2], size: [u32; 2], texels: Vec<u32>) -> Pane {
        Pane { at, size, texels: Arc::new(texels), solid: 1.0 }
    }
}

impl From<leonida_native_menu::Painted> for Pane {
    fn from(of: leonida_native_menu::Painted) -> Pane {
        Pane::new(of.at, of.size, of.texels)
    }
}

/// The size of the pictures the panels lie over: width, height.
static PICTURE: AtomicU64 = AtomicU64::new(0);
/// Something lies over them.
static ANY: AtomicBool = AtomicBool::new(false);
static PANES: Mutex<Vec<Arc<Pane>>> = Mutex::new(Vec::new());
static THREAD: OnceLock<Sender<Changed>> = OnceLock::new();

/// What the thread hears of.
enum Changed {
    /// There is something to look at: words, or the picture has another size.
    Look,
    /// The counter shows its next size.
    Figures,
    /// For the settings menu.
    Menu(f1::Heard),
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

fn say(what: Changed) {
    if let Some(thread) = THREAD.get() {
        let _ = thread.send(what);
    }
}

/// Something that a panel shows was turned on or off elsewhere.
pub(crate) fn changed() {
    tell();
}

fn tell() {
    say(Changed::Look);
}

/// Begins the thread that has the panels, with the player's files in `folder`. Without it there are none, and the game runs as well.
pub fn install(folder: &Path) {
    // (Here: what the files say of the keys and the pads counts before the game asks for its first.)
    trainer::install();
    mods::install();
    let menu = f1::Side::new(folder);
    let figures = f3::Shown::begin(menu.kept("fps_panel"));
    let panels =
        Panels { menu, figures, trainer: trainer::Shown::default(), mods: mods::Shown::default(), leave: leave::Shown::default(), notices: Notices::default(), painted: Default::default(), picture: [0; 2], failed: false };
    let (say, heard) = channel();
    match std::thread::Builder::new().name("pc-panels".into()).spawn(move || panels.run(&heard)) {
        Ok(_) => _ = THREAD.set(say),
        Err(e) => tracing::warn!("panels: there are none: {e}"),
    }
    tell();
}

/// What this PC is, in a line for the log.
pub(crate) fn pc() -> String {
    let mut memory = windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX { dwLength: 64, ..Default::default() };
    // SAFETY: a structure of the size it says.
    unsafe { windows_sys::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut memory) };
    let gib = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    let windows = windows_build().map_or("?".into(), |build| build.to_string());
    let (all, free, kept) = (gib(memory.ullTotalPhys), gib(memory.ullAvailPhys), gib(memory.ullTotalPageFile));
    format!("{}; {all:.1} GiB of memory, {free:.1} free, {kept:.1} with the page file; Windows build {windows}", specs::line())
}

/// Whether pads, keys and the mouse are a panel's own: while the settings menu is open.
pub fn open() -> bool {
    f1::is_open() || leave::takes_all()
}

/// Whether the game gets none of them: that, or a line of a session's chat is typed over the game.
pub fn takes_all() -> bool {
    open() || leonida_native_online::typing_over_game()
}

/// Does what the player asked with a pad.
pub(crate) fn asked(what: Asked) {
    match what {
        Asked::Menu => say(Changed::Menu(f1::Heard::Turn)),
        Asked::Figures => say(Changed::Figures),
        Asked::FirstPerson => settings::change_first_person(),
        Asked::Screenshot => screenshot::take(),
        Asked::Keep(line, value) => say(Changed::Menu(f1::Heard::KeepLine(line, value))),
        Asked::Trainer(_) => tracing::debug!("panels: {what:?} was asked for, which is not here"),
    }
}

/// An option was changed elsewhere (a key switches the view): the menu knows it from now on, and the player's file has it. False: there is no menu.
pub(crate) fn keep(key: &'static str, value: &'static str) -> bool {
    THREAD.get().is_some_and(|thread| thread.send(Changed::Menu(f1::Heard::Keep(key, value))).is_ok())
}

/// What lies over a picture of this size.
pub(crate) fn over(size: [u32; 2]) -> Vec<Arc<Pane>> {
    leonida_native_usual::mods::tick();
    let picture = u64::from(size[0]) << 32 | u64::from(size[1]);
    if PICTURE.load(Relaxed) != picture {
        PICTURE.store(picture, Relaxed);
        tell();
    }
    let own = if ANY.load(Acquire) { lock(&PANES).clone() } else { Vec::new() };
    // What a session shows of its players moves with every picture. It lies under the panels, but for the shade of the settings menu.
    let of_a_session = session::over(size);
    if of_a_session.is_empty() {
        return own;
    }
    if open() { own.into_iter().chain(of_a_session).collect() } else { of_a_session.into_iter().chain(own).collect() }
}

/// Whether the settings menu is open.
pub(crate) fn menu_is_open() -> bool {
    f1::is_open()
}

/// What a run of `crate::tune` came to: the menu opens with it.
pub(crate) fn measured(levers: Vec<leonida_game::tune::Lever>, end: Result<leonida_game::tune::Verdict, leonida_game::tune::Stop>) {
    say(Changed::Menu(f1::Heard::Measured(levers, end)));
}

fn picture() -> [u32; 2] {
    let packed = PICTURE.load(Relaxed);
    [(packed >> 32) as u32, packed as u32]
}

/// A message for the game's window. True: it was for a panel, and Windows has nothing more to do with it.
pub(crate) fn message(message: u32, wparam: usize, lparam: isize) -> bool {
    const F4: usize = 0x73;
    const STILL_DOWN: isize = 1 << 30;
    const ALT: isize = 1 << 29;
    let down = matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN);
    if THREAD.get().is_none() || !down && !matches!(message, WM_KEYUP | WM_SYSKEYUP) {
        return false;
    }
    // (With Alt it closes the window, which is Windows' affair.)
    if wparam == F4 && lparam & ALT != 0 {
        return false;
    }
    let first = lparam & STILL_DOWN == 0;
    // (The question looks at the keys itself.)
    if leave::takes_all() {
        return down;
    }
    // (A session's keys: the chat's begins a line, what follows is typed. Looked at right now, so that the game never gets the first.)
    let sessions = first && session::hears_key() || leonida_native_online::typing_over_game() || leonida_native_online::typing();
    // (While a key is waited for, any may be it.)
    if f1::waits_for_key() {
        f1::key_to_bind(wparam as u8, down, first);
        return down;
    }
    let own = f1::own_key(wparam).filter(|own| !sessions || *own == f1::OwnKey::Menu);
    if own.is_none() && sessions {
        return down;
    }
    if own.is_none() && screenshot::is_key(wparam) {
        if down && first {
            screenshot::take();
        }
        return down;
    }
    match own {
        Some(own) => {
            if down && first {
                match own {
                    f1::OwnKey::Menu => say(Changed::Menu(f1::Heard::Turn)),
                    f1::OwnKey::Figures => say(Changed::Figures),
                    f1::OwnKey::FirstPerson => settings::change_first_person(),
                }
            }
            true
        }
        // (All keys are the menu's while it is open. Of those let go the game's input hears all the same: it may have seen them go down.)
        None => open() && down && f1::key(wparam as u8, first),
    }
}

/// Words the player's input method has finished: no panel takes text.
pub(crate) fn typed(_text: String) {}

/// The layout of the keyboard for the thread that asks (`HKL`): the window's, on its own thread.
fn keyboard_here() -> isize {
    // SAFETY: a plain question about this thread.
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout(0) as isize }
}

/// The layout a message to the window says its keyboard has. (At the focus it is asked for: it may have changed elsewhere.)
fn layout_told(message: u32, lparam: isize) -> Option<isize> {
    match message {
        WM_INPUTLANGCHANGE => Some(lparam),
        WM_SETFOCUS => Some(keyboard_here()),
        _ => None,
    }
}

/// A message to the window that may tell of another keyboard: the ready-made keys then have their places on that one.
pub(crate) fn keyboard(message: u32, lparam: isize) {
    if let Some(layout) = layout_told(message, lparam) {
        say(Changed::Menu(f1::Heard::Keyboard(layout)));
    }
}

/// The mouse over the game's window.
pub(crate) fn pointer(window: HWND, message: u32, wparam: usize, lparam: isize) {
    if leave::takes_all() {
        leave::pointer(window, message, wparam, lparam);
    } else if open() {
        f1::pointer(window, message, wparam, lparam);
    }
}

/// The panels by how they lie over one another, the lowest first.
#[derive(Clone, Copy)]
enum Over {
    /// What the Lua mods draw.
    Mods,
    /// The shade over the game behind the menu.
    Shade,
    Figures,
    Trainer,
    Notice,
    Menu,
    /// What is asked before the game is left.
    Leave,
}

/// What the thread has.
struct Panels {
    menu: f1::Side,
    figures: f3::Shown,
    trainer: trainer::Shown,
    mods: mods::Shown,
    leave: leave::Shown,
    notices: Notices,
    /// The panels as they were painted last ([`Over`]).
    painted: [Option<Arc<Pane>>; 7],
    /// The size of the picture they were painted for.
    picture: [u32; 2],
    failed: bool,
}

impl Panels {
    /// How long it sleeps while nothing is due, and while a menu is open, when it looks at the pads or at the trainer's pictures.
    const REST: Duration = Duration::from_millis(50);
    const PADS: Duration = Duration::from_millis(8);

    fn run(mut self, heard: &Receiver<Changed>) {
        loop {
            let next = self.figures.due().into_iter().chain(self.notices.until()).min();
            let often = self.menu.is_open() || self.trainer.is_open() || mods::draw() || leave::takes_all() || session::polls();
            let rest = if often { Self::PADS } else { Self::REST };
            let wait = next.map_or(rest, |next| next.saturating_duration_since(Instant::now()).min(rest));
            match heard.recv_timeout(wait) {
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
                Ok(first) => {
                    // (Of many moves of the mouse the menu is painted once.)
                    for what in std::iter::once(first).chain(heard.try_iter()) {
                        self.hears(what);
                    }
                }
            }
            self.turn(Instant::now());
        }
    }

    fn hears(&mut self, what: Changed) {
        match what {
            Changed::Look => {}
            Changed::Figures => {
                let kept = self.figures.next();
                if let Some(value) = kept {
                    self.menu.keep_own("fps_panel", value);
                }
            }
            Changed::Menu(what) => self.menu.hears(what),
        }
    }

    fn put(&mut self, at: Over, pane: Option<Pane>) {
        self.painted[at as usize] = pane.map(Arc::new);
    }

    fn turn(&mut self, now: Instant) {
        session::look();
        self.menu.turn();
        self.menu.pads(now);
        if !self.menu.is_open() {
            leave::poll(now);
        }
        let picture = picture();
        let another = std::mem::replace(&mut self.picture, picture) != picture;
        // (Without a picture nobody would see it: it waits.)
        if picture[0] == 0 {
            return;
        }
        leonida_native_menu::shown_at(system::window::inside());
        let mut any = false;
        let numbers = self.figures.look(now, another, self.menu.is_open());
        if let Some(pane) = self.figures.paint(self.menu.painter(), picture) {
            self.put(Over::Figures, pane);
            any = true;
        }
        self.mods.screenshots();
        if let Some(pane) = self.mods.paint(picture) {
            self.put(Over::Mods, pane);
            any = true;
        }
        if let Some(pane) = self.trainer.paint(picture) {
            self.put(Over::Trainer, pane);
            any = true;
        }
        if self.notices.turn(now) || another {
            let pane = self.notices.page().and_then(|page| self.paint(&page));
            self.put(Over::Notice, pane);
            any = true;
        }
        if let Some(menu) = self.menu.paint(picture, another || numbers, self.figures.live()) {
            let (pane, see) = menu.unzip();
            self.put(Over::Shade, see.map(|see| Pane::new([0; 2], picture, vec![shade(see)])));
            self.put(Over::Menu, pane);
            any = true;
        }
        if let Some(pane) = self.leave.paint(picture) {
            self.put(Over::Leave, pane);
            any = true;
        }
        if any {
            let panes: Vec<_> = self.painted.iter().flatten().cloned().collect();
            let any = !panes.is_empty();
            *lock(&PANES) = panes;
            ANY.store(any, Release);
        }
    }

    /// Words for the picture as it is: in the middle, near the lower edge.
    fn paint(&mut self, page: &Page) -> Option<Pane> {
        let [width, height] = self.picture.map(|n| n as f32);
        // Text is a little over a sixtieth of the picture high, and smaller where the panel would not fit.
        let em = (height / 64.0).min(0.94 * width / page.size[0]).min(0.94 * height / page.size[1]).max(6.0);
        match paint::paint(page, em) {
            Ok((size, texels)) => {
                let free = [0, 1].map(|i| self.picture[i].saturating_sub(size[i]));
                Some(Pane::new([free[0] / 2, free[1].saturating_sub(4 * em.round() as u32)], size, texels))
            }
            Err(why) => {
                if !std::mem::replace(&mut self.failed, true) {
                    tracing::warn!("panels: {why}");
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_taken_from_the_game_without_panels() {
        // (No thread has them here.)
        assert!([0x70, 0x71, 0x72, 0x78, 0x79].iter().all(|&key| !message(WM_KEYDOWN, key, 0)) && !open());
        asked(Asked::Menu);
        assert!(!open() && !keep("first_person", "on"));
    }
}
