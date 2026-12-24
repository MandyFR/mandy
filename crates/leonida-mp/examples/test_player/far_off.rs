//! The scenario `s-eloigne`: a guest who drives two kilometres away from a host who stays where they are, and comes back.
//!
//! What a host's game does with its own street because a guest sees it is to end where the guest has gone: the host's log says
//! every ten seconds how much it holds for the guests, how far from the host, and what fell. The car stops where a guest still
//! shares the host's street, near its end, and long enough for that line; and far off, where nothing is to be held.

use crate::player::CAR_ORIGIN_DROP;
use crate::skid::Slid;

/// It stops this far from where the host was, in metres, and for so long, in seconds; and goes on with the first.
pub const STOPS: [(f32, f32); 4] = [(200.0, 25.0), (2_000.0, 25.0), (200.0, 25.0), (12.0, 12.0)];
/// 108 km/h.
const GOES: f32 = 30.0;
const PULLS: f32 = 4.0;
/// How fast it turns round where it stands, in degrees a second.
const TURNS: f32 = 90.0;
const STEP: f32 = 0.001;

/// The car: how far along its line it is, how fast it goes, and which way it looks on it (0: away from the host).
pub struct FarOff {
    from: Option<([f32; 3], f32)>,
    /// The stop it goes to.
    to: usize,
    m: f32,
    speed: f32,
    nose: f32,
    stays: f32,
    /// What it did in the last moment: it speeds up (1), brakes (-1), stands or rolls (0).
    foot: i8,
    news: Vec<String>,
}

impl Default for FarOff {
    fn default() -> Self {
        Self { from: None, to: 0, m: STOPS[STOPS.len() - 1].0, speed: 0.0, nose: 0.0, stays: 0.0, foot: 0, news: Vec::new() }
    }
}

impl FarOff {
    /// `dt` s later. The line is where the host looked when it began, through whatever is there, at their height.
    pub fn step(&mut self, host: [f32; 3], looks: f32, dt: f32) -> Slid {
        let (at, looks) = *self.from.get_or_insert((host, looks));
        let was = self.nose;
        for _ in 0..(dt / STEP).round() as u32 {
            self.moment();
        }
        // (The title's headings: 0 looks along +Y, and they grow counter-clockwise.)
        let (sin, cos) = looks.to_radians().sin_cos();
        let ahead = [-sin, cos];
        let goes = if STOPS[self.to].0 >= self.m { self.speed } else { -self.speed };
        Slid {
            pos: [at[0] + ahead[0] * self.m, at[1] + ahead[1] * self.m, at[2] - CAR_ORIGIN_DROP],
            vel: [ahead[0] * goes, ahead[1] * goes, 0.0],
            heading: (looks + self.nose + 180.0).rem_euclid(360.0) - 180.0,
            yaw_rate: if dt > 0.0 { (self.nose - was) / dt } else { 0.0 },
            handbrake: false,
            pedals: match self.foot {
                1 => 110,
                -1 => -100,
                _ => 0,
            },
            steer: 0.0,
        }
    }

    fn moment(&mut self) {
        self.foot = 0;
        if self.stays > 0.0 {
            self.stays -= STEP;
            return;
        }
        let (to, stays) = STOPS[self.to];
        let left = (to - self.m).abs();
        // It turns round first.
        let nose = if to >= self.m { 0.0 } else { 180.0 };
        if self.speed == 0.0 && self.nose != nose {
            self.nose += (nose - self.nose).clamp(-TURNS * STEP, TURNS * STEP);
            if (self.nose - nose).abs() < 0.01 {
                self.nose = nose;
                self.news.push(format!("part pour {to:.0} m de l'hôte, à {:.0} km/h", GOES * 3.6));
            }
            return;
        }
        let wanted = GOES.min((2.0 * PULLS * left).sqrt());
        self.foot = if wanted > self.speed + 0.01 { 1 } else if wanted < GOES { -1 } else { 0 };
        self.speed = (self.speed + PULLS * STEP).min(wanted);
        self.m += (to - self.m).clamp(-self.speed * STEP, self.speed * STEP);
        if left < 0.05 {
            (self.m, self.speed, self.stays) = (to, 0.0, stays);
            self.news.push(format!("à {to:.0} m de l'hôte, y reste {stays:.0} s"));
            self.to = (self.to + 1) % STOPS.len();
        }
    }

    pub fn take_news(&mut self) -> Vec<String> {
        std::mem::take(&mut self.news)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_two_kilometres_away_and_comes_back_without_a_jump() {
        const DT: f32 = 0.033;
        let mut car = FarOff::default();
        let (host, looks) = ([100.0, 200.0, 20.0], 90.0);
        let (mut stood, mut was, mut said) = (Vec::<(f32, f32)>::new(), None::<Slid>, Vec::new());
        for _ in 0..(260.0 / DT) as usize {
            let is = car.step(host, looks, DT);
            let away = (is.pos[0] - host[0]).hypot(is.pos[1] - host[1]);
            assert!((is.pos[1] - host[1]).abs() < 0.2 && is.pos[0] <= host[0], "it goes where the host looked, west: {:?}", is.pos);
            if let Some(was) = was {
                let went: f32 = (0..2).map(|i| (is.pos[i] - was.pos[i] - is.vel[i] * DT).abs()).sum();
                assert!(went < 0.1, "it goes as it says: {went}");
            }
            let speed = is.vel[0].hypot(is.vel[1]);
            if speed > 1.0 {
                let (sin, cos) = is.heading.to_radians().sin_cos();
                assert!((-sin * is.vel[0] + cos * is.vel[1]) / speed > 0.99, "its nose is before it");
            }
            match stood.last_mut() {
                Some((at, s)) if speed == 0.0 && (*at - away).abs() < 0.1 => *s += DT,
                _ if speed == 0.0 => stood.push((away, 0.0)),
                _ => {}
            }
            said.extend(car.take_news());
            was = Some(is);
        }
        let stood: Vec<_> = stood.iter().filter(|s| s.1 > 5.0).map(|s| (s.0.round(), (s.1 / 10.0).floor())).collect();
        assert_eq!(stood[..4], [(200.0, 2.0), (2_000.0, 2.0), (200.0, 2.0), (12.0, 1.0)], "{said:?}");
        assert!(said.iter().any(|s| s == "à 2000 m de l'hôte, y reste 25 s"), "{said:?}");
    }
}
