//! What the host's people do where they stand: Leonida's own packet of the `MYCP` protocol, like [`riders`](crate::riders).
//! Written for Leonida.
//!
//! Who sits on a bench, leans on a wall or has their telephone at the ear does so by what the title calls a scenario: a kind,
//! by its key, at a place and turned a certain way. A guest's game has the same kinds, and the same benches. Without a word
//! of it whoever sat at the host's stood on that bench at a guest's. It is said when it begins, when it ends and when it is
//! another, a few times over, and again now and then.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`riders`](crate::riders) and the others.
pub const PKT_BUSY: u8 = 0xBD;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEAD: usize = 17;
const EACH: usize = 24;
/// As many are in one packet at the most.
pub const BUSY_MOST: usize = (1_120 - HEAD) / EACH;

/// What one of the host's people does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Busy {
    pub net_id: u32,
    /// The title's key of it; 0: nothing any more.
    pub kind: u32,
    /// Where, and turned which way, as the title has it: an angle from -pi to pi.
    pub at: [f32; 3],
    pub turned: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BusyPacket {
    pub host_peer_id: u32,
    /// The host's time of it: of two words on one of them the later counts, whichever comes last.
    pub at_ms: u32,
    pub people: Vec<Busy>,
}

impl BusyPacket {
    /// `people` in as many packets as it takes.
    pub fn of(host_peer_id: u32, at_ms: u32, people: &[Busy]) -> Vec<Self> {
        people.chunks(BUSY_MOST).map(|people| Self { host_peer_id, at_ms, people: people.to_vec() }).collect()
    }

    pub fn encode(&self) -> Vec<u8> {
        let people = &self.people[..self.people.len().min(BUSY_MOST)];
        let mut w = WireWriter::with_capacity(HEAD + EACH * people.len());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_BUSY, MARK, VERSION]);
        w.write_u32(self.host_peer_id);
        w.write_u32(self.at_ms);
        w.write_u8(people.len() as u8);
        for one in people {
            w.write_u32(one.net_id);
            w.write_u32(one.kind);
            one.at.iter().chain([&one.turned]).for_each(|v| w.write_u32(v.to_bits()));
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD || buf[..4] != COOP_MAGIC || buf[4..8] != [COOP_PROTO_VER, PKT_BUSY, MARK, VERSION] {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (host_peer_id, at_ms, count) = (r.read_u32()?, r.read_u32()?, usize::from(r.read_u8()?));
        if host_peer_id == 0 || count == 0 || count > BUSY_MOST || buf.len() != HEAD + EACH * count {
            return None;
        }
        let mut one = || {
            let (net_id, kind) = (r.read_u32()?, r.read_u32()?);
            let [x, y, z, turned] = [r.read_u32()?, r.read_u32()?, r.read_u32()?, r.read_u32()?].map(f32::from_bits);
            let sound = net_id != 0 && [x, y, z].iter().all(|v| v.is_finite() && v.abs() < 20_000.0) && (-7.0..=7.0).contains(&turned);
            sound.then_some(Busy { net_id, kind, at: [x, y, z], turned })
        };
        let people = (0..count).map(|_| one()).collect::<Option<Vec<_>>>()?;
        Some(Self { host_peer_id, at_ms, people })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::myrl::MAX_RELAY_INNER_PAYLOAD;

    #[test]
    fn what_they_do_is_read_as_it_was_written_and_nothing_else_is() {
        let one = |net_id: u32| Busy { net_id, kind: net_id % 3, at: [net_id as f32, -5.5, 20.25], turned: -1.5 };
        let all: Vec<Busy> = (1..=100).map(one).collect();
        let packets = BusyPacket::of(3, 9, &all);
        let bytes: Vec<Vec<u8>> = packets.iter().map(BusyPacket::encode).collect();
        assert!(bytes.iter().all(|b| b.len() + leonida_invite::SEALING <= MAX_RELAY_INNER_PAYLOAD));
        let read: Vec<Busy> = bytes.iter().flat_map(|b| BusyPacket::decode(b).unwrap().people).collect();
        assert_eq!(read, all);
        (0..bytes[0].len()).for_each(|n| assert_eq!(BusyPacket::decode(&bytes[0][..n]), None));
        assert_eq!(BusyPacket::decode(&[&bytes[0][..], &[0]].concat()), None);
        for wrong in [
            Busy { net_id: 0, ..one(1) },
            Busy { at: [f32::NAN, 0.0, 0.0], ..one(1) },
            Busy { at: [0.0, 1e9, 0.0], ..one(1) },
            Busy { turned: f32::INFINITY, ..one(1) },
        ] {
            assert_eq!(BusyPacket::decode(&BusyPacket { host_peer_id: 3, at_ms: 0, people: alloc::vec![wrong] }.encode()), None);
        }
        assert_eq!(BusyPacket::decode(&BusyPacket { host_peer_id: 0, at_ms: 0, people: alloc::vec![one(1)] }.encode()), None);
        assert!(BusyPacket::of(3, 9, &[]).is_empty());
    }
}
