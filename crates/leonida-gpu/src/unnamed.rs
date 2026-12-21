//! One line a minute on the card's memory that no pool of the layer names:
//! the system's count of the card's own memory in use, less what
//! `crate::hostmem` accounts for (the runtime's and the driver's own,
//! pipelines, command allocators, descriptor heaps, DLSS's, the swap
//! chain).
//!
//! In a session of ten minutes on an 8 GB card that memory grew by about
//! 340 MB while every pool stayed level, and nothing said what took it: the
//! account's line gives it only while the use is over the budget, so a run
//! that starts under it has no first figure to compare with, and one look
//! catches what a frame has in flight. So the line says the least and the
//! most of a minute's looks (the least is what stays), what it gained since
//! the first line, and beside it the counts of what the driver takes memory
//! for on our behalf. A gain that follows one of them names its owner; one
//! that follows none is the driver's own.
//!
//! It also says how the system's budget moved in the minute, and for how
//! many looks the use was over it: a budget that falls with the use level is
//! another program's doing, not the layer's.
//!
//! It reads counts that are kept anyway, once a second, and asks the system
//! for the PC's side once a line. `LEONIDA_CARD_UNNAMED=0` turns it off.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::hostmem::Place;

/// How long a line's looks are gathered.
const EVERY: Duration = Duration::from_secs(60);

fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_CARD_UNNAMED"))
}

/// One look, in bytes.
#[derive(Debug, Clone, Copy)]
struct Look {
    /// The card's use by the system's count, less the layer's account.
    /// Under zero where an object is counted before the system has it.
    unnamed: i64,
    used: u64,
    /// The system's budget.
    budget: u64,
}

/// The looks of one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Window {
    looks: u32,
    /// Of them, those with the use over the budget.
    over: u32,
    unnamed: [i64; 2],
    used: [u64; 2],
    budget: [u64; 2],
}

impl Window {
    const EMPTY: Self =
        Self { looks: 0, over: 0, unnamed: [i64::MAX, i64::MIN], used: [u64::MAX, 0], budget: [u64::MAX, 0] };

    fn add(&mut self, look: Look) {
        self.looks += 1;
        self.over += u32::from(look.used > look.budget);
        self.unnamed = [self.unnamed[0].min(look.unnamed), self.unnamed[1].max(look.unnamed)];
        self.used = [self.used[0].min(look.used), self.used[1].max(look.used)];
        self.budget = [self.budget[0].min(look.budget), self.budget[1].max(look.budget)];
    }
}

/// What the lines before this one leave.
struct Track {
    window: Window,
    /// When the window began (`None`: no look yet).
    since: Option<Instant>,
    /// The first line's least, and when it was written.
    first: Option<(i64, Instant)>,
}

static TRACK: Mutex<Track> = Mutex::new(Track { window: Window::EMPTY, since: None, first: None });

/// Takes a look, and gives the window it ends, if it does, with the first
/// line's least and the time since that line.
fn look(track: &mut Track, look: Look, now: Instant) -> Option<(Window, Option<(i64, Duration)>)> {
    let since = *track.since.get_or_insert(now);
    track.window.add(look);
    if now.duration_since(since) < EVERY {
        return None;
    }
    let window = std::mem::replace(&mut track.window, Window::EMPTY);
    track.since = Some(now);
    let first = track.first.map(|(least, at)| (least, now.duration_since(at)));
    if first.is_none() {
        track.first = Some((window.unnamed[0], now));
    }
    Some((window, first))
}

/// Once a second (`crate::hostmem::second`).
pub(crate) fn second() {
    if !wanted() {
        return;
    }
    let Some(figures) = crate::cardmem::figures() else { return };
    let account = crate::hostmem::now();
    let seen = Look {
        unnamed: figures.used as i64 - account.total(Place::Card) as i64,
        used: figures.used,
        budget: figures.system,
    };
    let ended = look(&mut TRACK.lock().unwrap_or_else(|e| e.into_inner()), seen, Instant::now());
    let Some((window, first)) = ended else { return };
    let shared = crate::host::host_if_initialized()
        .and_then(|h| h.video_memory_groups())
        .map(|[_, shared]| (shared[1], shared[1] as i64 - account.total(Place::Pc) as i64));
    let allocators = crate::allocators::kept();
    let [made, loaded, ..] = crate::pipeline::host_counts();
    tracing::info!("{}", crate::hostmem::continued(&text(&window, first, shared, allocators, [made, loaded])));
}

fn mb(bytes: i64) -> i64 {
    bytes / (1 << 20)
}

