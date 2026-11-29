//! Leonida: the pads the title sees, written to a file and played back from one, so a game run needs nobody at
//! the controls and two runs (an A/B) get the same input. Adapted from trustno1-coder/VIctory-NVIDIA 1082df39e
//! (GPL-3.0), which taped the host pads; this one tapes what the title is handed, so play on the keyboard and
//! mouse (the stand-in pad) is taped too.
//!
//! - `LEONIDA_INPUT_RECORD=<file>` writes each change of a pad's reading, with the milliseconds since input
//!   started.
//! - `LEONIDA_INPUT_REPLAY=<file>` hands the title the file's readings at their times in place of the live pads;
//!   after the last line its readings stay (a line `ms slot -` lets go of a slot). It wins over
//!   `LEONIDA_INPUT_RECORD`.
//!
//! A line is `ms slot -` (no pad in that slot) or `ms slot buttons lt rt lx ly rx ry`, all hexadecimal, the
//! floats as their bits. Slots 0-3 are the host pads, 4 the keyboard's stand-in. In a replayed file a line
//! `wait` holds the readings until the file `<file>.go` exists (looked for four times a second at most); the line
//! after it plays at that moment and the ones after that keep their spacing, so a script can start the taped
//! play once a save has loaded, whatever the load took. Lines starting with `#`, and blank ones, are skipped.
//! A file of VIctory-NVIDIA's plays the same, but for the timing after a `wait`.
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::{PADS, PadState};

/// The pad devices the title can see: the host slots, then the keyboard's stand-in.
pub(super) type Pads = [Option<PadState>; PADS + 1];

const HEADER: &str = "# leonida pad tape: ms slot buttons lt rt lx ly rx ry (hex, floats as bits); `ms slot -`: no pad";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Wait,
    Set {
        ms: u64,
        slot: usize,
        pad: Option<PadState>,
    },
}

pub(super) enum Tape {
    Record { file: File, last: Option<Pads> },
    Replay(Replay),
}

pub(super) struct Replay {
    steps: Vec<Step>,
    at: usize,
    now: Pads,
    /// Our time minus the tape's: 0, or set when a `wait` ends so that the next step plays then.
    shift: i64,
    go: PathBuf,
    /// When `go` was last looked for.
    asked: Option<u64>,
}

impl Tape {
    /// The tape `LEONIDA_INPUT_REPLAY` or `LEONIDA_INPUT_RECORD` names, if any.
    pub(super) fn from_env() -> Option<Tape> {
        let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
        if let Some(path) = var("LEONIDA_INPUT_REPLAY") {
            return match Tape::replay(Path::new(&path)) {
                Ok(tape) => Some(tape),
                Err(e) => {
                    tracing::warn!(path = %Path::new(&path).display(), error = %e, "input replay: not read");
                    None
                }
            };
        }
        let path = var("LEONIDA_INPUT_RECORD")?;
        match Tape::record(Path::new(&path)) {
            Ok(tape) => {
                tracing::info!(path = %Path::new(&path).display(), "input recorded to a file");
                Some(tape)
            }
            Err(e) => {
                tracing::warn!(path = %Path::new(&path).display(), error = %e, "input record: not written");
                None
            }
        }
    }

    pub(super) fn record(path: &Path) -> std::io::Result<Tape> {
        let mut file = File::create(path)?;
        writeln!(file, "{HEADER}")?;
        Ok(Tape::Record { file, last: None })
    }

    pub(super) fn replay(path: &Path) -> std::io::Result<Tape> {
        Replay::open(path).map(Tape::Replay)
    }

    /// Called with each poll's pads, `ms` after input started: writes their changes, or puts the tape's
    /// readings in their place. A replay also returns the readings of each tape time that came due in this
    /// poll, with those times (ours, in ms), so a late poll still hands the title every edge in order and at
    /// its time.
    pub(super) fn apply(&mut self, ms: u64, pads: &mut Pads) -> Vec<(u64, Pads)> {
        match self {
            Tape::Replay(replay) => replay.apply(ms, pads),
            Tape::Record { file, last } => {
                for slot in 0..pads.len() {
                    if last.is_some_and(|last| last[slot] == pads[slot]) {
                        continue;
                    }
                    // Written unbuffered, line by line: a run that crashes keeps its tape up to the crash.
                    let _ = writeln!(file, "{}", text(ms, slot, pads[slot]));
                }
                *last = Some(*pads);
                Vec::new()
            }
        }
    }
}

impl Replay {
    fn open(path: &Path) -> std::io::Result<Replay> {
        let text = std::fs::read_to_string(path)?;
        let (steps, bad) = steps(&text);
        if bad > 0 {
            tracing::warn!(
                lines = bad,
                "input replay: lines that are not a step, skipped"
            );
        }
        tracing::info!(path = %path.display(), steps = steps.len(), "input replayed from a file");
        let mut go = path.as_os_str().to_owned();
        go.push(".go");
        Ok(Replay::new(steps, go.into()))
    }

