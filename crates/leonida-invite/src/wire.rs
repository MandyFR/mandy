//! The packets of the door, in the protocol's own frame (`MYCP`): of a kind far from the ten the
//! protocol has, so an engine that does not know them drops them where it drops any unknown kind.
//! Every length is exact, and no answer is longer than what it answers, but to who proved the
//! secret, or is known to be at that address.
//!
//! And how a packet of the game is sealed ([`is_sealed`]): in the same frame, its kind, the number of
//! the packet, what is in it and the tag.

use crate::crypto::{COOKIE, EPOCH, PROOF, SALT, SEALED, SHARE, TAG};

const START: [u8; 5] = *b"MYCP\x03";
/// The kind of these packets (`leonida-mp`'s `PKT_SHARE` is the one before).
pub const KIND: u8 = 0xA8;
/// A sealed packet of the protocol, without the five bytes each of those begins with; and a sealed
/// one of any other kind, whole.
const SEALED_KIND: u8 = 0xA9;
const SEALED_WHOLE: u8 = 0xAA;
/// Leonida's mark, then the version of all that is said in a session, these packets and those sealed after them: one
/// more each time one of them changes. Nobody is in a session of another version: what comes from there is not read but
/// for a refusal, which every version from 4 on has as it is here, and so has it the start of a knock ([`another`]).
const MARK: [u8; 2] = [b'M', 4];
const OPENS: u8 = 2;
const REFUSES: u8 = 6;
const HEAD: usize = 17;
/// The start of the guest's half: which exchange an answer is for.
pub(crate) const ECHO: usize = 8;
/// What an `Ask` gives back of the `Open` it answers (zeros when it answers none). An `Ask` is as
/// long as an `Open`.
pub(crate) const BACK: usize = SHARE - SALT;
/// How long an `Ask` is. Who sent less than that from an address nobody knows is not asked who they are: the address may
/// be somebody else's, and they would get more than was sent.
pub const ASKING: usize = HEAD + COOKIE + SHARE;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Say {
    /// Who are you? With the number to send back.
    Ask {
        cookie: [u8; COOKIE],
        salt: [u8; SALT],
        back: [u8; BACK],
    },
    /// The guest's half of an exchange; before it was asked, a knock: no cookie, and a number of
    /// the guest's, for it to know the answer by.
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
        epoch: [u8; EPOCH],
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
        epoch: [u8; EPOCH],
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

/// Of one of these packets: the player it says it is from, when it asks who this one is.
pub fn who_asks(bytes: &[u8]) -> Option<u32> {
    match Packet::decode(bytes)? {
        Packet {
            from,
            say: Say::Ask { .. },
            ..
        } => Some(from),
        _ => None,
    }
}

/// Of one of these packets of a game of another version, who it says it is from and the start of what it holds: of a
/// knock, what a refusal gives back.
pub(crate) fn another(bytes: &[u8]) -> Option<(u32, Option<[u8; ECHO]>)> {
    if !is_ours(bytes) || bytes[6] != MARK[0] || bytes[7] == MARK[1] {
        return None;
    }
    let from = u32::from_le_bytes(bytes[9..13].try_into().ok()?);
    let share = bytes.get(HEAD + COOKIE..HEAD + COOKIE + ECHO);
    let echo = share.filter(|_| bytes[8] == OPENS);
    (from != 0).then_some((from, echo.and_then(|s| s.try_into().ok())))
}

/// The readable start of a sealed packet: the frame, the kind and the packet's number.
pub(crate) const SEALED_HEAD: usize = 6 + 6;
/// What sealing adds to a packet of the protocol.
pub const SEALING: usize = SEALED_HEAD + TAG - START.len();

/// Whether `bytes` are a sealed packet, whoever sealed it.
pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.len() >= SEALED_HEAD + TAG
        && bytes[..5] == START
        && matches!(bytes[5], SEALED_KIND | SEALED_WHOLE)
}

/// `packet` as it is before it is sealed: the head with its `number`, then what is hidden.
pub(crate) fn to_seal(number: u64, packet: &[u8]) -> Vec<u8> {
    let (kind, inside) = match packet.strip_prefix(START.as_slice()) {
        Some(rest) => (SEALED_KIND, rest),
        None => (SEALED_WHOLE, packet),
    };
    let mut out = Vec::with_capacity(SEALED_HEAD + inside.len() + TAG);
    out.extend_from_slice(&START);
    out.push(kind);
    out.extend_from_slice(&number.to_le_bytes()[..6]);
    out.extend_from_slice(inside);
    out
}

/// The number of a sealed packet, as it says.
pub(crate) fn number(sealed: &[u8]) -> u64 {
    let mut out = [0; 8];
    out[..6].copy_from_slice(&sealed[6..SEALED_HEAD]);
    u64::from_le_bytes(out)
}

