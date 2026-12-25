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

/// A list for a guest that takes all its host has ([`RoomPacket::all`]) is longer than one packet, and goes in parts of so
/// many at the most.
const LONG_VERSION: u8 = 2;
const LONG_HEAD: usize = HEAD + 12;
pub const LONG_MOST: usize = 270;
pub const PARTS_MOST: usize = 6;

/// What such a list says besides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Long {
    /// Which part this is, from 0, and of how many. A list is one when all of them came.
    pub part: u8,
    pub parts: u8,
    /// What stands within `stands_m` of this point of the map is the host's, cars that are parked and boats that are
    /// moored; beyond it the host's game has too few, and there are the guest's own.
    pub centre: [i32; 2],
    pub stands_m: u16,
}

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
    /// `None`: a list as every guest reads it.
    pub long: Option<Long>,
}

impl NamedPacket {
    /// The whole list `self` in as many packets as it takes, for a guest that takes all.
    pub fn in_parts(&self, centre: [i32; 2], stands_m: u16) -> Vec<Self> {
        let all: Vec<(bool, u32)> =
            self.vehicles.iter().map(|id| (true, *id)).chain(self.people.iter().map(|id| (false, *id))).collect();
        let parts = all.len().div_ceil(LONG_MOST).clamp(1, PARTS_MOST);
        let part = |i: usize| {
            let some = all.iter().skip(i * LONG_MOST).take(LONG_MOST);
            let of = |vehicle: bool| some.clone().filter(|one| one.0 == vehicle).map(|one| one.1).collect();
            let long = Long { part: i as u8, parts: parts as u8, centre, stands_m };
            Self { vehicles: of(true), people: of(false), long: Some(long), ..self.clone() }
        };
        (0..parts).map(part).collect()
    }

    pub fn encode(&self) -> Vec<u8> {
        let (most, version) = if self.long.is_some() { (LONG_MOST, LONG_VERSION) } else { (NAMED_MOST, VERSION) };
        let vehicles = &self.vehicles[..self.vehicles.len().min(most)];
        let people = &self.people[..self.people.len().min(most - vehicles.len())];
        let mut w = WireWriter::with_capacity(LONG_HEAD + 4 * (vehicles.len() + people.len()));
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_NAMED, MARK, version]);
        w.write_u32(self.host_peer_id);
        w.write_u16(self.seq);
        w.write_u16(vehicles.len() as u16 | u16::from(self.shares) << 15);
        w.write_u16(people.len() as u16);
        self.reach.iter().for_each(|m| w.write_u16(*m));
        if let Some(long) = self.long {
            w.write_u8(long.part);
            w.write_u8(long.parts);
            long.centre.iter().for_each(|m| w.write_u32(*m as u32));
            w.write_u16(long.stands_m);
        }
        vehicles.iter().chain(people).for_each(|id| w.write_u32(*id));
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD
            || buf[..4] != COOP_MAGIC
            || buf[4..7] != [COOP_PROTO_VER, PKT_NAMED, MARK]
        {
            return None;
        }
        let (head, most) = match buf[7] {
            VERSION => (HEAD, NAMED_MOST),
            LONG_VERSION => (LONG_HEAD, LONG_MOST),
            _ => return None,
        };
        let mut r = WireReader::new(&buf[8..]);
        let (host_peer_id, seq) = (r.read_u32()?, r.read_u16()?);
        let (first, second) = (r.read_u16()?, r.read_u16()?);
        let (vehicles, people) = (usize::from(first & 0x7FFF), usize::from(second));
        if host_peer_id == 0
            || vehicles + people > most
            || buf.len() != head + 4 * (vehicles + people)
        {
            return None;
        }
        let reach = [r.read_u16()?, r.read_u16()?, r.read_u16()?, r.read_u16()?];
        let mut long = None;
        if head == LONG_HEAD {
            let (part, parts) = (r.read_u8()?, r.read_u8()?);
            let centre = [r.read_u32()? as i32, r.read_u32()? as i32];
            let on_the_map = centre.iter().all(|m| m.unsigned_abs() < 100_000);
            if part >= parts || usize::from(parts) > PARTS_MOST || !on_the_map {
                return None;
            }
            long = Some(Long { part, parts, centre, stands_m: r.read_u16()? });
        }
        let mut ids = |n: usize| (0..n).map(|_| r.read_u32()).collect::<Option<Vec<u32>>>();
        Some(Self {
            host_peer_id,
            seq,
            shares: first & 0x8000 != 0,
            reach,
            vehicles: ids(vehicles)?,
            people: ids(people)?,
            long,
        })
    }
}

