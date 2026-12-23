//! The scenario `belier`: a friend who runs into the cars of the host's streets, for the measure of what that does to the
//! true ones (`leonida_shocks.rs`; `LEONIDA_ONLINE_SHOCKS=1` on the host's PC). Into one that stands and one that drives, at
//! 30 and at 80 km/h, near the host and far.
//!
//! It comes from behind along the way the car looks, where the street is, and stops where it touches as a guest's car does,
//! which is held by what stands for the host's in the guest's own game.

use std::collections::BTreeMap;
use std::time::Instant;

use leonida_mp::*;

use crate::streets::Seen;

/// One of them takes this long: it stands behind the car, runs into it, and stays a while.
pub const ROUND_S: f32 = 10.0;
const STANDS_S: f32 = 1.5;
const HITS_S: f32 = 4.0;
/// Two cars whose middles are this far apart, one behind the other, touch.
const TOUCHES_M: f32 = 4.6;
/// What is left of its speed after that, and for how long.
const LEFT: f32 = 0.25;
const ROLLS_S: f32 = 0.6;
/// `(into one that drives, how fast, how far from the host)`.
const RAMS: [(bool, f32, f32); 8] = [
    (false, 30.0, 20.0),
    (true, 30.0, 20.0),
    (false, 80.0, 20.0),
    (true, 80.0, 20.0),
    (false, 30.0, 150.0),
    (true, 30.0, 150.0),
    (false, 80.0, 150.0),
    (true, 80.0, 150.0),
];

#[derive(Default)]
pub struct Ram {
    round: Option<usize>,
    target: Option<u32>,
    /// Those that were run into already: they are not where they were.
    had: Vec<u32>,
    pos: Option<[f32; 3]>,
    /// Where it touched, which way it went and how fast.
    touched: Option<([f32; 3], [f32; 3], f32)>,
    news: Vec<String>,
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Which car: of those that drive or stand, the one whose distance from the host is nearest to the one wanted.
fn choose(seen: &BTreeMap<u32, Seen>, had: &[u32], (drives, _, wanted): (bool, f32, f32), host: [f32; 3], now: Instant) -> Option<u32> {
    let fits = |s: &Seen| {
        let fast = s.vel[0].hypot(s.vel[1]);
        let fresh = now.duration_since(s.at).as_secs_f32() < 1.0;
        s.vehicle && (s.pos[2] - host[2]).abs() < 25.0 && if drives { fast >= 4.0 && fresh } else { fast < 0.3 }
    };
    let off = |s: &Seen| (flat(s.pos, host) - wanted).abs();
    let all = seen.iter().filter(|(id, s)| !had.contains(id) && fits(s));
    all.min_by(|a, b| off(a.1).total_cmp(&off(b.1))).map(|(id, _)| *id)
}

impl Ram {
    /// Where the car is `t` seconds after the first was begun; `None` as long as there was none to run into.
    pub fn step(&mut self, seen: &BTreeMap<u32, Seen>, host: [f32; 3], t: f32, now: Instant) -> Option<[f32; 3]> {
        let (round, into) = ((t / ROUND_S) as usize, t % ROUND_S);
        let which = round % RAMS.len();
        let (drives, kmh, wanted) = RAMS[which];
        let what = if drives { "qui roule" } else { "arrêtée" };
        if self.round != Some(round) {
            (self.round, self.touched) = (Some(round), None);
            self.target = choose(seen, &self.had, RAMS[which], host, now);
            self.news.push(match self.target.and_then(|id| Some((id, seen.get(&id)?))) {
                Some((id, s)) => format!(
                    "bélier {}/{} : dans {HITS_S:.0} s, à {kmh:.0} km/h dans la voiture {what} {id:#x}, à {:.0} m de l'hôte",
                    which + 1,
                    RAMS.len(),
                    flat(s.pos, host)
                ),
                None => format!("bélier {}/{} : aucune voiture {what} vers {wanted:.0} m de l'hôte", which + 1, RAMS.len()),
            });
        }
        if let Some((at, way, fast)) = self.touched {
            let rolled = fast * LEFT * (into - HITS_S).clamp(0.0, ROLLS_S);
            self.pos = Some(vec3_add(at, vec3_scale(way, rolled)));
            return self.pos;
        }
        let Some(one) = self.target.and_then(|id| seen.get(&id)) else { return self.pos };
        let passed = now.duration_since(one.at).as_secs_f32();
        // (One that stands is said now and then only.)
        let is = if drives { vec3_add(one.pos, vec3_scale(one.vel, passed.min(1.0))) } else { one.pos };
        let (sin, cos) = one.heading.to_radians().sin_cos();
        let (way, fast) = ([-sin, cos, 0.0], kmh / 3.6);
        let behind = TOUCHES_M + (HITS_S - into.clamp(STANDS_S, HITS_S)) * fast;
        let at = vec3_sub(is, vec3_scale(way, behind));
        self.pos = Some(at);
        if into >= HITS_S {
            self.touched = Some((at, way, fast + if drives { one.vel[0].hypot(one.vel[1]) } else { 0.0 }));
            self.had.extend(self.target);
            self.had.drain(..self.had.len().saturating_sub(6));
            self.news.push(format!("bélier {}/{} : touchée, à {:.0} m de l'hôte", which + 1, RAMS.len(), flat(is, host)));
        }
        self.pos
    }

