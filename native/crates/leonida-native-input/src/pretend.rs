//! A place for a test to stand in: what the game's memory would say of it, and what it is told.
use std::cell::{Cell, RefCell};

use crate::menumouse::UiMode;
use crate::mouselook::Phone;
use crate::native_actions::{StickContext, TriggerContext};
use crate::vehicle::Seat;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub seat: Seat,
    pub cinematic: bool,
    pub wheel: bool,
    pub phone: Phone,
    pub ui: UiMode,
    pub unarmed: bool,
    pub stick: StickContext,
    pub triggers: TriggerContext,
}

thread_local! {
    static PLACE: Cell<Option<Place>> = const { Cell::new(None) };
    static MOVED: Cell<[i32; 2]> = const { Cell::new([0; 2]) };
    static ASKED: RefCell<Vec<crate::Asked>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn now() -> Option<Place> {
    PLACE.get()
}

pub(crate) fn put(place: Option<Place>) {
    PLACE.set(place);
}

/// The mouse went so far since the last frame.
pub(crate) fn push(by: [i32; 2]) {
    MOVED.set(by);
}

pub(crate) fn moved() -> [i32; 2] {
    MOVED.take()
}

/// The program is asked for something.
pub(crate) fn ask(what: crate::Asked) {
    ASKED.with_borrow_mut(|asked| asked.push(what));
}

pub(crate) fn asked() -> Vec<crate::Asked> {
    ASKED.take()
}
