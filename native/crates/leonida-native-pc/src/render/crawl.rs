//! A card that reads what the processor wrote into its memory hundreds of times too slowly (`docs/PC_RENDER.md`, "Crawling").
//!
//! On a few PCs a frame takes the card a second or two where it should take twenty milliseconds, and all of that is in programs that read buffers.
//! One of them had half a frame a second, and 54 once what the processor writes went to the card by copies ([`super::carry`]). Why such a PC is so
//! is not known, and nothing it says of itself tells it apart. So it is seen by what the card takes: the next start on that PC goes by copies, and if
//! that does not help, none after it does. Another driver or Windows is tried anew.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};

/// A frame that takes the card so many milliseconds is no slow card's. (One such PC had 3.5 to 4 frames a second, whatever the picture's size, and 30
/// with the same version an hour later.)
const CRAWLS: f64 = 180.0;

static FILE: OnceLock<PathBuf> = OnceLock::new();
/// What the note counts for: the card (the last one looked at is the one taken), its driver and Windows.
static PC: Mutex<String> = Mutex::new(String::new());
/// This run goes by copies for the note's sake.
static COPIES: AtomicBool = AtomicBool::new(false);
/// This run writes the card's memory in place.
static IN_PLACE: AtomicBool = AtomicBool::new(false);

/// What the note says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Note {
    Copies,
    /// They were no better.
    NoUse,
}

impl Note {
    fn word(self) -> &'static str {
        match self {
            Note::Copies => "copies",
            Note::NoUse => "no use",
        }
    }

    /// The note in `text`, if it is one for this PC as it is now.
    fn of(text: &str, pc: &str) -> Option<Note> {
        let (word, of) = text.trim_end().split_once(": ")?;
        [Note::Copies, Note::NoUse].into_iter().find(|n| n.word() == word && of == pc)
    }

    /// What is to be written down when the card takes so long for a frame.
    fn then(took: f64, copies: bool, in_place: bool, before: Option<Note>) -> Option<Note> {
        match () {
            _ if took < CRAWLS => None,
            _ if copies => Some(Note::NoUse),
            _ if in_place && before.is_none() => Some(Note::Copies),
            _ => None,
        }
    }
}

fn read(pc: &str) -> Option<Note> {
    Note::of(&std::fs::read_to_string(FILE.get()?).ok()?, pc)
}

/// The note lies beside the settings. Before the card is chosen.
pub(crate) fn beside(settings: &Path) {
    let _ = FILE.set(settings.with_file_name("card-by-copies.txt"));
}

/// Whether what the processor writes goes to this card by copies because it crawled without. (Who sets the variable decides himself.)
pub(super) fn before(card: &str, driver: &str) {
    let pc = format!("{card}, driver {driver}, Windows {}", crate::panels::windows_build().unwrap_or(0));
    let copies = std::env::var_os("LEONIDA_NATIVE_RENDER_GPU_UPLOAD").is_none() && read(&pc) == Some(Note::Copies);
    COPIES.store(copies, Relaxed);
    *PC.lock().unwrap_or_else(PoisonError::into_inner) = pc;
    if copies {
        tracing::info!(
            "PC renderer: this card took far too long to read what the processor wrote into its memory, so that goes there by copies ({}; LEONIDA_NATIVE_RENDER_GPU_UPLOAD=1: not)",
            FILE.get().map_or(String::new(), |f| f.display().to_string())
        );
    }
}

pub(super) fn by_copies() -> bool {
    COPIES.load(Relaxed)
}

pub(super) fn chosen(in_place: bool) {
    IN_PLACE.store(in_place, Relaxed);
}

/// Whether far more is on the card than it has room for: that makes for such frames too (14 of 10 GiB, at 3840x2160: one a second), and copies are no
/// help there.
fn is_over([used, room]: [u64; 2]) -> bool {
    used > room + room / 10
}

/// The card took so many milliseconds for each of the frames that were looked at.
pub(super) fn took(ms: f64) {
    let Some(file) = FILE.get() else { return };
    if super::card::memory_used().is_some_and(is_over) {
        return;
    }
    let pc = PC.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let Some(note) = Note::then(ms, by_copies(), IN_PLACE.load(Relaxed), read(&pc)) else { return };
    if std::env::var_os("LEONIDA_NATIVE_RENDER_GPU_UPLOAD").is_some() {
        return;
    }
    if let Err(e) = std::fs::write(file, format!("{}: {pc}\n", note.word())) {
        tracing::warn!("PC renderer: the card crawls ({ms:.0} ms a frame), and the next start does not know: {e}");
        return;
    }
    match note {
        Note::Copies => {
            tracing::warn!("PC renderer: the card crawls ({ms:.0} ms a frame): from the next start on what the processor writes goes to it by copies");
        }
        Note::NoUse => tracing::warn!("PC renderer: the card crawls ({ms:.0} ms a frame) by copies too: the next start is without them again"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_are_tried_once_where_the_card_crawls() {
        let then = |took, copies, in_place, before| Note::then(took, copies, in_place, before);
        // A slow card is none that crawls.
        assert_eq!(then(120.0, false, true, None), None);
        assert_eq!(then(1906.0, false, true, None), Some(Note::Copies));
        // Without Resizable BAR all goes by copies as it is.
        assert_eq!(then(1906.0, false, false, None), None);
        // It is as slow by copies: never again, and not in turns.
        assert_eq!(then(1906.0, true, false, Some(Note::Copies)), Some(Note::NoUse));
        assert_eq!(then(1906.0, false, true, Some(Note::NoUse)), None);
        // They help: the note stays as it is.
        assert_eq!(then(18.5, true, false, Some(Note::Copies)), None);
    }

    #[test]
    fn a_card_that_is_over_full_is_slow_for_that() {
        let mib = |used: u64, room: u64| is_over([used << 20, room << 20]);
        assert!(mib(14091, 10312) && mib(14485, 10342));
        assert!(!mib(6293, 7065) && !mib(7200, 7065) && !mib(0, 0));
    }

    #[test]
    fn a_note_counts_for_the_pc_it_was_written_on_alone() {
        let pc = "A card: 16, driver 32.0.16.2147, Windows 29728";
        for note in [Note::Copies, Note::NoUse] {
            assert_eq!(Note::of(&format!("{}: {pc}\r\n", note.word()), pc), Some(note));
            assert_eq!(Note::of(&format!("{}: {pc}", note.word()), "A card: 16, driver 32.0.16.2200, Windows 29728"), None);
        }
        for text in ["", "copies", "something: else", "copies: "] {
            assert_eq!(Note::of(text, pc), None, "{text}");
        }
    }
}
