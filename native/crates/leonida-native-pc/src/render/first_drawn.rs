//! Two lines of the log about programs that were in lists lost cards were at: when one is first drawn with, and that the game went on ten frames later.
//!
//! In the usual engine's reports of lost GeForce RTX 50 cards the list the card was at nearly always had one pair of programs in it, the first of [`WATCHED`]; most that tell its age say
//! that it was new there. The third pair was in lists that RX 7000 cards were lost at, in both engines. A second mesh program, for the same animated models, was as new in one of them. In this engine's reports neither of those two was named so far, and they name only
//! the last pieces of a list. If the second line is missing the game ended within ten frames of that draw, for whatever reason. (The usual engine's `pairdrawn.rs`.)
//!
//! What the launcher sends of a long game's log lacks its middle, and these lines with it. So the report on a lost card says itself how it stood with them ([`told`]).
//!
//! On every card, once each in a start. It is looked for when a pipeline gets its number for the marks, as the first list goes on with it, and never again: a draw pays for it with one
//! word written, whether its count is the card's. Each frame looks at three.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// A mesh program, the pixel program it is drawn with (`None`: with any), and what is known of the two.
const WATCHED: [(u64, Option<u64>, &str); 3] = [
    (0x6ce7_85f9_a3e6_5af2, Some(0xa565_0efa_ef27_41c6), "in the usual engine lost RTX 50 cards were at a list with this pair, new in it as a rule"),
    (0x6004_555f_2283_c316, None, "in one report of a lost RTX 50 card, in the usual engine, it was new in the list the card was at"),
    (0xc5ff_a556_ab92_6155, Some(0xc4a2_69f4_eeba_3cac), "lost RX 7000 cards were at a list with this pair, in both engines"),
];
/// The second line comes so many frames after the first: more than are ever recorded ahead of the card.
const LATER: u64 = 10;
const NOT_YET: u64 = u64::MAX;
/// The second line is said; and the same of a draw whose count the card gave.
const TOLD: u64 = u64::MAX - 1;
const TOLD_BY_CARD: u64 = u64::MAX - 2;

/// The frames in which each was first drawn with, twice, and one more if the card gave that draw's count; or one of these three.
struct First([AtomicU64; WATCHED.len()]);

static FIRST: First = First([const { AtomicU64::new(NOT_YET) }; WATCHED.len()]);
/// Frames that are over.
static FRAMES: AtomicU64 = AtomicU64::new(0);

impl First {
    /// A list goes on with these programs for the first time, in frame `frame`: which of [`WATCHED`] they are, if that one was not drawn with before in another form.
    fn drawn(&self, mesh: u64, pixel: Option<u64>, frame: u64, indirect: bool) -> Option<usize> {
        let which = WATCHED.iter().position(|&(m, p, _)| m == mesh && (p.is_none() || p == pixel))?;
        self.0[which].compare_exchange(NOT_YET, 2 * frame + u64::from(indirect), Relaxed, Relaxed).is_ok().then_some(which)
    }

    /// So many frames are over: which was first drawn with [`LATER`] frames before or more, when, and whether the card gave the count. Once each.
    fn went_on(&self, frame: u64) -> Option<(usize, u64, bool)> {
        self.0.iter().enumerate().find_map(|(which, first)| {
            let was = first.load(Relaxed);
            let told = if was % 2 == 0 { TOLD } else { TOLD_BY_CARD };
            (was < TOLD_BY_CARD && frame >= was / 2 + LATER && first.compare_exchange(was, told, Relaxed, Relaxed).is_ok()).then_some((which, was / 2, was % 2 != 0))
        })
    }
}