    fn new(steps: Vec<Step>, go: PathBuf) -> Replay {
        Replay {
            steps,
            at: 0,
            now: [None; PADS + 1],
            shift: 0,
            go,
            asked: None,
        }
    }

    fn apply(&mut self, ms: u64, pads: &mut Pads) -> Vec<(u64, Pads)> {
        let playing = self.at < self.steps.len();
        let mut passed = Vec::new();
        // The time of the steps applied last; a step of another time keeps their readings first.
        let mut time: Option<i64> = None;
        while let Some(&step) = self.steps.get(self.at) {
            match step {
                Step::Wait => {
                    if self.asked.is_some_and(|asked| ms < asked + 250) {
                        break;
                    }
                    self.asked = Some(ms);
                    if !self.go.exists() {
                        break;
                    }
                    tracing::info!(ms, "input replay: wait over");
                    let next = self.steps[self.at + 1..].iter().find_map(|s| match s {
                        Step::Set { ms, .. } => Some(*ms),
                        Step::Wait => None,
                    });
                    self.shift = ms as i64 - next.unwrap_or(0) as i64;
                    self.asked = None;
                }
                Step::Set { ms: at, slot, pad } => {
                    let due = at as i64 + self.shift;
                    if due > ms as i64 {
                        break;
                    }
                    if let Some(t) = time.filter(|&t| t != due) {
                        passed.push((t.max(0) as u64, self.now));
                    }
                    time = Some(due);
                    self.now[slot] = pad;
                }
            }
            self.at += 1;
        }
        // The last due time too, so its readings get their tape time, not the poll's.
        if let Some(t) = time {
            passed.push((t.max(0) as u64, self.now));
        }
        *pads = self.now;
        if playing && self.at == self.steps.len() {
            tracing::info!(ms, "input replay: played out, its last readings stay");
        }
        passed
    }
}

/// One line of a tape.
fn text(ms: u64, slot: usize, pad: Option<PadState>) -> String {
    match pad {
        None => format!("{ms:x} {slot:x} -"),
        Some(p) => format!(
            "{ms:x} {slot:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x}",
            p.buttons,
            p.left_trigger.to_bits(),
            p.right_trigger.to_bits(),
            p.left_x.to_bits(),
            p.left_y.to_bits(),
            p.right_x.to_bits(),
            p.right_y.to_bits(),
        ),
    }
}

/// A tape's steps, and how many lines were neither a step nor skippable.
fn steps(text: &str) -> (Vec<Step>, usize) {
    let mut bad = 0;
    let steps = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let step = if l == "wait" {
                Some(Step::Wait)
            } else {
                step(l)
            };
            bad += usize::from(step.is_none());
            step
        })
        .collect();
    (steps, bad)
}

