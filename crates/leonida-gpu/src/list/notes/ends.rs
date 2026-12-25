//! What the title lets go of for the last time while calls noted before are still to be carried out ([`super`]): one of
//! them may name it, so it ends when they are, and the title's thread goes on (`LEONIDA_LISTS_NOTED_ENDS_LATER`, on by
//! default; `0` makes the thread wait for the calls, as it did at first: 1.5 waits of 10 ms a frame in driving on an RTX
//! 4070 Laptop).
//!
//! **Nothing ends sooner.** An object kept here is whole: it is found wherever it was, by its address too, as it was while
//! the title's thread stood in its release. Its end is the one it would have had there.
//!
//! **What must not come before it** is something new in its place: the title makes an object where it was, or a target in
//! the room it takes on the card. That waits for the end ([`make_room`], counted: `their place used again`).
//!
//! **When.** The carriers look when they have nothing to carry out, and every submission does behind the calls it waited
//! for: an object is kept for less than a frame more. No more than [`MOST`] are kept.

use std::sync::atomic::{AtomicUsize, Ordering, fence};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;

use super::{CARRIED, LOOK_AGAIN, N, Notes, add, live, waited};
use crate::object::This;

static LATER: crate::turns::Switch = crate::turns::Switch::on_by_default("LEONIDA_LISTS_NOTED_ENDS_LATER");

/// Objects kept at once: what a level's end lets go of waits as before.
const MOST: usize = 1024;

/// Where an object is, for what comes after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    /// Its memory where the title may put something else: from, to. The same twice: it is the object's own.
    pub(crate) from: u64,
    pub(crate) to: u64,
    /// A target: the title makes the next ones in the room it leaves on the card.
    pub(crate) target: bool,
}

impl Place {
    fn meets(self, new: Place) -> bool {
        self.from < new.to && new.from < self.to || self.target && new.target
    }
}

struct End {
    /// Tells it from the others.
    number: u64,
    /// The calls that may name it: those of each list up to there.
    after: Vec<(Arc<Notes>, u64)>,
    object: usize,
    end: unsafe fn(This),
    place: Place,
    since: Instant,
    /// A thread ends it now.
    ending: bool,
}

impl End {
    fn ready(&self) -> bool {
        !self.ending && self.after.iter().all(|(notes, upto)| notes.tape.played() >= *upto)
    }
}

struct Ends {
    kept: Vec<End>,
    last: u64,
}

static ENDS: Mutex<Ends> = Mutex::new(Ends { kept: Vec::new(), last: 0 });
/// One has ended.
static OVER: Condvar = Condvar::new();
/// How many are kept, to be looked at without the lock.
static KEPT: AtomicUsize = AtomicUsize::new(0);

fn ends() -> MutexGuard<'static, Ends> {
    ENDS.lock().unwrap_or_else(|e| e.into_inner())
}

#[inline]
pub(super) fn any() -> bool {
    KEPT.load(Ordering::SeqCst) != 0
}

/// The title let go of `object` for the last time, of `kind` (`crate::object`'s), at `place`: `end` is called on it when
/// the calls noted by now are carried out. False: none is to be, any more where it cannot be kept (no place), and the caller
/// ends it.
///
/// # Safety
/// `end` may be called on `object` once, on any thread, with no lock of the layer's held.
#[inline]
pub(crate) unsafe fn puts_off(object: This, kind: usize, end: unsafe fn(This), place: impl FnOnce() -> Option<Place>) -> bool {
    if live::none() || !CARRIED.get().is_null() {
        return false;
    }
    keeps(object, kind, end, place)
}

/// Who lets go of objects while lists are noted, of what kind, and whether one that could be kept: how often since the last
/// line.
static BY: Mutex<Vec<((String, usize, bool), u64)>> = Mutex::new(Vec::new());

/// This thread lets go of an object of `kind`, which can be `kept` or has to be waited for.
fn let_go_here(kind: usize, kept: bool) {
    let by = match () {
        () if super::HERE.get().list != 0 => "the thread that notes the lists".to_owned(),
        () if crate::phaseorder::here().is_some() => "a thread in another phase".to_owned(),
        () => {
            // SAFETY: a plain query.
            let thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
            let name = crate::stall::name_of(thread);
            if name.is_empty() { format!("thread {thread}") } else { format!("\"{name}\"") }
        }
    };
    let mut all = BY.lock().unwrap_or_else(|e| e.into_inner());
    let it = (by, kind, kept);
    match all.iter_mut().find(|(this, _)| *this == it) {
        Some((_, n)) => *n += 1,
        None => all.push((it, 1)),
    }
}

