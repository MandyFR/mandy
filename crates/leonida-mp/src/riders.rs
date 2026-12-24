//! Who sits in the host's cars: Leonida's own packet of the `MYCP` protocol, like [`named`](crate::named). Written for
//! Leonida.
//!
//! A place of the streets ([`streets`](crate::streets)) says that a car has a driver, and nothing of them: a guest's game put
//! somebody there it had at hand, the same in every car or a gull, and never a passenger. Here each seat of a car that is
//! taken has the model of who sits in it and what they wear. It is said when it changes, a few times over, and again now and
//! then; an older game does not read it and does as before.
//!
//! Who of them is dead where they sit goes in a second form of it ([`DeadRidersPacket`]), beside the first: a game that has
//! the first form only does not read the second, and has who sits there as ever. It comes every few seconds with nobody dead
//! too, for a guest to know that this host says it, and that it hears of harm to a passenger ([`number_of`]).

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`named`](crate::named) and the others.
pub const PKT_RIDERS: u8 = 0xBC;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const DEAD_VERSION: u8 = 2;
const HEAD: usize = 17;
/// Of a car, who is dead in it.
const EACH_DEAD: usize = 6;
/// A car without who sits in it, and each of them.
const CAR: usize = 5;
const EACH: usize = 13;
/// The most seats of one car, and about as many bytes in one packet.
pub const SEATS_MOST: usize = 8;
const BYTES_MOST: usize = 1_120;

