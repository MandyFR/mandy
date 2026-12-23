//! What of the host's streets a guest is to have: all of it by number, once a second, to each guest their own. Leonida's
//! own packet of the `MYCP` protocol, like [`share`](crate::share). Written for Leonida.
//!
//! The cars and people themselves go in a `PKT_WORLD_SYNC` ([`streets`](crate::streets)), each as often as it changes and
//! as near as it is; a parked car is said and then no more. So that one that is gone goes at the guest's too, and none
//! stays for a word that was lost, this says which there are. It says as well whether the streets around the guest are the
//! host's, or their own again: one of the two decides, not each for themselves.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`burns`](crate::burns) and the others.
pub const PKT_NAMED: u8 = 0xAB;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEAD: usize = 18;
/// As many as fit in a relay's frame.
pub const NAMED_MOST: usize = 280;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NamedPacket {
    pub host_peer_id: u32,
    /// One more at each packet: an older one that comes later says nothing.
    pub seq: u16,
    /// The streets around the guest are the host's.
    pub shares: bool,
    pub vehicles: Vec<u32>,
    pub people: Vec<u32>,
}

impl NamedPacket {
    pub fn encode(&self) -> Vec<u8> {
        let vehicles = &self.vehicles[..self.vehicles.len().min(NAMED_MOST)];
        let people = &self.people[..self.people.len().min(NAMED_MOST - vehicles.len())];
        let mut w = WireWriter::with_capacity(HEAD + 4 * (vehicles.len() + people.len()));
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_NAMED, MARK, VERSION]);
        w.write_u32(self.host_peer_id);
        w.write_u16(self.seq);
        w.write_u16(vehicles.len() as u16 | u16::from(self.shares) << 15);
        w.write_u16(people.len() as u16);
        vehicles.iter().chain(people).for_each(|id| w.write_u32(*id));
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_NAMED, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (host_peer_id, seq) = (r.read_u32()?, r.read_u16()?);
        let (first, second) = (r.read_u16()?, r.read_u16()?);
        let (vehicles, people) = (usize::from(first & 0x7FFF), usize::from(second));
        if host_peer_id == 0
            || vehicles + people > NAMED_MOST
            || buf.len() != HEAD + 4 * (vehicles + people)
        {
            return None;
        }
        let mut ids = |n: usize| (0..n).map(|_| r.read_u32()).collect::<Option<Vec<u32>>>();
        Some(Self {
            host_peer_id,
            seq,
            shares: first & 0x8000 != 0,
            vehicles: ids(vehicles)?,
            people: ids(people)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::myrl::MAX_RELAY_INNER_PAYLOAD;

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let full = NamedPacket {
            host_peer_id: 7,
            seq: 65_535,
            shares: true,
            vehicles: (1..=180).collect(),
            people: (500..600).collect(),
        };
        let none = NamedPacket { shares: false, vehicles: Vec::new(), people: Vec::new(), ..full.clone() };
        for one in [&full, &none] {
            let bytes = one.encode();
            assert!(bytes.len() <= MAX_RELAY_INNER_PAYLOAD);
            assert_eq!(NamedPacket::decode(&bytes).as_ref(), Some(one));
            for n in 0..bytes.len() {
                assert_eq!(NamedPacket::decode(&bytes[..n]), None);
            }
            assert_eq!(NamedPacket::decode(&[&bytes[..], &[0]].concat()), None);
        }
        assert_eq!(NamedPacket::decode(&NamedPacket { host_peer_id: 0, ..full }.encode()), None);
    }
}
