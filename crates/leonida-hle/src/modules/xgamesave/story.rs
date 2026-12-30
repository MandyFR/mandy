//! The saves of the story, counted as the title makes them, for who waits for one ([`crate::leaving`]): the title
//! only says that it will save, and the settings and the profile are saves of its too.

use std::sync::Mutex;

use super::HRESULT;

/// What came of the story's saves of this run, each by its number, from 1 on in the order the title asked for them.
struct Tally {
    begun: u64,
    /// The highest number that is whole on the disk, and the highest that was refused.
    written: u64,
    lost: u64,
}

impl Tally {
    const fn new() -> Tally {
        Tally { begun: 0, written: 0, lost: 0 }
    }

    fn begins(&mut self) -> u64 {
        self.begun += 1;
        self.begun
    }

    fn ends(&mut self, number: u64, hr: HRESULT) {
        let of = if hr >= 0 { &mut self.written } else { &mut self.lost };
        *of = (*of).max(number);
    }

    fn after(&self, mark: u64) -> After {
        if self.written > mark {
            After::Written
        } else if self.lost > mark && self.lost >= self.begun {
            After::Lost
        } else if self.begun > mark {
            After::Writing
        } else {
            After::Nothing
        }
    }
}

static TALLY: Mutex<Tally> = Mutex::new(Tally::new());

/// What came of the story's saves asked for after a mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    Nothing,
    Writing,
    /// One is whole on the disk.
    Written,
    /// The last one asked for could not be written, nor one before it.
    Lost,
}

/// A save of the story, by its container: a letter code and the number of its slot.
fn is_one(container: &str) -> bool {
    container.strip_prefix("SARC").is_some_and(|slot| slot.len() == 4 && slot.bytes().all(|b| b.is_ascii_digit()))
}

/// The title asks for a save in `container`: its number, for [`ends`], where it is one of the story.
pub(super) fn begins(container: &str) -> Option<u64> {
    is_one(container).then(|| TALLY.lock().unwrap_or_else(|e| e.into_inner()).begins())
}

pub(super) fn ends(number: Option<u64>, hr: HRESULT) {
    if let Some(number) = number {
        TALLY.lock().unwrap_or_else(|e| e.into_inner()).ends(number, hr);
    }
}

/// A mark for [`after`]: the saves asked for so far.
pub fn mark() -> u64 {
    TALLY.lock().unwrap_or_else(|e| e.into_inner()).begun
}

/// Another: the saves that are whole on the disk so far. One the title has begun already counts as one asked for after it.
pub fn written() -> u64 {
    TALLY.lock().unwrap_or_else(|e| e.into_inner()).written
}

pub fn after(mark: u64) -> After {
    TALLY.lock().unwrap_or_else(|e| e.into_inner()).after(mark)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_story_s_slots_count() {
        assert!(is_one("SARC0015") && is_one("SARC0000"));
        for other in ["Player", "SettingsProfileSettings", "SARC", "SARC15", "SARC00150", "SARC001x", "sarc0015"] {
            assert!(!is_one(other), "{other}");
        }
    }

    #[test]
    fn a_save_from_before_the_mark_is_not_the_one_waited_for() {
        let mut tally = Tally::new();
        let before = tally.begins();
        let mark = tally.begun;
        tally.ends(before, 0);
        assert_eq!(tally.after(mark), After::Nothing, "it was under way when the save was asked for");
        let own = tally.begins();
        assert_eq!(tally.after(mark), After::Writing);
        tally.ends(own, 0);
        assert_eq!(tally.after(mark), After::Written);
    }

    #[test]
    fn a_refused_save_is_no_save_until_the_title_has_made_another() {
        let mut tally = Tally::new();
        let mark = tally.begun;
        let first = tally.begins();
        tally.ends(first, -1);
        assert_eq!(tally.after(mark), After::Lost);
        let again = tally.begins();
        assert_eq!(tally.after(mark), After::Writing, "the title tries once more");
        tally.ends(again, 0);
        assert_eq!(tally.after(mark), After::Written);
    }
}