/// The line. `first`: the first line's least and the time since it.
/// `shared`: the PC's memory shared with the card in use, and of it what no
/// pool names. `pipelines`: created, and of blobs.
fn text(
    window: &Window,
    first: Option<(i64, Duration)>,
    shared: Option<(u64, i64)>,
    allocators: crate::allocators::Kept,
    pipelines: [u64; 2],
) -> String {
    let [least, most] = window.unnamed.map(mb);
    let gained = first.map_or_else(
        || "the first line".to_owned(),
        |(was, ago)| format!("{:+} since the first line, {} min ago", mb(window.unnamed[0] - was), ago.as_secs() / 60),
    );
    let shared = shared.map_or_else(
        || "the system reports no figures of the PC's shared memory".to_owned(),
        |(used, unnamed)| format!("the PC's memory shared with the card {}, in no pool {}", mb(used as i64), mb(unnamed)),
    );
    format!(
        "the card's memory in no pool of the layer, MB (LEONIDA_CARD_UNNAMED): least {least}, most {most} over {} looks, \
         {gained}; {shared}; the card's use {} to {}, the system's budget {} to {}, the use over it in {} looks; \
         command allocators alive {}, {} of them reset and free, the most lists each held between two resets {} in all; \
         pipelines asked for since the start: made {}, from their blob {}",
        window.looks,
        mb(window.used[0] as i64),
        mb(window.used[1] as i64),
        mb(window.budget[0] as i64),
        mb(window.budget[1] as i64),
        window.over,
        allocators.alive,
        allocators.free,
        allocators.fullest,
        pipelines[0],
        pipelines[1],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: i64 = 1 << 20;

    fn at(unnamed: i64, used: i64, budget: i64) -> Look {
        Look { unnamed: unnamed * MB, used: (used * MB) as u64, budget: (budget * MB) as u64 }
    }

    fn fresh() -> Track {
        Track { window: Window::EMPTY, since: None, first: None }
    }

    #[test]
    fn a_window_keeps_the_least_and_the_most_and_counts_the_looks_over_the_budget() {
        let mut w = Window::EMPTY;
        w.add(at(861, 7_044, 7_038));
        w.add(at(1_003, 7_151, 6_465));
        w.add(at(870, 6_971, 7_061));
        assert_eq!((w.looks, w.over), (3, 2));
        assert_eq!(w.unnamed.map(mb), [861, 1_003]);
        assert_eq!(w.used.map(|b| mb(b as i64)), [6_971, 7_151]);
        assert_eq!(w.budget.map(|b| mb(b as i64)), [6_465, 7_061]);
    }

    #[test]
    fn a_line_ends_a_minute_and_the_next_begins_afresh() {
        let mut track = fresh();
        let start = Instant::now();
        for s in 0..60 {
            assert!(look(&mut track, at(700, 6_000, 7_000), start + Duration::from_secs(s)).is_none());
        }
        let (window, first) = look(&mut track, at(690, 6_000, 7_000), start + EVERY).expect("a minute's looks");
        assert_eq!((window.looks, mb(window.unnamed[0])), (61, 690));
        assert!(first.is_none(), "nothing to compare the first line with");
        assert_eq!(track.window, Window::EMPTY);
        // The second line compares with the first one's least.
        for s in 61..120 {
            assert!(look(&mut track, at(750, 6_000, 7_000), start + Duration::from_secs(s)).is_none());
        }
        let (window, first) = look(&mut track, at(760, 6_000, 7_000), start + 2 * EVERY).expect("a second line");
        assert_eq!((window.looks, mb(window.unnamed[0])), (60, 750));
        assert_eq!(first, Some((690 * MB, EVERY)));
    }

    #[test]
    fn the_line_says_what_was_gained_and_which_counts_moved() {
        let mut w = Window::EMPTY;
        w.add(at(1_058, 7_363, 6_928));
        let kept = crate::allocators::Kept { alive: 212, free: 31, fullest: 540 };
        let shared = Some((926 << 20, -67 * MB));
        let said = text(&w, Some((714 * MB, Duration::from_secs(545))), shared, kept, [12, 4_667]);
        assert!(said.contains("least 1058, most 1058 over 1 looks, +344 since the first line, 9 min ago"), "{said}");
        assert!(said.contains("shared with the card 926, in no pool -67"), "{said}");
        assert!(said.contains("the use over it in 1 looks"), "{said}");
        assert!(said.contains("alive 212, 31 of them reset and free"), "{said}");
        assert!(said.contains("540 in all"), "{said}");
        assert!(said.ends_with("made 12, from their blob 4667"), "{said}");
        let first = text(&w, None, None, kept, [0, 0]);
        assert!(first.contains("over 1 looks, the first line;"), "{first}");
        assert!(crate::hostmem::continued(&said).lines().all(|l| l.len() <= 200));
    }
}
