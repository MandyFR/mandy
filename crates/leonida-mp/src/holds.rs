//! Who carries whom: a player who has somebody of the host's streets over their shoulder, or drags them. Leonida's own
//! packet of the `MYCP` protocol, like [`blows`](crate::blows). Written for Leonida.
//!
//! Each player says it of themselves, for as long as it lasts and a few times after: not that somebody was picked up, but
//! who is held now. So whoever comes later sees it too, and who hears nothing any more has them put down.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`blows`](crate::blows) and the others.
pub const PKT_HOLDS: u8 = 0xB1;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const SIZE: usize = 19;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    /// Somebody of the host's streets, by the host's title's number.
    pub net_id: u32,
    /// Where on whoever carries them, by the title's own number of it; 0: as the title has it.
    pub place: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HoldsPacket {
    pub peer_id: u32,
    /// One more at each packet: an older one that comes later says nothing.
    pub seq: u16,
    /// Whom they hold; `None`: nobody.
    pub held: Option<Held>,
}

impl HoldsPacket {
    pub fn encode(&self) -> Vec<u8> {
        let held = self.held.unwrap_or_default();
        let mut w = WireWriter::with_capacity(SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_HOLDS, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u16(self.seq);
        w.write_u32(held.net_id);
        w.write_u8(held.place);
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() != SIZE
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_HOLDS, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, seq) = (r.read_u32()?, r.read_u16()?);
        let held = Held { net_id: r.read_u32()?, place: r.read_u8()? };
        (peer_id != 0).then_some(Self { peer_id, seq, held: (held.net_id != 0).then_some(held) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let some = HoldsPacket { peer_id: 9, seq: 65_535, held: Some(Held { net_id: 77, place: 3 }) };
        for one in [some, HoldsPacket { held: None, ..some }] {
            let bytes = one.encode();
            assert_eq!(HoldsPacket::decode(&bytes), Some(one));
            (0..bytes.len()).for_each(|n| assert_eq!(HoldsPacket::decode(&bytes[..n]), None));
            assert_eq!(HoldsPacket::decode(&[&bytes[..], &[0]].concat()), None);
        }
        assert_eq!(HoldsPacket::decode(&HoldsPacket { peer_id: 0, ..some }.encode()), None);
    }
}
