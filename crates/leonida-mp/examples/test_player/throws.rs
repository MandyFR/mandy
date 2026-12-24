//! The scenario `lance`: a pretend friend throws a bottle that burns, a grenade and a charge they set off, ahead of the
//! host, and tells of them as the game does.

use leonida_mp::burns::{BurnsMsg, BurnsPacket, Fire, THROWN_FALLS, THROWN_RESTS, Thrown};
use leonida_mp::{ACT_AIM, ACT_FIRE, CoopEvent, CoopEventKind};

/// A round of the three; it starts again after that.
pub const ROUND_S: f32 = 40.0;
const G: f32 = 9.81;
const FLIES_EVERY_MS: u32 = 66;
const FIRES_EVERY_MS: u32 = 500;
/// A character's place is this high over the ground, and its hand this much higher.
const OVER_GROUND: f32 = 0.95;
const HAND: f32 = 0.7;

struct Throw {
    what: &'static str,
    at_s: f32,
    /// How far ahead of the host it comes down, how long it flies, and how long it lies there before it bursts.
    ahead_m: f32,
    flies_s: f32,
    lies_s: f32,
    /// The title's kind of explosion.
    bursts: i32,
}

const THROWS: [Throw; 3] = [
    Throw { what: "cocktail molotov", at_s: 4.0, ahead_m: 8.0, flies_s: 0.9, lies_s: 0.0, bursts: 3 },
    Throw { what: "grenade", at_s: 22.0, ahead_m: 12.0, flies_s: 1.1, lies_s: 1.6, bursts: 0 },
    Throw { what: "bombe collante", at_s: 30.0, ahead_m: 10.0, flies_s: 0.8, lies_s: 4.0, bursts: 2 },
];

/// The arm is drawn back this long before the thing leaves the hand, goes this long before it, and they look there for this
/// long after.
const DRAWN_S: f32 = 1.2;
const ARM_GOES_S: f32 = 0.3;
const LOOKS_S: f32 = 0.6;

/// The bottle's fires, from where it burst: where, since when, until when. As in the game: a dozen that are nearly all over
/// within a second, one that goes on.
const FIRES: [([f32; 2], f32, f32); 13] = [
    ([0.0, 0.0], 0.1, 10.5),
    ([1.3, 0.2], 0.1, 0.6),
    ([-1.2, 0.5], 0.2, 0.7),
    ([0.3, 1.4], 0.2, 0.7),
    ([-0.4, -1.3], 0.2, 0.8),
    ([1.5, 1.6], 0.2, 0.8),
    ([-1.6, 1.8], 0.2, 0.9),
    ([1.4, -1.5], 0.2, 0.9),
    ([-1.7, -1.2], 0.2, 1.0),
    ([2.6, -0.4], 0.2, 1.0),
    ([-2.7, 0.2], 0.2, 1.1),
    ([0.2, 2.8], 0.2, 1.1),
    // One that spreads.
    ([2.6, 0.8], 4.0, 9.0),
];

/// One in the air, or lying there.
struct Air {
    kind: usize,
    id: u16,
    since: f32,
    from: [f32; 3],
    to: [f32; 3],
    burst: bool,
}

#[derive(Default)]
pub struct Throws {
    /// The model and the weapon of the last thing the host threw: the pretend friend throws the same.
    model: Option<(u64, u32)>,
    round: u32,
    next: usize,
    air: Option<Air>,
    last_id: u16,
    burns: Option<(f32, [f32; 3])>,
    said: (Vec<u16>, u32),
    fires_said: (Vec<u16>, u32),
}

impl Throws {
    pub fn new(object: Option<u64>) -> Self {
        Self { model: object.map(|m| (m, 0)), ..Self::default() }
    }

    /// What the host throws has a model their game knows.
    pub fn heard(&mut self, p: &BurnsPacket, news: &mut Vec<String>) {
        let BurnsMsg::Thrown(all) = &p.msg else { return };
        for t in all {
            if self.model != Some((t.model, t.weapon)) {
                self.model = Some((t.model, t.weapon));
                news.push(format!("l'hôte a lancé quelque chose (modèle {:#x}) : le faux ami lancera la même chose", t.model));
            }
        }
    }

