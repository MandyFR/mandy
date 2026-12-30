//! The motors of the pads.
//!
//! Telling a pad to turn its motors can take milliseconds, so the game leaves what it wants here and a thread of its own tells the newest.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use crate::feedback::{Feedback, Motors};
use crate::joined::{MotorTarget, motor_updates};
use crate::{pads, playstation, sdl};

/// What the pads were told, or are to be told.
#[derive(Clone, Debug, Default, PartialEq)]
struct Wanted {
    motors: Motors,
    /// The pads whose motors turn; the others' rest.
    targets: Vec<MotorTarget>,
    /// The strength the player set, by its changes.
    feedback: Feedback,
    /// The program ends: whatever a frame still asks for, no motor turns again.
    over: bool,
}

static WANTED: Mutex<Wanted> = Mutex::new(Wanted { motors: Motors::NONE, targets: Vec::new(), feedback: Feedback::FIRST, over: false });
static CHANGED: Condvar = Condvar::new();
static TELLING: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
static STOPPING: Mutex<()> = Mutex::new(());

fn wanted() -> MutexGuard<'static, Wanted> {
    WANTED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The game's levels, 0 to 1: the low motor (left) and the high one (right).
pub(crate) fn set(low: f32, high: f32) {
    let speed = |level: f32| (level.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
    let motors = Feedback::current().motors(speed(low), speed(high));
    let mut wanted = wanted();
    if !wanted.over && wanted.motors != motors {
        wanted.motors = motors;
        CHANGED.notify_one();
    }
}

/// The pads whose motors turn from now on.
pub(crate) fn route(targets: &[MotorTarget]) {
    let mut wanted = wanted();
    if !wanted.over && wanted.targets != targets {
        wanted.targets.clear();
        wanted.targets.extend_from_slice(targets);
        CHANGED.notify_one();
    }
}

/// The player set another strength.
pub(crate) fn strength_changed(feedback: Feedback) {
    wanted().feedback = feedback;
    CHANGED.notify_one();
}

fn tell(target: MotorTarget, motors: Motors) {
    match target {
        MotorTarget::Host(place) => pads::rumble(place, motors),
        MotorTarget::Hid(id) => playstation::rumble(id, motors),
    }
}

/// Begins telling the pads.
pub(crate) fn start() {
    start_with(tell);
}

fn start_with(send: impl FnMut(MotorTarget, Motors) + Send + 'static) {
    let telling = std::thread::Builder::new()
        .name("input: rumble".into())
        .spawn(move || {
            let mut told = Wanted::default();
            let mut send = send;
            loop {
                let next = {
                    let mut wanted = wanted();
                    while *wanted == told {
                        wanted = CHANGED.wait(wanted).unwrap_or_else(PoisonError::into_inner);
                    }
                    wanted.clone()
                };
                motor_updates(&told.targets, &next.targets, next.motors, &mut send);
                told = next;
                if told.over {
                    break;
                }
            }
        });
    match telling {
        Ok(telling) => *TELLING.lock().unwrap_or_else(PoisonError::into_inner) = Some(telling),
        Err(why) => tracing::warn!(%why, "pads: no rumble"),
    }
}

fn stop_with(mut send: impl FnMut(MotorTarget, Motors)) {
    let _stopping = STOPPING.lock().unwrap_or_else(PoisonError::into_inner);
    let targets = {
        let mut wanted = wanted();
        wanted.over = true;
        wanted.motors = Motors::NONE;
        // The thread may be telling them the last levels just now; it says this after that.
        CHANGED.notify_one();
        std::mem::take(&mut wanted.targets)
    };
    stop_worker();
    for target in targets {
        send(target, Motors::NONE);
    }
}

fn telling() -> Option<JoinHandle<()>> {
    TELLING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

fn stop_worker() {
    if let Some(telling) = telling() {
        if let Err(why) = telling.join() {
            tracing::warn!(?why, "pads: rumble worker stopped unexpectedly");
        }
    }
}

/// Every motor off, before this returns, and for good.
pub(crate) fn stop() {
    stop_with(tell);
    sdl::told();
}

/// What the motors are to do now: the low one, and the high one.
#[cfg(test)]
pub(crate) fn wanted_speeds() -> (u16, u16) {
    wanted().motors.speeds()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_the_end_no_frame_turns_a_motor_again() {
        if !crate::alone(concat!(module_path!(), "::after_the_end_no_frame_turns_a_motor_again"), &[]) {
            return;
        }
        let pad = [MotorTarget::Host(0)];
        route(&pad);
        set(1.0, 0.5);
        assert_eq!((wanted_speeds(), &wanted().targets[..]), ((0xFFFF, 0x7FFF), &pad[..]));
        for _ in 0..2 {
            stop();
            route(&pad);
            set(1.0, 0.5);
            assert_eq!((wanted_speeds(), wanted().targets.len()), ((0, 0), 0));
        }
    }

    #[test]
    fn stop_waits_for_a_rumble_already_being_told() {
        if !crate::alone(
            concat!(
                module_path!(),
                "::stop_waits_for_a_rumble_already_being_told"
            ),
            &[],
        ) {
            return;
        }
        use std::sync::mpsc;
        use std::time::Duration;

        let (telling_tx, telling_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (writes_tx, writes_rx) = mpsc::channel();
        let worker_writes = writes_tx.clone();
        start_with(move |_, motors| {
            if motors != Motors::NONE {
                telling_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
                worker_writes.send("worker").unwrap();
            }
        });
        route(&[MotorTarget::Host(0)]);
        set(1.0, 0.0);
        telling_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the worker should take the pending rumble");

        let (stopped_tx, stopped_rx) = mpsc::channel();
        let first_stopped = stopped_tx.clone();
        // (Either of the two may be the one that stops it.)
        let second_writes = writes_tx.clone();
        let first = std::thread::spawn(move || {
            stop_with(|_, _| writes_tx.send("stop").unwrap());
            first_stopped.send(()).unwrap();
        });
        let second = std::thread::spawn(move || {
            stop_with(move |_, _| second_writes.send("stop").unwrap());
            stopped_tx.send(()).unwrap();
        });
        let returned_while_telling = stopped_rx.recv_timeout(Duration::from_millis(100)).is_ok();
        release_tx.send(()).unwrap();
        stopped_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("stop should finish after the worker");
        stopped_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("both stops should finish");
        first.join().unwrap();
        second.join().unwrap();
        assert!(
            !returned_while_telling,
            "stop returned while the worker could still write rumble"
        );
        assert_eq!(writes_rx.try_iter().collect::<Vec<_>>(), ["worker", "stop"]);
    }
}
