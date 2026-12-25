//! The menu painted by a thread of its own.
//!
//! Its cards take several milliseconds of the processor on a large output, and
//! each move of the mouse over them is a new painting. That was done by the thread
//! that presents, which held the frame meanwhile. Now a present asks for the
//! painting it lacks and shows the one before until the new one is there, pixels
//! in their buffer and all.
//!
//! - Only the newest is painted. One that is done is shown even if a newer was
//!   asked for since: a mouse that never rests still sees its way.
//! - A click aims at what the player sees: each painting goes with the word that
//!   says where its cards are ([`PresentAck`]), and that is only given once this
//!   very painting was presented. A painting of cards that have changed since is
//!   refused by who takes the word (its stamp).
//! - None is shown that was asked for before the menu was hidden.

use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use super::copy::Filled;
use super::*;

/// What a painting is made for: the output's size, its format and how the window squeezes it.
pub(super) type Output = (u32, u32, i32, (u32, u32));

struct Ask {
    number: u64,
    output: Output,
    paint: TrackedPainter,
}

/// A painting that is done and lies in a buffer.
pub(super) struct Made {
    pub(super) number: u64,
    output: Output,
    pub(super) filled: Filled,
    pub(super) ack: PresentAck,
}

struct Desk {
    /// What was asked for last, not asked again.
    asked: Option<(u64, Output)>,
    next: Option<Ask>,
    made: Option<Made>,
    /// The last number there was as the menu was hidden.
    gone: u64,
}

static DESK: Mutex<Desk> = Mutex::new(Desk { asked: None, next: None, made: None, gone: 0 });
static WORK: Condvar = Condvar::new();

fn desk() -> MutexGuard<'static, Desk> {
    DESK.lock().unwrap_or_else(|e| e.into_inner())
}

impl Desk {
    /// The painting to show in place of the one numbered `drawn`, if it is there; that of `wanted` is asked for unless
    /// it was.
    fn newest(&mut self, drawn: u64, wanted: Option<(u64, TrackedPainter)>, output: Output) -> Option<Made> {
        if let Some((number, paint)) = wanted
            && number != drawn
            && self.asked != Some((number, output))
        {
            self.asked = Some((number, output));
            self.next = Some(Ask { number, output, paint });
        }
        self.made.take().filter(|made| made.output == output && made.number > drawn)
    }

    /// A painting `made` for `ask` (none: it could not be), taken if the menu still shows and its output is the same.
    fn done(&mut self, (number, output): (u64, Output), made: Option<Made>) {
        match made {
            Some(made) if number > self.gone && self.asked.is_some_and(|(_, now)| now == output) => self.made = Some(made),
            // (Asked again by the next present.)
            None if self.asked == Some((number, output)) => self.asked = None,
            _ => {}
        }
    }

    fn let_go(&mut self, last: u64) {
        *self = Desk { asked: None, next: None, made: None, gone: last };
    }
}

/// The painting a present shows in place of the one numbered `drawn`: the newest that is done for `output`, once.
pub(super) fn newest(drawn: u64, output: Output) -> Option<Made> {
    let wanted = {
        let panel = SLOTS[Place::Middle as usize].panel.lock().unwrap_or_else(|e| e.into_inner());
        match panel.as_ref() {
            Some((number, Content::Tracked(paint))) => Some((*number, paint.clone())),
            _ => None,
        }
    };
    let mut desk = desk();
    let made = desk.newest(drawn, wanted, output);
    if desk.next.is_some() {
        WORK.notify_one();
    }
    made
}

/// Whether the menu is painted here: asked for ([`apart`]), and the thread is there, started by the first who asks.
/// Without one the thread that presents paints it, as before: a menu that takes the mouse is always seen.
pub(super) fn here() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    apart()
        && *STARTED.get_or_init(|| {
            std::thread::Builder::new()
                .name("leonida-menu-painter".into())
                .spawn(work)
                .inspect_err(|e| tracing::warn!("overlay: no thread to paint the menu, the one that presents does ({e})"))
                .is_ok()
        })
}

/// The menu is hidden: what was painted, or is being, is not shown, up to the one numbered `last`.
pub(super) fn let_go(last: u64) {
    desk().let_go(last);
}

fn work() {
    loop {
        let ask = {
            let mut desk = desk();
            loop {
                match desk.next.take() {
                    Some(ask) => break ask,
                    None => desk = WORK.wait(desk).unwrap_or_else(|e| e.into_inner()),
                }
            }
        };
        let which = (ask.number, ask.output);
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| paint(ask))).unwrap_or(None);
        desk().done(which, made);
    }
}

fn paint(ask: Ask) -> Option<Made> {
    let host = crate::host::host_if_initialized()?;
    let (width, height, format, squeeze) = ask.output;
    let start = Instant::now();
    let (sheet, ack) = (ask.paint)(width, height)?;
    let drawing = Drawing::of(sheet, (width, height), (squeeze.0 as f32 / 4096.0, squeeze.1 as f32 / 4096.0))?;
    let filled = copy::fill(host, windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(format), &drawing)?;
    told::painted(true, start.elapsed(), filled.bytes(), (width, height));
    Some(Made { number: ask.number, output: ask.output, filled, ack })
}

/// What the menu's picture cost while it was open, told as it closes.
pub(super) mod told {
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    struct Told {
        /// By the thread for it.
        apart: bool,
        paintings: u32,
        time: Duration,
        most: Duration,
        bytes: u64,
        /// The bytes read by a picture shown, from the PC's memory and from the card's, and the pictures.
        pc: (u32, u64),
        card: (u32, u64),
        output: (u32, u32),
    }