/// The packet's kind by which a player says that their game takes lists of their own; an older one is not heard to say it.
pub const PKT_ROOM: u8 = 0xAD;
const ROOM_SIZE: usize = 14;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomPacket {
    pub peer_id: u32,
    /// How many of a host's cars and people their game has room for. One that takes all says how many of each
    /// ([`all`](Self::all)), in a number that a host who does not know of it takes for more than it ever sends.
    pub things: u16,
}

/// In `things`: this game takes all its host has; and after it the vehicles and the people, by fours.
const TAKES_ALL: u16 = 1 << 15;

impl RoomPacket {
    pub fn all(peer_id: u32, vehicles: usize, people: usize) -> Self {
        let (vehicles, people) = ((vehicles / 4).min(0xFF) as u16, (people / 4).min(0x7F) as u16);
        Self { peer_id, things: TAKES_ALL | vehicles << 7 | people }
    }

    /// The vehicles and people there is room for, of a game that takes all.
    pub fn of_all(&self) -> Option<(usize, usize)> {
        let of = |by_fours: u16| usize::from(by_fours) * 4;
        (self.things & TAKES_ALL != 0).then(|| (of(self.things >> 7 & 0xFF), of(self.things & 0x7F)))
    }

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

    /// A guest that takes all says how many of each; to an older host it is more than that sends anybody.
    #[test]
    fn a_game_that_takes_all_says_so_in_the_same_packet() {
        for (vehicles, people) in [(0, 0), (468, 216), (540, 448), (5_000, 5_000)] {
            let one = RoomPacket::all(7, vehicles, people);
            assert_eq!(RoomPacket::decode(&one.encode()), Some(one));
            assert_eq!(one.of_all(), Some((vehicles.min(1_020), people.min(508))));
            assert!(one.things > 1_000);
        }
        assert_eq!(RoomPacket { peer_id: 7, things: 600 }.of_all(), None);
    }

    #[test]
    fn a_long_list_goes_in_parts_and_none_of_it_is_lost() {
        let whole = |vehicles: u32, people: u32| NamedPacket {
            host_peer_id: 7,
            seq: 9,
            shares: true,
            reach: [WHOLE, 0, 132, 65_534],
            vehicles: (1..=vehicles).collect(),
            people: (5_000..5_000 + people).collect(),
            long: None,
        };
        for (vehicles, people, packets) in [(0, 0, 1), (100, 170, 1), (500, 300, 3), (0, 271, 2)] {
            let all = whole(vehicles, people);
            let parts: Vec<_> = all.in_parts([-1_500, 2_000], 560).iter().map(NamedPacket::encode).collect();
            assert_eq!(parts.len(), packets);
            assert!(parts.iter().all(|p| p.len() <= MAX_RELAY_INNER_PAYLOAD));
            let read: Vec<_> = parts.iter().map(|p| NamedPacket::decode(p).unwrap()).collect();
            for (i, part) in read.iter().enumerate() {
                let long = Long { part: i as u8, parts: packets as u8, centre: [-1_500, 2_000], stands_m: 560 };
                assert_eq!((part.long, part.seq, part.shares, part.reach), (Some(long), 9, true, all.reach));
            }
            let of = |ids: fn(&NamedPacket) -> &Vec<u32>| read.iter().flat_map(|p| ids(p).clone()).collect::<Vec<_>>();
            assert_eq!((of(|p| &p.vehicles), of(|p| &p.people)), (all.vehicles.clone(), all.people.clone()));
            for n in 0..parts[0].len() {
                assert_eq!(NamedPacket::decode(&parts[0][..n]), None);
            }
        }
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
            long: None,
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
