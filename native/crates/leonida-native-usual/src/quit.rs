//! « Save & quit » in the game's own pause menu with this engine: the row, the question and the order of saving and ending are the usual engine's
//! (`pause_entry.rs`, `settings/leave.rs`, `leaving.rs`), over what stands here of the rest of that engine: which of the game's menus is open, a menu that shows
//! only that question, and the saves of the story as this engine writes them.
//!
//! The panels ask [`settings::poll`] for its turn, and paint [`settings::shown`].

pub mod hooks {
    pub const RETAIL_BUILD: &str = crate::BUILD;

    /// Whether the game's updates are heard of here ([`crate::updated`]).
    pub fn updates_are_seen() -> bool {
        crate::HOST.get().is_some_and(|host| host.updates)
    }

    include!(concat!(env!("OUT_DIR"), "/jump.rs"));
}

pub mod mousehook {
    //! Which of the game's menus is open.
    use std::sync::atomic::{AtomicUsize, Ordering};

    static KNOWN: AtomicUsize = AtomicUsize::new(0);

    /// The game's program of the one build is mapped at `base`.
    pub(crate) fn known(base: usize) {
        KNOWN.store(base, Ordering::Release);
    }

    include!(concat!(env!("OUT_DIR"), "/menus.rs"));
}

pub mod modules {
    pub mod xgamesave {
        //! The saves of the story, for who waits for one: this engine's saves say of each when it was asked for and what came of it.
        pub type HRESULT = i32;
        include!(concat!(env!("OUT_DIR"), "/story_mod.rs"));

        /// The game asks for a save in this slot, before it hears an answer.
        pub fn begins(slot: &str) -> Option<u64> {
            story::begins(slot)
        }

        pub fn ends(number: Option<u64>, answer: HRESULT) {
            story::ends(number, answer);
        }
    }

    pub mod lifecycle {
        pub fn end_run(why: &str) {
            match crate::HOST.get() {
                Some(host) => (host.end)(why),
                None => tracing::warn!("nobody ends the game: {why}"),
            }
        }
    }
}

pub mod settings {
    //! The question's turn and its picture.
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use std::time::Instant;

    use leonida_menu::settings::{Hit, MenuView};

    include!(concat!(env!("OUT_DIR"), "/leave_mod.rs"));

    pub use crate::light::settings::highlights;

    /// (F1's row has it said through [`crate::advice`] here.)
    pub fn advice_by(_: fn()) {}

    pub fn shader_heap() -> Option<Option<u32>> {
        None
    }

    /// Ray tracing is off in this run: the options that size its work are at their least, where the player has not chosen.
    pub fn without_rays() {
        if let Some(host) = crate::HOST.get() {
            (host.without_rays)();
        }
    }

    pub mod menu {
        use std::time::{Duration, Instant};

        use super::{Changed, State};

        include!(concat!(env!("OUT_DIR"), "/keys.rs"));

        #[derive(Default)]
        pub struct Look {
            /// The last press came from a pad.
            pub pad: bool,
        }

        #[derive(Default)]
        pub struct Menu {
            pub(in crate::quit::settings) leaving: Option<super::leave::Leave>,
            pub(in crate::quit::settings) look: Look,
            pub(in crate::quit::settings) held: u32,
            pub(in crate::quit::settings) mouse: Vec<(MouseAct, super::cards::Pointed)>,
        }

        impl Menu {
            pub(super) fn set_held(&mut self, held: u32) -> u32 {
                held & !std::mem::replace(&mut self.held, held)
            }

            pub(super) fn mouse_let_go(&mut self) -> Vec<(MouseAct, super::cards::Pointed)> {
                std::mem::take(&mut self.mouse)
            }
        }

        pub(super) fn show(_: &mut State) {
            Changed::now();
        }

        pub(super) fn close(_: &mut State) {
            Changed::now();
        }

        pub(super) fn take_away() {
            Changed::now();
        }
    }

    mod cards {
        use super::{Hit, State, leave, menu::MouseAct};

