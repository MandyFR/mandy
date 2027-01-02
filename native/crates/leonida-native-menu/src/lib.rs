//! F1 with this engine: the usual engine's settings menu, its pages and its words (`crates/leonida-menu`, `locales/`), with what each row does here
//! ([`does`]). A row this engine has nothing for yet is there too, greyed, and says so: it takes no value.
//!
//! What is chosen goes to this engine at once ([`Engine`]) and into the player's own files, with the usual engine's keys and words: `settings.ini`,
//! `menu_style.ini` and `controls.ini`. Nothing here knows a window or a card: the panels (`leonida-native-pc`) give it presses and lay its picture over the
//! game's.
pub use leonida_menu::{self as trainer, hud, settings as shown};

mod choices;
mod controls;
pub mod does;
/// `settings.ini` as the usual engine reads and writes it: that crate's own source.
#[path = "../../../../crates/leonida-hle/src/settings/file.rs"]
#[allow(dead_code, reason = "another crate's source")]
mod file;
mod files;
mod looks;
mod menu;
mod picture;
/// What the source below asks of its crate.
mod host {
    pub(crate) fn on_wine() -> bool {
        // SAFETY: a plain question about a library every program has; the name ends with a nought.
        unsafe {
            let module = windows_sys::Win32::System::LibraryLoader::GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
            !module.is_null() && windows_sys::Win32::System::LibraryLoader::GetProcAddress(module, c"wine_get_version".as_ptr().cast()).is_some()
        }
    }

    /// (After WinMac's `wine_darwin`: docs/macos.md.)
    pub(crate) fn on_mac() -> bool {
        use std::ffi::{CStr, c_char};
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        type HostVersion = unsafe extern "C" fn(*mut *const c_char, *mut *const c_char);
        // SAFETY: a plain lookup in ntdll, always loaded; Wine's function (cdecl) sets both pointers to strings that stay: the system's name and release.
        unsafe {
            let Some(host) = GetProcAddress(GetModuleHandleA(c"ntdll.dll".as_ptr().cast()), c"wine_get_host_version".as_ptr().cast()) else { return false };
            let host: HostVersion = std::mem::transmute(host);
            let (mut system, mut release) = (std::ptr::null(), std::ptr::null());
            host(&mut system, &mut release);
            !system.is_null() && CStr::from_ptr(system) == c"Darwin"
        }
    }
}
/// The same. The usual engine notes the cards before a frame generation tool can give one as another; this engine loads no such tool, and a card is what
/// Windows says it is.
mod real_card {
    use windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1;

    pub(crate) fn of(given: DXGI_ADAPTER_DESC1) -> DXGI_ADAPTER_DESC1 {
        given
    }
}
/// What this PC is: the usual engine's own look at it.
#[allow(dead_code, clippy::all, reason = "another crate's source")]
#[path = "../../../../crates/leonida-gpu/src/hwinfo.rs"]
mod hwinfo;
mod recommend;
mod rows;
mod share;
#[cfg(test)]
mod tests;
mod usual;
mod view;

pub use controls::Functions;
pub use does::{Asked, given, has_trainer, lacking, pro_runs, turn_off, variables};
pub use menu::{Act, Menu, Mouse};
pub use recommend::Measuring;
pub use picture::{Painted, Painter, shade, trainer_picture};

/// How large the picture is on the screen, where that is known: the menu and the counter take the same room there whatever the picture's own size is.
pub fn shown_at(size: Option<[u32; 2]>) {
    leonida_menu::shown::set(size.map(|[w, h]| (w, h)));
}

/// What is said of an option a key has just turned on or off, in the player's language.
pub fn words_for_a_switch(key: &str, on: bool) -> String {
    let name = leonida_core::i18n::text;
    let label = format!("setting.{key}.label");
    format!("{}: {}", name(&label), name(if on { "menu.choice.on" } else { "menu.choice.off" }))
}

/// What the menu asks of the engine around it.
pub trait Engine: Send {
    /// One of its settings has this value from now on, by its own key and word (`default`: as if none were chosen). An error says why not.
    fn give(&self, key: &str, value: &str) -> Result<(), String>;
    /// What the game has of its own for a field of its settings, once that is known.
    fn own(&self, key: &str) -> Option<f64>;
    /// The variable that fixes a setting, and what it says.
    fn fixed(&self, key: &str) -> Option<(String, &'static str)>;
    /// A row of its own by its name and word.
    fn row(&self, key: &str, value: &str) -> bool;
    /// Why this computer has nothing such a row could change, where another has; none: it can be chosen.
    fn not_here(&self, _key: &str) -> Option<&'static str> {
        None
    }
    /// The player picks a value only the next start takes: the variable that start is given it by, and what it says then.
    fn next_start(&self, _variable: &str, _value: &str) {}
    fn pad(&self, what: does::Pad, value: &str) -> bool;
    /// All the keys, as `controls.ini` would have them if it said every one.
    fn controls(&self, whole: &str) -> Result<(), String>;
    /// Which pictures the prompts have, from the next start on.
    fn prompts(&self, value: &str) -> Result<(), String>;
    /// The keys of the program itself are these.
    fn functions(&self, keys: Functions);
    /// The trainer (F4) is there, or not.
    fn trainer(&self, on: bool);
    /// The game ends, its saves whole, and begins again with what the player's files say by then (`small`: with the settings of the smaller console).
    fn restart(&self, small: bool);
    /// How an option of the usual engine's stands here right now, for the player to read; none: there is nothing to say.
    fn runs(&self, key: &str) -> Option<String>;
    /// The picture is shown without the filters of the player, to compare, or with them again.
    fn before(&self, on: bool);
    /// How large the menu and the trainer are (1: as they are by themselves).
    fn size(&self, of: f32);
    /// The card has more than 8 GB.
    fn large_card(&self) -> bool;
    /// How many pixels the screen has.
    fn screen(&self) -> Option<(u32, u32)>;
    /// Whether DLSS is what this card gets while no upscaler is chosen.
    fn has_dlss(&self) -> bool;
    /// The card is a Radeon RX 9000.
    fn is_rx_9000(&self) -> bool {
        false
    }
    /// The sun's ray-traced shadows stay low on this card, whatever is chosen ([`does::keeps_the_sun_low`]).
    fn keeps_the_sun_low(&self) -> bool {
        false
    }
    /// This run has the settings of the smaller console.
    fn small_console(&self) -> bool;
    /// The game runs on a Mac, whose screens have a shape of their own.
    fn on_mac(&self) -> bool;
    /// That Mac has 16 or 18 GB, half of it for the card.
    fn small_mac(&self) -> bool {
        false
    }
    /// Whether the settings could be measured in the game now, but for the menu; if so, the frames a second it is held to.
    fn can_measure(&self) -> Option<Option<f64>> {
        None
    }
    /// Measures them, and says it to [`Menu::measured`].
    fn measure(&self, _run: Measuring) {}
}
