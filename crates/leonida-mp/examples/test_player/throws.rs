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
    /// The weapon, by the title's key: `thrown_molotov_default`, `thrown_grenade_default` and `thrown_bomb_default` of
    /// `leonida-menu`'s list.
    weapon: u32,
}

const THROWS: [Throw; 3] = [
    Throw { what: "cocktail molotov", at_s: 4.0, ahead_m: 8.0, flies_s: 0.9, lies_s: 0.0, bursts: 3, weapon: 0x517A_B3F0 },
    Throw { what: "grenade", at_s: 22.0, ahead_m: 12.0, flies_s: 1.1, lies_s: 1.6, bursts: 0, weapon: 0xC24E_18BF },
    Throw { what: "bombe collante", at_s: 30.0, ahead_m: 10.0, flies_s: 0.8, lies_s: 4.0, bursts: 2, weapon: 0x25EA_E03C },
];

/// What they are seen to have in their hand, always; and while they throw, what they do and where they look.
pub type InHand = (u32, Option<(u16, [f32; 3])>);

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
    /// The weapon that was asked for, whatever the host throws.
    asked_for: Option<u32>,
    held: Option<u32>,
    round: u32,
    next: usize,
    air: Option<Air>,
    last_id: u16,
    burns: Option<(f32, [f32; 3])>,
    said: (Vec<u16>, u32),
    fires_said: (Vec<u16>, u32),
}

impl Throws {
    pub fn new(object: Option<u64>, weapon: Option<u32>) -> Self {
        Self { model: object.map(|m| (m, 0)), asked_for: weapon, ..Self::default() }
    }

    /// What is thrown as `throw`: what was asked for, what the host threw last, or that very thing.
    fn weapon(&self, throw: &Throw) -> u32 {
        self.asked_for.or(self.model.map(|m| m.1).filter(|w| *w != 0)).unwrap_or(throw.weapon)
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

    /// What is in their hand `t` seconds after the two met: the thing they throw next, long before they do, as a player who
    /// chose it has it, for the other game takes a second to give it to the character. Then where they look with it and
    /// whether the arm goes. `host`: where they are and where they look.
    pub fn arm(&self, t: f32, (host, heading): ([f32; 3], f32)) -> InHand {
        let now = t % ROUND_S;
        let throw = THROWS.iter().find(|w| now < w.at_s + LOOKS_S).unwrap_or(&THROWS[0]);
        let does = (throw.at_s - DRAWN_S..throw.at_s + LOOKS_S).contains(&now).then(|| {
            let (sin, cos) = heading.to_radians().sin_cos();
            let to = [host[0] - sin * throw.ahead_m, host[1] + cos * throw.ahead_m, host[2] + 1.0];
            let goes = (throw.at_s - ARM_GOES_S..throw.at_s).contains(&now);
            (ACT_AIM | if goes { ACT_FIRE } else { 0 }, to)
        });
        (self.weapon(throw), does)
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
        let held = self.arm(t, (host, heading)).0;
        if self.held.replace(held) != Some(held) {
            let what = THROWS.iter().find(|w| w.weapon == held).map_or("ce que l'hôte a lancé, ou --arme", |w| w.what);
            news.push(format!("a en main : {what} ({held:#x})"));
        }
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
        if let Some(mut air) = self.air.take() {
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
                let (model, weapon) = (self.model.map_or(0, |m| m.0), self.weapon(throw));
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
            self.air = Some(air).filter(|a| !a.burst);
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
            "ce qui vole ne se voit pas encore : lancez quelque chose, il lancera la même chose (ou --objet)"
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
        let mut throws = Throws::new(None, None);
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
        assert_eq!([arm(2.0), arm(5.0)], [(7, None); 2]);
        let (weapon, Some((does, to))) = arm(3.0) else { panic!("they look there") };
        assert_eq!((weapon, does), (7, ACT_AIM));
        assert!((200.0 - to[0] - 8.0).abs() < 0.1 && (to[1] - 300.0).abs() < 0.1, "at where it comes down");
        assert_eq!([arm(3.8).1.unwrap().0, arm(4.2).1.unwrap().0], [ACT_AIM | ACT_FIRE, ACT_AIM]);
        assert!(air.iter().all(|(_, a)| (a.model, a.weapon) == (0xB0, 7) && a.pos[2] > 20.0), "over the ground");
        // The charge holds on for four seconds.
        let rests = air.iter().filter(|(t, a)| *t > 30.0 && a.flags == THROWN_RESTS);
        assert!(rests.clone().count() > 40 && rests.clone().all(|(_, a)| a.vel == [0.0; 3]));
    }

    /// The host has thrown nothing: seen from their game the pretend friend stood there with empty hands, aimed at nothing
    /// and had no arm that went, while a bottle burst out of nowhere.
    #[test]
    fn they_have_what_they_throw_in_their_hand_though_the_host_threw_nothing() {
        const BOTTLE: u32 = 0x517A_B3F0;
        const GRENADE: u32 = 0xC24E_18BF;
        const CHARGE: u32 = 0x25EA_E03C;
        let host = ([200.0, 300.0, 21.0], 90.0);
        let what = |throws: &Throws, t: f32| {
            let (weapon, does) = throws.arm(t, host);
            (weapon, does.map(|d| d.0))
        };
        let own = Throws::new(None, None);
        let (looks, goes) = (Some(ACT_AIM), Some(ACT_AIM | ACT_FIRE));
        // From the first moment on, and each a second at least before the arm is drawn back.
        assert_eq!([0.0, 2.7, 2.9, 3.8, 4.5].map(|t| what(&own, t)), [None, None, looks, goes, looks].map(|d| (BOTTLE, d)));
        assert_eq!([4.7, 20.0, 21.0, 21.9].map(|t| what(&own, t)), [None, None, looks, goes].map(|d| (GRENADE, d)));
        assert_eq!([22.7, 28.7, 29.0, 29.8].map(|t| what(&own, t)), [None, None, looks, goes].map(|d| (CHARGE, d)));
        assert_eq!([30.7, 39.9, ROUND_S, ROUND_S + 3.8].map(|t| what(&own, t)), [None, None, None, goes].map(|d| (BOTTLE, d)));
        // One weapon for all three, and that of the thing in the air; the host's word does not change it.
        let mut asked_for = Throws::new(Some(0xB0), Some(CHARGE));
        let mut news = Vec::new();
        let threw = Thrown { id: 1, model: 0xB1, weapon: 7, ..Thrown::default() };
        asked_for.heard(&BurnsPacket { peer_id: 1, at_ms: 5, msg: BurnsMsg::Thrown(vec![threw]) }, &mut news);
        assert_eq!([0.0, 3.8, 21.9].map(|t| what(&asked_for, t).0), [CHARGE; 3]);
        let in_the_air: Vec<u32> = (0..300u32)
            .flat_map(|tick| asked_for.due(tick as f32 / 30.0, (9, host.0), host, tick * 33 + 1, &mut news))
            .filter_map(|bytes| match MycpPacket::decode(&bytes) {
                Some(MycpPacket::Burns(BurnsPacket { msg: BurnsMsg::Thrown(all), .. })) => all.first().map(|t| t.weapon),
                _ => None,
            })
            .collect();
        assert!(in_the_air.len() > 5 && in_the_air.iter().all(|w| *w == CHARGE), "{in_the_air:x?}");
        assert_eq!(news.iter().filter(|n| n.starts_with("a en main")).count(), 1, "{news:?}");
    }
}
