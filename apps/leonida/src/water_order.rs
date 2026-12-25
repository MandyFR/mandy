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
//! So a pass that would be the second of its turn waits for the next turn,
//! [`LONGEST`] at most. It takes none of the title's locks and moves none of
//! its records. Where the two never cross, nothing ever waits: a pass costs
//! one count. Where the turns stop and the passes go on (or a view of its own
//! has water), a wait is in vain: after [`IN_VAIN`] of those in a row none is
//! tried for the next [`REST`] turns.
//!
//! On by default. `LEONIDA_WATER_ORDER=0` leaves the title's order;
//! `LEONIDA_WATER_ORDER=probe` too, and says the counts every [`SAY_EVERY`]
//! turns: one pass a turn is the console's order; turns that had two, with as
//! many that had none, are the defect. On, the first line is said, then those
//! of the turns that were not all in order.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use leonida_loader::callhook::{Regs, redirect_call};

/// The longest a pass waits for a turn.
const LONGEST: Duration = Duration::from_millis(2);
/// How long it looks without giving up its processor.
const SPIN: Duration = Duration::from_micros(30);
/// So many waits in a row whose turn did not come, and none is tried for so
/// many turns.
const IN_VAIN: u32 = 8;
const REST: u32 = 600;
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
        Some("0" | "off" | "false" | "no") => Mode::Off,
        Some("probe") => Mode::Probe,
        _ => Mode::Wait,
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
    /// Waits in vain since the last that was not, and the turn before which
    /// none is tried again.
    in_vain: AtomicU32,
    rests_until: AtomicU32,
}

impl Order {
    const fn new() -> Self {
        Self {
            turns: AtomicU32::new(0),
            passes: AtomicU32::new(0),
            had: [const { AtomicU32::new(0) }; 4],
            waited: [const { AtomicU64::new(0) }; 3],
            in_vain: AtomicU32::new(0),
            rests_until: AtomicU32::new(0),
        }
    }

    /// A pass begins: with `wait`, one that is not the first since the last
    /// turn waits for the next.
    fn pass(&self, wait: Option<Duration>) {
        let turn = self.turns.load(Ordering::Acquire);
        if let Some(longest) = wait
            && self.passes.load(Ordering::Acquire) > 0
            && turn.wrapping_sub(self.rests_until.load(Ordering::Relaxed)) as i32 >= 0
        {
            let began = Instant::now();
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
            if came {
                self.in_vain.store(0, Ordering::Relaxed);
            } else if self.in_vain.fetch_add(1, Ordering::Relaxed) + 1 >= IN_VAIN {
                self.in_vain.store(0, Ordering::Relaxed);
                self.rests_until.store(turn.wrapping_add(REST), Ordering::Relaxed);
            }
        }
        self.passes.fetch_add(1, Ordering::AcqRel);
    }

    /// The banks have been turned over; the line's text when one is due:
    /// `always`, or the first and then those with something to say.
    fn turned(&self, always: bool) -> Option<String> {
        let passes = self.passes.swap(0, Ordering::AcqRel) as usize;
        self.had[passes.min(self.had.len() - 1)].fetch_add(1, Ordering::Relaxed);
        let turns = self.turns.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        if !turns.is_multiple_of(SAY_EVERY) {
            return None;
        }
        let [none, one, two, more] = self.had.each_ref().map(|n| n.swap(0, Ordering::Relaxed));
        let [waited, in_vain, micros] = self.waited.each_ref().map(|n| n.swap(0, Ordering::Relaxed));
        // (Under the menus and while a place loads there is no water pass: turns without one alone say nothing.)
        if !always && turns != SAY_EVERY && two + more == 0 && waited == 0 {
            return None;
        }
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
    if let Some(line) = ORDER.turned(MODE.get() == Some(&Mode::Probe)) {
        tracing::info!("{line}");
    }
}

/// Places both hooks in the image at `base` unless `LEONIDA_WATER_ORDER` says
/// no, if there is a table for its build. Call before the title runs.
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
    fn the_switch_is_on_unless_told() {
        for on in [None, Some(""), Some("1"), Some("ON"), Some("2")] {
            assert_eq!(mode_of(on), Mode::Wait, "{on:?}");
        }
        assert_eq!(mode_of(Some(" Probe ")), Mode::Probe);
        assert_eq!([mode_of(Some("0")), mode_of(Some("Off"))], [Mode::Off; 2]);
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
            assert_eq!(order.turned(true), None);
        }
        order.pass(None);
        order.pass(None);
        order.turned(true);
        order.turned(true);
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
                order.turned(true);
            });
            order.pass(Some(Duration::from_secs(5)));
        });
        // It went into the next turn.
        order.turned(true);
        assert_eq!(had(&order), [0, 2, 0, 0]);
        // With no turn to come: not for ever.
        order.pass(Some(LONGEST));
        order.pass(Some(LONGEST));
        let waited = order.waited.each_ref().map(|n| n.load(Ordering::Relaxed));
        assert_eq!((waited[0], waited[1]), (2, 1));
        assert!(waited[2] >= 20_000);
    }

    #[test]
    fn turns_that_do_not_come_are_not_waited_for_again_and_again() {
        let order = Order::new();
        let waits = || order.waited[0].load(Ordering::Relaxed) as u32;
        let brief = Some(Duration::from_micros(50));
        for _ in 0..100 {
            order.pass(brief);
        }
        assert_eq!(waits(), IN_VAIN);
        // The turns are back: after a while a pass that comes too early waits again.
        for _ in 0..REST - 1 {
            order.turned(false);
        }
        order.pass(brief);
        order.pass(brief);
        assert_eq!(waits(), IN_VAIN);
        order.turned(false);
        order.pass(brief);
        order.pass(brief);
        assert_eq!(waits(), IN_VAIN + 1);
    }

    #[test]
    fn a_line_is_said_first_and_then_where_the_order_was_lost() {
        let order = Order::new();
        let half = |two: bool| {
            let mut said = None;
            for i in 0..SAY_EVERY {
                order.pass(None);
                if two && i == 5 {
                    order.pass(None);
                }
                said = order.turned(false).or(said);
            }
            said
        };
        assert!(half(false).unwrap().contains("1800 had one water pass"));
        assert_eq!(half(false), None);
        assert!(half(true).unwrap().contains("1799 had one water pass, 0 none, 1 two"));
        assert_eq!(half(false), None);
    }

    #[test]
    fn the_line_says_the_counts_and_starts_again() {
        let order = Order::new();
        let mut lines = Vec::new();
        for i in 0..2 * SAY_EVERY {
            for _ in 0..[1, 2, 0][(i % 3) as usize] {
                order.pass(None);
            }
            lines.extend(order.turned(true));
        }
        assert_eq!(lines.len(), 2);
        assert!(lines[1].contains("600 had one water pass, 600 none, 600 two, 0 more"), "{}", lines[1]);
    }
}
