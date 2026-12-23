//! What time it is on another player's PC: a question and its answer, Leonida's own packet of the `MYCP` protocol, like
//! [`share`](crate::share). Written for Leonida.
//!
//! The places a player gives have the time of their own clock. To carry one on to now ([`crate::course`]), this PC
//! has to know what their clock shows now: it asks, and [`PeerClock`](crate::course::PeerClock) reads the answers.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside the one of [`share`](crate::share).
pub const PKT_TIME: u8 = 0xA6;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const SIZE: usize = 28;

/// A question, or the answer to one: the times are those of the clock of who writes them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimePacket {
    pub peer_id: u32,
    /// Whom it is for: a host passes it on.
    pub to: u32,
    /// When it was asked, by who asked.
    pub asked_ms: u32,
    /// When the question came and when the answer left, by who answers; `None` in a question.
    pub answer: Option<(u32, u32)>,
}

impl TimePacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_TIME, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u32(self.to);
        w.write_u32(self.asked_ms);
        let (came, left) = self.answer.unwrap_or_default();
        w.write_u32(came);
        w.write_u32(left);
        w.into_vec()
    }

    /// (A question is shorter by nothing: as long as its answer, so that nobody gets more than they sent.)
    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() != SIZE
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_TIME, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, to, asked_ms) = (r.read_u32()?, r.read_u32()?, r.read_u32()?);
        let answer = Some((r.read_u32()?, r.read_u32()?)).filter(|a| *a != (0, 0));
        (peer_id != 0 && to != 0 && peer_id != to).then_some(Self {
            peer_id,
            to,
            asked_ms,
            answer,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_and_its_answer_are_read_as_they_were_written() {
        let asks = TimePacket {
            peer_id: 7,
            to: 9,
            asked_ms: u32::MAX,
            answer: None,
        };
        let answers = TimePacket {
            peer_id: 9,
            to: 7,
            asked_ms: u32::MAX,
            answer: Some((5, 21)),
        };
        for packet in [asks, answers] {
            let bytes = packet.encode();
            assert_eq!(TimePacket::decode(&bytes), Some(packet));
            for n in 0..bytes.len() {
                assert_eq!(TimePacket::decode(&bytes[..n]), None);
            }
        }
        // Nobody asks themselves, and nobody is nobody.
        for (peer_id, to) in [(7, 7), (0, 7), (7, 0)] {
            assert_eq!(
                TimePacket::decode(
                    &TimePacket {
                        peer_id,
                        to,
                        ..asks
                    }
                    .encode()
                ),
                None
            );
        }
    }
}
