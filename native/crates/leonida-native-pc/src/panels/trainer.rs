//! The trainer (F4) over the picture. Its menu has a thread of its own, which reads its keys and paints it (`leonida-menu`); the game goes on beside it, and
//! its input keeps the menu's keys from the game ([`leonida_native_input::beside`]).
use leonida_native_input::beside::Beside;
use leonida_native_menu::trainer as menu;

use super::Pane;

/// Before the game asks for its first key.
pub(super) fn install() {
    leonida_native_input::beside::has_beside(Beside {
        on: || menu::enabled() && !super::takes_all(),
        keeps_key: menu::withheld_key,
        keeps_buttons: menu::withheld_pad,
        pads: menu::set_host_pad_buttons,
        axes: menu::flight::set_axes,
        turn: menu::pad_toggle,
    });
    // (With the settings open the keys are theirs, and while a line of the chat is typed they are its.)
    menu::knobs::provide_keyboard_elsewhere(super::takes_all);
    menu::knobs::provide_title_menu(leonida_native_input::paused);
}

/// The menu as the panels' thread shows it.
#[derive(Default)]
pub(super) struct Shown {
    /// Which of its pictures was shown last (0: none), and for a picture so large.
    last: (u64, [u32; 2]),
}

impl Shown {
    /// Whether it is open now: its pictures come from another thread.
    pub(super) fn is_open(&self) -> bool {
        menu::is_open()
    }

    /// The menu for a picture so large, where it is another than before; `Some(None)`: it is closed.
    pub(super) fn paint(&mut self, picture: [u32; 2]) -> Option<Option<Pane>> {
        menu::start();
        let Some(frame) = menu::frame(picture[1]) else {
            return (std::mem::take(&mut self.last).0 != 0).then_some(None);
        };
        if std::mem::replace(&mut self.last, (frame.version, picture)) == (frame.version, picture) {
            return None;
        }
        Some(leonida_native_menu::trainer_picture(&frame.layers, picture).map(Pane::from))
    }
}