impl First {
    /// How it stands with each of them that was drawn with, once so many frames are over. (One that was not is not named: whoever looks for its number in the reports is to find
    /// those it was in. `WATCHED` stands in front of one that is: it need not have been in the list the card was at.)
    fn told(&self, frame: u64) -> String {
        let one = |(&(mesh, pixel, _), first): (&(u64, Option<u64>, &str), &AtomicU64)| {
            let was = first.load(Relaxed);
            let (what, by_card) = match was {
                NOT_YET => return None,
                TOLD | TOLD_BY_CARD => (format!("first drawn {LATER} frames before or more"), was == TOLD_BY_CARD),
                _ => (format!("DRAWN FOR THE FIRST TIME {} frames before the last one that was over", frame.saturating_sub(was / 2)), was % 2 != 0),
            };
            Some(format!("WATCHED {} {what}{}", name(mesh, pixel), if by_card { ", and the card said how much, which may be nothing" } else { "" }))
        };
        let drawn: Vec<String> = WATCHED.iter().zip(&self.0).filter_map(one).collect();
        if drawn.is_empty() { "none was drawn in this run".to_owned() } else { drawn.join("; ") }
    }
}

/// For the report on a lost card.
pub(super) fn told() -> String {
    format!("; of the {} programs watched, which were in lists that lost cards were at: {}", WATCHED.len(), FIRST.told(FRAMES.load(Relaxed)))
}

fn name(mesh: u64, pixel: Option<u64>) -> String {
    format!("ms {mesh:016x}{}", pixel.map(|p| format!(" with ps {p:016x}")).unwrap_or_default())
}

/// A list goes on with a pipeline of these programs, and none did before. `indirect`: how much is drawn the card says, and that may be nothing.
pub(super) fn drawn(mesh: u64, pixel: Option<u64>, indirect: bool) {
    let frame = FRAMES.load(Relaxed);
    if let Some(which) = FIRST.drawn(mesh, pixel, frame, indirect) {
        let none = if indirect { "; how much is drawn the card says, and that may be nothing" } else { "" };
        tracing::info!(frame, indirect, "PC renderer: {} drawn for the first time in this run ({}{none})", name(mesh, pixel), WATCHED[which].2);
    }
}

/// How many frames are over.
pub(super) fn frames() -> u64 {
    FRAMES.load(Relaxed)
}

