//! A card that is lost at a first draw with [`MESH`] is lost there once.
//!
//! Every log of an RTX 50 that tells of that draw ends with it, also where the draw went to the card alone and had its
//! division made without 64-bit numbers (`crate::firstalone`, [`super::Shells::WithoutWideProducts`]). What the card stops at
//! is not known, so each new start would lose it again at the same place of the game. Therefore a file is written before the
//! draw is sent, and taken away [`LATER`] frames after the card came through with it. Where it is still there at a start, the
//! run that wrote it ended in between, and the program is left out, unless the player's switch says what to do.
//!
//! A draw that goes alone is noted as it is sent, and the card is known to be through with it. Any other is noted as it is
//! recorded, the first with the pixel program of `crate::pairdrawn`, and the card is taken to be through with it once the game
//! has gone on for ten frames. Its file goes ten frames after that, twenty after the draw, and not at once: there is one file,
//! and another first draw may have been sent alone just then. Were it taken away under that one, a card lost at it would be
//! lost there again. (Where another one that went alone is through meanwhile, it goes ten frames after that one.)
//!
//! Not noted, where it does not go alone: a first draw with another pixel program; one with another pipeline of the pair, later
//! in the run; any behind a recorded first one that drew nothing (no groups, or an indirect one of none); and the draw of nothing
//! that binds a pipeline ahead. A card lost at one of these is lost there again.
//!
//! It holds for the driver it was written with: another one gets a try of its own, and so does another form of the program
//! ([`FORM`]). A run that draws another one, for the player's switch says so, writes none and leaves the one there is. It is of
//! this one program: none is kept of its near twin, whose form changes with it, for no lost card is known to have stopped there;
//! the twin is drawn again after any loss.
//!
//! Nothing of this happens as long as nothing is drawn by itself ([`super::BY_ITSELF`]), as now: no file is written, and one
//! that is there is neither read nor taken away. It is here for a form that is drawn by itself again. No release has had it.
//!
//! The file may also be there because the PC or the game was stopped in just those frames: then something thin is missing that
//! could have been drawn. That is taken for the smaller harm.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

use super::MESH;

/// Which form of the program a card was lost with: one more each time what is drawn by itself changes. 1 had its division made
/// without 64-bit numbers, 2 has its corners held within bounds as well.
const FORM: u32 = 2;
/// So many frames after the card came through, it is through.
const LATER: u64 = 10;

/// No such draw is being watched, or one was sent and the card is not through with it. Else the frame it was through in.
const NONE: u64 = u64::MAX;
const SENT: u64 = u64::MAX - 1;

pub(super) struct Kept {
    file: PathBuf,
    words: String,
    state: AtomicU64,
    /// Held while the file is written or taken away.
    turn: Mutex<()>,
}

impl Kept {
    /// For the card's `driver`, in the folder `data` of the player's.
    pub(super) fn of(data: &Path, driver: i64) -> Self {
        let part = |shift: u32| (driver >> shift) & 0xffff;
        let words = format!("mesh program {MESH}, form {FORM}, driver {}.{}.{}.{}\n", part(48), part(32), part(16), part(0));
        Self { file: data.join("rtx50-first-draw.txt"), words, state: AtomicU64::new(NONE), turn: Mutex::new(()) }
    }

    /// Whether a run before this one ended at such a draw, with this driver.
    pub(super) fn lost_before(&self) -> bool {
        std::fs::read_to_string(&self.file).is_ok_and(|kept| kept == self.words)
    }

    /// Such a draw is the next thing sent to the card. What was written is on the disk when this returns: the PC itself may
    /// go down with the card.
    pub(super) fn goes(&self) {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        if self.state.swap(SENT, Relaxed) != NONE {
            return; // (It is there from the one before.)
        }
        let written = std::fs::File::create(&self.file).and_then(|mut file| {
            file.write_all(self.words.as_bytes())?;
            file.sync_all()
        });
        if let Err(e) = written {
            tracing::warn!("the first draw with mesh program {MESH} could not be noted for the next start: {e}");
        }
    }

    /// The card is through with it, in frame `frame`.
    pub(super) fn ran(&self, frame: u64) {
        let _ = self.state.compare_exchange(SENT, frame.min(SENT - 1), Relaxed, Relaxed);
    }

