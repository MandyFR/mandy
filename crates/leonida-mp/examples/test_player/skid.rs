//! The scenario `glisse`: turns on the handbrake in front of the host, a spin, a brake to a stop, over and over, for seeing
//! whether the car slides there as it does at its driver's.

use crate::player::CAR_ORIGIN_DROP;

/// In front of the host this far, along a line across what they look at when it begins.
pub const AWAY: f32 = 12.0;
/// The line begins this far on the host's left.
const BEGINS: f32 = -27.0;
const PULLS: f32 = 7.0;
const SLIDES: f32 = 7.5;
/// What it stands for between two.
const STANDS: f32 = 1.2;
const STEP: f32 = 0.001;

/// What the car does at the end of one way: from which speed, how far it turns, how fast.
struct Turn {
    says: &'static str,
    speed: f32,
    turns: f32,
    rate: f32,
}

const fn turn(says: &'static str, speed: f32, turns: f32, rate: f32) -> Turn {
    Turn { says, speed, turns, rate }
}

/// Two and two of a speed, or it would go farther away at each round.
const ROUND: [Turn; 6] = [
    turn("demi-tour au frein à main à 60 km/h", 16.7, 180.0, 200.0),
    turn("demi-tour au frein à main à 60 km/h, retour", 16.7, 180.0, 200.0),
    turn("demi-tour au frein à main à 100 km/h", 27.8, 180.0, 200.0),
    turn("demi-tour au frein à main à 100 km/h, retour", 27.8, 180.0, 200.0),
    turn("tête-à-queue d'un tour et demi à 80 km/h", 22.2, 540.0, 270.0),
    turn("freinage à 80 km/h, puis demi-tour sur place", 22.2, 0.0, 0.0),
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Goes,
    Slides,
    /// Turns on the spot, if it has to.
    Stands,
}

/// The car: along its line, its speed on it, where its nose is and how fast that turns, in degrees.
pub struct Skid {
    /// The host's place when it began, and where they looked.
    from: Option<([f32; 3], f32)>,
    n: usize,
    part: Part,
    since: f32,
    x: f32,
    speed: f32,
    /// 1 to the host's right, -1 back.
    way: f32,
    nose: f32,
    rate: f32,
    turned: f32,
    news: Vec<String>,
}

/// What is said of the car at a moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slid {
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub heading: f32,
    pub yaw_rate: f32,
    pub handbrake: bool,
    /// As the state packet has it: the throttle from 1 to 127, the brake below 0.
    pub pedals: i8,
    pub steer: f32,
}

impl Default for Skid {
    fn default() -> Self {
        Self {
            from: None,
            n: 0,
            part: Part::Goes,
            since: 0.0,
            x: BEGINS,
            speed: 0.0,
            way: 1.0,
            nose: 0.0,
            rate: 0.0,
            turned: 0.0,
            news: Vec::new(),
        }
    }
}

impl Skid {
    /// `dt` s later. The line stays where it was put: a host who walks is not followed.
    pub fn step(&mut self, host: [f32; 3], looks: f32, dt: f32) -> Slid {
        let (at, looks) = *self.from.get_or_insert((host, looks));
        for _ in 0..(dt / STEP).round() as u32 {
            self.moment();
        }
        // The title's headings: 0 looks along +Y and they grow counter-clockwise; the right of the host is 90 less.
        let (sin, cos) = looks.to_radians().sin_cos();
        let (ahead, right) = ([-sin, cos], [cos, sin]);
        let speed = self.speed * self.way;
        let turn = &ROUND[self.n];
        let slides = self.part == Part::Slides && turn.turns > 0.0;
        Slid {
            pos: [
                at[0] + ahead[0] * AWAY + right[0] * self.x,
                at[1] + ahead[1] * AWAY + right[1] * self.x,
                at[2] - CAR_ORIGIN_DROP,
            ],
            vel: [right[0] * speed, right[1] * speed, 0.0],
            heading: (looks - 90.0 + self.nose + 180.0).rem_euclid(360.0) - 180.0,
            yaw_rate: self.rate,
            handbrake: slides,
            pedals: match self.part {
                Part::Goes => 110,
                Part::Slides if !slides => -127,
                _ => 0,
            },
            steer: if self.rate.abs() > 5.0 { 0.5 } else { 0.0 },
        }
    }

