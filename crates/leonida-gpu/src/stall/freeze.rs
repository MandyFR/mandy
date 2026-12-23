//! One line for each frame that took two seconds or more, from the thread that watches for stalls.
//!
//! A frame that stood for five seconds left nothing in the log: a stall is said after twenty. A late frame is looked at
//! ten times a second, at what every thread of ours notes that it waits for, and what was seen is said when it ends: the
//! longest wait of each kind by thread. Nothing noted says that the wait is not one of ours. A frame that comes in time
//! is not looked at, and a look takes no lock and asks nothing of the driver.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::fmt::Write;
use std::sync::atomic::Ordering::Relaxed;

use super::{Doing, SLOT, SLOTS, Slot, TAKEN, name_of, now_ms};

/// How late a frame is when it is looked at, and when it is said.
const LATE_MS: u64 = 500;
const FROZEN_MS: u64 = 2000;
/// Waits named in a line, longest first.
const NAMED: usize = 8;
/// Lines a run has at most.
const LINES: u32 = 200;

/// What was seen of the frame under way.
#[derive(Default)]
pub(super) struct Freeze {
    /// The longest of each kind of wait, by thread.
    waits: Vec<(u32, Doing, u64)>,
    ram_free: Option<u64>,
    said: u32,
}

impl Freeze {
    /// Looks at the frame under way, begun `ms` ago.
    pub(super) fn look(&mut self, ms: u64) {
        if ms < LATE_MS {
            return;
        }
        self.slots(&SLOT[..(TAKEN.load(Relaxed) as usize).min(SLOTS)], now_ms(), ms);
        self.ram_free = [self.ram_free, crate::host::available_physical_ram()].into_iter().flatten().min();
    }

    /// The waits in `slots` at `now`, of which only the part inside the frame counts, begun `frame` ms ago.
    fn slots(&mut self, slots: &[Slot], now: u64, frame: u64) {
        for slot in slots {
            let (thread, noted) = (slot.thread.load(Relaxed), slot.what.load(Relaxed));
            let ms = now.saturating_sub(slot.since.load(Relaxed)).min(frame);
            let what = Doing::from(noted);
            // (Noted anew in between: the time may be the other wait's.)
            if matches!(what, Doing::Nothing | Doing::Idle) || slot.what.load(Relaxed) != noted {
                continue;
            }
            match self.waits.iter_mut().find(|w| (w.0, w.1) == (thread, what)) {
                Some(wait) => wait.2 = wait.2.max(ms),
                None => self.waits.push((thread, what, ms)),
            }
        }
    }

    /// The frame ended after `ms`: what to say of it, if it was that long. What was seen of it is forgotten.
    pub(super) fn ended(&mut self, frame: u64, ms: u64) -> Option<String> {
        if ms < LATE_MS {
            return None;
        }
        let seen = std::mem::take(self);
        self.said = seen.said;
        if ms < FROZEN_MS || self.said >= LINES {
            return None;
        }
        self.said += 1;
        Some(seen.line(&format!("frame {frame} took {ms} ms")))
    }

    /// The frame has not ended after `ms`, and the run may not outlive it.
    pub(super) fn lasts(&self, frame: u64, ms: u64) -> String {
        self.line(&format!("frame {frame} has not ended after {ms} ms"))
    }

    fn line(&self, what: &str) -> String {
        let mut waits = self.waits.clone();
        waits.sort_by_key(|w| std::cmp::Reverse(w.2));
        let mut out = format!("freeze: {what}; longest waits of ours:");
        for (thread, what, ms) in waits.iter().take(NAMED) {
            let _ = write!(out, " {what:?} {ms} ms (thread {thread} \"{}\"),", name_of(*thread));
        }
        match waits.len() {
            0 => out.push_str(" none noted"),
            n => _ = write!(out, " {} more", n.saturating_sub(NAMED)),
        }
        match self.ram_free {
            Some(bytes) => _ = write!(out, "; free RAM at the least {} MB", bytes >> 20),
            None => out.push_str("; free RAM not known"),
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_frame_keeps_the_longest_of_each_wait_by_thread() {
        let slots = [Slot::free(), Slot::free()];
        let note = |i: usize, what: Doing, since: u64| {
            slots[i].thread.store(i as u32 + 1, Relaxed);
            slots[i].what.store(what as u32, Relaxed);
            slots[i].since.store(since, Relaxed);
        };
        let mut seen = Freeze::default();
        note(0, Doing::CardWait, 1000);
        note(1, Doing::Idle, 0);
        seen.slots(&slots, 1700, 5000);
        // A second one of the same thread, shorter, and one of the other thread's.
        note(0, Doing::CardWait, 1600);
        note(1, Doing::PipelineMake, 1100);
        seen.slots(&slots, 2000, 5000);
        note(0, Doing::Nothing, 0);
        seen.slots(&slots, 2100, 5000);
        assert_eq!(seen.waits, [(1, Doing::CardWait, 700), (2, Doing::PipelineMake, 1000)]);
        // Begun long before the frame: the frame's part.
        let mut seen = Freeze::default();
        note(1, Doing::GuardsLock, 0);
        seen.slots(&slots, 9000, 600);
        assert_eq!(seen.waits, [(2, Doing::GuardsLock, 600)]);
    }

    #[test]
    fn a_frame_is_said_from_two_seconds_on_and_then_forgotten() {
        let mut seen = Freeze::default();
        seen.look(LATE_MS - 1);
        assert!(seen.waits.is_empty() && seen.ram_free.is_none(), "in time: not looked at");
        let late = |waits: &[(u32, Doing, u64)]| Freeze { waits: waits.to_vec(), ..Default::default() };
        assert_eq!(late(&[(1, Doing::CardWait, 1900)]).ended(7, FROZEN_MS - 1), None);
        let mut seen = late(&[(1, Doing::CardWait, 1900)]);
        let line = seen.ended(7, 2400).unwrap();
        assert!(line.starts_with("freeze: frame 7 took 2400 ms; longest waits of ours: CardWait 1900 ms"), "{line}");
        // Nothing of it is left for the next one.
        assert!(seen.ended(8, 3000).unwrap().contains("none noted; free RAM not known"));
        seen.said = LINES;
        assert_eq!(seen.ended(9, 3000), None);
        assert_eq!(seen.said, LINES);
    }

    #[test]
    fn a_line_names_the_longest_waits_first() {
        let waits = (1..=NAMED as u64 + 2).map(|i| (0, Doing::LineWait, i * 100)).chain([(0, Doing::CardWait, 2100)]);
        let seen = Freeze { waits: waits.collect(), ram_free: Some(300 << 20), said: 0 };
        let line = seen.lasts(7, 20_000);
        assert!(line.starts_with("freeze: frame 7 has not ended after 20000 ms; longest waits of ours: CardWait 2100 ms (thread 0 \""), "{line}");
        assert!(line.contains("LineWait 1000 ms") && !line.contains("LineWait 300 ms"), "{line}");
        assert!(line.ends_with(", 3 more; free RAM at the least 300 MB"), "{line}");
    }
}
