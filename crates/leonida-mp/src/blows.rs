//! Blows, and who goes down: what the players do to the people of the host's streets, and those to the players. Leonida's
//! own packet of the `MYCP` protocol, like [`named`](crate::named). Written for Leonida.
//!
//! The marks of a player's place say that they are in a fight, for as long as it lasts, and of the host's people only their
//! health was told, twice a second: a friend saw the first blow of ten, and somebody a car had thrown over walk on.
//!
//! - A [`Blow`] is one move of a fight as the title numbers them, of who strikes or of who is struck: the title has both
//!   play one. Each player tells their own, and the host those of its people.
//! - A [`Down`] is somebody of the host's streets whose body went loose, or who is up again, or dead: from the host it is
//!   what became of them; from a guest it is what that guest did to them, for the host to do to the true one.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`turned`](crate::turned) and the others.
pub const PKT_BLOWS: u8 = 0xB0;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEAD: usize = 14;
const EACH_BLOW: usize = 15;
const EACH_DOWN: usize = 11;
pub const BLOWS_MOST: usize = 16;
pub const DOWNS_MOST: usize = 40;
/// Faster than this nobody is thrown, in metres a second.
const THROWN_MOST: f32 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Who {
    Player(u32),
    /// Somebody of the host's streets, by the host's title's number.
    Street(u32),
}

impl Who {
    fn of(id: u32, player: bool) -> Self {
        if player { Self::Player(id) } else { Self::Street(id) }
    }

    pub const fn id(self) -> u32 {
        match self {
            Self::Player(id) | Self::Street(id) => id,
        }
    }

    const fn is_player(self) -> bool {
        matches!(self, Self::Player(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blow {
    /// One more for each of its teller's: it is said a few times over, and played once.
    pub seq: u16,
    pub who: Who,
    /// Whom it is against, if anybody.
    pub whom: Option<Who>,
    /// The move, by the title's key.
    pub blow: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Down {
    pub net_id: u32,
    pub loose: bool,
    pub dead: bool,
    /// How fast they go, or were thrown, in metres a second.
    pub vel: [f32; 3],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlowsPacket {
    pub peer_id: u32,
    pub blows: Vec<Blow>,
    pub downs: Vec<Down>,
}

impl BlowsPacket {
    pub fn encode(&self) -> Vec<u8> {
        let blows = &self.blows[..self.blows.len().min(BLOWS_MOST)];
        let downs = &self.downs[..self.downs.len().min(DOWNS_MOST)];
        let mut w = WireWriter::with_capacity(HEAD + EACH_BLOW * blows.len() + EACH_DOWN * downs.len());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_BLOWS, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_bytes(&[blows.len() as u8, downs.len() as u8]);
        for one in blows {
            let whom = one.whom.map_or(0, |whom| 2 | u8::from(whom.is_player()) << 2);
            w.write_u16(one.seq);
            w.write_u8(u8::from(one.who.is_player()) | whom);
            w.write_u32(one.who.id());
            w.write_u32(one.whom.map_or(0, Who::id));
            w.write_u32(one.blow);
        }
        for one in downs {
            w.write_u32(one.net_id);
            w.write_u8(u8::from(one.loose) | u8::from(one.dead) << 1);
            for v in one.vel {
                let v = if v.is_finite() { v.clamp(-THROWN_MOST, THROWN_MOST) } else { 0.0 };
                w.write_u16((v * 100.0) as i16 as u16);
            }
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_BLOWS, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let peer_id = r.read_u32()?;
        let (blows, downs) = (usize::from(r.read_u8()?), usize::from(r.read_u8()?));
        if peer_id == 0
            || blows > BLOWS_MOST
            || downs > DOWNS_MOST
            || buf.len() != HEAD + EACH_BLOW * blows + EACH_DOWN * downs
        {
            return None;
        }
        let blow = |r: &mut WireReader<'_>| {
            let (seq, marks) = (r.read_u16()?, r.read_u8()?);
            let (who, whom, blow) = (r.read_u32()?, r.read_u32()?, r.read_u32()?);
            let whom = (marks & 2 != 0).then(|| Who::of(whom, marks & 4 != 0));
            (marks < 8 && who != 0 && blow != 0).then(|| Blow { seq, who: Who::of(who, marks & 1 != 0), whom, blow })
        };
        let down = |r: &mut WireReader<'_>| {
            let (net_id, marks) = (r.read_u32()?, r.read_u8()?);
            let mut vel = [0.0; 3];
            for v in &mut vel {
                *v = (f32::from(r.read_u16()? as i16) / 100.0).clamp(-THROWN_MOST, THROWN_MOST);
            }
            (marks < 4 && net_id != 0).then(|| Down { net_id, loose: marks & 1 != 0, dead: marks & 2 != 0, vel })
        };
        let blows = (0..blows).map(|_| blow(&mut r)).collect::<Option<Vec<_>>>()?;
        let downs = (0..downs).map(|_| down(&mut r)).collect::<Option<Vec<_>>>()?;
        Some(Self { peer_id, blows, downs })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::myrl::MAX_RELAY_INNER_PAYLOAD;

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let blow = Blow { seq: 65_535, who: Who::Player(9), whom: Some(Who::Street(77)), blow: 0xAB12_CD34 };
        let some = BlowsPacket {
            peer_id: 9,
            blows: alloc::vec![
                blow,
                Blow { who: Who::Street(77), whom: Some(Who::Player(9)), ..blow },
                Blow { whom: None, ..blow }
            ],
            downs: alloc::vec![
                Down { net_id: 77, loose: true, dead: false, vel: [12.5, -3.25, 4.0] },
                Down { net_id: 78, loose: false, dead: true, vel: [0.0; 3] }
            ],
        };
        for packet in [some.clone(), BlowsPacket { peer_id: 9, ..BlowsPacket::default() }] {
            let bytes = packet.encode();
            assert_eq!(BlowsPacket::decode(&bytes), Some(packet));
            (0..bytes.len()).for_each(|n| assert_eq!(BlowsPacket::decode(&bytes[..n]), None));
            assert_eq!(BlowsPacket::decode(&[&bytes[..], &[0]].concat()), None);
        }
        let full = BlowsPacket { blows: alloc::vec![blow; 99], downs: alloc::vec![some.downs[0]; 99], ..some.clone() };
        assert!(full.encode().len() <= MAX_RELAY_INNER_PAYLOAD);
        let read = BlowsPacket::decode(&full.encode()).unwrap();
        assert_eq!((read.blows.len(), read.downs.len()), (BLOWS_MOST, DOWNS_MOST));
        for wrong in [
            BlowsPacket { peer_id: 0, ..some.clone() },
            BlowsPacket { blows: alloc::vec![Blow { blow: 0, ..blow }], ..some.clone() },
            BlowsPacket { downs: alloc::vec![Down::default()], ..some },
        ] {
            assert_eq!(BlowsPacket::decode(&wrong.encode()), None);
        }
    }

    #[test]
    fn nobody_is_thrown_faster_than_there_is_sense_in() {
        let down = Down { net_id: 1, loose: true, dead: false, vel: [f32::NAN, 9_000.0, -9_000.0] };
        let bytes = BlowsPacket { peer_id: 9, blows: Vec::new(), downs: alloc::vec![down] }.encode();
        assert_eq!(BlowsPacket::decode(&bytes).unwrap().downs[0].vel, [0.0, 60.0, -60.0]);
    }
}