    static TOLD: Mutex<Option<Told>> = Mutex::new(None);

    fn note(f: impl FnOnce(&mut Told)) {
        f(TOLD.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default());
    }

    pub(in crate::overlay) fn painted(apart: bool, took: Duration, bytes: u64, output: (u32, u32)) {
        note(|t| {
            t.apart = apart;
            t.paintings += 1;
            t.time += took;
            t.most = t.most.max(took);
            t.bytes += bytes;
            t.output = output;
        });
    }

    /// A picture was shown with the menu over it, read from the card's memory or the PC's.
    pub(in crate::overlay) fn read(on_card: bool, bytes: u64) {
        note(|t| {
            let from = if on_card { &mut t.card } else { &mut t.pc };
            from.0 += 1;
            from.1 += bytes;
        });
    }

    fn line(t: &Told) -> String {
        let mb = |bytes: u64| bytes as f64 / (1u64 << 20) as f64;
        let ms = |time: Duration| time.as_secs_f64() * 1e3;
        format!(
            "the menu over {}x{}: painted {} times by {}, {:.1} ms each ({:.1} at most), {:.1} MB each; \
             read {} times from the PC's memory ({:.0} MB over the bus) and {} times from the card's",
            t.output.0, t.output.1, t.paintings, if t.apart { "a thread of its own" } else { "the thread that presents" },
            ms(t.time) / f64::from(t.paintings.max(1)), ms(t.most), mb(t.bytes) / f64::from(t.paintings.max(1)),
            t.pc.0, mb(t.pc.1), t.card.0,
        )
    }

    /// Says it in the log, and starts anew.
    pub(in crate::overlay) fn close() {
        if let Some(t) = TOLD.lock().unwrap_or_else(|e| e.into_inner()).take() {
            tracing::info!("{}", line(&t));
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_line_says_what_crossed_the_bus() {
            let ms = Duration::from_millis;
            let t = Told {
                apart: true, paintings: 4, time: ms(48), most: ms(20), bytes: 48 << 20, pc: (8, 96 << 20), card: (120, 1440 << 20), output: (3840, 2160),
            };
            assert_eq!(
                line(&t),
                "the menu over 3840x2160: painted 4 times by a thread of its own, 12.0 ms each (20.0 at most), 12.0 MB each; \
                 read 8 times from the PC's memory (96 MB over the bus) and 120 times from the card's"
            );
            assert!(line(&Told::default()).contains("painted 0 times by the thread that presents, 0.0 ms each"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: Output = (1920, 1080, 28, (4096, 4096));
    const LARGE: Output = (3840, 2160, 28, (4096, 4096));

    fn a_painter() -> TrackedPainter {
        Arc::new(|_, _| None)
    }

    fn made(number: u64, output: Output) -> Option<Made> {
        Some(Made { number, output, filled: Filled::nothing(), ack: Arc::new(|| {}) })
    }

    fn new_desk() -> Desk {
        Desk { asked: None, next: None, made: None, gone: 0 }
    }

    #[test]
    fn a_painting_is_asked_for_once_and_shown_once() {
        let mut desk = new_desk();
        assert!(desk.newest(0, Some((5, a_painter())), OUT).is_none(), "nothing yet: what was shown stays");
        assert_eq!(desk.next.take().map(|a| a.number), Some(5));
        assert!(desk.newest(0, Some((5, a_painter())), OUT).is_none());
        assert!(desk.next.is_none(), "asked already");
        desk.done((5, OUT), made(5, OUT));
        assert_eq!(desk.newest(0, Some((5, a_painter())), OUT).map(|m| m.number), Some(5));
        assert!(desk.newest(5, Some((5, a_painter())), OUT).is_none() && desk.next.is_none());
    }

    #[test]
    fn only_the_newest_is_painted_and_one_done_meanwhile_is_shown() {
        let mut desk = new_desk();
        desk.newest(0, Some((5, a_painter())), OUT);
        desk.next.take();
        // The mouse moves on while 5 is painted: of 6 and 7 only the last.
        desk.newest(0, Some((6, a_painter())), OUT);
        desk.newest(0, Some((7, a_painter())), OUT);
        desk.done((5, OUT), made(5, OUT));
        assert_eq!(desk.newest(0, Some((7, a_painter())), OUT).map(|m| m.number), Some(5));
        assert_eq!(desk.next.take().map(|a| a.number), Some(7));
    }

    #[test]
    fn a_painting_for_another_output_or_a_menu_since_hidden_is_not_shown() {
        let mut desk = new_desk();
        desk.newest(0, Some((5, a_painter())), OUT);
        desk.newest(0, Some((5, a_painter())), LARGE);
        assert_eq!(desk.next.take().map(|a| a.output), Some(LARGE), "asked again for the new size");
        desk.done((5, OUT), made(5, OUT));
        assert!(desk.made.is_none());
        desk.let_go(5);
        desk.done((5, LARGE), made(5, LARGE));
        assert!(desk.made.is_none());
        // Shown again before the old one was done.
        desk.newest(0, Some((6, a_painter())), LARGE);
        desk.done((5, LARGE), made(5, LARGE));
        assert!(desk.made.is_none());
        desk.done((6, LARGE), made(6, LARGE));
        assert!(desk.newest(0, Some((6, a_painter())), LARGE).is_some());
    }

    #[test]
    fn one_that_could_not_be_painted_is_asked_for_again() {
        let mut desk = new_desk();
        desk.newest(0, Some((5, a_painter())), OUT);
        desk.next.take();
        desk.done((5, OUT), None);
        desk.newest(0, Some((5, a_painter())), OUT);
        assert!(desk.next.is_some());
    }
}
