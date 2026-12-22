//! The order of the title's water pass against the turn of its lists of what
//! stirs the water (`leonida_game::hooks::WaterOrder`,
//! `LEONIDA_WATER_ORDER`).
//!
//! What stirs small water (pools, fountains: foam, ripples) is kept as
//! records in two banks: one is written while the other is read, and once a
//! frame a job turns them over and empties the one to write next. The render
//! side's water pass adds its records from a recording thread, and nothing
//! orders the two: it is after the frame's turn on the console because that
//! is how long things take there. A pass that comes before its frame's turn
//! adds to the bank the last pass already filled: that bank is shown with two
//! frames' records and the next with none, which is foam and ripples that
//! double and drop out from one frame to the next.
//!
//! - `LEONIDA_WATER_ORDER=probe` changes nothing in the title and counts, for
//!   every turn, the passes since the one before. One each is the console's
//!   order; two or more, with as many turns that had none, is the defect.
//! - `LEONIDA_WATER_ORDER=1` also makes a pass that would be the second of
//!   its turn wait for the next turn, [`LONGEST`] at most. It takes none of
//!   the title's locks and moves none of its records; a turn that does not
//!   come is not waited for longer than that, and the pass goes on as before.
//!
//! Off by default: how often the two cross here is not known, and the wait is
//! a recording thread's. One line every [`SAY_EVERY`] turns says the counts.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use leonida_loader::callhook::{Regs, redirect_call};

/// The longest a pass waits for a turn.
const LONGEST: Duration = Duration::from_millis(2);
/// How long it looks without giving up its processor.
const SPIN: Duration = Duration::from_micros(30);
/// The turns between two lines (half a minute at 60 frames a second).
const SAY_EVERY: u32 = 1800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    /// Counts only.
    Probe,
    /// Counts, and a second pass waits.
    Wait,
}

/// What `LEONIDA_WATER_ORDER` asks for.
fn mode_of(value: Option<&str>) -> Mode {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "on" | "true" | "yes") => Mode::Wait,
        Some("probe") => Mode::Probe,
        _ => Mode::Off,
    }
}

static MODE: OnceLock<Mode> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

/// How passes fall between turns.
struct Order {
    /// Turns since the start.
    turns: AtomicU32,
    /// Passes since the last turn.
    passes: AtomicU32,
    /// Turns since the last line that had no pass, one, two, more.
    had: [AtomicU32; 4],
    /// Passes that waited since the last line, those whose turn did not come,
    /// and the microseconds.
    waited: [AtomicU64; 3],
}

impl Order {
    const fn new() -> Self {
        Self {
            turns: AtomicU32::new(0),
            passes: AtomicU32::new(0),
            had: [const { AtomicU32::new(0) }; 4],
            waited: [const { AtomicU64::new(0) }; 3],
        }
    }