/// So many frames are over.
pub(super) fn frame(all: u64) {
    FRAMES.store(all, Relaxed);
    while let Some((which, first, indirect)) = FIRST.went_on(all) {
        let (mesh, pixel, _) = WATCHED[which];
        let none = if indirect { "; the card said how much, and it may have been nothing" } else { "" };
        tracing::info!(frame = all, first, indirect, "PC renderer: {}: {LATER} frames after their first draw the game goes on{none}", name(mesh, pixel));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none_yet() -> First {
        First([const { AtomicU64::new(NOT_YET) }; WATCHED.len()])
    }

    #[test]
    fn each_line_is_said_once() {
        let ((mesh, pixel, _), first) = (WATCHED[0], none_yet());
        assert_eq!(first.went_on(5000), None, "nothing is drawn yet");
        assert_eq!(first.drawn(mesh, pixel, 700, false), Some(0));
        assert_eq!((first.drawn(mesh, pixel, 700, true), first.drawn(mesh, pixel, 705, false)), (None, None), "the other form of it");
        assert_eq!((first.went_on(701), first.went_on(709)), (None, None));
        assert_eq!((first.went_on(712), first.went_on(713)), (Some((0, 700, false)), None), "a frame may be over without this being asked");
        assert_eq!((first.drawn(mesh, pixel, 900, false), first.went_on(2000)), (None, None), "and not again");
        // The other has lines of its own, also in the same frame. Whether the card gave the count is kept.
        let first = none_yet();
        assert_eq!((first.drawn(WATCHED[1].0, Some(7), 3, true), first.drawn(mesh, pixel, 3, false)), (Some(1), Some(0)));
        let (one, other) = ("WATCHED ms 6ce785f9a3e65af2 with ps a5650efaef2741c6", "WATCHED ms 6004555f2283c316");
        assert_eq!(none_yet().told(5), "none was drawn in this run", "and no number is named");
        let new = "DRAWN FOR THE FIRST TIME 4 frames before the last one that was over";
        assert_eq!(first.told(7), format!("{one} {new}; {other} {new}, and the card said how much, which may be nothing"));
        assert_eq!((first.went_on(13), first.told(13)), (Some((0, 3, false)), format!("{one} first drawn 10 frames before or more; {other} {}, and the card said how much, which may be nothing", new.replace('4', "10"))));
        assert_eq!((first.went_on(13), first.went_on(13)), (Some((1, 3, true)), None));
        // Whether the card gave the count stays known.
        assert_eq!(first.told(900), format!("{one} first drawn 10 frames before or more; {other} first drawn 10 frames before or more, and the card said how much, which may be nothing"));
    }

    #[test]
    fn the_first_takes_both_its_programs_and_the_second_any_pixel_program() {
        let (mesh, pixel, _) = WATCHED[0];
        for (mesh, pixel) in [(mesh, None), (mesh, Some(7)), (7, pixel), (WATCHED[1].0 ^ 1, None)] {
            assert_eq!(none_yet().drawn(mesh, pixel, 1, false), None, "{mesh:x} {pixel:x?}");
        }
        assert_eq!((none_yet().drawn(WATCHED[1].0, None, 1, false), none_yet().drawn(WATCHED[1].0, pixel, 1, false)), (Some(1), Some(1)));
        assert_eq!(name(mesh, pixel), "ms 6ce785f9a3e65af2 with ps a5650efaef2741c6");
    }

    /// If one of these calls were not there, the second line would never come, and that would read as if cards were lost at the first draw. No game shows it: in many recorded frames of this
    /// engine the pair was in none.
    #[test]
    fn it_is_told_of_draws_and_of_frames() {
        let body = |text: &str, from: &str, to: &str| {
            let text = text.replace("\r\n", "\n");
            text.split_once(from).unwrap_or_else(|| panic!("`{from}`")).1.split_once(to).expect("its end").0.to_owned()
        };
        let marked = body(include_str!("pipelines.rs"), "    pub(super) fn marked(&self,", "\n    }\n");
        let arguments = body(include_str!("recorder.rs"), "    unsafe fn arguments(&mut self,", "\n    }\n");
        let draw = body(include_str!("recorder.rs"), "    pub(crate) unsafe fn draw(&mut self, work: Work) {", "\n    }\n");
        let ends = body(include_str!("hooks.rs"), "\nfn the_frame_ends() {", "\n}\n");
        let hook = body(include_str!("hooks.rs"), "extern \"system\" fn frame_ends() -> u64 {", "\n}\n");
        let known = body(include_str!("crash.rs"), "fn known(device: &ID3D12Device) -> String {", "\n}\n");
        let before = |text: &str, first: &str, then: &str| matches!((text.find(first), text.find(then)), (Some(a), Some(b)) if a < b);
        let missing: Vec<&str> = [
            ("both programs of a draw", marked.contains("super::first_drawn::drawn(first.hash, if let Pixel::Of(p) = pixel { Some(p.hash) } else { None }, indirect)")),
            ("who gives the count", arguments.contains("made.marked(open, self.indirect)")),
            ("whose count it is, in front of that", before(&draw, "self.indirect = matches!(work, Work::Indirect { .. });", "self.arguments(&list, Pipe::Graphics,")),
            ("the report on a lost card", known.contains("super::first_drawn::told()")),
            ("the frames", ends.matches("super::first_drawn::frame(s.r.ends.all());").count() == 1 && ends.contains("\n        super::first_drawn::frame(s.r.ends.all());\n")),
            // (Its first step, under no condition.)
            ("the end of each", hook.starts_with("\n    crate::engine::round::ends_frame(the_frame_ends);\n")),
        ]
        .into_iter()
        .filter_map(|(what, there)| (!there).then_some(what))
        .collect();
        assert_eq!(missing, [""; 0]);
    }
}
