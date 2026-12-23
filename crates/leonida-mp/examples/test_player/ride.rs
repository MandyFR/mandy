//! The scenario `passager`: gets into the vehicle the host drives, rides along and gets out, as a second player does.
//!
//! A player's game says them a passenger from the press of the key on, still on the way to the door, and on foot from the
//! press of the key to get out: the host's game plays both ways itself. Which seats a vehicle has is not in what the host
//! sends: `--places` says it.

use std::time::{Duration, Instant};

use leonida_mp::*;

use crate::player::CAR_ORIGIN_DROP;

/// The host's vehicle has stood still this long when the player presses the key.
const STANDS_FOR: Duration = Duration::from_secs(1);
const STANDS: f32 = 0.5;
/// The farthest from it the key does something, with the half metre the host sits beside its middle.
const REACH: f32 = 5.0;
/// To the door, then from the door to the seat; faster than that, the vehicle drives off and the player is put in it.
const TO_THE_DOOR: f32 = 2.0;
const THROUGH_THE_DOOR: f32 = 2.0;
const DRIVES_OFF: f32 = 3.0;
const GETS_OUT: f32 = 1.2;
/// On foot this long before they get in again.
const AGAIN_AFTER: Duration = Duration::from_secs(5);

/// A vehicle the host is at the wheel of.
#[derive(Clone, Copy)]
pub struct Car {
    pub model: u64,
    pub pos: [f32; 3],
    /// Heading, pitch and roll.
    pub turned: [f32; 3],
    pub vel: [f32; 3],
    pub yaw_rate: f32,
    pub rgb: Option<[u8; 3]>,
}

impl Car {
    /// A place in it or beside it: to the right and ahead of its middle.
    fn place(&self, right: f32, ahead: f32) -> [f32; 3] {
        let (sin, cos) = self.turned[0].to_radians().sin_cos();
        vec3_add(self.pos, [cos * right - sin * ahead, sin * right + cos * ahead, CAR_ORIGIN_DROP])
    }

    /// Of a seat, `out` metres farther out than it.
    fn seat(&self, seat: i8, out: f32) -> [f32; 3] {
        let right = if seat % 2 == 1 { 0.4 + out } else { -0.4 - out };
        self.place(right, -0.9 * f32::from(seat / 2))
    }

    fn speed(&self) -> f32 {
        vec3_len(self.vel)
    }
}

/// What the player says of the vehicle they are a passenger of.
#[derive(Clone, Copy)]
pub struct Riding {
    pub seat: i8,
    pub car: Car,
    pub sits: bool,
}

/// `seat`: 1 is beside the driver, 2 and 3 are behind, left and right, and so on.
enum Stage {
    Foot { until: Option<Instant> },
    Way { seat: i8, key: Instant, from: [f32; 3] },
    Sits { seat: i8, since: Instant },
    Out { seat: i8, since: Instant, car: Car },
}

pub struct Ride {
    /// None for a player there is no place for.
    seat: Option<i8>,
    /// How long they stay in; for as long as the host does if none.
    lasts: Option<Duration>,
    /// The host's vehicle while they drive it, since when it stands still, and the last one.
    car: Option<Car>,
    still: Option<Instant>,
    last: Option<Car>,
    stage: Stage,
    me: Option<[f32; 3]>,
    pub keys: u32,
    pub seated: u32,
    pub outs: u32,
    news: Vec<String>,
}

impl Ride {
    pub fn new(index: usize, places: u8, lasts: Option<Duration>) -> Self {
        Self {
            seat: (index + 1 < usize::from(places)).then_some(index as i8 + 1),
            lasts,
            car: None,
            still: None,
            last: None,
            stage: Stage::Foot { until: None },
            me: None,
            keys: 0,
            seated: 0,
            outs: 0,
            news: Vec::new(),
        }
    }

    pub fn host(&mut self, s: &CoopStatePacket, now: Instant) {
        let drives = s.flags & FLAG_IN_VEHICLE != 0
            && s.seat_idx <= 0
            && s.ride_host_peer_id == 0
            && s.veh_model != 0;
        self.car = drives.then_some(Car {
            model: s.veh_model,
            pos: s.veh_pos,
            turned: [s.veh_heading_deg, s.veh_pitch_deg, s.veh_roll_deg],
            vel: s.vel,
            yaw_rate: s.veh_yaw_rate_deg_s,
            rgb: s.has_veh_rgb.then_some(s.veh_rgb),
        });
        self.last = self.car.or(self.last);
        if self.car.is_some_and(|c| c.speed() < STANDS) {
            self.still.get_or_insert(now);
        } else {
            self.still = None;
        }
    }

