//! A place for a test to stand in: what the title's memory would say of it.
use std::cell::Cell;

use crate::vehicle::Seat;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Place {
    pub seat: Seat,
    pub cinematic: bool,
    pub wheel: bool,
    pub phone: bool,
    pub map: bool,
}

thread_local! {
    static PLACE: Cell<Option<Place>> = const { Cell::new(None) };
}

pub(crate) fn now() -> Option<Place> {
    PLACE.get()
}

pub(crate) fn put(place: Option<Place>) {
    PLACE.set(place);
}
