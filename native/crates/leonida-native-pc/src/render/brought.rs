//! Long waits for a texture, each with a line of its own (`docs/PC_RENDER.md`, "Work that is done only once").
//!
//! The sums say how many waits there were and how long all of them took, and a long frame's line how long its longest was. Neither says which texture it was, nor
//! what kept it. So who waits looks once when it has become a long wait: where the texture is then, and what is before it. Once it has come nothing tells that any more.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use super::files::For;
use super::files_tiles::Key;

/// A wait is a long one from here on. (As long as one for what the title writes again and again may take: `BRING_AGAIN` in [`super::views`].)
pub(super) const LONG: Duration = Duration::from_millis(8);
/// So many lines in a run, and of textures that look alike. (One small picture that the title writes itself is nearly all there is, at several addresses.)
const LINES: u32 = 40;
const ALIKE: u32 = 3;

/// A program that is about to read a texture: its kind and its hash.
pub(crate) type Reader = (&'static str, u64);

/// A texture somebody waits for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct What {
    pub(super) key: Key,
    /// The title writes it itself, in memory of its own.
    pub(super) own: bool,
    /// How often something came for it, or came to nothing.
    pub(super) came: u32,
    /// How long one has been on its way without a break (none: there is none).
    pub(super) asked: Option<Duration>,
}

/// How far it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Way {
    /// Another thread has what would tell.
    #[default]
    Unknown,
    /// Its rows are still to be laid out, behind so many others.
    ToLayOut(usize),
    /// They are, and wait for a list, behind so many others with so many bytes.
    ToSend(usize, u64),
    /// Neither: somebody is at it, or the card.
    InHand,
    /// Nothing of it is on its way any more.
    Over,
}

/// What stood before it when the wait had become long, or as soon as it was known which it was: all of it at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Stands {
    /// How old the wait was then.
    pub(super) after: Duration,
    /// (None: another thread had the books, or it was not found yet.)
    pub(super) what: Option<What>,
    /// So many of all textures were asked whether it is theirs.
    pub(super) asked: usize,
    pub(super) way: Way,
    /// Lists with copies for the files' textures that the card is not through with; whether the next one waits until Windows has memory for a heap.
    /// (None: a list was just being sent.)
    pub(super) lists: Option<u64>,
    pub(super) held_back: bool,
    /// What the engine's two threads waited for, if they did.
    pub(super) engine: Option<&'static str>,
}

/// What the log was told.
#[derive(Default)]
pub(super) struct Told {
    lines: u32,
    alike: BTreeMap<Option<(bool, Key)>, u32>,
    #[cfg(test)]
    pub(super) said: Vec<String>,
}

impl Told {
    pub(super) fn any_left(&self) -> bool {
        self.lines < LINES
    }

    /// Whether a long wait for this is to have a line. (It counts as told.)
    pub(super) fn worth(&mut self, what: Option<&What>) -> bool {
        let alike = self.alike.entry(what.map(|w| (w.own, w.key))).or_default();
        let worth = self.lines < LINES && *alike < ALIKE;
        *alike += u32::from(worth);
        self.lines += u32::from(worth);
        worth
    }
}

