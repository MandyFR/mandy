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
const HEAD: usize = 26;
/// As many as fit in a relay's frame.
pub const NAMED_MOST: usize = 280;

/// Of a sort of things, all that there are were named.
pub const WHOLE: u16 = u16::MAX;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NamedPacket {
    pub host_peer_id: u32,
    /// One more at each packet: an older one that comes later says nothing.
    pub seq: u16,
    /// The streets around the guest are the host's.
    pub shares: bool,
    /// How far around the guest, in metres, nothing of the host's was left out, for want of room or of time: of aircraft,
    /// boats, cars and people. The guest's own go no further than that. [`WHOLE`]: nothing was left out.
    pub reach: [u16; 4],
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
        self.reach.iter().for_each(|m| w.write_u16(*m));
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
        let reach = [r.read_u16()?, r.read_u16()?, r.read_u16()?, r.read_u16()?];
        let mut ids = |n: usize| (0..n).map(|_| r.read_u32()).collect::<Option<Vec<u32>>>();
        Some(Self {
            host_peer_id,
            seq,
            shares: first & 0x8000 != 0,
            reach,
            vehicles: ids(vehicles)?,
            people: ids(people)?,
        })
    }
}

/// The packet's kind by which a player says that their game takes lists of their own; an older one is not heard to say it.
pub const PKT_ROOM: u8 = 0xAD;
const ROOM_SIZE: usize = 14;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomPacket {
    pub peer_id: u32,
    /// How many of a host's cars and people their game has room for.
    pub things: u16,
}

impl RoomPacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(ROOM_SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_ROOM, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u16(self.things);
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() != ROOM_SIZE
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_ROOM, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, things) = (r.read_u32()?, r.read_u16()?);
        (peer_id != 0).then_some(Self { peer_id, things })
    }
}

/// The packet's kind that has the colours of some of the host's cars, said a few times when a guest first gets them.
pub const PKT_COLOURS: u8 = 0xAC;
const COLOURS_HEAD: usize = 14;
const COLOURS_EACH: usize = 11;
pub const COLOURS_MOST: usize = 100;

/// The two colours a car is painted in, of those that are known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CarColours {
    pub net_id: u32,
    pub colours: [Option<[u8; 3]>; 2],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColoursPacket {
    pub host_peer_id: u32,
    pub cars: Vec<CarColours>,
}

impl ColoursPacket {
    pub fn encode(&self) -> Vec<u8> {
        let cars = &self.cars[..self.cars.len().min(COLOURS_MOST)];
        let mut w = WireWriter::with_capacity(COLOURS_HEAD + COLOURS_EACH * cars.len());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_COLOURS, MARK, VERSION]);
        w.write_u32(self.host_peer_id);
        w.write_u16(cars.len() as u16);
        for car in cars {
            let [first, second] = car.colours;
            w.write_u32(car.net_id);
            w.write_u8(u8::from(first.is_some()) | u8::from(second.is_some()) << 1);
            w.write_bytes(&first.unwrap_or_default());
            w.write_bytes(&second.unwrap_or_default());
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < COLOURS_HEAD
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_COLOURS, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (host_peer_id, count) = (r.read_u32()?, usize::from(r.read_u16()?));
        if host_peer_id == 0
            || count > COLOURS_MOST
            || buf.len() != COLOURS_HEAD + COLOURS_EACH * count
        {
            return None;
        }
        let colour = |r: &mut WireReader<'_>| Some([r.read_u8()?, r.read_u8()?, r.read_u8()?]);
        let mut one = || {
            let (net_id, known) = (r.read_u32()?, r.read_u8()?);
            let (first, second) = (colour(&mut r)?, colour(&mut r)?);
            let colours = [(known & 1 != 0).then_some(first), (known & 2 != 0).then_some(second)];
            Some(CarColours { net_id, colours })
        };
        let cars = (0..count).map(|_| one()).collect::<Option<Vec<_>>>()?;
        Some(Self { host_peer_id, cars })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::myrl::MAX_RELAY_INNER_PAYLOAD;

    #[test]
    fn the_room_there_is_is_read_as_it_was_written() {
        let one = RoomPacket { peer_id: 7, things: 462 };
        let bytes = one.encode();
        assert_eq!(RoomPacket::decode(&bytes), Some(one));
        (0..bytes.len()).for_each(|n| assert_eq!(RoomPacket::decode(&bytes[..n]), None));
        assert_eq!(RoomPacket::decode(&RoomPacket { peer_id: 0, things: 9 }.encode()), None);
    }

    #[test]
    fn colours_are_read_as_they_were_written() {
        let car = |net_id, a, b| CarColours { net_id, colours: [a, b] };
        let some = ColoursPacket {
            host_peer_id: 3,
            cars: alloc::vec![car(5, Some([1, 2, 3]), None), car(6, None, Some([0, 0, 0])), car(7, None, None)],
        };
        let bytes = some.encode();
        assert_eq!(ColoursPacket::decode(&bytes), Some(some.clone()));
        (0..bytes.len()).for_each(|n| assert_eq!(ColoursPacket::decode(&bytes[..n]), None));
        let full = ColoursPacket { cars: alloc::vec![car(5, None, None); 300], ..some };
        assert!(full.encode().len() <= MAX_RELAY_INNER_PAYLOAD);
        assert_eq!(ColoursPacket::decode(&full.encode()).map(|p| p.cars.len()), Some(COLOURS_MOST));
    }

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let full = NamedPacket {
            host_peer_id: 7,
            seq: 65_535,
            shares: true,
            reach: [WHOLE, 0, 132, 65_534],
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
