//! Hair of strands one drawn pixel wide where an upscaler of ours makes the picture, and no blur over it close by.
//!
//! The engine draws no strand narrower than two pixels of its own picture, thins them out by an even pattern of dots, and blurs all hair behind its
//! upscaler, for the dots as that one leaves them. Another upscaler makes soft hair with small waves of it. So the two programs that do it
//! (`emit/strands.rs` in the converter) are told here how wide a strand is to be at least, as a part of those two pixels. With the engine's own upscaler
//! all stays as the title has it. (Who found that out and measured it stands in `native/NOTICE.md`.)
//!
//! F1's row "Hair" (`LEONIDA_NATIVE_RENDER_HAIR`) says which: `fine` as above, by itself; `softer` with strands of a pixel and a half, for whom that is too
//! sharp; `game`, the title's own way with every upscaler. It counts from the next list of commands on.
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// What the row can be, the first by itself.
pub(crate) const CHOICES: &[&str] = &["fine", "softer", "game"];
/// How much of two pixels a strand is wide at least with each of them; nought is the title's own way.
const WIDE: [f32; 3] = [0.5, 0.75, 0.0];
const _: () = assert!(CHOICES.len() == WIDE.len());

/// The bits of one of [`WIDE`].
static ASKED: AtomicU32 = AtomicU32::new(WIDE[0].to_bits());

fn wide(choice: &str) -> Option<f32> {
    CHOICES.iter().position(|c| *c == choice).map(|i| WIDE[i])
}

/// The row has this one of [`CHOICES`] now. False: it is none of them, and nothing changes.
pub(crate) fn set(choice: &str) -> bool {
    let wide = wide(choice);
    if let Some(wide) = wide {
        ASKED.store(wide.to_bits(), Relaxed);
    }
    wide.is_some()
}

/// The word both programs ask for.
pub(super) fn strands() -> u32 {
    word(ASKED.load(Relaxed), super::upscaler::is_ours())
}

fn word(asked: u32, ours: bool) -> u32 {
    if ours { asked } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strands_are_narrow_with_an_upscaler_of_ours_alone() {
        assert_eq!(CHOICES.iter().map(|c| wide(c)).collect::<Vec<_>>(), [Some(0.5), Some(0.75), Some(0.0)]);
        for bits in WIDE.map(f32::to_bits) {
            assert_eq!([word(bits, true), word(bits, false)], [bits, 0]);
        }
    }

    /// (The one test that touches the choice, which is one for all.)
    #[test]
    fn they_are_fine_by_themselves_and_the_row_counts_at_once() {
        let asked = || f32::from_bits(ASKED.load(Relaxed));
        assert_eq!(asked(), 0.5);
        for (choice, wide) in [("softer", 0.75), ("game", 0.0), ("fine", 0.5)] {
            assert!(set(choice) && asked() == wide, "{choice}");
        }
        assert!(!set("none") && !set("") && asked() == 0.5);
    }
}