    /// What they are seen to do with the thing before it flies, `t` seconds after the two met: what is held, where they look
    /// and whether the arm goes. `host`: where they are and where they look.
    pub fn arm(&self, t: f32, (host, heading): ([f32; 3], f32)) -> Option<(u32, u16, [f32; 3])> {
        let weapon = self.model.map(|m| m.1).filter(|w| *w != 0)?;
        let now = t % ROUND_S;
        let throw = THROWS.iter().find(|w| now >= w.at_s - DRAWN_S && now < w.at_s + LOOKS_S)?;
        let (sin, cos) = heading.to_radians().sin_cos();
        let to = [host[0] - sin * throw.ahead_m, host[1] + cos * throw.ahead_m, host[2] + 1.0];
        let goes = now >= throw.at_s - ARM_GOES_S && now < throw.at_s;
        Some((weapon, ACT_AIM | if goes { ACT_FIRE } else { 0 }, to))
    }

    /// The packets of this moment, `t` seconds after the two met. `host`: where they are and where they look.
    pub fn due(
        &mut self,
        t: f32,
        (me, pos): (u32, [f32; 3]),
        (host, heading): ([f32; 3], f32),
        ms: u32,
        news: &mut Vec<String>,
    ) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let (round, now) = ((t / ROUND_S) as u32, t % ROUND_S);
        if round != self.round {
            (self.round, self.next) = (round, 0);
        }
        if let Some(throw) = THROWS.get(self.next).filter(|w| now >= w.at_s && self.air.is_none()) {
            // The title's headings: 0 looks along +Y and they grow counter-clockwise.
            let (sin, cos) = heading.to_radians().sin_cos();
            self.last_id = self.last_id.wrapping_add(1).max(1);
            self.air = Some(Air {
                kind: self.next,
                id: self.last_id,
                since: t,
                from: [pos[0], pos[1], pos[2] + HAND],
                to: [host[0] - sin * throw.ahead_m, host[1] + cos * throw.ahead_m, host[2] - OVER_GROUND + 0.1],
                burst: false,
            });
            self.next += 1;
            news.push(format!("lance {} : il tombe à {:.0} m devant l'hôte", throw.what, throw.ahead_m));
        }
        let mut thrown = Vec::new();
        if let Some(air) = &mut self.air {
            let throw = &THROWS[air.kind];
            let s = t - air.since;
            if s >= throw.flies_s + throw.lies_s {
                air.burst = true;
                news.push(format!("{} : éclate", throw.what));
                let kind = CoopEventKind::ExplosionEx { pos: air.to, explosion_tag: throw.bursts, dmg_scale: 1.0 };
                out.push(CoopEvent { peer_id: me, kind }.encode());
                if air.kind == 0 {
                    self.burns = Some((t, air.to));
                }
            } else {
                let rests = s >= throw.flies_s;
                let (at, vel) = if rests { (air.to, [0.0; 3]) } else { flight(air.from, air.to, throw.flies_s, s) };
                let (model, weapon) = self.model.unwrap_or((0, 0));
                thrown.push(Thrown {
                    id: air.id,
                    flags: if rests { THROWN_RESTS } else { THROWN_FALLS },
                    model,
                    weapon,
                    pos: at,
                    vel,
                    turn: [if rests { 0.0 } else { (s * 400.0) % 360.0 }, 0.0, 0.0],
                });
            }
        }
        if self.air.as_ref().is_some_and(|a| a.burst) {
            self.air = None;
        }
        // (A thing with no model is nothing the other game can show.)
        thrown.retain(|t| t.model != 0);
        let ids: Vec<u16> = thrown.iter().map(|t| t.id).collect();
        if ids != self.said.0 || !ids.is_empty() && ms.wrapping_sub(self.said.1) >= FLIES_EVERY_MS {
            self.said = (ids, ms);
            out.push(BurnsPacket { peer_id: me, at_ms: ms, msg: BurnsMsg::Thrown(thrown) }.encode());
        }