/// The line: `took` so long and it `came` or not; `who`: a slot, with the program that is about to read it, or a handle; `thread`: who waited.
pub(super) fn line(took: Duration, came: bool, stands: &Stands, who: &For, thread: &str) -> String {
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    let mut line = format!("a texture was waited for {:.1} ms{}: ", ms(took), if came { "" } else { ", in vain" });
    match &stands.what {
        Some(w) => {
            let (deep, levels) = (w.key[7] & 0xffff, w.key[7] >> 16);
            let deep = if deep > 1 { format!("x{deep}") } else { String::new() };
            let whose = if w.own { "the title writes it itself" } else { "of the game's files" };
            let _ = write!(line, "{}x{}{deep}, format {}, {levels} levels, {whose}, {} came before", w.key[4], w.key[6], w.key[8], w.came);
            if let Some(asked) = w.asked {
                let _ = write!(line, ", on its way for {:.1} ms then", ms(asked));
            }
        }
        None => line.push_str("nobody could say which"),
    }
    match who {
        For::Slot(_, Some((kind, program))) => _ = write!(line, "; {kind} program {program:016x} reads it"),
        For::Slot(_, None) => line.push_str("; nobody could say which program reads it"),
        For::Handle(_) => line.push_str("; for a view of one draw alone, a copy of it, or a picture for the processor"),
    }
    let _ = write!(line, "; after {:.0} ms ", ms(stands.after));
    match stands.way {
        Way::Unknown => line.push_str("another thread had what would say how far it was"),
        Way::ToLayOut(n) => _ = write!(line, "it was still to be laid out, behind {n} others"),
        Way::ToSend(n, bytes) => _ = write!(line, "it was still to be sent, behind {n} others with {} MiB", bytes >> 20),
        Way::InHand => line.push_str("it was being laid out, or with the card"),
        Way::Over => line.push_str("nothing of it was on its way any more"),
    }
    match stands.lists {
        Some(lists) => _ = write!(line, ", {lists} lists with the card"),
        None => line.push_str(", and a list was just being sent"),
    }
    if stands.held_back {
        line.push_str(" and the next one held back until there was memory for a heap");
    }
    if let Some(engine) = stands.engine {
        let _ = write!(line, "; {engine}");
    }
    let _ = write!(line, "; waited by thread {thread}");
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Key = [0, 0, 0, 0, 128, 0, 72, 7 << 16 | 1, 41, 1, 0, 0, 0, 0];

    fn small(own: bool) -> What {
        What { key: SMALL, own, came: 38, asked: Some(Duration::from_micros(8100)) }
    }

    #[test]
    fn the_line_says_which_texture_it_was_and_what_was_before_it() {
        let stands = Stands { after: LONG, what: Some(small(true)), way: Way::ToLayOut(2), lists: Some(3), engine: Some("the engine's render thread waited for a frame's list"), ..Stands::default() };
        assert_eq!(
            line(Duration::from_micros(8240), false, &stands, &For::Slot(1, Some(("pixel", 0x8dd8_d739_047f_e557))), "12 (engine: records lists)"),
            "a texture was waited for 8.2 ms, in vain: 128x72, format 41, 7 levels, the title writes it itself, 38 came before, on its way for 8.1 ms then; pixel program 8dd8d739047fe557 reads it; after 8 ms it was still to be \
             laid out, behind 2 others, 3 lists with the card; the engine's render thread waited for a frame's list; waited by thread 12 (engine: records lists)"
        );
        let mut key = SMALL;
        (key[4], key[6], key[7], key[8]) = (64, 64, 5 << 16 | 16, 99);
        let stands = Stands { what: Some(What { key, own: false, came: 0, asked: None }), after: Duration::from_millis(21), way: Way::ToSend(12, 40 << 20), lists: Some(1), held_back: true, ..Stands::default() };
        assert_eq!(
            line(Duration::from_millis(27), true, &stands, &For::Handle(9), "12"),
            "a texture was waited for 27.0 ms: 64x64x16, format 99, 5 levels, of the game's files, 0 came before; for a view of one draw alone, a copy of it, or a picture for the processor; after 21 ms it was still to be sent, behind 12 others with 40 MiB, \
             1 lists with the card and the next one held back until there was memory for a heap; waited by thread 12"
        );
        let said = |way: Way| line(LONG, false, &Stands { after: LONG, way, ..Stands::default() }, &For::Slot(1, None), "1");
        assert!(said(Way::Unknown).contains(", in vain: nobody could say which; nobody could say which program reads it; after 8 ms another thread had what would say how far it was, and a list was just being sent; waited"));
        assert!(said(Way::InHand).contains(" reads it; after 8 ms it was being laid out, or with the card, and a list"));
        assert!(said(Way::Over).contains(" reads it; after 8 ms nothing of it was on its way any more, and a list"));
    }

    /// One small picture would have all the lines otherwise, and the one wait in a run that matters none.
    #[test]
    fn of_textures_that_look_alike_three_waits_have_a_line_and_forty_in_all() {
        let mut told = Told::default();
        let of = |n: u32| {
            let mut what = small(false);
            what.key[4] = n;
            what
        };
        // (How often it came and for how long is not what it looks like.)
        let alike = [small(true), What { came: 39, ..small(true) }, What { asked: None, ..small(true) }, small(true)];
        assert_eq!(alike.map(|w| told.worth(Some(&w))), [true, true, true, false]);
        assert!(told.worth(Some(&small(false))), "one of the files' that looks the same is another");
        assert_eq!([0; 4].map(|_| told.worth(None)), [true, true, true, false], "of those nobody could name");
        let more = (1000..1100).filter(|&n| told.worth(Some(&of(n)))).count();
        assert_eq!((more, told.any_left()), (40 - 7, false));
        assert!(!told.worth(Some(&of(5000))));
    }
}
