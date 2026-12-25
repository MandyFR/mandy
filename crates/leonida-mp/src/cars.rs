//! What the host's vehicles look like: Leonida's own packets of the `MYCP` protocol, like [`named`](crate::named).
//! Written for Leonida.
//!
//! A vehicle of the title's is what is on it: its colours, how they shine, its rims, its livery and every part that can be
//! another one are items, each by a key of the title's, and a car of the street has forty to a hundred of them. Told all of
//! them a guest's game, which has the same items, makes the same car; two colours in red, green and blue were neither the
//! paint nor anything else of it. What is no item is said besides: the colours the model comes in are numbered, and which one
//! a car has, how worn it is and more of the kind follow from one number the title gives each.
//!
//! Each player says it of the vehicle they are in as well ([`PLAYERS_OWN`]), of which the first two dozen items were told.
//!
//! A guest asks for those of the vehicles it hears of ([`PKT_ASKS`]) and the host answers ([`PKT_CARS`]); what was lost is
//! asked for again, and nothing is said twice that came.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packets' kinds, beside those of [`holds`](crate::holds) and the others.
pub const PKT_CARS: u8 = 0xB8;
pub const PKT_ASKS: u8 = 0xB9;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEAD: usize = 13;
/// Of one vehicle, without its items.
const EACH: usize = 35;
/// The most items of one vehicle: more is not said at all, for a part of them would make another car of it.
pub const ITEMS_MOST: usize = 255;
/// In place of a number of the host's: the vehicle that the player who says it is in. It goes alone.
pub const PLAYERS_OWN: u32 = u32::MAX;
/// A packet is not made longer than this, unless one vehicle alone is.
const BYTES_MOST: usize = 1_120;
/// As many vehicles are in one at the most.
pub const CARS_MOST: usize = (BYTES_MOST - HEAD) / EACH;

const HAS_PAINT: u8 = 1;
const HAS_DIRT: u8 = 2;

/// What one of the host's vehicles looks like.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CarLook {
    pub net_id: u32,
    /// Its model: of a number that stands for another vehicle by now nothing is put on.
    pub model: u64,
    /// The kit its parts are of; 0: none.
    pub kit: u32,
    /// The number what is by chance on it follows from, and which of its model's colours it has.
    pub seed: u32,
    pub combo: u8,
    /// The first of its two colours as the host's game reads it: not put on, but compared, for the log.
    pub paint: Option<[u8; 3]>,
    /// How dirty it is, of 255.
    pub dirt: Option<u8>,
    /// What is on its plate; empty: not known.
    pub plate: [u8; 8],
    /// All that is on it, by the title's keys, in the title's order.
    pub items: Vec<u32>,
}

impl CarLook {
    /// As many bytes as it takes in a packet.
    fn bytes(&self) -> usize {
        EACH + 4 * self.items.len()
    }
}

/// Some of the host's vehicles; or, from any player, the one they are in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CarsPacket {
    /// Who says it.
    pub host_peer_id: u32,
    pub cars: Vec<CarLook>,
}

impl CarsPacket {
    /// `cars` in as many packets as it takes. One with more items than there may be is left out.
    pub fn of(host_peer_id: u32, cars: &[CarLook]) -> Vec<Self> {
        let mut all: Vec<Self> = Vec::new();
        let mut long = BYTES_MOST;
        for car in cars.iter().filter(|car| car.items.len() <= ITEMS_MOST) {
            if long + car.bytes() > BYTES_MOST {
                all.push(Self { host_peer_id, cars: Vec::new() });
                long = HEAD;
            }
            long += car.bytes();
            if let Some(last) = all.last_mut() {
                last.cars.push(car.clone());
            }
        }
        all
    }

