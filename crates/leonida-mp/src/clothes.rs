//! What somebody of the host's streets wears that was put together of single pieces: Leonida's own packet of the `MYCP`
//! protocol, like [`cars`](crate::cars). Written for Leonida.
//!
//! Most people of the title's wear an outfit it has a key for, and that key is told with how they are
//! ([`mycp`](crate::mycp)). Whoever wears one that was put together has none, and stood in one by chance at a guest's: another
//! face, another skin, other clothes. Such an outfit is a recipe: its pieces, each with the variation it comes in, and lists
//! of keys and of numbers for what goes over all of them, as the colour of skin and hair. A guest's game that has the recipe
//! puts the same person together.
//!
//! A guest asks for it with the vehicles' looks ([`cars::LookOf`](crate::cars::LookOf)), by the number of who is on foot, or by
//! the vehicle and the seat of who rides. Whoever wears an outfit with a key is told by that key alone, without a piece.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`cars`](crate::cars) and the others.
pub const PKT_CLOTHES: u8 = 0xBB;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEAD: usize = 13;
/// Of one person, without their lists.
const EACH: usize = 20;
/// The most pieces of one outfit, lists of each sort, and values in one of them.
pub const PIECES_MOST: usize = 100;
pub const LISTS_MOST: usize = 64;
pub const VALUES_MOST: usize = 32;
/// A packet is not longer than this, nor one person in it.
const BYTES_MOST: usize = 1_120;
/// As many people are in one at the most.
pub const PEOPLE_MOST: usize = (BYTES_MOST - HEAD) / EACH;

/// What goes over all pieces: a key of the title's, and values under it.
pub type List = (u32, Vec<u32>);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clothes {
    /// Whose: the number of somebody on foot, or that of a vehicle and the seat in it.
    pub net_id: u32,
    pub seat: Option<u8>,
    /// Who wears it is of this model: nothing is put on another.
    pub model: u64,
    /// The outfit of the title's, by its key: all of it if there are no pieces, else the one they were put together over. 0:
    /// none.
    pub outfit: u32,
    /// Each piece and its variation, in the title's order.
    pub pieces: Vec<[u32; 2]>,
    pub keys: Vec<List>,
    pub numbers: Vec<List>,
}

fn bytes_of(lists: &[List]) -> usize {
    lists.iter().map(|list| 5 + 4 * list.1.len()).sum()
}

impl Clothes {
    fn bytes(&self) -> usize {
        EACH + 8 * self.pieces.len() + bytes_of(&self.keys) + bytes_of(&self.numbers)
    }

    /// Leaves out, from the end, what of the lists does not fit into one packet. Whether that is nothing; `None`: the pieces
    /// alone are too many, or none can be told.
    pub fn fits(&mut self) -> Option<bool> {
        let whole = self.keys.len() + self.numbers.len();
        for lists in [&mut self.keys, &mut self.numbers] {
            lists.retain(|list| list.0 != 0 && (1..=VALUES_MOST).contains(&list.1.len()));
            lists.truncate(LISTS_MOST);
        }
        while HEAD + self.bytes() > BYTES_MOST && self.numbers.pop().or_else(|| self.keys.pop()).is_some() {}
        let fits = self.pieces.len() <= PIECES_MOST && HEAD + self.bytes() <= BYTES_MOST;
        fits.then_some(self.keys.len() + self.numbers.len() == whole)
    }
}

/// Some of the host's people.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClothesPacket {
    pub host_peer_id: u32,
    pub people: Vec<Clothes>,
}

impl ClothesPacket {
    /// `people`, each of whom [fits](Clothes::fits), in as many packets as it takes.
    pub fn of(host_peer_id: u32, people: &[Clothes]) -> Vec<Self> {
        let mut all: Vec<Self> = Vec::new();
        let mut long = BYTES_MOST;
        for one in people.iter().filter(|one| one.pieces.len() <= PIECES_MOST && HEAD + one.bytes() <= BYTES_MOST) {
            if long + one.bytes() > BYTES_MOST {
                all.push(Self { host_peer_id, people: Vec::new() });
                long = HEAD;
            }
            long += one.bytes();
            if let Some(last) = all.last_mut() {
                last.people.push(one.clone());
            }
        }
        all
    }

