// Whether one of the host's cars has its foot on the brake: included into `coop.rs`, before `leonida_path.rs`. Written for
// Leonida.
//
// No word says it, and there is no room left in the one that says the rest. But each says how fast it goes, and so how it
// slows down: by the host's own places and times, not by where it is shown, some of which is guessed. (A hitch of the host's
// game takes time and no speed.) The lamps at its back are lit by that (`leonida_controls.rs`), a tenth of a second before it
// is seen to slow down.

/// How it slows down is told over so long, in ms.
const SLOWS_OVER_MS: f32 = 180.0;
/// It brakes from this on, in m/s², and does not any more below that: one that rolls out, or whose driver lifts the foot, loses
/// less than one metre a second in a second.
const BRAKES_FROM: f32 = 1.6;
const LETS_GO_BELOW: f32 = 0.5;
/// Lit once, they are for so long at the least.
const LIT_FOR_MS: u32 = 400;
/// Slower than this, in m/s, it stands: who braked to a stand keeps the foot there.
const STANDS_BELOW: f32 = 0.35;
/// After so long without a word, a long hitch and a lost one or two, nothing is told by the one before; of one that stands there
/// is none for seconds.
const NO_WORD_MS: u32 = 1_200;

#[derive(Clone, Copy, Debug, Default)]
struct Slows {
    at_ms: u32,
    /// Its speed as it was said last, and a little behind.
    said: f32,
    speed: f32,
    lit_since: Option<u32>,
}

impl Slows {
    /// It went so fast at `at_ms`, by a word newer than those before. Whether it brakes.
    fn goes(&mut self, at_ms: u32, speed: f32) -> bool {
        let passed = at_ms.wrapping_sub(std::mem::replace(&mut self.at_ms, at_ms));
        let said = std::mem::replace(&mut self.said, speed);
        if passed > NO_WORD_MS {
            let stood = said.max(speed) <= STANDS_BELOW;
            self.lit_since = self.lit_since.filter(|_| stood).map(|_| at_ms.wrapping_sub(LIT_FOR_MS));
            self.speed = speed;
            return self.lit_since.is_some();
        }
        let passed = passed as f32;
        self.speed += (speed - self.speed) * passed / (passed + SLOWS_OVER_MS);
        let slows = (self.speed - speed) * 1_000.0 / SLOWS_OVER_MS;
        self.lit_since = match self.lit_since {
            None if slows > BRAKES_FROM => Some(at_ms),
            Some(since) if slows < LETS_GO_BELOW && speed > STANDS_BELOW && at_ms.wrapping_sub(since) >= LIT_FOR_MS => None,
            as_is => as_is,
        };
        self.lit_since.is_some()
    }
}

/// `LEONIDA_ONLINE_STREET_BRAKES=0`: the lamps at the back of the host's cars are what this game makes of them.
pub(crate) fn leonida_street_brakes_are_shown() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("LEONIDA_ONLINE_STREET_BRAKES").is_ok_and(|v| v.trim() == "0"))
}

#[cfg(test)]
mod leonida_slows_tests {
    use super::*;
    use menyoo_mp_proto::path::{Place, TruePath};

    /// A way by what its driver does: for how long, in ms, and how much faster it gets in a second.
    fn drives(from: f32, does: &[(u32, f32)]) -> Vec<(f32, f32)> {
        let (mut at, mut speed, mut all) = (0.0f32, from, Vec::new());
        for (ms, pull) in does {
            for _ in 0..*ms {
                speed = (speed + pull * 0.001).max(0.0);
                at += speed * 0.001;
                all.push((at, speed));
            }
        }
        all
    }

    /// Heard at a guest's: from when to when its lamps were lit, in ms of the host's game. That says a place every 33 ms while it
    /// goes and three times when it stands, a tenth of them are lost, and it hangs for `hitch` ms every three seconds.
    /// And for how long that was.
    fn lit(way: &[(f32, f32)], hitch: u32) -> Vec<(u32, u32, u32)> {
        let (mut path, mut slows, mut spans) = (TruePath::new(), Slows::default(), Vec::<(u32, u32, u32)>::new());
        let mut since = 0;
        let (mut game, mut was_lit, mut stood) = (0u32, false, 0);
        for ms in 0..way.len() as u32 {
            let hangs = hitch > 0 && ms % 3_000 < hitch && ms > 3_000;
            game += u32::from(!hangs);
            if ms % 33 != 0 || hangs || (ms / 33) % 10 == 4 {
                continue;
            }
            let (at, speed) = way[game as usize];
            stood = if speed == 0.0 { stood + 1 } else { 0 };
            if stood > 3 && stood % 150 != 0 {
                continue;
            }
            path.hear(Place { stamp_ms: ms, pos: [0.0, at, 0.0], vel: [0.0, speed, 0.0], yaw_deg: 0.0 }, ms + 15);
            let is = path.newest().unwrap();
            let is_lit = slows.goes(is.stamp_ms, is.vel[1]);
            match is_lit {
                true if !was_lit => {
                    since = ms;
                    spans.push((game, game, 0));
                }
                _ if was_lit => (spans.last_mut().unwrap().1, spans.last_mut().unwrap().2) = (game, ms - since),
                _ => {}
            }
            was_lit = is_lit;
        }
        spans
    }

    /// Sets off, goes on, brakes for a light, stands there, sets off, rolls out, and touches the brake.
    const STREET: [(u32, f32); 9] =
        [(3_500, 4.0), (2_000, 0.0), (2_800, -5.0), (3_000, 0.0), (3_000, 4.0), (2_500, -0.7), (1_000, 0.0), (700, -3.0), (6_000, 0.0)];

    #[test]
    fn who_brakes_is_seen_to_and_who_rolls_out_is_not() {
        let way = drives(0.0, &STREET);
        let spans = lit(&way, 0);
        assert_eq!(spans.len(), 2, "{spans:?}");
        // For the light from 5.5 s on, and as long as it stands there; and the touch of 0.7 s.
        let ((on, off, _), (touched, let_go, _)) = (spans[0], spans[1]);
        assert!((5_500..5_800).contains(&on) && (11_250..11_800).contains(&off), "{spans:?}");
        assert!((17_800..18_100).contains(&touched) && (18_450..19_000).contains(&let_go), "{spans:?}");
    }

    /// The lamps are no lights that blink: not by the hitches of the host's game, and not by a driver who trembles.
    #[test]
    fn nothing_blinks() {
        for hitch in [150, 260, 400] {
            let spans = lit(&drives(0.0, &STREET), hitch);
            assert!(spans.len() == 2 && spans.iter().all(|s| s.2 >= LIT_FOR_MS), "hitches of {hitch} ms: {spans:?}");
        }
        // Straight on with hitches: nobody brakes.
        assert_eq!(lit(&drives(14.0, &[(30_000, 0.0)]), 260), []);
        // A driver behind another one: a metre a second in a second, to and fro.
        let trembles: Vec<(u32, f32)> = (0..60).map(|i| (400, if i % 2 == 0 { 1.0 } else { -1.0 })).collect();
        assert_eq!(lit(&drives(14.0, &trembles), 0), []);
    }
}
