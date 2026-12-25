//! What is seen of a player besides where they are: the weapon they carry and do not hold, the indicators of the
//! vehicle they drive, and their parachute. Leonida's own packet of the `MYCP` protocol, like [`share`](crate::share).
//! Written for Leonida.
//!
//! Said when it changes and every two seconds, to everybody: one that is lost is made good by the next.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`share`](crate::share), [`time`](crate::time) and [`sure`](crate::sure).
pub const PKT_LOOKS: u8 = 0xA8;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const SIZE: usize = 20;

/// The lamps that flash: both at once are the hazard lights.
pub const LAMP_LEFT: u8 = 1;
pub const LAMP_RIGHT: u8 = 2;

/// How a player with a parachute is in the air ([`LooksPacket::in_the_air`]).
pub const AIR_NONE: u8 = 0;
pub const AIR_FREE: u8 = 1;
pub const AIR_OPENS: u8 = 2;
pub const AIR_OPEN: u8 = 3;
/// It is lost: they fall with what is left of it.
pub const AIR_LOST: u8 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LooksPacket {
    pub peer_id: u32,
    /// The weapon chosen and put away, by the title's key; 0: none, or it is in the hand.
    pub away: u32,
    /// One more at each packet: an older one that comes later says nothing.
    pub seq: u16,
    /// [`LAMP_LEFT`] and [`LAMP_RIGHT`].
    pub lamps: u8,
    /// The throttle they give with the brake down as well, in eighths: the state packet has room for one of the two. An
    /// earlier version sends 0 here, and does not look.
    pub foot: u8,
}

/// The throttle all the way down.
pub const FOOT_DOWN: u8 = 8;

impl LooksPacket {
    /// Who is on foot has neither lamps nor a throttle: both lamps at once and 1 to 4 for the throttle say how they are in
    /// the air. A version from before parachutes reads that packet as any other, and looks at neither for who is on foot.
    #[must_use]
    pub fn in_the_air(self, air: u8) -> Self {
        if air == AIR_NONE {
            return self;
        }
        Self {
            lamps: LAMP_LEFT | LAMP_RIGHT,
            foot: air.min(AIR_LOST),
            ..self
        }
    }

    /// How a player who is on foot is in the air: [`AIR_NONE`] to [`AIR_LOST`].
    #[must_use]
    pub fn air(&self) -> u8 {
        let said = self.lamps == LAMP_LEFT | LAMP_RIGHT && self.foot <= AIR_LOST;
        if said { self.foot } else { AIR_NONE }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_LOOKS, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u32(self.away);
        w.write_u16(self.seq);
        w.write_bytes(&[self.lamps, self.foot]);
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() != SIZE
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_LOOKS, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, away, seq) = (r.read_u32()?, r.read_u32()?, r.read_u16()?);
        let (lamps, foot) = (r.read_u8()?, r.read_u8()?);
        (peer_id != 0 && lamps <= LAMP_LEFT | LAMP_RIGHT && foot <= FOOT_DOWN).then_some(Self {
            peer_id,
            away,
            seq,
            lamps,
            foot,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let one = LooksPacket {
            peer_id: 7,
            away: 0x6370_1876,
            seq: 65_535,
            lamps: LAMP_LEFT | LAMP_RIGHT,
            foot: FOOT_DOWN,
        };
        let bytes = one.encode();
        assert_eq!(LooksPacket::decode(&bytes), Some(one));
        for n in 0..bytes.len() {
            assert_eq!(LooksPacket::decode(&bytes[..n]), None);
        }
        assert_eq!(LooksPacket::decode(&[&bytes[..], &[0]].concat()), None);
        for wrong in [
            LooksPacket { lamps: 4, ..one },
            LooksPacket { foot: 9, ..one },
            LooksPacket { peer_id: 0, ..one },
        ] {
            assert_eq!(LooksPacket::decode(&wrong.encode()), None);
        }
    }

    /// Whatever is said of a parachute is a packet as versions before it take it: no lamp nor throttle beyond what there is.
    #[test]
    fn a_parachute_is_said_within_what_there_was() {
        let one = LooksPacket {
            peer_id: 7,
            away: 9,
            seq: 3,
            ..LooksPacket::default()
        };
        assert_eq!((one.in_the_air(AIR_NONE), one.air()), (one, AIR_NONE));
        for air in [AIR_FREE, AIR_OPENS, AIR_OPEN, AIR_LOST, 200] {
            let said = one.in_the_air(air);
            assert!(said.lamps <= LAMP_LEFT | LAMP_RIGHT && said.foot <= FOOT_DOWN);
            let read = LooksPacket::decode(&said.encode()).expect("taken");
            assert_eq!((read.air(), read.away), (air.min(AIR_LOST), 9));
        }
        // An indicator, or the whole foot: neither is a parachute.
        for (lamps, foot) in [(0, 0), (1, 3), (2, 3), (0, 4), (3, 8), (3, 0)] {
            assert_eq!(LooksPacket { lamps, foot, ..one }.air(), AIR_NONE);
        }
    }
}
