//! One time left for a whole preparation, whatever step it is at.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::{Countdown, Pipelines, Times, WorkLeft, awake, step};

/// What the steps after the one at hand have to do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToDo {
    /// The pipelines that are looked over before the first is made.
    pub looked_over: usize,
    pub pipelines: Pipelines,
    /// The pipelines gone through for their compiled files.
    pub stored: usize,
    /// The pipelines given to the driver, and the seconds that step has at most.
    pub driver_blobs: usize,
    pub driver_blobs_most: Option<f64>,
}

impl ToDo {
    /// The seconds all of it takes, by what earlier preparations took. A step none of them had counts for what is
    /// guessed of it ([`GUESSED`]), and one of more units than any had for as many as they had ([`Times::of`]).
    fn secs(&self, times: &Times) -> f64 {
        let of = |step, units: usize| times.of(step, units as f64).unwrap_or(guessed(step).unwrap_or(0.0) * units as f64);
        let pipelines = WorkLeft::new(self.pipelines, 0.0, times).left(0.0).unwrap_or(0.0);
        let driver_blobs = of(step::DRIVER_BLOBS, self.driver_blobs).min(self.driver_blobs_most.unwrap_or(f64::INFINITY));
        of(step::LOOK_OVER, self.looked_over) + pipelines + of(step::STORE, self.stored) + driver_blobs
    }
}

/// The seconds a unit takes of the two short steps at the end, where this PC has not timed them yet. The driver's took
/// 27 s for 11,681 pipelines and 45 s for 13,316, the store 7 and 11 s for 100,000, on the one PC they were timed on:
/// without them "10 s" were said where a minute was left.
const GUESSED: [(&str, f64); 2] = [(step::DRIVER_BLOBS, 0.003), (step::STORE, 0.0001)];

fn guessed(step: &str) -> Option<f64> {
    GUESSED.iter().find(|(name, _)| *name == step).map(|(_, each)| *each)
}

/// A preparation from its first step to its last: what earlier ones took on this PC, and the time said.
#[derive(Debug)]
pub struct Preparation {
    /// ([`awake`])
    began: f64,
    file: Option<PathBuf>,
    times: Times,
    /// The seconds the steps after the one at hand take; none while nobody knows: no time is said then, for that of the
    /// step at hand alone would be too little by far.
    later: Mutex<Option<f64>>,
    said: Mutex<Countdown>,
}

impl Preparation {
    /// One that begins now; `file`: where the times of this PC are kept ([`Times::FILE`]).
    pub fn new(file: Option<PathBuf>) -> Preparation {
        let times = file.as_deref().map(Times::read).unwrap_or_default();
        Preparation {
            began: awake(),
            file,
            times,
            later: Mutex::new(None),
            said: Mutex::default(),
        }
    }

    /// Seconds since it began, without those the PC slept: every step goes by this one clock.
    pub fn secs(&self) -> f64 {
        awake() - self.began
    }

    pub fn times(&self) -> &Times {
        &self.times
    }

    /// The seconds a unit of `step` took before, or what is guessed of it.
    pub fn each(&self, step: &str) -> Option<f64> {
        self.times.each(step).or_else(|| guessed(step))
    }

    /// Whether what earlier preparations took tells how long the pipelines take.
    pub fn foresees(&self) -> bool {
        self.each(step::STARTS).is_some()
    }

    /// `to_do` comes after the step at hand. Until this is called no time is said, nor when that is pipelines and nobody
    /// timed any here.
    pub fn then(&self, to_do: &ToDo) {
        let known = self.foresees() || to_do.pipelines.drawn + to_do.pipelines.others == 0;
        *lock(&self.later) = known.then(|| to_do.secs(&self.times));
    }

    /// The seconds to say at `secs` when the step at hand takes `own` more (none: not known just now): with those of the
    /// steps after it. 0: not known, or nothing is left.
    pub fn say(&self, secs: f64, own: Option<f64>) -> f64 {
        let (later, mut said) = (*lock(&self.later), lock(&self.said));
        match later.map(|later| own.map(|own| own + later)) {
            Some(left) if left.is_none_or(|left| left > 0.0) => said.say(secs, left),
            _ => {
                said.forget();
                0.0
            }
        }
    }

    /// Keeps that a step went through `units` of a list of `all` in `secs`, if that tells how long all of it takes: a
    /// step has costs of its own before the first (30 pipelines were looked over in 0.75 s, and 100,371 in 10).
    pub fn note_list(&self, step: &str, secs: f64, units: usize, all: usize) {
        if tells(units, all) {
            self.note(&[(step, secs, units as f64)]);
        }
    }

    /// Keeps what steps just took, each `(step, seconds, units)`, for the preparations after this one.
    pub fn note(&self, took: &[(&str, f64, f64)]) {
        // (Only an estimate's: where it cannot be written, the next one measures again.)
        if let Some(file) = &self.file {
            let _ = Times::add(file, took);
        }
    }
}

/// Whether `units` of a list of `all` are most of a large one.
pub fn tells(units: usize, all: usize) -> bool {
    all >= 1000 && units * 10 >= all * 9
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "preparation_tests.rs"]
mod tests;