/// The packet again, from what was hidden in `sealed`.
pub(crate) fn opened(sealed: &[u8], inside: Vec<u8>) -> Vec<u8> {
    if sealed[5] == SEALED_KIND {
        [START.as_slice(), &inside].concat()
    } else {
        inside
    }
}

impl Packet {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let (what, body): (u8, Vec<u8>) = match &self.say {
            Say::Ask { cookie, salt, back } => {
                (1, [cookie.as_slice(), salt.as_slice(), back].concat())
            }
            Say::Open { cookie, share } => (OPENS, [*cookie, *share].concat()),
            Say::Reply { echo, share } => (3, [echo.as_slice(), share.as_slice()].concat()),
            Say::Proof { echo, proof, epoch } => {
                (4, [echo.as_slice(), proof.as_slice(), epoch].concat())
            }
            Say::Welcome {
                echo,
                proof,
                sealed,
            } => (
                5,
                [echo.as_slice(), proof.as_slice(), sealed.as_slice()].concat(),
            ),
            Say::Refuse { echo, why } => (REFUSES, [echo.as_slice(), &[*why]].concat()),
            Say::Here {
                cookie,
                proof,
                epoch,
            } => (7, [cookie.as_slice(), proof.as_slice(), epoch].concat()),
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
        if !is_ours(bytes) || bytes[6] != MARK[0] || (bytes[7] != MARK[1] && bytes[8] != REFUSES) {
            return None;
        }
        let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        let (from, to) = (number(9)?, number(13)?);
        let mut rest = Rest(&bytes[HEAD..]);
        let say = match bytes[8] {
            1 => Say::Ask {
                cookie: rest.take()?,
                salt: rest.take()?,
                back: rest.take()?,
            },
            OPENS => Say::Open {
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
                epoch: rest.take()?,
            },
            5 => Say::Welcome {
                echo: rest.take()?,
                proof: rest.take()?,
                sealed: rest.take()?,
            },
            REFUSES => Say::Refuse {
                echo: rest.take()?,
                why: rest.take::<1>()?[0],
            },
            7 => Say::Here {
                cookie: rest.take()?,
                proof: rest.take()?,
                epoch: rest.take()?,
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
                back: [15; BACK],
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
                epoch: [16; EPOCH],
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
                epoch: [17; EPOCH],
            }),
        ]
    }

    #[test]
    fn a_question_is_as_long_as_is_said() {
        for p in all() {
            if matches!(p.say, Say::Ask { .. } | Say::Open { .. }) {
                assert_eq!(p.encode().len(), ASKING);
            }
        }
    }

    #[test]
    fn a_sealed_packet_is_told_from_the_others_and_gives_back_what_was_in_it() {
        let state = [START.as_slice(), &[2, 0, 0, 7, 7, 7, 7]].concat();
        let ping = b"MYRL\x01\x07 and so on".to_vec();
        for packet in [state, ping] {
            let hidden = to_seal(0x0102_0304_0506, &packet);
            let mut sealed = hidden.clone();
            sealed.extend([0; TAG]);
            assert!(is_sealed(&sealed) && !is_ours(&sealed) && Packet::decode(&sealed).is_none());
            assert_eq!(number(&sealed), 0x0102_0304_0506);
            let inside = hidden[SEALED_HEAD..].to_vec();
            assert_eq!(opened(&sealed, inside), packet);
            assert!(!is_sealed(&packet) && !is_sealed(&sealed[..SEALED_HEAD + TAG - 1]));
        }
        assert!(all().iter().all(|p| !is_sealed(&p.encode())));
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
            // The frame, the kind, the mark and the version; a kind of packet nobody has. (Another version's refusal is
            // read: it says so.)
            let refuses = matches!(p.say, Say::Refuse { .. });
            assert!((0..9).all(|at| changed(at).is_none() != (refuses && at == 7)));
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
    /// (Who is known to be at one is told a little more there: sixteen bytes.)
    #[test]
    fn an_answer_is_no_longer_than_the_question() {
        let long = |n: usize| all()[n].encode().len();
        let (ask, open, reply, proof, refuse, here) =
            (long(0), long(1), long(2), long(3), long(5), long(6));
        assert!(ask <= open && reply <= open && refuse <= proof && here <= ask + EPOCH);
    }

    #[test]
    fn who_asks_is_said_of_a_question_only() {
        for (n, p) in all().iter().enumerate() {
            assert_eq!(who_asks(&p.encode()), (n == 0).then_some(7));
        }
        assert_eq!(who_asks(b"MYCP"), None);
    }
}
