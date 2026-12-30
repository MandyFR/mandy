//! A card that reads what the processor wrote into its memory hundreds of times too slowly (`docs/PC_RENDER.md`, "Crawling").
//!
//! On a few PCs a frame takes the card a second or two where it should take twenty milliseconds, and all of that is in programs that read buffers.
//! One of them had half a frame a second, and 54 once what the processor writes went to the card by copies ([`super::carry`]). Why such a PC is so
//! is not known, and nothing it says of itself tells it apart. So it is seen by what the card takes: the next start on that PC goes by copies, and if
//! that does not help, none after it does. Another driver or Windows is tried anew.
//!
//! Such a PC crawls from the first picture of the world on. A card that went well in it for minutes and crawls then is a full one, which copies do not
//! help: nothing is written down. And NVIDIA's cards under Wine never go by copies for a note's sake: the frames' data would be ordinary memory, and one
//! PC lost the card at both starts that did so. (origin: NOTICE.md)
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use super::driver_profile::NVIDIA;

/// A frame that takes the card so many milliseconds is no slow card's. (One such PC had 3.5 to 4 frames a second, whatever the picture's size, and 30
/// with the same version an hour later.)
const CRAWLS: f64 = 180.0;

/// A look (one in 3,600 frames, [`super::clock`]) at which the card needed less than this was a good one. Between the two it is neither: slow frames are
/// looked at more often than others.
const FINE: f64 = CRAWLS / 2.0;

/// After so many good looks in the world this is not the kind of PC that reads badly. (More than one: some of the pictures while it loads are quick.)
const WELL: u32 = 3;

static FILE: OnceLock<PathBuf> = OnceLock::new();
/// `LEONIDA_NATIVE_RENDER_GPU_UPLOAD`: who sets it decides himself.
const DECIDES: &str = "LEONIDA_NATIVE_RENDER_GPU_UPLOAD";

/// What this run knows of its card (the last one looked at is the one taken).
struct Run {
    /// What the note counts for: the card, its driver and Windows.
    pc: String,
    /// No note is written or followed for this card: copies would lose it (see the module).
    never: bool,
    /// Somebody decided himself.
    decided: bool,
    /// It goes by copies for the note's sake.
    copies: bool,
    /// It writes the card's memory in place.
    in_place: bool,
    /// Its good looks ([`well`]).
    went_well: u32,
}

static RUN: Mutex<Run> = Mutex::new(Run { pc: String::new(), never: false, decided: false, copies: false, in_place: false, went_well: 0 });

