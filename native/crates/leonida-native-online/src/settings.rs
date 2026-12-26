//! F1's page of a session, and the keys that are typed for one: the usual engine's source (`settings/online.rs` there), with as much of that engine's menu
//! around it as it asks for. [`page`] is what the menu of this engine shows of it and tells it.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

pub mod page;

include!(concat!(env!("OUT_DIR"), "/page_mod.rs"));
include!(concat!(env!("OUT_DIR"), "/file.rs"));
include!(concat!(env!("OUT_DIR"), "/cards.rs"));

pub(crate) use menu::trainer_key_text;
pub(crate) use online::{chat_key, draft};
/// The session as the page's rows would, for a test without a keyboard (`LEONIDA_GAME_ACTIONS_RUN`).
pub use online::asked as online_asked;

/// The menu around the page, as its source knows it.
pub(crate) mod menu {
    use std::time::{Duration, Instant};

    use crate::modules::gameinput::mouse;

    include!(concat!(env!("OUT_DIR"), "/f1.rs"));

    pub(crate) struct Menu {
        /// What the foot of the menu says.
        pub(crate) note: Option<String>,
        /// The keys that ended a line, which the game has again once they are let go.
        pub(crate) swallow: Option<Swallow>,
        pub(crate) look: super::look::Place,
    }
}

pub(crate) mod look {
    use super::State;

    /// Where the cursor is. There is one page here, the first.
    pub(crate) struct Place {
        pub(crate) tab: usize,
        pub(crate) row: Vec<usize>,
        pub(crate) hover: Option<leonida_menu::settings::Spot>,
        pub(crate) choosing: Option<usize>,
        pub(in crate::settings) online: super::online::Place,
    }

    pub(crate) struct Tab {
        pub(crate) name: &'static str,
    }

    pub(crate) fn tabs(_: &State) -> Vec<Tab> {
        vec![Tab { name: super::online::TAB }]
    }
}

pub(crate) struct State {
    pub(crate) path: PathBuf,
    pub(crate) menu: menu::Menu,
    own: page::Own,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

pub(crate) fn state() -> MutexGuard<'static, Option<State>> {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.get_or_insert_with(|| State {
        path: crate::settings_file().to_owned(),
        menu: menu::Menu { note: None, swallow: None, look: look::Place { tab: 0, row: vec![0], hover: None, choosing: None, online: Default::default() } },
        own: page::Own::default(),
    });
    state
}

pub(crate) fn menu_open() -> bool {
    crate::host().is_some_and(|host| (host.menu_open)())
}

pub(crate) fn keyboard_taken() -> bool {
    menu_open() || online::chatting()
}

/// Commands of tests, which are for the usual engine's settings.
pub fn set_by_words(_key: &str, _value: &str) -> Result<String, String> {
    Err("not with this engine".into())
}

/// The player's keys, as they stand and as their file has them, and the one that opens F1.
pub fn keys(whole: &str, file: &str) {
    crate::keys::follow(whole, file);
}

pub fn menu_key(vk: u8) {
    crate::keys::has_menu_key(vk);
}

// ---- The keys -----------------------------------------------------------------------------------------------------------------------------

/// A text is typed on a row of the page.
static TYPES: AtomicBool = AtomicBool::new(false);
/// The page has something new to show since [`page::changed`] was asked last.
static CHANGED: AtomicBool = AtomicBool::new(false);
/// The keys that ended a line are still down.
static SWALLOWS: AtomicBool = AtomicBool::new(false);

/// Whether a text is typed on F1's page: every key is its own then, and none of them a press for the menu.
pub fn typing() -> bool {
    TYPES.load(Acquire)
}

/// Whether a line of the chat is typed over the game, or the keys that ended one are still down: the game gets none of them.
pub fn typing_over_game() -> bool {
    online::chatting() || SWALLOWS.load(Acquire)
}

/// The keys that are down in the game's window. (Not the mouse's buttons, which type nothing.)
fn down() -> Vec<u8> {
    if !leonida_menu::poll::focused() {
        return Vec::new();
    }
    (0x08..=0xFE).filter(|&vk| leonida_menu::poll::down(vk)).collect()
}

/// A look at the keys, to be taken some hundred times a second while a session is on or a text is typed, and at once when the window hears of a key;
/// `buttons`: the pads'. Without a session: a few numbers. Whether the keys are the session's now.
pub fn poll(buttons: u32) -> bool {
    (typing() || typing_over_game() || crate::online::active()) && poll_with(buttons, &down())
}

/// [`poll`] with the keys that are down, for a test without a keyboard.
#[doc(hidden)]
pub fn poll_with(buttons: u32, vks: &[u8]) -> bool {
    let mut guard = state();
    guard.as_mut().is_some_and(|s| look_at(s, buttons, vks, Instant::now()))
}

fn look_at(s: &mut State, buttons: u32, vks: &[u8], now: Instant) -> bool {
    /// As the console's pad has them.
    const PAD: [(u32, u32); 2] = [(0x4, menu::CONFIRM), (0x8, menu::BACK)];
    let keys = [(crate::keys::menu_key(), menu::TOGGLE), (0x0D, menu::CONFIRM), (0x1B, menu::BACK)];
    let of_keys = keys.iter().filter(|(vk, _)| *vk != 0 && vks.contains(vk)).fold(0, |all, (_, does)| all | does);
    let held = PAD.iter().filter(|(button, _)| buttons & button != 0).fold(of_keys, |all, (_, does)| all | does);
    if menu_open() {
        // (One begun over the game stays there no longer than the menu is shut.)
        if online::chatting() {
            online::over_game(s, menu::TOGGLE, 0, &[], now);
        }
        let done = online::typing(s, held, vks);
        // (None: there is no text, or it is over.)
        let typed = TYPES.swap(done.is_some(), AcqRel);
        if done == Some(true) || typed && done.is_none() {
            CHANGED.store(true, Release);
        }
        return done.is_some();
    }
    TYPES.store(false, Release);
    crate::online::together::poll_key(vks, online::chatting() || leonida_menu::typing());
    let taken = online::over_game(s, held, buttons, vks, now);
    let ends = !taken && s.menu.swallow.as_ref().is_some_and(|keys| keys.active(held, buttons, vks, now));
    if !ends && !taken {
        s.menu.swallow = None;
    }
    SWALLOWS.store(s.menu.swallow.is_some(), Release);
    taken || ends
}