        let burning: Vec<Fire> = self.burns.map_or_else(Vec::new, |(since, at)| {
            let s = t - since;
            let there = FIRES.iter().enumerate().filter(|(_, f)| s >= f.1 && s < f.2);
            there
                .map(|(i, f)| Fire { id: 100 * (self.round as u16 + 1) + i as u16, pos: [at[0] + f.0[0], at[1] + f.0[1], at[2]], size: 10 })
                .collect()
        });
        let ids: Vec<u16> = burning.iter().map(|f| f.id).collect();
        if ids != self.fires_said.0 {
            news.push(format!("{} feux au sol", ids.len()));
        }
        if ids != self.fires_said.0 || ms.wrapping_sub(self.fires_said.1) >= FIRES_EVERY_MS {
            self.fires_said = (ids, ms);
            out.push(BurnsPacket { peer_id: me, at_ms: ms, msg: BurnsMsg::Fires(burning) }.encode());
        }
        out
    }

    pub fn says(&self) -> &'static str {
        if self.model.is_some() {
            "lance ce que l'hôte a lancé"
        } else {
            "ne sait pas à quoi ressemble une grenade : lancez-en une, il lancera la même"
        }
    }
}

/// Where a thing is `s` seconds after it left `from`, to be at `to` after `whole`, and how fast it goes.
fn flight(from: [f32; 3], to: [f32; 3], whole: f32, s: f32) -> ([f32; 3], [f32; 3]) {
    let mut v: [f32; 3] = std::array::from_fn(|i| (to[i] - from[i]) / whole);
    v[2] += G * whole / 2.0;
    let mut at: [f32; 3] = std::array::from_fn(|i| from[i] + v[i] * s);
    at[2] -= G * s * s / 2.0;
    v[2] -= G * s;
    (at, v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_mp::MycpPacket;

    #[test]
    fn a_round_has_a_bottle_and_its_fires_a_grenade_and_a_charge() {
        let host = ([200.0, 300.0, 21.0], 90.0);
        let mut throws = Throws::new(None);
        let (mut news, mut blasts, mut fires, mut air) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        throws.heard(
            &BurnsPacket {
                peer_id: 1,
                at_ms: 5,
                msg: BurnsMsg::Thrown(vec![Thrown { id: 1, model: 0xB0, weapon: 7, ..Thrown::default() }]),
            },
            &mut news,
        );
        for tick in 0..(ROUND_S * 30.0) as u32 {
            let t = tick as f32 / 30.0;
            for bytes in throws.due(t, (9, [204.0, 300.0, 21.0]), host, tick * 33 + 1, &mut news) {
                match MycpPacket::decode(&bytes).expect("as the game reads it") {
                    MycpPacket::Event(CoopEvent { peer_id: 9, kind: CoopEventKind::ExplosionEx { pos, explosion_tag, .. } }) => {
                        blasts.push((t, pos, explosion_tag));
                    }
                    MycpPacket::Burns(BurnsPacket { peer_id: 9, msg: BurnsMsg::Fires(all), .. }) => fires.push((t, all.len())),
                    MycpPacket::Burns(BurnsPacket { peer_id: 9, msg: BurnsMsg::Thrown(all), .. }) => {
                        air.extend(all.iter().map(|f| (t, *f)));
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        // Ahead of who looks along -X.
        let kinds: Vec<(i32, f32)> = blasts.iter().map(|b| (b.2, 200.0 - b.1[0])).collect();
        assert_eq!(kinds, [(3, 8.0), (0, 12.0), (2, 10.0)]);
        let most = |from: f32, to: f32| fires.iter().filter(|f| f.0 >= from && f.0 < to).map(|f| f.1).max().unwrap_or(0);
        assert_eq!([most(0.0, 4.8), most(5.0, 5.5), most(6.1, 8.8), most(9.2, 13.0), most(16.0, 40.0)], [0, 12, 1, 2, 0]);
        // The arm is drawn back a second before, and goes just before the thing is in the air.
        let arm = |t: f32| throws.arm(t, host);
        assert!(arm(2.0).is_none() && arm(5.0).is_none());
        let (weapon, does, to) = arm(3.0).unwrap();
        assert_eq!((weapon, does), (7, ACT_AIM));
        assert!((200.0 - to[0] - 8.0).abs() < 0.1 && (to[1] - 300.0).abs() < 0.1, "at where it comes down");
        assert_eq!([arm(3.8).unwrap().1, arm(4.2).unwrap().1], [ACT_AIM | ACT_FIRE, ACT_AIM]);
        assert!(air.iter().all(|(_, a)| (a.model, a.weapon) == (0xB0, 7) && a.pos[2] > 20.0), "over the ground");
        // The charge holds on for four seconds.
        let rests = air.iter().filter(|(t, a)| *t > 30.0 && a.flags == THROWN_RESTS);
        assert!(rests.clone().count() > 40 && rests.clone().all(|(_, a)| a.vel == [0.0; 3]));
    }
}
