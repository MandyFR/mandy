//! The scenarios `brule`, `fumee` and `gaz`: a pretend friend who burns, or whose grenade smokes ahead of the host, and who
//! tells of it as the game does.

use leonida_mp::burns::{BurnsMsg, BurnsPacket, Cloud};

/// Said this often while it lasts, and this often for a moment after it changed.
const AGAIN_MS: u32 = 1_000;
const CHANGED_AGAIN_MS: u32 = 150;
const CHANGED_FOR_MS: u32 = 750;
/// A round of each; it starts again after that.
pub const ALIGHT_ROUND_S: f32 = 20.0;
pub const CLOUD_ROUND_S: f32 = 30.0;
/// In a round: burns from here to there.
const ALIGHT_S: std::ops::Range<f32> = 4.0..12.0;
/// The grenade begins to smoke, rolls on for a moment, and has smoked itself out.
const CLOUD_S: std::ops::Range<f32> = 4.0..20.0;
const ROLLS_S: f32 = 1.5;
const ROLLS_M: f32 = 3.0;
const AHEAD_M: f32 = 9.0;
/// A character's place is this high over the ground.
const OVER_GROUND: f32 = 0.95;

/// When a word was said last, and when it last changed.
#[derive(Default)]
struct Word {
    said_ms: Option<u32>,
    changed_ms: u32,
}

impl Word {
    fn is_due(&mut self, changed: bool, lasts: bool, ms: u32) -> bool {
        if changed {
            self.changed_ms = ms;
        }
        let fresh = self.said_ms.is_some() && ms.wrapping_sub(self.changed_ms) < CHANGED_FOR_MS;
        let every = if fresh { CHANGED_AGAIN_MS } else { AGAIN_MS };
        let due = changed || (fresh || lasts) && self.said_ms.is_none_or(|said| ms.wrapping_sub(said) >= every);
        if due {
            self.said_ms = Some(ms);
        }
        due
    }
}

#[derive(Default)]
pub struct Burning {
    alight: bool,
    /// Where the grenade came down, which way it rolls, and its number.
    cloud: Option<([f32; 3], [f32; 2], u16)>,
    last_id: u16,
    word: Word,
}

impl Burning {
    /// `brule`: the packets of this moment, `t` seconds after the two met.
    pub fn alight(&mut self, t: f32, me: u32, ms: u32, news: &mut Vec<String>) -> Option<Vec<u8>> {
        let burns = ALIGHT_S.contains(&(t % ALIGHT_ROUND_S));
        let changed = burns != self.alight;
        if changed {
            news.push(if burns { "brûle : il doit être en flammes chez l'hôte" } else { "ne brûle plus" }.to_owned());
        }
        self.alight = burns;
        let msg = BurnsMsg::Alight(burns);
        self.word.is_due(changed, burns, ms).then(|| BurnsPacket { peer_id: me, at_ms: ms, msg }.encode())
    }

    /// `fumee` and `gaz`: the same, of a cloud of this kind of the title's. `host`: where they are and where they look.
    pub fn cloud(
        &mut self,
        kind: u8,
        t: f32,
        me: u32,
        (host, heading): ([f32; 3], f32),
        ms: u32,
        news: &mut Vec<String>,
    ) -> Option<Vec<u8>> {
        let now = t % CLOUD_ROUND_S;
        let smokes = CLOUD_S.contains(&now);
        let changed = smokes != self.cloud.is_some();
        if changed && smokes {
            // The title's headings: 0 looks along +Y and they grow counter-clockwise.
            let (sin, cos) = heading.to_radians().sin_cos();
            self.last_id = self.last_id.wrapping_add(1).max(1);
            let at = [host[0] - sin * AHEAD_M, host[1] + cos * AHEAD_M, host[2] - OVER_GROUND + 0.1];
            self.cloud = Some((at, [cos, sin], self.last_id));
            let lasts = CLOUD_S.end - CLOUD_S.start;
            news.push(format!("sa grenade fume (sorte {kind}) à {AHEAD_M:.0} m devant l'hôte, pour {lasts:.0} s"));
        } else if changed {
            self.cloud = None;
            news.push("la fumée est finie".to_owned());
        }
        let rolled = ROLLS_M * ((now - CLOUD_S.start) / ROLLS_S).clamp(0.0, 1.0);
        let rolls = smokes && rolled < ROLLS_M;
        let all = self.cloud.map(|(at, way, id)| Cloud {
            id,
            kind,
            pos: [at[0] + way[0] * rolled, at[1] + way[1] * rolled, at[2]],
            left_s: CLOUD_S.end - now,
        });
        let msg = BurnsMsg::Clouds(all.into_iter().collect());
        // (While it rolls it is said as often as when it changes.)
        if rolls {
            self.word.changed_ms = ms;
        }
        self.word.is_due(changed, smokes, ms).then(|| BurnsPacket { peer_id: me, at_ms: ms, msg }.encode())
    }