/// The number by which a guest says what it did to who sits in seat `seat` of the host's car `car`: a driver's is as it has
/// always been, and those beside have the seat where the title has the sort of a thing. (An older host finds nobody by one
/// of theirs.)
pub const fn number_of(car: u32, seat: u8) -> u32 {
    car ^ 0x4000_0000 ^ ((seat as u32) << 17)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rider {
    /// 0: the wheel.
    pub seat: u8,
    pub model: u64,
    /// The title's hash of what they wear; 0: not known.
    pub outfit: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Riders {
    pub net_id: u32,
    /// Empty: nobody sits in it any more.
    pub all: Vec<Rider>,
}

impl Riders {
    fn bytes(&self) -> usize {
        CAR + EACH * self.all.len().min(SEATS_MOST)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RidersPacket {
    pub host_peer_id: u32,
    /// The host's time of it: of two words on one car the later counts, whichever comes last.
    pub at_ms: u32,
    pub cars: Vec<Riders>,
}

impl RidersPacket {
    /// `cars` in as many packets as it takes.
    pub fn of(host_peer_id: u32, at_ms: u32, cars: Vec<Riders>) -> Vec<Self> {
        let (mut all, mut long): (Vec<Self>, usize) = (Vec::new(), BYTES_MOST);
        for car in cars {
            if long + car.bytes() > BYTES_MOST {
                all.push(Self { host_peer_id, at_ms, cars: Vec::new() });
                long = HEAD;
            }
            long += car.bytes();
            if let Some(last) = all.last_mut() {
                last.cars.push(car);
            }
        }
        all
    }

    pub fn encode(&self) -> Vec<u8> {
        let cars = &self.cars[..self.cars.len().min(usize::from(u8::MAX))];
        let mut w = WireWriter::with_capacity(HEAD + cars.iter().map(Riders::bytes).sum::<usize>());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_RIDERS, MARK, VERSION]);
        w.write_u32(self.host_peer_id);
        w.write_u32(self.at_ms);
        w.write_u8(cars.len() as u8);
        for car in cars {
            let riders = &car.all[..car.all.len().min(SEATS_MOST)];
            w.write_u32(car.net_id);
            w.write_u8(riders.len() as u8);
            for one in riders {
                w.write_u8(one.seat);
                w.write_u32(one.model as u32);
                w.write_u32((one.model >> 32) as u32);
                w.write_u32(one.outfit);
            }
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD || buf[..4] != COOP_MAGIC || buf[4..8] != [COOP_PROTO_VER, PKT_RIDERS, MARK, VERSION] {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (host_peer_id, at_ms, count) = (r.read_u32()?, r.read_u32()?, r.read_u8()?);
        if host_peer_id == 0 {
            return None;
        }
        let mut cars = Vec::new();
        for _ in 0..count {
            let (net_id, seats) = (r.read_u32()?, usize::from(r.read_u8()?));
            if net_id == 0 || seats > SEATS_MOST {
                return None;
            }
            let mut all: Vec<Rider> = Vec::with_capacity(seats);
            for _ in 0..seats {
                let seat = r.read_u8()?;
                let model = u64::from(r.read_u32()?) | u64::from(r.read_u32()?) << 32;
                let outfit = r.read_u32()?;
                if usize::from(seat) >= 16 || model == 0 || all.iter().any(|one| one.seat == seat) {
                    return None;
                }
                all.push(Rider { seat, model, outfit });
            }
            cars.push(Riders { net_id, all });
        }
        let bytes = HEAD + cars.iter().map(Riders::bytes).sum::<usize>();
        (buf.len() == bytes).then_some(Self { host_peer_id, at_ms, cars })
    }
}

/// Who is dead where they sit in the host's cars: of each car that has one, which seats, a bit each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeadRidersPacket {
    pub host_peer_id: u32,
    /// As that of [`RidersPacket`].
    pub at_ms: u32,
    /// 0: nobody any more.
    pub cars: Vec<(u32, u16)>,
}

impl DeadRidersPacket {
    /// `cars` in as many packets as it takes: one at the least.
    pub fn of(host_peer_id: u32, at_ms: u32, cars: &[(u32, u16)]) -> Vec<Self> {
        let of = |cars: &[(u32, u16)]| Self { host_peer_id, at_ms, cars: cars.to_vec() };
        if cars.is_empty() { alloc::vec![of(cars)] } else { cars.chunks((BYTES_MOST - HEAD) / EACH_DEAD).map(of).collect() }
    }

    pub fn encode(&self) -> Vec<u8> {
        let cars = &self.cars[..self.cars.len().min(usize::from(u8::MAX))];
        let mut w = WireWriter::with_capacity(HEAD + EACH_DEAD * cars.len());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_RIDERS, MARK, DEAD_VERSION]);
        w.write_u32(self.host_peer_id);
        w.write_u32(self.at_ms);
        w.write_u8(cars.len() as u8);
        for (net_id, seats) in cars {
            w.write_u32(*net_id);
            w.write_u16(*seats);
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD || buf[..4] != COOP_MAGIC || buf[4..8] != [COOP_PROTO_VER, PKT_RIDERS, MARK, DEAD_VERSION] {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (host_peer_id, at_ms, count) = (r.read_u32()?, r.read_u32()?, r.read_u8()?);
        if host_peer_id == 0 || buf.len() != HEAD + EACH_DEAD * usize::from(count) {
            return None;
        }
        let mut cars = Vec::with_capacity(usize::from(count));
        for _ in 0..count {
            let (net_id, seats) = (r.read_u32()?, r.read_u16()?);
            if net_id == 0 {
                return None;
            }
            cars.push((net_id, seats));
        }
        Some(Self { host_peer_id, at_ms, cars })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::myrl::MAX_RELAY_INNER_PAYLOAD;

    /// An engine that has the first form only takes the second for nothing it knows, and the first is as it was.
    #[test]
    fn who_is_dead_is_read_as_it_was_said_and_dropped_by_who_does_not_know_it() {
        let packet = DeadRidersPacket { host_peer_id: 3, at_ms: 9, cars: alloc::vec![(0x0184_0195, 1), (7, 0), (8, 0b110)] };
        let bytes = packet.encode();
        assert_eq!(DeadRidersPacket::decode(&bytes), Some(packet.clone()));
        assert_eq!(RidersPacket::decode(&bytes), None);
        assert!(matches!(crate::mycp::MycpPacket::decode(&bytes), Some(crate::mycp::MycpPacket::DeadRiders(p)) if p == packet));
        (0..bytes.len()).for_each(|n| assert_eq!(DeadRidersPacket::decode(&bytes[..n]), None));
        assert_eq!(DeadRidersPacket::decode(&[&bytes[..], &[0]].concat()), None);
        assert_eq!(DeadRidersPacket::decode(&DeadRidersPacket { cars: alloc::vec![(0, 1)], ..packet.clone() }.encode()), None);
        assert_eq!(DeadRidersPacket::decode(&DeadRidersPacket { host_peer_id: 0, ..packet }.encode()), None);
        let riders = RidersPacket { host_peer_id: 3, at_ms: 1, cars: alloc::vec![Riders { net_id: 7, all: alloc::vec![one(0)] }] };
        assert_eq!((DeadRidersPacket::decode(&riders.encode()), riders.encode()[7]), (None, 1));
        // A massacre goes through a relay; and nobody at all is said too.
        let many: Vec<(u32, u16)> = (1..=400).map(|i| (i, 1)).collect();
        let packets = DeadRidersPacket::of(3, 9, &many);
        assert!(packets.iter().all(|p| p.encode().len() <= MAX_RELAY_INNER_PAYLOAD.min(BYTES_MOST)));
        let read: Vec<(u32, u16)> = packets.iter().flat_map(|p| DeadRidersPacket::decode(&p.encode()).unwrap().cars).collect();
        assert_eq!((read, DeadRidersPacket::of(3, 9, &[]).len()), (many, 1));
    }

    #[test]
    fn each_seat_has_a_number_of_its_own() {
        let car = 0x0184_0195;
        assert_eq!(number_of(car, 0), car ^ 0x4000_0000, "as an older game says it");
        let all: alloc::collections::BTreeSet<u32> = (0..16).map(|seat| number_of(car, seat)).chain([car]).collect();
        assert_eq!(all.len(), 17);
    }

    fn one(seat: u8) -> Rider {
        Rider { seat, model: 0x672d_bb57_6a4c_4fb0 + u64::from(seat), outfit: 0x3197_9dc0 }
    }

    #[test]
    fn who_sits_where_is_read_as_it_was_said() {
        let cars = alloc::vec![
            Riders { net_id: 0x0184_0195, all: alloc::vec![one(0), one(2)] },
            Riders { net_id: 7, all: Vec::new() },
        ];
        let packet = RidersPacket { host_peer_id: 3, at_ms: 123_456, cars };
        let bytes = packet.encode();
        assert_eq!(RidersPacket::decode(&bytes), Some(packet));
        (0..bytes.len()).for_each(|n| assert_eq!(RidersPacket::decode(&bytes[..n]), None));
        assert_eq!(RidersPacket::decode(&[&bytes[..], &[0]].concat()), None);
        assert!(matches!(crate::mycp::MycpPacket::decode(&bytes), Some(crate::mycp::MycpPacket::Riders(_))));
    }

    /// A friend whose game is older reads what it knows, by its number, and this is none of that.
    #[test]
    fn an_engine_without_this_packet_drops_it() {
        use crate::{blows, burns, doors, holds, lives, looks, mycp, named, share, sure, time, turned};
        let cars = alloc::vec![Riders { net_id: 7, all: alloc::vec![one(0)] }];
        let b = RidersPacket { host_peer_id: 3, at_ms: 1, cars }.encode();
        assert!(!(1..=10).contains(&b[5]));
        assert!(mycp::CoopStatePacket::decode(&b).is_none() && mycp::CoopEvent::decode(&b).is_none());
        assert!(mycp::WorldSyncPacket::decode(&b).is_none() && mycp::StateBagPacket::decode(&b).is_none());
        assert!(mycp::StorySyncPacket::decode(&b).is_none() && mycp::PartySyncPacket::decode(&b).is_none());
        assert!(mycp::ChatPacket::decode(&b).is_none() && mycp::KillNoticePacket::decode(&b).is_none());
        assert!(share::SharePacket::decode(&b).is_none() && looks::LooksPacket::decode(&b).is_none());
        assert!(sure::SurePacket::decode(&b).is_none() && time::TimePacket::decode(&b).is_none());
        assert!(doors::DoorsPacket::decode(&b).is_none() && burns::BurnsPacket::decode(&b).is_none());
        assert!(named::NamedPacket::decode(&b).is_none() && named::ColoursPacket::decode(&b).is_none());
        assert!(named::RoomPacket::decode(&b).is_none() && lives::LivesPacket::decode(&b).is_none());
        assert!(turned::TurnedPacket::decode(&b).is_none() && blows::BlowsPacket::decode(&b).is_none());
        assert!(holds::HoldsPacket::decode(&b).is_none());
        // Nor does it take a kind that nobody has for one it knows.
        let mut unknown = b;
        unknown[5] = 0xEE;
        assert_eq!(mycp::MycpPacket::decode(&unknown), None);
    }

    #[test]
    fn a_whole_street_goes_through_a_relay_and_nothing_strange_is_read() {
        let street: Vec<Riders> = (1..=120).map(|i| Riders { net_id: i, all: (0..(i % 4 + 1) as u8).map(one).collect() }).collect();
        let packets = RidersPacket::of(3, 9, street.clone());
        assert!(packets.len() > 1 && packets.iter().all(|p| p.encode().len() <= MAX_RELAY_INNER_PAYLOAD.min(BYTES_MOST)));
        let read: Vec<Riders> = packets.iter().flat_map(|p| RidersPacket::decode(&p.encode()).unwrap().cars).collect();
        assert_eq!(read, street);
        let of = |host_peer_id, all: Vec<Rider>| RidersPacket { host_peer_id, at_ms: 1, cars: alloc::vec![Riders { net_id: 5, all }] }.encode();
        for strange in [
            of(0, alloc::vec![one(0)]),
            of(3, alloc::vec![one(0), one(0)]),
            of(3, alloc::vec![one(40)]),
            of(3, alloc::vec![Rider { model: 0, ..one(0) }]),
        ] {
            assert_eq!(RidersPacket::decode(&strange), None);
        }
    }
}
