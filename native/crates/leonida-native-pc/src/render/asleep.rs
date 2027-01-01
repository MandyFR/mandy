//! Pictures nobody writes any more leave a full card (`docs/PC_RENDER.md`, "Pictures that sleep").
//!
//! What is surely over with ([`super::stale::over_with`]) keeps its memory for as long as the engine has it, and counting least for Windows does not
//! help: with 800 MiB too much on a card of 8 GB, 160 of them old pictures, a pass over all the rest took 161 ms whether they counted least or not, and
//! 151 with their memory gone. So where the card is short their texels go into ordinary memory, where whoever still reads them finds them, and the
//! texture itself is taken off the card (`Evict`). Nothing of it is lost: whoever writes it has the very same one back.
//!
//! Only on a card with little memory that is short of it ([`card::small`], [`card::short`]). `LEONIDA_NATIVE_PICTURES_SLEEP=0`: never.
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList7;

use super::layouts::lay_open;
use super::recorder::Recorder;
use super::textures::Tex;
use super::{card, stale};

/// Frames a copy stays at the least. (The card is asked besides whether it is through with it.)
const FRAMES: u32 = 8;
/// So many frames nobody is looked for where nobody was found.
const QUIET: u32 = 300;

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_PICTURES_SLEEP"))
}

/// A picture whose texels are on their way.
struct Job {
    object: usize,
    tex: Arc<Tex>,
    last: u32,
    beside: Arc<Tex>,
    frames: u32,
    /// Behind its recording.
    since: Instant,
}

/// See the module.
#[derive(Default)]
pub(super) struct Beds {
    job: Option<Job>,
    wait: u32,
}

impl Beds {
    /// A frame ended: one picture is looked for, copied, or put to sleep.
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(super) unsafe fn frame(&mut self, r: &mut Recorder) {
        // SAFETY: the caller's.
        unsafe { self.frame_at(r, stale::now()) }
    }

    /// # Safety
    /// As [`Self::frame`], in frame `now`.
    pub(super) unsafe fn frame_at(&mut self, r: &mut Recorder, now: u32) {
        if let Some(job) = &mut self.job {
            job.frames += 1;
            if job.frames >= FRAMES
                && r.renderer().lists.through(job.since)
                && let Some(job) = self.job.take()
            {
                r.renderer().textures.sleeps(job.object, &job.tex, job.last, job.beside);
            }
            return;
        }
        if self.wait > 0 {
            self.wait -= 1;
            return;
        }
        if !on() || !card::small() || !card::short() {
            return;
        }
        let Some((object, tex, last)) = r.renderer().textures.over_with(now) else {
            self.wait = QUIET;
            return;
        };
        let beside = match r.renderer().textures.stand_beside(&tex) {
            Ok(t) => Arc::new(t),
            Err(why) => {
                tracing::info!("PC renderer: an old picture stays on the card: {why}");
                self.wait = QUIET;
                return;
            }
        };
        // (Without a word that anything is done with it, or it would be one that was used just now and stay: it is only read. The job keeps both.)
        // (On an AMD card it rests packed, and is laid open for the way into the PC's memory.)
        let copy = |list: &ID3D12GraphicsCommandList7| {
            lay_open(list, &tex, true);
            // SAFETY: the caller's; both have the same shape and format, one is laid open and the other as new, where a copy reads and writes, and both are kept.
            unsafe { list.CopyResource(&beside.resource, &tex.resource) };
            lay_open(list, &tex, false);
        };
        // SAFETY: the caller's.
        if unsafe { r.aside(&[], copy) } {
            self.job = Some(Job { object, tex, last, beside, frames: 0, since: Instant::now() });
        }
    }
}

#[cfg(test)]
#[path = "asleep_tests.rs"]
mod tests;
