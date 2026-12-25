//! What a game does with a question for the time and with what must arrive (`time.rs`, `sure.rs` of the protocol): it
//! answers. Without that the real game would not know this player's clock, and would say everything again and again.

use std::collections::HashMap;

use leonida_mp::MycpPacket;
use leonida_mp::sure::Sure;
use leonida_mp::time::TimePacket;

#[derive(Default)]
pub struct Spoken {
    sure: HashMap<u32, Sure>,
}

/// What came of a packet.
#[derive(Default)]
pub struct Heard {
    /// To be sent back to who said it.
    pub answers: Vec<Vec<u8>>,
    /// The packet that was inside, the first time it came.
    pub inside: Option<Vec<u8>>,
    /// It was for somebody else.
    pub for_another: Option<u32>,
}

/// A word is said again for so long, until it is there.
const SAID_FOR_MS: u32 = 10_000;

impl Spoken {
    /// `word` for `to`, the way that is said again until it is there. `None`: too long for that.
    pub fn say(&mut self, me: u32, to: u32, word: &[u8], now_ms: u32) -> Option<Vec<u8>> {
        self.sure.entry(to).or_default().say((me, to), word, now_ms, SAID_FOR_MS)
    }

    /// What is to be said to them again now.
    pub fn again(&mut self, me: u32, to: u32, now_ms: u32) -> Vec<Vec<u8>> {
        self.sure.get_mut(&to).map_or_else(Vec::new, |sure| sure.due((me, to), now_ms, 100))
    }

    /// `None`: `packet` is neither.
    pub fn hear(&mut self, me: u32, packet: &MycpPacket, now_ms: u32) -> Option<Heard> {
        let mut heard = Heard::default();
        match packet {
            MycpPacket::Time(t) if t.to != me => heard.for_another = Some(t.to),
            MycpPacket::Sure(p) if p.to != me => heard.for_another = Some(p.to),
            MycpPacket::Time(t) => {
                if t.answer.is_none() {
                    let back = TimePacket {
                        peer_id: me,
                        to: t.peer_id,
                        asked_ms: t.asked_ms,
                        answer: Some((now_ms, now_ms)),
                    };
                    heard.answers.push(back.encode());
                }
            }
            MycpPacket::Sure(p) => {
                let with = self.sure.entry(p.peer_id).or_default();
                heard.inside = with.hear(p.clone());
                heard.answers = with.due((me, p.peer_id), now_ms, 100);
            }
            _ => return None,
        }
        Some(heard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_mp::{ChatPacket, PlatformTag};

    #[test]
    fn it_answers_as_a_game_does() {
        let mut they = Sure::default();
        let mut me = Spoken::default();
        let word = ChatPacket {
            sender_peer_id: 1,
            platform: PlatformTag::PcWindows,
            flags: 0,
            seq: 1,
            name: "A".into(),
            text: "hello".into(),
        }
        .encode();
        let said = they.say((1, 2), &word, 100, 5_000).unwrap();
        let said = MycpPacket::decode(&said).unwrap();
        let heard = me.hear(2, &said, 40).unwrap();
        assert_eq!(heard.inside.as_deref(), Some(word.as_slice()));
        let Some(MycpPacket::Sure(back)) = MycpPacket::decode(&heard.answers[0]) else {
            panic!("no answer");
        };
        assert!(they.hear(back).is_none() && they.waits() == 0);
        assert!(me.hear(2, &said, 41).unwrap().inside.is_none(), "once");
        assert_eq!(me.hear(3, &said, 42).unwrap().for_another, Some(2));

        let ask = TimePacket {
            peer_id: 1,
            to: 2,
            asked_ms: 7,
            answer: None,
        };
        let heard = me.hear(2, &MycpPacket::Time(ask), 50).unwrap();
        let Some(MycpPacket::Time(t)) = MycpPacket::decode(&heard.answers[0]) else {
            panic!("no answer");
        };
        assert_eq!((t.asked_ms, t.answer), (7, Some((50, 50))));
        assert!(
            me.hear(2, &MycpPacket::decode(&word).unwrap(), 51)
                .is_none()
        );
    }
}