        pub type Pointed = Option<Hit>;

        pub fn apply(s: &mut State, act: MouseAct, at: &Pointed) -> (bool, bool) {
            let done = leave::mouse(s, act, *at);
            if done.1 {
                super::Changed::now();
            }
            done
        }
    }

    #[derive(Default)]
    pub struct State {
        pub(in crate::quit) menu: menu::Menu,
    }

    static STATE: Mutex<Option<State>> = Mutex::new(None);
    /// The keys and the mouse are the question's.
    static TAKES: AtomicBool = AtomicBool::new(false);
    static VERSION: AtomicU64 = AtomicU64::new(0);

    struct Changed;
    impl Changed {
        fn now() {
            VERSION.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn state() -> MutexGuard<'static, Option<State>> {
        let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        state.get_or_insert_default();
        state
    }

    fn set_menu_open(_: bool) {}

    /// Whether the game gets no key, no button and no mouse now.
    pub fn takes_input() -> bool {
        TAKES.load(Ordering::Acquire)
    }

    /// Its turn, some times a second: what is `held` for a menu ([`menu`]'s bits), by a pad or not, and all buttons and keys that are down.
    pub fn poll(held: u32, from_pad: bool, buttons: u32, keys: &[u8], now: Instant) {
        let mut guard = state();
        let Some(s) = guard.as_mut() else { return };
        if held != 0 && std::mem::replace(&mut s.menu.look.pad, from_pad) != from_pad {
            Changed::now();
        }
        leave::poll(s, held, buttons, keys, now);
        TAKES.store(leave::takes_input(s), Ordering::Release);
    }

    /// The mouse, over this part of the question.
    pub fn mouse(act: menu::MouseAct, hit: Option<Hit>) {
        if let Some(s) = state().as_mut().filter(|s| leave::takes_input(s)) {
            s.menu.mouse.push((act, hit));
        }
    }

    /// A number that is another one whenever the picture is.
    pub fn version() -> u64 {
        VERSION.load(Ordering::Acquire)
    }

    /// What is on the screen of it, if anything.
    pub fn shown() -> Option<MenuView> {
        leave::view(state().as_ref()?)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use menu::{BACK, CONFIRM, DOWN, MouseAct};

        /// The row is confirmed, the question comes, and « no » takes it away: with the game's keys back only then.
        #[test]
        fn the_question_comes_and_goes() {
            let t = Instant::now();
            poll(CONFIRM, false, 0, &[0x0D], t);
            assert!(shown().is_none() && !takes_input());
            assert!(crate::leaving::row_confirmed());
            let before = version();
            poll(CONFIRM, false, 0, &[0x0D], t);
            assert!(takes_input() && version() != before && !crate::leaving::row_confirmed());
            // (Without updates of the game there is nothing to be saved: to leave without it, or to stay, which is picked.)
            let view = shown().unwrap();
            assert_eq!((view.buttons.len(), view.button), (2, Some(1)));
            // The press that brought it answers nothing.
            poll(CONFIRM, false, 0, &[0x0D], t);
            assert_eq!(shown().unwrap().button, Some(1));
            poll(0, false, 0, &[], t);
            poll(DOWN, true, 0x2, &[], t);
            assert_eq!(shown().unwrap().button, Some(0));
            mouse(MouseAct::Move, Some(Hit::Button(1)));
            poll(0, false, 0, &[], t);
            assert_eq!(shown().unwrap().button, Some(1));
            poll(BACK, false, 0, &[0x1B], t);
            assert!(shown().is_none() && !takes_input());
        }

        #[test]
        fn a_save_is_followed_to_the_disk() {
            use crate::modules::xgamesave::{begins, ends, story};
            let mark = story::mark();
            assert_eq!((begins("Player"), story::after(mark)), (None, story::After::Nothing));
            let number = begins("SARC0001");
            assert_eq!((number.is_some(), story::after(mark)), (true, story::After::Writing));
            ends(number, 0);
            assert_eq!(story::after(mark), story::After::Written);
        }
    }
}