    /// Frame `frame` begins: whether the file was taken away, for the game went on.
    #[inline]
    pub(super) fn frame_begins(&self, frame: u64) -> bool {
        let through = self.state.load(Relaxed);
        through < SENT && frame >= through.saturating_add(LATER) && self.forget(through)
    }

    #[cold]
    fn forget(&self, through: u64) -> bool {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        // (Another such draw may have been sent since.)
        let ours = self.state.compare_exchange(through, NONE, Relaxed, Relaxed).is_ok();
        if ours && let Err(e) = std::fs::remove_file(&self.file) {
            tracing::warn!("the note of the first draw with mesh program {MESH} could not be taken away, and the next start leaves it out: {e}");
        }
        ours
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRIVER: i64 = 0x0020_0000_000f_1dcc;

    #[test]
    fn a_run_that_ends_at_the_draw_tells_the_next_one_with_that_driver() {
        let data = tempfile::tempdir().unwrap();
        let run = || Kept::of(data.path(), DRIVER);
        let first = run();
        assert!(!first.lost_before() && !first.frame_begins(5), "nothing is kept yet");
        first.goes();
        // (The card never comes through, and the frames of other threads that still begin change nothing.)
        assert!(!first.frame_begins(900) && run().lost_before());
        assert!(!Kept::of(data.path(), DRIVER + 1).lost_before(), "another driver has its own try");
        let text = std::fs::read_to_string(data.path().join("rtx50-first-draw.txt")).unwrap();
        assert_eq!(text, format!("mesh program {MESH}, form 2, driver 32.0.15.7628\n"));
        // That other driver's loss takes the place of this one's.
        let other = Kept::of(data.path(), DRIVER + 1);
        other.goes();
        assert!(Kept::of(data.path(), DRIVER + 1).lost_before() && !run().lost_before());
    }

    /// Where a card was lost with the form before, by a build between two releases: the new one has a try, and a loss with it is
    /// kept as its own.
    #[test]
    fn a_card_lost_with_the_form_before_tries_this_one() {
        let data = tempfile::tempdir().unwrap();
        let file = data.path().join("rtx50-first-draw.txt");
        std::fs::write(&file, format!("mesh program {MESH}, form 1, driver 32.0.15.7628\n")).unwrap();
        let kept = Kept::of(data.path(), DRIVER);
        assert!(!kept.lost_before());
        kept.goes();
        assert!(kept.lost_before() && std::fs::read_to_string(&file).unwrap().contains("form 2"));
    }

    #[test]
    fn a_game_that_goes_on_leaves_nothing() {
        let data = tempfile::tempdir().unwrap();
        let kept = Kept::of(data.path(), DRIVER);
        kept.goes();
        kept.ran(700);
        assert!(!kept.frame_begins(709) && kept.lost_before(), "a card was once lost five frames later");
        // Another pipeline with the program has its first draw in between: what is kept stays until that is through too.
        kept.goes();
        assert!(!kept.frame_begins(712) && kept.lost_before());
        kept.ran(712);
        assert!(!kept.frame_begins(721) && kept.frame_begins(722) && !kept.lost_before());
        assert!(!kept.frame_begins(723), "once");
        // And one much later is kept again.
        kept.goes();
        assert!(kept.lost_before());
    }

    /// One draw is recorded in frame 700 and taken to be through in 710, as another one is sent alone: the card is lost at that
    /// one, and the few frames that still begin leave the note.
    #[test]
    fn a_draw_sent_alone_keeps_the_note_when_the_one_before_is_through() {
        let data = tempfile::tempdir().unwrap();
        let kept = Kept::of(data.path(), DRIVER);
        kept.goes();
        kept.goes();
        kept.ran(710);
        assert!((710..720).all(|frame| !kept.frame_begins(frame)) && kept.lost_before());
        assert!(kept.frame_begins(720) && !kept.lost_before(), "the game went on");
        // Sent alone after the other was taken to be through: nothing but its own end takes the note away.
        kept.goes();
        kept.ran(810);
        kept.goes();
        assert!(!kept.frame_begins(900) && kept.lost_before());
    }

    #[test]
    fn a_folder_that_is_not_there_stops_nothing() {
        let data = tempfile::tempdir().unwrap();
        let kept = Kept::of(&data.path().join("gone"), DRIVER);
        kept.goes();
        kept.ran(1);
        assert!(!kept.lost_before() && kept.frame_begins(11));
    }
}