    pub fn encode(&self) -> Vec<u8> {
        let people = &self.people[..self.people.len().min(PEOPLE_MOST)];
        let mut w = WireWriter::with_capacity(HEAD + people.iter().map(Clothes::bytes).sum::<usize>());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_CLOTHES, MARK, VERSION]);
        w.write_u32(self.host_peer_id);
        w.write_u8(people.len() as u8);
        for one in people {
            w.write_u32(one.net_id);
            w.write_u8(one.seat.map_or(0, |seat| seat.saturating_add(1)));
            w.write_bytes(&one.model.to_le_bytes());
            w.write_u32(one.outfit);
            let pieces = &one.pieces[..one.pieces.len().min(PIECES_MOST)];
            let lists = [&one.keys, &one.numbers].map(|lists| &lists[..lists.len().min(LISTS_MOST)]);
            w.write_bytes(&[pieces.len() as u8, lists[0].len() as u8, lists[1].len() as u8]);
            pieces.iter().flatten().for_each(|word| w.write_u32(*word));
            for (key, values) in lists.into_iter().flatten() {
                let values = &values[..values.len().min(VALUES_MOST)];
                w.write_u32(*key);
                w.write_u8(values.len() as u8);
                values.iter().for_each(|value| w.write_u32(*value));
            }
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD || buf[..4] != COOP_MAGIC || buf[4..8] != [COOP_PROTO_VER, PKT_CLOTHES, MARK, VERSION] {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (host_peer_id, count) = (r.read_u32()?, usize::from(r.read_u8()?));
        if host_peer_id == 0 || count == 0 || count > PEOPLE_MOST {
            return None;
        }
        let mut long = HEAD;
        let mut one = || {
            let (net_id, seat) = (r.read_u32()?, r.read_u8()?.checked_sub(1));
            let model = u64::from(r.read_u32()?) | u64::from(r.read_u32()?) << 32;
            let outfit = r.read_u32()?;
            let many = [r.read_u8()?, r.read_u8()?, r.read_u8()?].map(usize::from);
            if net_id == 0 || model == 0 || many[0] > PIECES_MOST || many[1].max(many[2]) > LISTS_MOST {
                return None;
            }
            let pieces = (0..many[0]).map(|_| Some([r.read_u32()?, r.read_u32()?])).collect::<Option<Vec<_>>>()?;
            let mut lists = |many: usize| {
                let mut list = || {
                    let (key, long) = (r.read_u32()?, usize::from(r.read_u8()?));
                    let sound = key != 0 && (1..=VALUES_MOST).contains(&long);
                    sound.then(|| (0..long).map(|_| r.read_u32()).collect::<Option<Vec<u32>>>()).flatten().map(|all| (key, all))
                };
                (0..many).map(|_| list()).collect::<Option<Vec<List>>>()
            };
            let (keys, numbers) = (lists(many[1])?, lists(many[2])?);
            let is_none = pieces.is_empty() && !(keys.is_empty() && numbers.is_empty());
            let one = Clothes { net_id, seat, model, outfit, pieces, keys, numbers };
            long += one.bytes();
            (!is_none && one.pieces.iter().all(|piece| piece[0] != 0)).then_some(one)
        };
        let people = (0..count).map(|_| one()).collect::<Option<Vec<_>>>()?;
        (buf.len() == long).then_some(Self { host_peer_id, people })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::myrl::MAX_RELAY_INNER_PAYLOAD;

    fn somebody(net_id: u32, pieces: u32, lists: u32) -> Clothes {
        let list = |of: u32| (0..lists).map(|i| (of + i, (0..=i % 5).collect())).collect();
        Clothes {
            net_id,
            seat: (net_id % 3 == 0).then_some((net_id % 8) as u8),
            model: 0x1234_5678_9ABC_DEF0,
            outfit: 0xCAFE,
            pieces: (1..=pieces).map(|i| [i * 0x0101, i]).collect(),
            keys: list(0x100),
            numbers: list(0x200),
        }
    }

    #[test]
    fn somebody_is_read_as_they_were_written_and_nothing_else_is() {
        let some = ClothesPacket { host_peer_id: 3, people: alloc::vec![somebody(5, 30, 4), somebody(6, 0, 0), somebody(9, 1, 1)] };
        let bytes = some.encode();
        assert_eq!(ClothesPacket::decode(&bytes), Some(some.clone()));
        (0..bytes.len()).for_each(|n| assert_eq!(ClothesPacket::decode(&bytes[..n]), None));
        assert_eq!(ClothesPacket::decode(&[&bytes[..], &[0]].concat()), None);
        let one = somebody(5, 2, 1);
        for wrong in [
            Clothes { net_id: 0, ..one.clone() },
            Clothes { model: 0, ..one.clone() },
            Clothes { pieces: Vec::new(), ..one.clone() },
            Clothes { pieces: alloc::vec![[0, 7]], ..one.clone() },
            Clothes { keys: alloc::vec![(0, alloc::vec![1])], ..one.clone() },
            Clothes { numbers: alloc::vec![(7, Vec::new())], ..one },
        ] {
            assert_eq!(ClothesPacket::decode(&ClothesPacket { host_peer_id: 3, people: alloc::vec![wrong] }.encode()), None);
        }
        assert_eq!(ClothesPacket::decode(&ClothesPacket { people: Vec::new(), ..some.clone() }.encode()), None);
        assert_eq!(ClothesPacket::decode(&ClothesPacket { host_peer_id: 0, ..some }.encode()), None);
    }

    /// A whole street goes in packets that every way takes. Whoever has more on them than one takes loses of what goes over
    /// their pieces, never a piece.
    #[test]
    fn a_street_goes_in_packets_that_are_not_too_long() {
        let mut street: Vec<Clothes> = (1..=200).map(|i| somebody(i, i % 60, if i % 60 == 0 { 0 } else { i % 14 })).collect();
        street.extend([somebody(201, PIECES_MOST as u32, 60), somebody(202, 101, 0)]);
        let whole: Vec<Option<bool>> = street.iter_mut().map(Clothes::fits).collect();
        assert!(whole[..200].iter().all(|fits| *fits == Some(true)));
        assert_eq!(whole[200..], [Some(false), None]);
        assert_eq!(street[200].pieces.len(), PIECES_MOST);
        let packets = ClothesPacket::of(3, &street);
        assert!(packets.iter().all(|p| !p.people.is_empty() && p.encode().len() + leonida_invite::SEALING <= MAX_RELAY_INNER_PAYLOAD));
        let read: Vec<Clothes> = packets.iter().flat_map(|p| ClothesPacket::decode(&p.encode()).unwrap().people).collect();
        assert_eq!(read, street[..201], "and the one who cannot be told is not");
    }
}