fn run() -> MutexGuard<'static, Run> {
    RUN.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Run {
    /// A run on `pc`, whose card is `vendor`'s and has this `note`.
    fn new(pc: String, vendor: u32, wine: bool, decided: bool, note: Option<Note>) -> Run {
        let never = vendor == NVIDIA && wine;
        Run { pc, never, decided, copies: !decided && !never && note == Some(Note::Copies), in_place: false, went_well: 0 }
    }

    /// A look at which a frame took the card `ms`, with `note` as it is now: what is to be written down. `plays`: somebody was at the world; `over`: far more
    /// is on the card than it has room for.
    fn looked(&mut self, ms: f64, plays: bool, over: bool, note: Option<Note>) -> Option<Note> {
        self.went_well = well(self.went_well, ms, plays);
        if self.never || self.decided || over {
            return None;
        }
        Note::then(ms, self.copies, self.in_place, note, self.went_well)
    }
}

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
            // (2.2.3 and 2.2.4 wrote "copies" and "no use", for full cards as well: those no longer count.)
            Note::Copies => "by copies",
            Note::NoUse => "copies are no use",
        }
    }

    /// The note in `text`, if it is one for this PC as it is now.
    fn of(text: &str, pc: &str) -> Option<Note> {
        let (word, of) = text.trim_end().split_once(": ")?;
        [Note::Copies, Note::NoUse].into_iter().find(|n| n.word() == word && of == pc)
    }

    /// What is to be written down when the card takes so long for a frame, after so many good looks.
    fn then(took: f64, copies: bool, in_place: bool, before: Option<Note>, went_well: u32) -> Option<Note> {
        match () {
            _ if took < CRAWLS || went_well >= WELL => None,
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

/// The card `card` of `vendor` is looked at: whether what the processor writes goes to it by copies because it crawled without ([`by_copies`]).
pub(super) fn before(card: &str, driver: &str, vendor: u32) {
    let pc = format!("{card}, driver {driver}, Windows {}", crate::panels::windows_build().unwrap_or(0));
    let note = read(&pc);
    let new = Run::new(pc, vendor, crate::panels::on_wine(), std::env::var_os(DECIDES).is_some(), note);
    if new.copies {
        tracing::info!(
            "PC renderer: this card took far too long to read what the processor wrote into its memory, so that goes there by copies ({}; LEONIDA_NATIVE_RENDER_GPU_UPLOAD=1: not)",
            FILE.get().map_or(String::new(), |f| f.display().to_string())
        );
    }
    *run() = new;
}

/// The good looks after `so_far` and one at which a frame took the card `ms` (nought: no list had a clock). `plays`: at the world, not at a menu, where such a
/// PC is quick too.
fn well(so_far: u32, ms: f64, plays: bool) -> u32 {
    so_far + u32::from(plays && ms > 0.0 && ms < FINE)
}

pub(super) fn by_copies() -> bool {
    run().copies
}

pub(super) fn chosen(in_place: bool) {
    run().in_place = in_place;
}

/// Whether far more is on the card than it has room for: that makes for such frames too (14 of 10 GiB, at 3840x2160: one a second), and copies are no
/// help there.
fn is_over([used, room]: [u64; 2]) -> bool {
    used > room + room / 10
}

/// Whether memory is why a frame takes long: far more in use than there is room for, or so much `outside` the card, put there by Windows
/// ([`super::strayed`]), that every read of it goes over the bus.
fn is_memory(used: Option<[u64; 2]>, outside: u64) -> bool {
    used.is_some_and(is_over) || outside >= super::strayed::WORTH_A_WORD
}

/// The card took so many milliseconds for each of the frames that were looked at.
pub(super) fn took(ms: f64) {
    let Some(file) = FILE.get() else { return };
    let over = is_memory(super::card::memory_used(), super::strayed::bytes());
    let (note, pc) = {
        let mut run = run();
        let before = read(&run.pc);
        (run.looked(ms, super::frames::somebody_plays(), over, before), run.pc.clone())
    };
    let Some(note) = note else { return };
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
        let then = |took, copies, in_place, before| Note::then(took, copies, in_place, before, 0);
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
    fn a_card_that_went_well_in_the_world_and_then_crawls_is_full() {
        assert_eq!(Note::then(204.0, false, true, None, WELL), None);
        // By copies as well: that it is full says nothing against them.
        assert_eq!(Note::then(204.0, true, false, Some(Note::Copies), WELL), None);
        // One good look may be a picture while the game loads.
        assert_eq!(Note::then(204.0, false, true, None, WELL - 1), Some(Note::Copies));
    }

    /// One frame in 3,600 begins a look: a card that filled up in 36 minutes had 21 looks at 35 frames a second, and one in four minutes has 4 at 60.
    #[test]
    fn minutes_are_few_looks() {
        let looks = |minutes: u64, rate: u64| (minutes * 60 * rate / super::super::clock::EVERY) as u32;
        assert!(looks(36, 5) >= WELL && looks(4, 60) >= WELL, "{WELL}");
        assert!(looks(1, 60) < WELL, "{WELL}");
    }

    #[test]
    fn only_looks_at_the_world_that_are_far_from_a_crawl_count_as_well() {
        assert_eq!(well(1, 16.0, true), 2);
        // The menus of a PC that crawls in the world run well (7 looks on one).
        assert_eq!(well(0, 4.0, false), 0);
        // Neither well nor a crawl: slow frames are looked at more often than others.
        assert_eq!(well(1, 170.0, true), 1);
        assert_eq!(well(1, 1906.0, true), 1);
        // No list that was looked at had a clock.
        assert_eq!(well(1, 0.0, true), 1);
    }

    /// (vendor, under Wine): a note is followed and written, but for the one pair whose card would be lost.
    #[test]
    fn nvidias_cards_under_wine_never_go_by_copies_for_a_note() {
        const AMD: u32 = 0x1002;
        let on = |vendor, wine, decided, note| Run { in_place: true, ..Run::new("a PC".into(), vendor, wine, decided, note) };
        for (vendor, wine, never) in [(NVIDIA, true, true), (NVIDIA, false, false), (AMD, true, false), (AMD, false, false), (0x8086, true, false)] {
            assert_eq!(on(vendor, wine, false, Some(Note::Copies)).copies, !never, "{vendor:x}, Wine: {wine}");
            assert_eq!(on(vendor, wine, false, None).looked(1906.0, true, false, None), (!never).then_some(Note::Copies), "{vendor:x}, Wine: {wine}");
        }
        // Who decided himself is asked nothing and told nothing; and one that says copies are no use is no reason for them.
        assert!(!on(AMD, false, true, Some(Note::Copies)).copies && on(AMD, false, true, None).looked(1906.0, true, false, None).is_none());
        assert!(!on(AMD, false, false, Some(Note::NoUse)).copies);
    }

    #[test]
    fn good_looks_add_up_and_those_at_menus_do_not_count() {
        for (plays, over, then) in [(true, false, None), (false, false, Some(Note::Copies)), (false, true, None)] {
            let mut run = Run { in_place: true, ..Run::new("a PC".into(), NVIDIA, false, false, None) };
            (0..WELL).for_each(|_| assert_eq!(run.looked(9.0, plays, false, None), None));
            assert_eq!(run.looked(1906.0, true, over, None), then, "at the world: {plays}, over its memory: {over}");
        }
    }

    /// From the look to the file, in a process of its own: the file, the run and whether the world was drawn are the whole program's.
    #[test]
    fn a_look_at_a_menu_and_one_at_the_world_reach_the_note() {
        const CHILD: &str = "LEONIDA_NATIVE_TEST_CRAWL_NOTE";
        if std::env::var_os(CHILD).is_none() {
            let me = std::env::current_exe().expect("this program");
            let all = std::process::Command::new(me).args(["--exact", std::thread::current().name().expect("a name"), "--nocapture"]).env(CHILD, "1").env_remove(DECIDES).output();
            let all = all.expect("the test by itself");
            let text = String::from_utf8_lossy(&all.stdout);
            assert!(all.status.success() && text.contains("1 passed;"), "{text}{}", String::from_utf8_lossy(&all.stderr));
            return;
        }
        let folder = std::env::temp_dir().join(format!("leonida-native-crawl-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        beside(&folder.join("settings.ini"));
        let note = folder.join("card-by-copies.txt");
        let run = |looks: &[f64]| {
            before("a card", "1.2.3.4", NVIDIA);
            chosen(true);
            looks.iter().for_each(|&ms| took(ms));
            let said = std::fs::read_to_string(&note).ok();
            let _ = std::fs::remove_file(&note);
            said
        };
        let looks = [9.0, 9.0, 9.0, 1906.0];
        // The menus are quick on such a PC too.
        assert!(run(&looks).is_some_and(|text| text.starts_with("by copies: a card, driver 1.2.3.4, Windows ")), "the menu's looks do not count");
        // The world is drawn.
        super::super::frames::ends(0);
        super::super::frames::ends(5_000);
        assert_eq!(run(&looks), None);
        assert!(run(&looks[1..]).is_some());
        // The next start goes by it.
        std::fs::write(&note, format!("by copies: {}\n", super::run().pc)).unwrap();
        before("a card", "1.2.3.4", NVIDIA);
        assert!(by_copies());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// 2.2.3 and 2.2.4 wrote "copies" for full cards too, and "no use" where one that needs copies was full by copies. Both would stay for good, now that a
    /// full card changes no note.
    #[test]
    fn a_note_from_before_full_cards_were_told_apart_does_not_count() {
        for word in ["copies", "no use"] {
            assert_eq!(Note::of(&format!("{word}: a card, driver 1.2.3.4, Windows 26100\n"), "a card, driver 1.2.3.4, Windows 26100"), None, "{word}");
        }
    }

    #[test]
    fn a_card_that_is_over_full_is_slow_for_that() {
        let mib = |used: u64, room: u64| is_over([used << 20, room << 20]);
        assert!(mib(14091, 10312) && mib(14485, 10342));
        assert!(!mib(6293, 7065) && !mib(7200, 7065) && !mib(0, 0));
    }

    /// A card with room to spare by its own count, of which Windows has moved a part out: copies are no help there either.
    #[test]
    fn a_card_whose_memory_lies_outside_is_slow_for_that() {
        let mib = |used: u64, room: u64, outside: u64| is_memory(Some([used << 20, room << 20]), outside << 20);
        assert!(mib(6200, 7030, 192) && mib(6200, 7030, 64) && is_memory(None, 192 << 20));
        assert!(mib(14091, 10312, 0));
        assert!(!mib(6200, 7030, 0) && !mib(6200, 7030, 63) && !is_memory(None, 0));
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
