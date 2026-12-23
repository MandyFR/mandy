//! What is seen of a player besides where they are: the weapon they carry and do not hold, and the indicators of the
//! vehicle they drive; and what their game takes of a host's streets. Leonida's own packet of the `MYCP` protocol, like [`share`](crate::share). Written for Leonida.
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LooksPacket {
    pub peer_id: u32,
    /// The weapon chosen and put away, by the title's key; 0: none, or it is in the hand.
    pub away: u32,
    /// One more at each packet: an older one that comes later says nothing.
    pub seq: u16,
    /// [`LAMP_LEFT`] and [`LAMP_RIGHT`].
    pub lamps: u8,
    /// How many of a host's cars and people their game has room for, in dozens, when it takes them one by one as
    /// [`named`](crate::named) says; and as a host, whether they are sent so. 0: an engine that does not know of it, which
    /// left this byte out of account.
    pub streets: u8,
}

impl LooksPacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_LOOKS, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u32(self.away);
        w.write_u16(self.seq);
        w.write_bytes(&[self.lamps, self.streets]);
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
        let (lamps, streets) = (r.read_u8()?, r.read_u8()?);
        (peer_id != 0 && lamps <= LAMP_LEFT | LAMP_RIGHT).then_some(Self {
            peer_id,
            away,
            seq,
            lamps,
            streets,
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
            streets: 12,
        };
        let bytes = one.encode();
        assert_eq!(LooksPacket::decode(&bytes), Some(one));
        for n in 0..bytes.len() {
            assert_eq!(LooksPacket::decode(&bytes[..n]), None);
        }
        assert_eq!(LooksPacket::decode(&[&bytes[..], &[0]].concat()), None);
        for wrong in [
            LooksPacket { lamps: 4, ..one },
            LooksPacket { peer_id: 0, ..one },
        ] {
            assert_eq!(LooksPacket::decode(&wrong.encode()), None);
        }
    }
}
