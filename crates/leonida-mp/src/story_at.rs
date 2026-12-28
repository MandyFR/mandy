//! Where a player's own story stands, for a word to the player where two stories are not at the same place: a game that
//! knows nothing of it hears nothing. Leonida's own packet of the `MYCP` protocol, like [`able`](crate::able). Written for
//! Leonida.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`able`](crate::able) and the others.
pub const PKT_STORY_AT: u8 = 0xBE;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const SIZE: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoryAtPacket {
    pub peer_id: u32,
    /// The title's own number for the mission its saves are named after. (Never 0: who has none says nothing.)
    pub mission: u32,
}

impl StoryAtPacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_STORY_AT, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u32(self.mission);
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() != SIZE
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_STORY_AT, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, mission) = (r.read_u32()?, r.read_u32()?);
        (peer_id != 0 && mission != 0).then_some(Self { peer_id, mission })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let one = StoryAtPacket { peer_id: 9, mission: 0x1234_5678 };
        let bytes = one.encode();
        assert_eq!(StoryAtPacket::decode(&bytes), Some(one));
        (0..bytes.len()).for_each(|n| assert_eq!(StoryAtPacket::decode(&bytes[..n]), None));
        assert_eq!(StoryAtPacket::decode(&[&bytes[..], &[0]].concat()), None);
        for none in [StoryAtPacket { peer_id: 0, ..one }, StoryAtPacket { mission: 0, ..one }] {
            assert_eq!(StoryAtPacket::decode(&none.encode()), None);
        }
    }
}
