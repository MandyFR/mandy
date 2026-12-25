//! What a guest heard of the host's street, said by the guest: the host sends hundreds of packets a second and could not know
//! whether they came. Leonida's own packet of the `MYCP` protocol, like [`named`](crate::named). Written for Leonida.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`holds`](crate::holds) and the others.
pub const PKT_HEARD: u8 = 0xB3;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const SIZE: usize = 24;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeardPacket {
    pub peer_id: u32,
    /// How many packets with places of the host's street came since the guest counts, and the newest time in one, on the
    /// host's clock: the host knows how many it had sent by then.
    pub came: u32,
    pub newest_ms: u32,
    /// How old the places were when they came, and how late they are drawn, in milliseconds; 0: not known.
    pub late_ms: u16,
    pub drawn_ms: u16,
}

impl HeardPacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_HEARD, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u32(self.came);
        w.write_u32(self.newest_ms);
        w.write_u16(self.late_ms);
        w.write_u16(self.drawn_ms);
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() != SIZE
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_HEARD, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, came, newest_ms) = (r.read_u32()?, r.read_u32()?, r.read_u32()?);
        let (late_ms, drawn_ms) = (r.read_u16()?, r.read_u16()?);
        (peer_id != 0).then_some(Self { peer_id, came, newest_ms, late_ms, drawn_ms })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let one = HeardPacket { peer_id: 9, came: 123_456, newest_ms: 4_000_000_000, late_ms: 31, drawn_ms: 104 };
        let bytes = one.encode();
        assert_eq!(HeardPacket::decode(&bytes), Some(one));
        (0..bytes.len()).for_each(|n| assert_eq!(HeardPacket::decode(&bytes[..n]), None));
        assert_eq!(HeardPacket::decode(&[&bytes[..], &[0]].concat()), None);
        assert_eq!(HeardPacket::decode(&HeardPacket { peer_id: 0, ..one }.encode()), None);
    }
}