/// [`BY`] for the log's line, a frame of `frames`, the most first.
pub(super) fn by(frames: f64) -> String {
    let mut all = std::mem::take(&mut *BY.lock().unwrap_or_else(|e| e.into_inner()));
    all.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    let of = all.iter().take(8).map(|((who, kind, kept), n)| {
        let kind = crate::object::KINDS.get(*kind).unwrap_or(&"?");
        format!("{:.2} {kind}{} by {who}", *n as f64 / frames, if *kept { "" } else { " (cannot be kept)" })
    });
    let said = of.collect::<Vec<_>>().join(", ");
    if said.is_empty() { "none".to_owned() } else { said }
}

#[cold]
fn keeps(object: This, kind: usize, end: unsafe fn(This), place: impl FnOnce() -> Option<Place>) -> bool {
    let place = (LATER.on() && KEPT.load(Ordering::Relaxed) < MOST).then(place).flatten();
    let_go_here(kind, place.is_some());
    let Some(place) = place else {
        super::end_waits();
        return false;
    };
    let after = live::owing();
    if after.is_empty() {
        return false;
    }
    after.iter().for_each(|(notes, _)| notes.ask());
    let number = {
        let mut ends = ends();
        ends.last += 1;
        let number = ends.last;
        ends.kept.push(End { number, after, object: object as usize, end, place, since: Instant::now(), ending: false });
        KEPT.store(ends.kept.len(), Ordering::SeqCst);
        number
    };
    // (Carried out since they were looked at: nobody may look again before the next submission.)
    fence(Ordering::SeqCst);
    end_those(|end| end.number == number);
    true
}

/// Ends every object whose calls are carried out. Not while this thread carries calls out.
#[inline]
pub(super) fn look() {
    if any() {
        end_those(|_| true);
    }
}

fn end_those(which: impl Fn(&End) -> bool) {
    loop {
        let (number, object, end, since) = {
            let mut ends = ends();
            let Some(next) = ends.kept.iter_mut().find(|end| which(end) && end.ready()) else { return };
            next.ending = true;
            (next.number, next.object, next.end, next.since)
        };
        // SAFETY: as `puts_off` was told: once, as only this thread found it not ending; and no lock is held.
        unsafe { end(object as This) };
        {
            let mut ends = ends();
            ends.kept.retain(|end| end.number != number);
            KEPT.store(ends.kept.len(), Ordering::SeqCst);
        }
        OVER.notify_all();
        add(N::Later, 1);
        add(N::LaterNs, since.elapsed().as_nanos() as u64);
    }
}

/// The title makes something at a place: what it let go of there before has ended when this returns, and for a target every
/// other target it let go of. No lock of the layer's is held.
#[inline]
pub(crate) fn make_room(at: impl FnOnce() -> Place) {
    if any() && CARRIED.get().is_null() {
        let new = at();
        ended(|end| end.place.meets(new));
    }
}

fn ended(which: impl Fn(&End) -> bool) {
    let mut began = None;
    loop {
        let after: Vec<(Arc<Notes>, u64)> = {
            let ends = ends();
            let mut those = ends.kept.iter().filter(|end| which(end)).peekable();
            if those.peek().is_none() {
                break;
            }
            those.flat_map(|end| end.after.iter().map(|(notes, upto)| (Arc::clone(notes), *upto))).collect()
        };
        began.get_or_insert_with(Instant::now);
        after.iter().for_each(|(notes, upto)| notes.reach(*upto));
        end_those(&which);
        let ends = ends();
        if ends.kept.iter().any(|end| end.ending && which(end)) {
            drop(OVER.wait_timeout(ends, LOOK_AGAIN).unwrap_or_else(|e| e.into_inner()));
        }
    }
    if let Some(began) = began {
        waited(N::Reused, began);
    }
}

#[cfg(test)]
mod tests;
