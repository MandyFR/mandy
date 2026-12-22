//! The packets of the door, in the protocol's own frame (`MYCP`): of a kind far from the ten the
//! protocol has, so an engine that does not know them drops them where it drops any unknown kind.
//! Every length is exact, and no answer is longer than what it answers, but the last one, to who
//! proved the secret.

use crate::crypto::{COOKIE, PROOF, SALT, SEALED, SHARE};

const START: [u8; 5] = *b"MYCP\x03";
/// The kind of these packets (`leonida-mp`'s `PKT_SHARE` is the one before).
pub const KIND: u8 = 0xA8;
/// Leonida's mark, then the version of these packets; another version is not read.
const MARK: [u8; 2] = [b'M', 1];
const HEAD: usize = 17;
/// The start of the guest's half: which exchange an answer is for.
pub(crate) const ECHO: usize = 8;
/// An `Ask` is as long as the `Open` or the `Here` that answers it.
const PAD: usize = SHARE - SALT;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Say {
    /// Who are you? With the number to send back.
    Ask {
        cookie: [u8; COOKIE],
        salt: [u8; SALT],
    },
    /// The guest's half of an exchange; zeros before it was asked: a knock.
    Open {
        cookie: [u8; COOKIE],
        share: [u8; SHARE],
    },
    /// The host's half.
    Reply {
        echo: [u8; ECHO],
        share: [u8; SHARE],
    },
    /// The guest knows the secret.
    Proof {
        echo: [u8; ECHO],
        proof: [u8; PROOF],
    },
    /// So does the host, and here is the session's key.
    Welcome {
        echo: [u8; ECHO],
        proof: [u8; PROOF],
        sealed: [u8; SEALED],
    },
    Refuse {
        echo: [u8; ECHO],
        why: u8,
    },
    /// Who already has the session's key says so.
    Here {
        cookie: [u8; COOKIE],
        proof: [u8; PROOF],
    },
}

/// A packet: from one player's number to another's (0: not known yet).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Packet {
    pub from: u32,
    pub to: u32,
    pub say: Say,
}

/// Whether `bytes` are one of these packets, whatever they say.
pub fn is_ours(bytes: &[u8]) -> bool {
    bytes.len() >= HEAD && bytes[..5] == START && bytes[5] == KIND
}

impl Packet {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let (what, body): (u8, Vec<u8>) = match &self.say {
            Say::Ask { cookie, salt } => {
                (1, [cookie.as_slice(), salt.as_slice(), &[0; PAD]].concat())
            }
            Say::Open { cookie, share } => (2, [*cookie, *share].concat()),
            Say::Reply { echo, share } => (3, [echo.as_slice(), share.as_slice()].concat()),
            Say::Proof { echo, proof } => (4, [echo.as_slice(), proof.as_slice()].concat()),
            Say::Welcome {
                echo,
                proof,
                sealed,
            } => (
                5,
                [echo.as_slice(), proof.as_slice(), sealed.as_slice()].concat(),
            ),
            Say::Refuse { echo, why } => (6, [echo.as_slice(), &[*why]].concat()),
            Say::Here { cookie, proof } => (7, [*cookie, *proof].concat()),
        };
        let mut out = Vec::with_capacity(HEAD + body.len());
        out.extend_from_slice(&START);
        out.push(KIND);
        out.extend_from_slice(&MARK);
        out.push(what);
        out.extend_from_slice(&self.from.to_le_bytes());
        out.extend_from_slice(&self.to.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        if !is_ours(bytes) || bytes[6..8] != MARK {
            return None;
        }
        let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        let (from, to) = (number(9)?, number(13)?);
        let mut rest = Rest(&bytes[HEAD..]);
        let say = match bytes[8] {
            1 => {
                let (cookie, salt) = (rest.take()?, rest.take()?);
                rest.take::<PAD>()?;
                Say::Ask { cookie, salt }
            }
            2 => Say::Open {
                cookie: rest.take()?,
                share: rest.take()?,
            },
            3 => Say::Reply {
                echo: rest.take()?,
                share: rest.take()?,
            },
            4 => Say::Proof {
                echo: rest.take()?,
                proof: rest.take()?,
            },
            5 => Say::Welcome {
                echo: rest.take()?,
                proof: rest.take()?,
                sealed: rest.take()?,
            },
            6 => Say::Refuse {
                echo: rest.take()?,
                why: rest.take::<1>()?[0],
            },
            7 => Say::Here {
                cookie: rest.take()?,
                proof: rest.take()?,
            },
            _ => return None,
        };
        (rest.0.is_empty() && from != 0).then_some(Self { from, to, say })
    }
}

struct Rest<'a>(&'a [u8]);

impl Rest<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (now, then) = self.0.split_first_chunk::<N>()?;
        self.0 = then;
        Some(*now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Packet> {
        let of = |say| Packet {
            from: 7,
            to: 9,
            say,
        };
        vec![
            of(Say::Ask {
                cookie: [1; COOKIE],
                salt: [2; SALT],
            }),
            of(Say::Open {
                cookie: [3; COOKIE],
                share: [4; SHARE],
            }),
            of(Say::Reply {
                echo: [5; ECHO],
                share: [6; SHARE],
            }),
            of(Say::Proof {
                echo: [7; ECHO],
                proof: [8; PROOF],
            }),
            of(Say::Welcome {
                echo: [9; ECHO],
                proof: [10; PROOF],
                sealed: [11; SEALED],
            }),
            of(Say::Refuse {
                echo: [12; ECHO],
                why: 1,
            }),
            of(Say::Here {
                cookie: [13; COOKIE],
                proof: [14; PROOF],
            }),
        ]
    }

    #[test]
    fn a_packet_is_read_as_it_was_written_and_no_other_way() {
        for p in all() {
            let bytes = p.encode();
            assert_eq!(Packet::decode(&bytes).as_ref(), Some(&p));
            for n in 0..bytes.len() {
                assert_eq!(Packet::decode(&bytes[..n]), None, "{n} bytes of {p:?}");
            }
            assert_eq!(Packet::decode(&[bytes.as_slice(), &[0]].concat()), None);
            let changed = |at: usize| {
                let mut b = bytes.clone();
                b[at] ^= 0x40;
                Packet::decode(&b)
            };
            // The frame, the kind, the mark and the version; a kind of packet nobody has.
            assert!((0..9).all(|at| changed(at).is_none()));
        }
        assert_eq!(
            Packet::decode(
                &Packet {
                    from: 0,
                    ..all()[0].clone()
                }
                .encode()
            ),
            None
        );
    }

    /// Nobody can have a host send more than was sent to it, to an address that did not answer.
    #[test]
    fn an_answer_is_no_longer_than_the_question() {
        let long = |n: usize| all()[n].encode().len();
        let (ask, open, reply, proof, refuse, here) =
            (long(0), long(1), long(2), long(3), long(5), long(6));
        assert!(ask <= open && here <= ask && reply <= open && refuse <= proof);
    }
}
