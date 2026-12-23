//! Blows and falls. The scenario `frappe`: a pretend friend who hits the passer-by nearest to them, as a guest's game tells
//! it; and what the pretend host has happen to its passers-by (`--bagarre`), as a host's does.

use std::collections::BTreeMap;

use leonida_mp::blows::{Blow, BlowsPacket, Down, Who};
use leonida_mp::*;

use crate::streets::Seen;

/// A blow this often, and the marks of a fight for so long with each.
const EVERY_S: f32 = 3.0;
const FIGHTS_S: f32 = 1.2;
const BESIDE_M: f32 = 1.1;
const TAKES: f32 = 15.0;
/// Every so many blows knock somebody down.
const KNOCKS_DOWN: u32 = 3;

#[derive(Default)]
pub struct Brawl {
    /// A move, by the title's key: the one given, or the last the host made.
    blow: Option<u32>,
    made: u32,
    seq: u16,
    whom: Option<u32>,
    news: Vec<String>,
}

/// Where the friend stands, which way they look, and what they say.
pub struct Now {
    pub at: Option<[f32; 3]>,
    pub looks: f32,
    pub fights: bool,
    pub packets: Vec<Vec<u8>>,
}

impl Brawl {
    pub fn new(blow: Option<u32>) -> Self {
        Self { blow, ..Self::default() }
    }

    /// What the host said of blows and falls.
    pub fn heard(&mut self, packet: &BlowsPacket) {
        for one in &packet.blows {
            if one.who == Who::Player(packet.peer_id) && self.blow != Some(one.blow) {
                self.news.push(format!("l'hôte a fait le coup {:#x} contre {:?} : je le referai", one.blow, one.whom));
                self.blow = Some(one.blow);
            }
        }
        for one in &packet.downs {
            let is = if one.dead { "mort" } else if one.loose { "au sol" } else { "relevé" };
            self.news.push(format!("l'hôte dit : le passant {:#x} est {is}", one.net_id));
        }
    }

    pub fn step(&mut self, seen: &BTreeMap<u32, Seen>, host: [f32; 3], t: f32, me: u32) -> Now {
        let people = || seen.iter().filter(|(_, s)| !s.vehicle);
        let near = |s: &Seen| vec3_dist(s.pos, host);
        // (The same one as long as they are there.)
        self.whom = self.whom.filter(|id| people().any(|(i, _)| i == id));
        self.whom = self.whom.or_else(|| people().min_by(|a, b| near(a.1).total_cmp(&near(b.1))).map(|(id, _)| *id));
        let mut now = Now { at: None, looks: 0.0, fights: false, packets: Vec::new() };
        let Some((id, one)) = self.whom.and_then(|id| Some((id, seen.get(&id)?))) else { return now };
        now.at = Some([one.pos[0] - BESIDE_M, one.pos[1], one.pos[2]]);
        // (To the east: the title's headings grow counter-clockwise from +Y.)
        now.looks = -90.0;
        now.fights = t % EVERY_S < FIGHTS_S;
        let due = (t / EVERY_S) as u32;
        if due < self.made {
            return now;
        }
        self.made = due + 1;
        let knocks = self.made % KNOCKS_DOWN == 0;
        let Some(blow) = self.blow else {
            self.news.push("aucun coup connu : frappez une fois devant moi, ou --coup 0xCLE".to_owned());
            return now;
        };
        self.seq = self.seq.wrapping_add(1);
        let blows = vec![Blow { seq: self.seq, who: Who::Player(me), whom: Some(Who::Street(id)), blow }];
        let downs = if knocks { vec![Down { net_id: id, loose: true, ..Down::default() }] } else { Vec::new() };
        let says = BlowsPacket { peer_id: me, blows, downs }.encode();
        now.packets = vec![says.clone(), says];
        now.packets.push(CoopEvent::encode_world_npc_damage_with_seq(me, id, TAKES, 0, false, self.seq));
        self.news.push(format!(
            "frappe le passant {id:#x} (coup {blow:#x}, {TAKES:.0} de vie){}",
            if knocks { " et le met au sol : il doit tomber chez l'hôte" } else { "" }
        ));
        now
    }

    pub fn take_news(&mut self) -> Vec<String> {
        std::mem::take(&mut self.news)
    }
}

/// How the pretend host's passer-by `which` is, `t` seconds after the start: loose, dead. The first falls at 5 s of each
/// half minute and gets up 3 s later; the second dies at 15 s and stays so.
pub fn how_they_are(which: u32, t: f32) -> (bool, bool) {
    match which {
        0 => ((5.0..8.0).contains(&(t % 30.0)), false),
        1 => ((15.0..16.0).contains(&t), t >= 15.0),
        _ => (false, false),
    }
}

/// The host's word on them, ten times a second, and only while there is one. `first`: the number of the first.
pub fn downs(first: u32, t: f32) -> Vec<Down> {
    let one = |which: u32| {
        let ((loose, dead), was) = (how_they_are(which, t), how_they_are(which, t - 0.4));
        let vel = if loose { [3.0, 0.0, 1.0] } else { [0.0; 3] };
        ((loose, dead) != was || loose).then_some(Down { net_id: first + which, loose, dead, vel })
    };
    (0..2).filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    const HOST: [f32; 3] = [500.0, 500.0, 20.0];

    fn street() -> BTreeMap<u32, Seen> {
        let one = |x: f32, vehicle: bool| Seen {
            vehicle,
            pos: [HOST[0] + x, HOST[1], HOST[2]],
            heading: 0.0,
            vel: [0.0; 3],
            at: Instant::now(),
        };
        [(1, one(3.0, true)), (2, one(6.0, false)), (3, one(40.0, false))].into()
    }

    #[test]
    fn it_hits_the_nearest_passer_by_and_every_third_blow_knocks_them_down() {
        let (mut brawl, seen) = (Brawl::default(), street());
        assert!(brawl.step(&seen, HOST, 0.0, 9).packets.is_empty(), "it knows no blow yet");
        let host = Blow { seq: 1, who: Who::Player(4), whom: None, blow: 0xAB };
        brawl.heard(&BlowsPacket { peer_id: 4, blows: vec![host], downs: Vec::new() });
        let mut all = Vec::new();
        for i in 1..300 {
            let now = brawl.step(&seen, HOST, i as f32 / 10.0, 9);
            assert!(vec3_dist(now.at.unwrap(), seen[&2].pos) < 1.2);
            all.extend(now.packets);
        }
        let blows: Vec<BlowsPacket> = all.iter().filter_map(|p| BlowsPacket::decode(p)).collect();
        assert!(blows.iter().all(|b| b.blows[0].whom == Some(Who::Street(2)) && b.blows[0].blow == 0xAB), "{blows:?}");
        let downs = blows.iter().filter(|b| !b.downs.is_empty()).count();
        assert!(blows.len() >= 16 && (downs * 3).abs_diff(blows.len()) <= 4, "{downs} of {}", blows.len());
        let harms = all.iter().filter(|p| matches!(MycpPacket::decode(p), Some(MycpPacket::Event(_)))).count();
        assert_eq!(harms * 2, blows.len());
    }

    #[test]
    fn the_hosts_passers_by_fall_get_up_and_die() {
        let said = |t: f32| downs(300, t).into_iter().map(|d| (d.net_id, d.loose, d.dead)).collect::<Vec<_>>();
        assert_eq!([said(4.0), said(6.0), said(8.2), said(10.0)], [vec![], vec![(300, true, false)], vec![(300, false, false)], vec![]]);
        assert_eq!([said(15.2), said(20.0)], [vec![(301, true, true)], vec![]]);
    }
}
