//! Who and what of the host's streets a player has to do with: Leonida's own packet of the `MYCP` protocol, like
//! [`holds`](crate::holds). Written for Leonida.
//!
//! Whom a player strikes, aims at, carries or runs into, who is after them, and the car they touch come before everything
//! else at the others': made at once, told at every update, and never taken away for want of room while it lasts. Each game
//! finds out who that is for its own player, and says it to all: the host keeps on a guest's list whom that guest fights, and
//! the guest who stands beside sees whom the host fights.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`holds`](crate::holds) and the others.
pub const PKT_PINS: u8 = 0xBA;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEAD: usize = 15;
pub const PINS_MOST: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinsPacket {
    pub peer_id: u32,
    /// One more at each packet: an older one that comes later says nothing.
    pub seq: u16,
    /// By the host's numbers, people and vehicles alike.
    pub net_ids: Vec<u32>,
}

impl PinsPacket {
    pub fn encode(&self) -> Vec<u8> {
        let net_ids = &self.net_ids[..self.net_ids.len().min(PINS_MOST)];
        let mut w = WireWriter::with_capacity(HEAD + 4 * net_ids.len());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_PINS, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u16(self.seq);
        w.write_u8(net_ids.len() as u8);
        net_ids.iter().for_each(|id| w.write_u32(*id));
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD || buf[..4] != COOP_MAGIC || buf[4..8] != [COOP_PROTO_VER, PKT_PINS, MARK, VERSION] {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, seq, count) = (r.read_u32()?, r.read_u16()?, usize::from(r.read_u8()?));
        if peer_id == 0 || count > PINS_MOST || buf.len() != HEAD + 4 * count {
            return None;
        }
        let net_ids = (0..count).map(|_| r.read_u32().filter(|id| *id != 0)).collect::<Option<Vec<u32>>>()?;
        Some(Self { peer_id, seq, net_ids })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        for n in [0, 3, PINS_MOST as u32] {
            let one = PinsPacket { peer_id: 9, seq: 65_535, net_ids: (100..100 + n).collect() };
            let bytes = one.encode();
            assert_eq!(PinsPacket::decode(&bytes), Some(one));
            (0..bytes.len()).for_each(|n| assert_eq!(PinsPacket::decode(&bytes[..n]), None));
            assert_eq!(PinsPacket::decode(&[&bytes[..], &[0]].concat()), None);
        }
        let of = |net_ids| PinsPacket { peer_id: 9, seq: 1, net_ids }.encode();
        assert_eq!(PinsPacket::decode(&of(alloc::vec![5; 100])).map(|p| p.net_ids.len()), Some(PINS_MOST));
        assert_eq!(PinsPacket::decode(&of(alloc::vec![5, 0])), None);
        assert_eq!(PinsPacket::decode(&PinsPacket::default().encode()), None);
    }
}