    pub fn encode(&self) -> Vec<u8> {
        let cars = &self.cars[..self.cars.len().min(CARS_MOST)];
        let mut w = WireWriter::with_capacity(HEAD + cars.iter().map(CarLook::bytes).sum::<usize>());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_CARS, MARK, VERSION]);
        w.write_u32(self.host_peer_id);
        w.write_u8(cars.len() as u8);
        for car in cars {
            let items = &car.items[..car.items.len().min(ITEMS_MOST)];
            w.write_u32(car.net_id);
            w.write_bytes(&car.model.to_le_bytes());
            w.write_u32(car.kit);
            w.write_u32(car.seed);
            w.write_u8(car.combo);
            w.write_u8(u8::from(car.paint.is_some()) * HAS_PAINT | u8::from(car.dirt.is_some()) * HAS_DIRT);
            w.write_u8(car.dirt.unwrap_or_default());
            w.write_bytes(&car.paint.unwrap_or_default());
            w.write_bytes(&car.plate);
            w.write_u8(items.len() as u8);
            items.iter().for_each(|item| w.write_u32(*item));
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD || buf[..4] != COOP_MAGIC || buf[4..8] != [COOP_PROTO_VER, PKT_CARS, MARK, VERSION] {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (host_peer_id, count) = (r.read_u32()?, usize::from(r.read_u8()?));
        if host_peer_id == 0 || count == 0 || count > CARS_MOST {
            return None;
        }
        let mut long = HEAD;
        let mut one = || {
            let (net_id, low, high) = (r.read_u32()?, r.read_u32()?, r.read_u32()?);
            let (kit, seed, combo) = (r.read_u32()?, r.read_u32()?, r.read_u8()?);
            let (has, dirt) = (r.read_u8()?, r.read_u8()?);
            let paint = [r.read_u8()?, r.read_u8()?, r.read_u8()?];
            let mut plate = [0; 8];
            for letter in &mut plate {
                *letter = r.read_u8()?;
            }
            let items = usize::from(r.read_u8()?);
            let items = (0..items).map(|_| r.read_u32()).collect::<Option<Vec<u32>>>()?;
            let is_text = plate.iter().all(|c| *c == 0 || (0x20..0x7F).contains(c));
            if net_id == 0 || has & !(HAS_PAINT | HAS_DIRT) != 0 || !is_text || items.contains(&0) {
                return None;
            }
            let car = CarLook {
                net_id,
                model: u64::from(high) << 32 | u64::from(low),
                kit,
                seed,
                combo,
                paint: (has & HAS_PAINT != 0).then_some(paint),
                dirt: (has & HAS_DIRT != 0).then_some(dirt),
                plate,
                items,
            };
            long += car.bytes();
            Some(car)
        };
        let cars = (0..count).map(|_| one()).collect::<Option<Vec<_>>>()?;
        (buf.len() == long).then_some(Self { host_peer_id, cars })
    }
}

const ASKS_HEAD: usize = 13;
pub const ASKS_MOST: usize = 120;

/// What a guest has not heard how it looks: a vehicle of the host's or somebody on foot, by the number; or who rides in that
/// vehicle at a seat, 0 for the wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct LookOf {
    pub net_id: u32,
    pub seat: Option<u8>,
}

impl LookOf {
    const BYTES: usize = 5;

    /// The vehicle, or the one on foot, of that number.
    pub fn itself(net_id: u32) -> Self {
        Self { net_id, seat: None }
    }
}

/// All of that ([`CarsPacket`], [`clothes`](crate::clothes)); or nothing now and then, so that the host knows that this
/// guest's game has a use for it still.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AsksPacket {
    pub peer_id: u32,
    pub all: Vec<LookOf>,
}