    pub fn take_news(&mut self) -> Vec<String> {
        std::mem::take(&mut self.news)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const HOST: [f32; 3] = [500.0, 500.0, 20.0];

    /// One that stands and one that goes north at 10 m/s, near the host and far, and a plane over them.
    fn street(now: Instant, t: f32) -> BTreeMap<u32, Seen> {
        let one = |x: f32, fast: f32, high: f32| Seen {
            vehicle: true,
            pos: [HOST[0] + x, HOST[1] + fast * t, HOST[2] + high],
            heading: 0.0,
            vel: [0.0, fast, 0.0],
            at: now,
        };
        [one(22.0, 0.0, 0.0), one(-18.0, 10.0, 0.0), one(140.0, 0.0, 0.0), one(-155.0, 10.0, 0.0), one(20.0, 60.0, 90.0)]
            .into_iter()
            .zip(1..)
            .map(|(s, id)| (id, s))
            .collect()
    }

    #[test]
    fn it_touches_the_right_car_at_the_right_speed_and_stops() {
        let (mut ram, began) = (Ram::default(), Instant::now());
        let mut was: Option<[f32; 3]> = None;
        for i in 0..400 {
            let t = i as f32 / 10.0;
            let now = began + Duration::from_millis(i * 100);
            let seen = street(now, t);
            let at = ram.step(&seen, HOST, t, now).expect("there is a car for each");
            let (round, into) = ((t / ROUND_S) as usize, t % ROUND_S);
            let (drives, kmh, _) = RAMS[round];
            let its = seen[&ram.target.unwrap()].pos;
            let went = was.map_or(0.0, |was| vec3_dist(at, was) * 10.0);
            let theirs = if drives { 10.0 } else { 0.0 };
            if (STANDS_S + 0.2..HITS_S).contains(&into) {
                assert!((went - theirs - kmh / 3.6).abs() < 0.3, "{t} s: {went} m/s");
            }
            if (into - HITS_S).abs() < 0.05 {
                assert!((flat(at, its) - TOUCHES_M).abs() < 0.3, "{t} s: {} m apart", flat(at, its));
                // (Those near the host first, never the plane, and then others than those it ran into.)
                assert_eq!(ram.target, Some([1, 2, 3, 4][round]));
            }
            if into > HITS_S + ROLLS_S + 0.2 {
                assert!(went < 0.01, "{t} s: it stands");
            }
            was = Some(at);
        }
        let news = ram.take_news();
        assert!(news.len() == 8 && news[0].contains("30 km/h dans la voiture arrêtée 0x1, à 22 m"), "{news:?}");
    }

    #[test]
    fn far_from_the_host_it_takes_the_far_ones_and_with_none_it_says_so() {
        let now = Instant::now();
        let seen = street(now, 0.0);
        assert_eq!([4, 5].map(|i| choose(&seen, &[], RAMS[i], HOST, now)), [Some(3), Some(4)]);
        assert_eq!(choose(&seen, &[3], RAMS[4], HOST, now), Some(1), "one that was hit already is not taken again");
        let mut ram = Ram::default();
        assert_eq!(ram.step(&BTreeMap::new(), HOST, 0.0, now), None);
        assert!(ram.take_news()[0].contains("aucune voiture arrêtée"));
    }
}
