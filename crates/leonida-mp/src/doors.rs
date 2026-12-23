//! The doors of the world: how far one stands open that a player moved. Leonida's own packet of the `MYCP` protocol, like
//! [`share`](crate::share). Written for Leonida.
//!
//! While a door moves its opening is said a few times a second to everybody, and one that is lost is made good by the
//! next; where it came to rest is said once, by the way of what must arrive ([`sure`](crate::sure)). A door that is locked
//! is never said, and nothing here says that one is to be unlocked. Which door is whose to say: [`keep`].

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

pub mod keep;

/// The packet's kind, beside those of [`looks`](crate::looks), [`share`](crate::share), [`time`](crate::time) and
/// [`sure`](crate::sure).
pub const PKT_DOORS: u8 = 0xA9;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEAD: usize = 16;
const EACH: usize = 9;
/// The most doors in one packet.
pub const MOST: usize = 16;
/// Wide open to one side, on the wire.
const WIDE: f32 = 127.0;

/// A door and how far it stands open: 0 shut, 1 and -1 wide open to one side and to the other.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DoorSaid {
    /// The title's own number of the door, the same in every player's game: it comes of its place in the world.
    pub key: u64,
    pub open: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DoorsPacket {
    pub peer_id: u32,
    /// One more at each packet of this player's: an older word on a door that comes later says nothing.
    pub seq: u16,
    /// They came to rest there; else they are on their way.
    pub still: bool,
    pub doors: Vec<DoorSaid>,
}

impl DoorsPacket {
    pub fn encode(&self) -> Vec<u8> {
        let doors = &self.doors[..self.doors.len().min(MOST)];
        let mut w = WireWriter::with_capacity(HEAD + EACH * doors.len());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_DOORS, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u16(self.seq);
        w.write_bytes(&[u8::from(self.still), doors.len() as u8]);
        for door in doors {
            w.write_u64(door.key);
            // (What is no number becomes 0.)
            let open = crate::math_core::roundf(door.open.clamp(-1.0, 1.0) * WIDE) as i8;
            w.write_bytes(&open.to_le_bytes());
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD + EACH
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_DOORS, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, seq) = (r.read_u32()?, r.read_u16()?);
        let (still, count) = (r.read_u8()?, usize::from(r.read_u8()?));
        if peer_id == 0 || still > 1 || count > MOST || buf.len() != HEAD + EACH * count {
            return None;
        }
        let mut doors = Vec::with_capacity(count);
        for _ in 0..count {
            let (key, open) = (r.read_u64()?, r.read_u8()? as i8);
            if key == 0 || open == i8::MIN {
                return None;
            }
            doors.push(DoorSaid {
                key,
                open: f32::from(open) / WIDE,
            });
        }
        Some(Self {
            peer_id,
            seq,
            still: still == 1,
            doors,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(doors: usize) -> DoorsPacket {
        DoorsPacket {
            peer_id: 7,
            seq: 65_535,
            still: true,
            doors: (0..doors)
                .map(|i| DoorSaid {
                    key: 0x9000_0000_0000_0000 + i as u64,
                    open: (i as f32 - 8.0) / WIDE,
                })
                .collect(),
        }
    }

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        for n in [1, 2, MOST] {
            let one = packet(n);
            let bytes = one.encode();
            assert_eq!(DoorsPacket::decode(&bytes), Some(one));
            assert!((0..bytes.len()).all(|n| DoorsPacket::decode(&bytes[..n]).is_none()));
            assert_eq!(DoorsPacket::decode(&[&bytes[..], &[0]].concat()), None);
        }
        // The most there are, and they fit in what must arrive.
        assert_eq!(packet(MOST + 9).encode().len(), packet(MOST).encode().len());
        assert!(packet(MOST).encode().len() <= crate::sure::MAX_INSIDE);
        let with = |at: usize, to: u8| {
            let mut bytes = packet(2).encode();
            bytes[at] = to;
            DoorsPacket::decode(&bytes)
        };
        assert!(with(8, 0).is_none(), "nobody's");
        assert!(with(14, 2).is_none() && with(15, 3).is_none() && with(15, 0).is_none());
        assert!(with(24, 0x80).is_none(), "wider than open");
        let nameless = DoorsPacket {
            doors: alloc::vec![DoorSaid { key: 0, open: 1.0 }],
            ..packet(1)
        };
        assert_eq!(DoorsPacket::decode(&nameless.encode()), None);
    }

    #[test]
    fn what_is_no_opening_is_written_as_one() {
        for (open, read) in [
            (f32::NAN, 0.0),
            (f32::INFINITY, 1.0),
            (f32::NEG_INFINITY, -1.0),
            (7.0, 1.0),
            (-1.0, -1.0),
        ] {
            let one = DoorsPacket {
                doors: alloc::vec![DoorSaid { key: 1, open }],
                ..packet(1)
            };
            let back = DoorsPacket::decode(&one.encode()).unwrap();
            assert_eq!(back.doors[0].open, read, "{open}");
        }
    }
}