fn step(line: &str) -> Option<Step> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let ms = u64::from_str_radix(words.first()?, 16).ok()?;
    let slot = usize::from_str_radix(words.get(1)?, 16)
        .ok()
        .filter(|&s| s <= PADS)?;
    let pad = match &words[2..] {
        ["-"] => None,
        rest if rest.len() == 7 => {
            let v: Vec<u32> = rest
                .iter()
                .map(|w| u32::from_str_radix(w, 16))
                .collect::<Result<_, _>>()
                .ok()?;
            Some(PadState {
                buttons: v[0],
                left_trigger: f32::from_bits(v[1]),
                right_trigger: f32::from_bits(v[2]),
                left_x: f32::from_bits(v[3]),
                left_y: f32::from_bits(v[4]),
                right_x: f32::from_bits(v[5]),
                right_y: f32::from_bits(v[6]),
            })
        }
        _ => return None,
    };
    Some(Step::Set { ms, slot, pad })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(buttons: u32, left_x: f32) -> PadState {
        PadState {
            buttons,
            left_trigger: 0.25,
            right_trigger: 1.0,
            left_x,
            left_y: -1.0,
            right_x: 0.0,
            right_y: -0.0,
        }
    }

    #[test]
    fn a_line_reads_back_as_written() {
        let p = pad(0x4 | 0x400, -0.123_456_78);
        for (slot, pad) in [(0, Some(p)), (PADS, Some(p)), (2, None)] {
            assert_eq!(
                step(&text(0x1234, slot, pad)),
                Some(Step::Set {
                    ms: 0x1234,
                    slot,
                    pad
                })
            );
        }
        // Bit for bit, the sign of zero too.
        let Some(Step::Set {
            pad: Some(back), ..
        }) = step(&text(0, 0, Some(p)))
        else {
            panic!()
        };
        assert_eq!(back.right_y.to_bits(), (-0.0f32).to_bits());
    }

    #[test]
    fn lines_that_are_not_steps_are_skipped_and_counted() {
        let text = format!(
            "{HEADER}\n\n  # a note\nwait\n10 0 -\n10 5 -\n10 0 4 0 0\n10 0 4 0 0 0 0 0 0 0\nzz 0 -\n10 0 4 0 0 0 0 0 g\n"
        );
        let (steps, bad) = steps(&text);
        assert_eq!(
            steps,
            [
                Step::Wait,
                Step::Set {
                    ms: 0x10,
                    slot: 0,
                    pad: None
                }
            ]
        );
        // Slot 5, a short and a long reading, a bad time, a bad word: never a disconnect.
        assert_eq!(bad, 5);
    }

    fn replay(text: &str, go: PathBuf) -> Replay {
        let (steps, bad) = steps(text);
        assert_eq!(bad, 0);
        Replay::new(steps, go)
    }

    fn missing() -> PathBuf {
        std::env::temp_dir().join(format!("leonida_tape_missing_{}", std::process::id()))
    }

    #[test]
    fn a_replay_hands_out_each_reading_at_its_time() {
        let (a, b) = (pad(0x4, 0.5), pad(0x8, -0.5));
        let tape = [
            text(0, 0, Some(a)),
            text(100, 4, Some(b)),
            text(250, 0, None),
        ]
        .join("\n");
        let mut r = replay(&tape, missing());
        let live = Some(pad(0x10, 1.0));
        let mut seen = |ms| {
            let mut pads = [live; PADS + 1];
            r.apply(ms, &mut pads);
            pads
        };
        assert_eq!(seen(0), [Some(a), None, None, None, None]);
        assert_eq!(seen(99), [Some(a), None, None, None, None]);
        assert_eq!(seen(100), [Some(a), None, None, None, Some(b)]);
        assert_eq!(seen(260), [None, None, None, None, Some(b)]);
        // Played out: its last readings stay, never the live pads.
        assert_eq!(seen(60_000), [None, None, None, None, Some(b)]);
    }

    #[test]
    fn a_late_poll_returns_each_earlier_tape_time() {
        let (n, a) = (pad(0, 0.0), pad(0x4, 0.0));
        let tape = [
            text(0, 4, Some(n)),
            text(8, 4, Some(a)),
            text(16, 4, Some(n)),
        ]
        .join("\n");
        let mut r = replay(&tape, missing());
        let mut pads = [None; PADS + 1];
        let passed = r.apply(16, &mut pads);
        let only = |p| [None, None, None, None, Some(p)];
        assert_eq!(passed, [(0, only(n)), (8, only(a)), (16, only(n))]);
        assert_eq!(pads, only(n));
        // Nothing more came due.
        assert_eq!(r.apply(20, &mut pads), []);
    }

    #[test]
    fn a_wait_holds_until_the_go_file_then_the_tape_keeps_its_spacing() {
        let dir = tempfile::tempdir().unwrap();
        let go = dir.path().join("run.tape.go");
        let (a, b, c) = (pad(0x4, 0.0), pad(0x20, 0.0), pad(0x40, 0.0));
        // Taped from the start of a run: the times after the wait are long past when it ends.
        let tape = [
            text(0, 4, Some(a)),
            "wait".into(),
            text(90_000, 4, Some(b)),
            text(90_100, 4, Some(c)),
        ];
        let tape = tape.join("\n");
        let mut r = replay(&tape, go.clone());
        let mut seen = |ms| {
            let mut pads = [None; PADS + 1];
            r.apply(ms, &mut pads);
            pads[PADS]
        };
        assert_eq!(seen(0), Some(a));
        assert_eq!(seen(5_000), Some(a));
        std::fs::write(&go, "").unwrap();
        // Looked for at most four times a second: the last look was at 5000.
        assert_eq!(seen(5_100), Some(a));
        assert_eq!(seen(5_249), Some(a));
        // The step after the wait plays at once, the next one keeps its 100 ms.
        assert_eq!(seen(5_250), Some(b));
        assert_eq!(seen(5_349), Some(b));
        assert_eq!(seen(5_350), Some(c));
    }

    #[test]
    fn a_recording_writes_only_changes_and_replays_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run.tape");
        let (a, b) = (pad(0x4, 0.75), pad(0x4, 0.5));
        let polls: [(u64, Pads); 4] = [
            (0, [None, None, None, None, Some(a)]),
            (8, [None, None, None, None, Some(a)]),
            (16, [Some(b), None, None, None, None]),
            (24, [Some(b), None, None, None, None]),
        ];
        let mut tape = Tape::record(&path).unwrap();
        for (ms, mut pads) in polls {
            tape.apply(ms, &mut pads);
            assert_eq!(
                pads,
                polls.iter().find(|p| p.0 == ms).unwrap().1,
                "recording leaves the pads alone"
            );
        }
        drop(tape);
        let written = std::fs::read_to_string(&path).unwrap();
        // The header, all five slots at the first poll, then the two that changed.
        assert_eq!(written.lines().count(), 1 + 5 + 2);
        let mut r = Tape::replay(&path).unwrap();
        for (ms, want) in polls {
            let mut pads = [None; PADS + 1];
            r.apply(ms, &mut pads);
            assert_eq!(pads, want);
        }
    }
}