    /// A pass begins: with `wait`, one that is not the first since the last
    /// turn waits for the next.
    fn pass(&self, wait: Option<Duration>) {
        if let Some(longest) = wait
            && self.passes.load(Ordering::Acquire) > 0
        {
            let (began, turn) = (Instant::now(), self.turns.load(Ordering::Acquire));
            let came = loop {
                if self.turns.load(Ordering::Acquire) != turn {
                    break true;
                }
                let spent = began.elapsed();
                if spent >= longest {
                    break false;
                }
                if spent < SPIN {
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
            };
            self.waited[0].fetch_add(1, Ordering::Relaxed);
            self.waited[1].fetch_add(u64::from(!came), Ordering::Relaxed);
            self.waited[2].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
        self.passes.fetch_add(1, Ordering::AcqRel);
    }

    /// The banks have been turned over; the line's text when one is due.
    fn turned(&self) -> Option<String> {
        let passes = self.passes.swap(0, Ordering::AcqRel) as usize;
        self.had[passes.min(self.had.len() - 1)].fetch_add(1, Ordering::Relaxed);
        let turns = self.turns.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        if !turns.is_multiple_of(SAY_EVERY) {
            return None;
        }
        let [none, one, two, more] = self.had.each_ref().map(|n| n.swap(0, Ordering::Relaxed));
        let [waited, in_vain, micros] = self.waited.each_ref().map(|n| n.swap(0, Ordering::Relaxed));
        Some(format!(
            "water order: of the last {SAY_EVERY} turns of the water's lists, {one} had one water pass, {none} none, \
             {two} two, {more} more; passes that waited for a turn: {waited} ({in_vain} in vain), {:.2} ms in all",
            micros as f64 / 1e3
        ))
    }
}

static ORDER: Order = Order::new();

/// Runs before the title's water pass, on its thread.
unsafe extern "C" fn before_pass(_: *mut Regs) {
    ORDER.pass((MODE.get() == Some(&Mode::Wait)).then_some(LONGEST));
}

/// The title's turn, then the count: a pass let go by it finds the new bank.
extern "system" fn turn(lists: usize) {
    // SAFETY: stored by the detour before this hook can be reached; the title's own function and argument.
    let original: extern "system" fn(usize) = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    original(lists);
    if let Some(line) = ORDER.turned() {
        tracing::info!("{line}");
    }
}

/// Places both hooks in the image at `base` if `LEONIDA_WATER_ORDER` asks for
/// them and there is a table for its build. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let mode = mode_of(std::env::var("LEONIDA_WATER_ORDER").ok().as_deref());
    if mode == Mode::Off {
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.water_order) else {
        return;
    };
    let _ = MODE.set(mode);
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title code runs yet: a function's
    // entry of whole instructions, none of them relative, and a call, both compared before they are changed.
    let placed = unsafe {
        leonida_loader::detour(
            base + table.turn.rva,
            &table.turn.entry,
            table.turn.rip_relative,
            turn as *const () as usize,
            &ORIGINAL,
        )
        .map_err(|e| e.to_string())
        .and_then(|()| {
            redirect_call(base + table.pass.rva, base + table.pass.target, before_pass).map_err(|e| e.to_string())
        })
    };
    match placed {
        Ok(()) => tracing::info!(?mode, "hook: the order of the water pass against its lists' turn (LEONIDA_WATER_ORDER)"),
        Err(e) => tracing::warn!("water order: not placed ({e})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_off_unless_asked() {
        for off in [None, Some(""), Some("0"), Some("off"), Some("2")] {
            assert_eq!(mode_of(off), Mode::Off, "{off:?}");
        }
        assert_eq!(mode_of(Some(" Probe ")), Mode::Probe);
        assert_eq!([mode_of(Some("1")), mode_of(Some("ON"))], [Mode::Wait; 2]);
    }

    fn had(order: &Order) -> [u32; 4] {
        order.had.each_ref().map(|n| n.load(Ordering::Relaxed))
    }

    #[test]
    fn a_pass_before_its_turn_is_two_in_one_and_none_in_the_next() {
        let order = Order::new();
        // In order; then one that comes early, and its frame's turn.
        for _ in 0..3 {
            order.pass(None);
            assert_eq!(order.turned(), None);
        }
        order.pass(None);
        order.pass(None);
        order.turned();
        order.turned();
        assert_eq!(had(&order), [1, 3, 1, 0]);
    }

    #[test]
    fn a_second_pass_waits_for_the_turn_and_never_for_long() {
        let order = Order::new();
        let start = Instant::now();
        order.pass(Some(Duration::from_secs(5)));
        assert!(start.elapsed() < Duration::from_secs(1), "the first of a turn does not wait");
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(20));
                order.turned();
            });
            order.pass(Some(Duration::from_secs(5)));
        });
        // It went into the next turn.
        order.turned();
        assert_eq!(had(&order), [0, 2, 0, 0]);
        // With no turn to come: not for ever.
        order.pass(Some(LONGEST));
        order.pass(Some(LONGEST));
        let waited = order.waited.each_ref().map(|n| n.load(Ordering::Relaxed));
        assert_eq!((waited[0], waited[1]), (2, 1));
        assert!(waited[2] >= 20_000);
    }

    #[test]
    fn the_line_says_the_counts_and_starts_again() {
        let order = Order::new();
        let mut lines = Vec::new();
        for i in 0..2 * SAY_EVERY {
            for _ in 0..[1, 2, 0][(i % 3) as usize] {
                order.pass(None);
            }
            lines.extend(order.turned());
        }
        assert_eq!(lines.len(), 2);
        assert!(lines[1].contains("600 had one water pass, 600 none, 600 two, 0 more"), "{}", lines[1]);
    }
}