    fn moment(&mut self) {
        let turn = &ROUND[self.n];
        self.since += STEP;
        let mut wanted = 0.0;
        match self.part {
            Part::Goes => {
                self.speed += PULLS * STEP;
                if self.speed >= turn.speed {
                    self.goes_on(Part::Slides);
                    self.news.push(turn.says.to_owned());
                }
            }
            Part::Slides => {
                self.speed = (self.speed - SLIDES * STEP).max(0.0);
                wanted = turn.rate;
                if self.speed == 0.0 && self.turned >= turn.turns {
                    self.goes_on(Part::Stands);
                }
            }
            Part::Stands => {
                wanted = 90.0;
                if self.since > STANDS && self.turned >= 180.0 {
                    self.way = -self.way;
                    // (What a turn is off by at its end is not carried on from round to round.)
                    self.nose = if self.way < 0.0 { 180.0 } else { 0.0 };
                    self.n = (self.n + 1) % ROUND.len();
                    self.goes_on(Part::Goes);
                    self.turned = 0.0;
                }
            }
        }
        self.x += self.way * self.speed * STEP;
        // It turns until it stands the other way round, and stops doing so a little before.
        let whole = turn.turns.max(180.0);
        let whole = if self.part == Part::Slides { turn.turns } else { whole };
        let left = (whole - self.turned).max(0.0);
        const TWIST: f32 = 900.0;
        let wanted = if self.part == Part::Goes { 0.0 } else { wanted.min((2.0 * 0.9 * TWIST * left).sqrt()) };
        self.rate += (wanted - self.rate).clamp(-TWIST * STEP, TWIST * STEP);
        let by = (self.rate * STEP).min(left);
        self.nose += by;
        self.turned += by;
        if left <= 0.01 {
            (self.turned, self.rate) = (self.turned + left, 0.0);
        }
    }

    fn goes_on(&mut self, part: Part) {
        (self.part, self.since) = (part, 0.0);
    }

    pub fn take_news(&mut self) -> Vec<String> {
        std::mem::take(&mut self.news)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_turns_in_front_of_the_host_and_comes_back() {
        let mut skid = Skid::default();
        let (host, looks) = ([100.0, 200.0, 5.0], 30.0);
        let (mut was, mut fastest, mut most, mut said) = (None::<Slid>, 0.0f32, 0.0f32, Vec::new());
        let (mut least_x, mut most_x) = (f32::MAX, f32::MIN);
        for _ in 0..30 * 120 {
            let is = skid.step(host, looks, 0.033);
            if let Some(was) = was {
                // Where it goes is what its speed says, and so is its heading.
                for i in 0..3 {
                    let went = (is.pos[i] - was.pos[i]) / 0.033;
                    assert!((went - (is.vel[i] + was.vel[i]) / 2.0).abs() < 0.3, "{went} {is:?} {was:?}");
                }
                let turned = (is.heading - was.heading + 540.0).rem_euclid(360.0) - 180.0;
                assert!((turned / 0.033 - (is.yaw_rate + was.yaw_rate) / 2.0).abs() < 20.0, "{is:?} {was:?}");
            }
            let speed = is.vel[0].hypot(is.vel[1]);
            (fastest, most) = (fastest.max(speed), most.max(is.yaw_rate));
            (least_x, most_x) = (least_x.min(skid.x), most_x.max(skid.x));
            said.extend(skid.take_news());
            was = Some(is);
        }
        assert!(fastest > 27.0 && most > 260.0, "{fastest} m/s, {most} deg/s");
        assert!(least_x > -60.0 && most_x < 100.0, "from {least_x} to {most_x} m");
        assert!(said.len() > ROUND.len(), "a round, and another: {said:?}");
        assert_eq!(said[0], said[ROUND.len()]);
    }

    #[test]
    fn it_drives_off_the_way_its_nose_is() {
        let mut skid = Skid::default();
        for _ in 0..30 * 90 {
            let is = skid.step([0.0; 3], 0.0, 0.033);
            if skid.part == Part::Goes && skid.speed > 1.0 {
                let ahead = [-is.heading.to_radians().sin(), is.heading.to_radians().cos()];
                let along = (ahead[0] * is.vel[0] + ahead[1] * is.vel[1]) / skid.speed;
                assert!(along > 0.99, "{is:?}");
            }
        }
    }
}
