//! Filters of our own behind steps of the engine's, for pictures it makes of a few rays a frame: its fog and smoke ([`fog`]), and what water
//! mirrors ([`water`]). (Origin: NOTICE.md.)
//!
//! The engine's own step runs as ever and ours goes over what it wrote. Where something is not as it has to be, its picture stays, and the log
//! says once why. Both are off until the player asks (F1, `crate::rows`), and count from the next frame on. But lone dots in the fog go on the
//! cards that make them, asked or not ([`fog::lone`]), and before that out of what the engine has just traced ([`dots`]).
//!
//! One goes before a step of the engine's, and is on: double glass mirrors one picture ([`panes`]).
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::engine::Pipe;
use super::recorder::Recorder;
use super::rr;
use super::textures::Tex;

pub(super) mod dots;
mod fog;
mod panes;
mod water;

static FOG: AtomicBool = AtomicBool::new(false);
static WATER: AtomicBool = AtomicBool::new(false);

/// The player wants the pattern in fog and smoke evened out, or not.
pub(crate) fn ask_fog(on: bool) {
    FOG.store(on, Relaxed);
}

/// The player wants what water mirrors gathered by us, or not.
pub(crate) fn ask_water(on: bool) {
    WATER.store(on, Relaxed);
}

pub(super) fn held<T>(lock: &'static Mutex<T>) -> MutexGuard<'static, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

fn size(tex: &Tex) -> [u32; 2] {
    [tex.title.width as u32, tex.title.height]
}

/// Says once that it went well, and once why it did not.
fn said(once: &AtomicU8, what: &str, done: Result<(), String>) {
    match done {
        Ok(()) if once.fetch_or(1, Relaxed) & 1 == 0 => tracing::info!("{what}: filtered"),
        Err(why) if once.fetch_or(2, Relaxed) & 2 == 0 => tracing::warn!("{what}: left as the game made it: {why}"),
        _ => {}
    }
}

/// `LEONIDA_NATIVE_GLASS_PANES=0`: each pane of double glass keeps its own direction, as the engine draws them.
fn one_picture() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_GLASS_PANES"))
}

/// For the log.
pub(super) fn line() -> Option<String> {
    panes::line()
}

impl Recorder {
    /// Before a dispatch: ours may have to go before that step of the engine's. Whether the list that was open has to be begun again.
    ///
    /// # Safety
    /// As [`Recorder::dispatch`], with the program known and nothing of the dispatch in the list yet.
    pub(super) unsafe fn smooth_before(&mut self, pipe: Pipe) -> bool {
        static SAID: AtomicU8 = AtomicU8::new(1);
        if !self.hashes()[0].is_some_and(panes::before) || !one_picture() {
            return false;
        }
        // SAFETY: the caller's.
        said(&SAID, "double glass", unsafe { self.one_picture_in_double_glass(pipe) });
        true
    }

    /// Behind a dispatch: was it one of those steps, ours follows it.
    ///
    /// # Safety
    /// As [`Recorder::dispatch`], right behind it, with nothing more to come into its list: that may end here.
    pub(super) unsafe fn smooth(&mut self, pipe: Pipe) {
        static SAID: [AtomicU8; 3] = [const { AtomicU8::new(0) }; 3];
        let [fog, water] = [&FOG, &WATER].map(|on| on.load(Relaxed));
        let does = fog::Does { even: fog, lone: fog::lone() };
        let dots = dots::on();
        if !(fog || water || does.lone || dots) {
            return;
        }
        let Some(hash) = self.hashes()[0] else { return };
        if dots {
            dots::watch(hash);
        }
        // SAFETY: the caller's.
        unsafe {
            if dots && dots::after(hash) {
                said(&SAID[2], "lone dots in the fog as it is traced", self.undot_fog(pipe));
            } else if (fog || does.lone) && let Some(moved) = fog::after(hash) {
                said(&SAID[0], "fog and smoke", self.even_fog(pipe, moved, does));
            } else if water && water::after(hash) && !rr::makes() {
                // (Ray Reconstruction wants the rays as they are, and does this itself.)
                said(&SAID[1], "what water mirrors", self.gather_water(pipe));
            }
        }
    }
}

#[cfg(test)]
#[path = "smooth_tests.rs"]
pub(super) mod tests;