    pub fn says(&self) -> &'static str {
        match (self.alight, self.cloud) {
            (true, _) => "brûle",
            (_, Some(_)) => "sa grenade fume",
            _ => "attend",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_mp::MycpPacket;

    /// What was said, and when.
    fn heard(seconds: f32, mut due: impl FnMut(f32, u32) -> Option<Vec<u8>>) -> Vec<(f32, BurnsMsg)> {
        let mut all = Vec::new();
        for tick in 0..(seconds * 30.0) as u32 {
            let t = tick as f32 / 30.0;
            let Some(bytes) = due(t, tick * 33 + 1) else { continue };
            match MycpPacket::decode(&bytes).expect("as the game reads it") {
                MycpPacket::Burns(BurnsPacket { peer_id: 9, msg, .. }) => all.push((t, msg)),
                other => panic!("{other:?}"),
            }
        }
        all
    }

    #[test]
    fn a_round_has_eight_seconds_in_flames() {
        let (mut who, mut news) = (Burning::default(), Vec::new());
        let all = heard(ALIGHT_ROUND_S, |t, ms| who.alight(t, 9, ms, &mut news));
        assert!(all.iter().all(|(t, msg)| *msg == BurnsMsg::Alight(ALIGHT_S.contains(t))), "{all:?}");
        let said = |from: f32, to: f32| all.iter().filter(|a| a.0 >= from && a.0 < to).count();
        assert!(said(0.0, 4.0) == 0 && said(4.0, 5.0) >= 5 && said(5.0, 12.0) >= 6 && said(12.0, 13.0) >= 5);
        assert_eq!((said(13.0, 20.0), news.len()), (0, 2));
    }

    #[test]
    fn a_round_has_a_cloud_that_rolls_and_smokes_itself_out() {
        let (mut who, mut news) = (Burning::default(), Vec::new());
        // Ahead of who looks along -X.
        let host = ([200.0, 300.0, 21.0], 90.0);
        let all = heard(CLOUD_ROUND_S, |t, ms| who.cloud(14, t, 9, host, ms, &mut news));
        let clouds: Vec<(f32, Cloud)> = all
            .iter()
            .filter_map(|(t, msg)| match msg {
                BurnsMsg::Clouds(all) => all.first().map(|c| (*t, *c)),
                other => panic!("{other:?}"),
            })
            .collect();
        let (first, last) = (clouds[0], clouds[clouds.len() - 1]);
        assert!((first.1.pos[0] - 191.0).abs() < 0.1 && (last.1.pos[1] - first.1.pos[1] - ROLLS_M).abs() < 0.1, "{clouds:?}");
        assert!(clouds.iter().all(|(t, c)| c.kind == 14 && (t + c.left_s - 20.0).abs() < 0.2 && c.pos[2] > 20.0));
        assert!(first.0 < 4.1 && last.0 > 18.5 && clouds.len() > 25);
        assert!(matches!(all.last(), Some((t, BurnsMsg::Clouds(none))) if none.is_empty() && *t < 21.0));
    }
}
