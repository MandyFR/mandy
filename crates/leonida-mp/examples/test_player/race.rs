//! The race of the host, as a pretend player runs it: the countdown, a straight way to the finish,
//! and what it tells the others of it, as `leonida-coop` does (five times a second, arrived within
//! 18 m).

use std::time::{Duration, Instant};

use leonida_mp::*;

const SPEED: f32 = 15.0;
const ARRIVED: f32 = 18.0;
const TOLD_EVERY: Duration = Duration::from_millis(200);

#[derive(Default)]
pub struct Race {
    on: Option<On>,
}

struct On {
    id: u32,
    begins: Instant,
    finish: [f32; 3],
    /// Where the player was at the start.
    from: Option<[f32; 3]>,
    arrived_ms: Option<u32>,
    told: Option<Instant>,
}

/// The way over the ground: a finish placed on the map has no height.
fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

impl Race {
    pub fn told(&mut self, msg: &PartySyncMsg, now: Instant) {
        let PartySyncMsg::RaceControl { phase, finish_pos, countdown_ms, race_id, .. } = msg else {
            return;
        };
        match *phase {
            RACE_PHASE_COUNTDOWN => {
                self.on = Some(On {
                    id: *race_id,
                    begins: now + Duration::from_millis(u64::from(*countdown_ms)),
                    finish: *finish_pos,
                    from: None,
                    arrived_ms: None,
                    told: None,
                });
            }
            RACE_PHASE_IDLE => self.on = None,
            _ => {}
        }
    }

    /// Where the player is on its way, from where it was (`pos`) at the start: `None` before it and
    /// without a race. It stops a little before the finish.
    pub fn step(&mut self, pos: Option<[f32; 3]>, height: f32, now: Instant) -> Option<[f32; 3]> {
        let on = self.on.as_mut()?;
        let since = now.checked_duration_since(on.begins)?.as_secs_f32();
        let from = *on.from.get_or_insert(pos?);
        let way = flat(from, on.finish);
        let part = (since * SPEED / way.max(0.1)).min(((way - 5.0) / way.max(0.1)).max(0.0));
        let along = |i: usize| from[i] + (on.finish[i] - from[i]) * part;
        Some([along(0), along(1), height])
    }

    /// What to tell the others now.
    pub fn progress(&mut self, pos: Option<[f32; 3]>, now: Instant) -> Option<PartySyncMsg> {
        let (on, pos) = (self.on.as_mut()?, pos?);
        let since = now.checked_duration_since(on.begins)?;
        on.from?;
        let left = flat(pos, on.finish);
        let just = left <= ARRIVED && on.arrived_ms.is_none();
        if just {
            on.arrived_ms = Some(since.as_millis() as u32);
        }
        if !just && on.told.is_some_and(|at| now.duration_since(at) < TOLD_EVERY) {
            return None;
        }
        on.told = Some(now);
        Some(PartySyncMsg::RaceProgress {
            race_id: on.id,
            dist_to_finish_m: left,
            finished: on.arrived_ms.is_some(),
            elapsed_ms: on.arrived_ms.unwrap_or(0),
        })
    }
}