    /// Where the player is now, and what they ride. `stands`: where they are when they do not.
    pub fn step(&mut self, stands: [f32; 3], now: Instant, dt: f32) -> ([f32; 3], Option<Riding>) {
        let me = self.me.unwrap_or(stands);
        let secs = |since: Instant| now.duration_since(since).as_secs_f32();
        let foot = |after: Duration| Stage::Foot { until: Some(now + after) };
        let (pos, rides) = match (&self.stage, self.car) {
            (Stage::Foot { until }, Some(car))
                if until.is_none_or(|t| now >= t)
                    && self.still.is_some_and(|t| now >= t + STANDS_FOR)
                    && vec3_dist(me, car.pos) <= REACH
                    && let Some(seat) = self.seat =>
            {
                self.keys += 1;
                self.news.push(format!("touche pour monter, place {seat}"));
                self.stage = Stage::Way { seat, key: now, from: me };
                (me, Some(Riding { seat, car, sits: false }))
            }
            (Stage::Foot { .. }, _) => (towards(me, stands, dt), None),
            (&Stage::Way { seat, key, from }, Some(car)) => {
                let since = secs(key);
                let (door, place) = (car.seat(seat, 0.9), car.seat(seat, 0.0));
                let walks = vec3_dist(from, door) / TO_THE_DOOR;
                let drives_off = car.speed() >= DRIVES_OFF;
                if drives_off || since >= walks + THROUGH_THE_DOOR {
                    let how = if drives_off { " d'un coup, la voiture part" } else { "" };
                    self.seated += 1;
                    self.news.push(format!("assis{how}, {since:.1} s après la touche"));
                    self.stage = Stage::Sits { seat, since: now };
                    (place, Some(Riding { seat, car, sits: true }))
                } else {
                    let pos = if since < walks {
                        between(from, door, since / walks)
                    } else {
                        between(door, place, (since - walks) / THROUGH_THE_DOOR)
                    };
                    (pos, Some(Riding { seat, car, sits: false }))
                }
            }
            (Stage::Way { .. }, None) => {
                self.news.push("l'hôte n'est plus au volant : reste à pied".to_owned());
                self.stage = foot(AGAIN_AFTER);
                (me, None)
            }
            // (Not out of a vehicle that drives.)
            (&Stage::Sits { seat, since }, Some(car))
                if car.speed() >= STANDS || self.lasts.is_none_or(|l| now < since + l) =>
            {
                (car.seat(seat, 0.0), Some(Riding { seat, car, sits: true }))
            }
            (&Stage::Sits { seat, since }, car) => {
                let why = if car.is_some() { "c'est l'heure" } else { "l'hôte est descendu" };
                self.outs += 1;
                self.news.push(format!("descendu après {:.0} s assis, {why}", secs(since)));
                self.stage = match self.last {
                    Some(car) => Stage::Out { seat, since: now, car },
                    None => foot(AGAIN_AFTER),
                };
                (me, None)
            }
            (&Stage::Out { seat, since, car }, _) => {
                let done = secs(since) / GETS_OUT;
                if done >= 1.0 {
                    self.stage = foot(AGAIN_AFTER);
                }
                (between(car.seat(seat, 0.0), car.seat(seat, 1.1), done), None)
            }
        };
        self.me = Some(pos);
        (pos, rides)
    }

    /// What happened since the last look.
    pub fn take_news(&mut self) -> Vec<String> {
        std::mem::take(&mut self.news)
    }

    pub fn says(&self) -> String {
        match (self.seat, self.last) {
            (None, _) => "reste à pied, pas de place pour lui".to_owned(),
            (_, None) => "l'hôte n'a pas encore conduit".to_owned(),
            _ => format!("touches {}, assis {}, descendu {}", self.keys, self.seated, self.outs),
        }
    }
}

fn between(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    vec3_add(a, vec3_scale(vec3_sub(b, a), t.clamp(0.0, 1.0)))
}

/// At a walk, faster the farther it is; at once where nobody walks to.
fn towards(from: [f32; 3], to: [f32; 3], dt: f32) -> [f32; 3] {
    let away = vec3_dist(from, to);
    let step = away.max(2.0) * dt;
    if away > 50.0 || away <= step { to } else { between(from, to, step / away) }
}
