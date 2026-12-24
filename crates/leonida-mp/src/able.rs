//! What else a player's game can do, beyond what every game of a session does: a packet for what would be wrong to do to a
//! game that does not know of it. Leonida's own packet of the `MYCP` protocol, like [`named`](crate::named). Written for
//! Leonida.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`holds`](crate::holds) and the others.
pub const PKT_ABLE: u8 = 0xB2;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const SIZE: usize = 16;

/// A guest's game has its own street around it where the host's has none, beside the host's.
pub const KEEPS_ITS_OWN: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AblePacket {
    pub peer_id: u32,
    /// Those of the marks above that are so. (Others: of a newer game, and nothing to this one.)
    pub marks: u32,
}

impl AblePacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_ABLE, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u32(self.marks);
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() != SIZE
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_ABLE, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, marks) = (r.read_u32()?, r.read_u32()?);
        (peer_id != 0).then_some(Self { peer_id, marks })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let one = AblePacket { peer_id: 9, marks: KEEPS_ITS_OWN | 1 << 31 };
        let bytes = one.encode();
        assert_eq!(AblePacket::decode(&bytes), Some(one));
        (0..bytes.len()).for_each(|n| assert_eq!(AblePacket::decode(&bytes[..n]), None));
        assert_eq!(AblePacket::decode(&[&bytes[..], &[0]].concat()), None);
        assert_eq!(AblePacket::decode(&AblePacket { peer_id: 0, ..one }.encode()), None);
    }
}