impl AsksPacket {
    pub fn encode(&self) -> Vec<u8> {
        let all = &self.all[..self.all.len().min(ASKS_MOST)];
        let mut w = WireWriter::with_capacity(ASKS_HEAD + LookOf::BYTES * all.len());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_ASKS, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u8(all.len() as u8);
        for one in all {
            w.write_u32(one.net_id);
            w.write_u8(one.seat.map_or(0, |seat| seat.saturating_add(1)));
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < ASKS_HEAD || buf[..4] != COOP_MAGIC || buf[4..8] != [COOP_PROTO_VER, PKT_ASKS, MARK, VERSION] {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, count) = (r.read_u32()?, usize::from(r.read_u8()?));
        if peer_id == 0 || count > ASKS_MOST || buf.len() != ASKS_HEAD + LookOf::BYTES * count {
            return None;
        }
        let one = |_| Some(LookOf { net_id: r.read_u32()?, seat: r.read_u8()?.checked_sub(1) });
        let all = (0..count).map(one).collect::<Option<Vec<LookOf>>>()?;
        Some(Self { peer_id, all })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::myrl::MAX_RELAY_INNER_PAYLOAD;

    fn car(net_id: u32, items: usize) -> CarLook {
        CarLook {
            net_id,
            model: 0x1234_5678_9ABC_DEF0,
            kit: 0xCAFE,
            seed: 0xBEEF,
            combo: 3,
            paint: Some([200, 0, 7]),
            dirt: Some(90),
            plate: *b"MANDY 22",
            items: (1..=items as u32).map(|i| i * 0x0101).collect(),
        }
    }

    #[test]
    fn a_car_is_read_as_it_was_written_and_nothing_else_is() {
        let plain = CarLook { net_id: 9, model: 7, combo: 0xFF, ..CarLook::default() };
        let some = CarsPacket { host_peer_id: 3, cars: alloc::vec![car(5, 64), plain, car(7, 0)] };
        let bytes = some.encode();
        assert_eq!(CarsPacket::decode(&bytes), Some(some.clone()));
        (0..bytes.len()).for_each(|n| assert_eq!(CarsPacket::decode(&bytes[..n]), None));
        assert_eq!(CarsPacket::decode(&[&bytes[..], &[0]].concat()), None);
        for cars in [Vec::new(), alloc::vec![CarLook { net_id: 0, ..car(1, 1) }], alloc::vec![CarLook { plate: [7; 8], ..car(1, 1) }]] {
            assert_eq!(CarsPacket::decode(&CarsPacket { cars, ..some.clone() }.encode()), None);
        }
        assert_eq!(CarsPacket::decode(&CarsPacket { host_peer_id: 0, ..some }.encode()), None);
    }

    /// A whole street, some of its cars with more on them than others: all of it goes, in packets that every way takes.
    #[test]
    fn a_street_goes_in_packets_that_are_not_too_long() {
        let street: Vec<CarLook> = (1..=300).map(|i| car(i, i as usize % 130)).chain([car(301, ITEMS_MOST), car(302, 300)]).collect();
        let packets = CarsPacket::of(3, &street);
        assert!(packets.iter().all(|p| !p.cars.is_empty() && p.encode().len() + leonida_invite::SEALING <= MAX_RELAY_INNER_PAYLOAD));
        let read: Vec<CarLook> = packets.iter().flat_map(|p| CarsPacket::decode(&p.encode()).unwrap().cars).collect();
        assert_eq!(read, street[..301], "and the one that cannot be said whole is not said");
        assert!(CarsPacket::of(3, &[]).is_empty());
    }

    #[test]
    fn what_is_asked_for_is_read_as_it_was_written() {
        for n in [0, 1, ASKS_MOST as u32] {
            let one = AsksPacket { peer_id: 9, all: (100..100 + n).map(|i| LookOf { net_id: i, seat: (i as u8 % 9).checked_sub(1) }).collect() };
            let bytes = one.encode();
            assert!(bytes.len() + leonida_invite::SEALING <= MAX_RELAY_INNER_PAYLOAD);
            assert_eq!(AsksPacket::decode(&bytes), Some(one));
            (0..bytes.len()).for_each(|n| assert_eq!(AsksPacket::decode(&bytes[..n]), None));
        }
        let many = AsksPacket { peer_id: 9, all: alloc::vec![LookOf::itself(5); 400] };
        assert_eq!(AsksPacket::decode(&many.encode()).map(|p| p.all.len()), Some(ASKS_MOST));
        assert_eq!(AsksPacket::decode(&AsksPacket::default().encode()), None);
    }
}
