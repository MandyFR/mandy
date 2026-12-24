//! What a player makes appear, and what players hand each other: Leonida's own packet of the
//! `MYCP` protocol. Written for Leonida.
//!
//! Its kind ([`PKT_SHARE`]) is far from the ten the protocol has, so a player with an engine that
//! does not know it (Menyoo DX12, an older Mandy) drops it where it drops any unknown kind
//! ([`MycpPacket::decode`](crate::MycpPacket::decode)): nothing of the other packets changes.
//!
//! A player says again and again **all** they have of a kind ([`ShareMsg::Things`]): what is not
//! in the last list is gone, so a lost packet needs no answer and nothing is put together from
//! parts. A thing's number belongs to the player who says it: nobody can speak of another's.
//!
//! Decoding is strict: a wrong length, a number that is not one, a place outside the world or a
//! kind not known here refuses the whole packet. How many, how far and how often is the
//! receiver's to say (`leonida-coop`'s `guard.rs`).

use alloc::vec::Vec;

use crate::wire::{
    COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter, dequantize_angle_i16, dequantize_vel_i16,
    is_valid_pos3, quantize_angle_i16, quantize_vel_i16,
};

/// The packet's kind: the protocol has 1 to 10.
pub const PKT_SHARE: u8 = 0xA7;
/// Leonida's mark and the version of this packet; another version is refused.
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEADER: usize = 14;
const THING_SIZE: usize = 47;
/// The most things of a list: what one packet holds, inside a relay's too and sealed
/// (`leonida-invite`), which takes 23 bytes.
pub const MAX_THINGS: usize = 23;

/// Someone is at the wheel in the world of the player who made it.
pub const THING_DRIVEN: u8 = 1 << 0;
pub const THING_WRECKED: u8 = 1 << 1;
/// [`Thing::colours`] says the first one, and the second one.
pub const THING_COLOUR: u8 = 1 << 2;
pub const THING_COLOUR_2: u8 = 1 << 3;
/// Held where it is (an object that does not fall).
pub const THING_HELD: u8 = 1 << 4;
const THING_FLAGS: u8 = 0x1F;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ThingKind {
    Vehicle = 1,
    Object = 2,
    Person = 3,
    /// A weapon on the ground: `item` is the weapon, `amount` its rounds.
    Weapon = 4,
}

impl ThingKind {
    pub const ALL: [ThingKind; 4] =
        [ThingKind::Vehicle, ThingKind::Object, ThingKind::Person, ThingKind::Weapon];

    fn from_u8(v: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|k| *k as u8 == v)
    }
}

/// One thing a player made appear.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thing {
    /// Its number, the maker's own; never 0.
    pub id: u16,
    pub flags: u8,
    /// The title's 64-bit key of its model.
    pub model: u64,
    pub pos: [f32; 3],
    /// Heading, pitch and roll, in degrees.
    pub turn: [f32; 3],
    pub vel: [f32; 3],
    pub item: u32,
    pub amount: u16,
    pub colours: [[u8; 3]; 2],
}

impl Default for Thing {
    fn default() -> Self {
        Self {
            id: 1,
            flags: 0,
            model: 0,
            pos: [0.0; 3],
            turn: [0.0; 3],
            vel: [0.0; 3],
            item: 0,
            amount: 0,
            colours: [[0; 3]; 2],
        }
    }
}

/// What a player holds out to another, who takes it or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum OfferKind {
    /// `item`: the weapon; `amount`: its rounds.
    Weapon = 1,
    /// `item`: the weapon the rounds are for.
    Ammo = 2,
    Armour = 3,
    Health = 4,
    /// `amount` dollars.
    Money = 5,
    /// `item`: which one.
    Bag = 6,
    /// To come beside the player who asks.
    Come = 7,
}

impl OfferKind {
    pub const ALL: [OfferKind; 7] = [
        OfferKind::Weapon,
        OfferKind::Ammo,
        OfferKind::Armour,
        OfferKind::Health,
        OfferKind::Money,
        OfferKind::Bag,
        OfferKind::Come,
    ];

    fn from_u8(v: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|k| *k as u8 == v)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub kind: OfferKind,
    pub item: u32,
    pub amount: u32,
}

/// What came of an offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    No = 0,
    Yes = 1,
    /// They said yes, and their game could not take it.
    Failed = 2,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShareMsg {
    /// All the things of `kind` the player has in the world now.
    Things { kind: ThingKind, things: Vec<Thing> },
    /// Held out to the player `to`, under the giver's number `id`.
    Offer { to: u32, id: u16, offer: Offer },
    /// To the giver `to`: what came of its offer `id`.
    Answer { to: u32, id: u16, reply: Reply },
    /// Asks `owner` for the weapon it says is on the ground.
    Take { owner: u32, id: u16 },
    /// The owner's word: the weapon `id` is `by`'s now.
    Taken { by: u32, id: u16 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SharePacket {
    pub peer_id: u32,
    pub seq: u16,
    pub msg: ShareMsg,
}

impl SharePacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(HEADER + 3 + 4 * THING_SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_u8(COOP_PROTO_VER);
        w.write_u8(PKT_SHARE);
        w.write_u8(MARK);
        w.write_u8(VERSION);
        w.write_u32(self.peer_id);
        w.write_u16(self.seq);
        match &self.msg {
            ShareMsg::Things { kind, things } => {
                let things = &things[..things.len().min(MAX_THINGS)];
                w.write_u8(1);
                w.write_u8(*kind as u8);
                w.write_u8(things.len() as u8);
                things.iter().for_each(|t| write_thing(&mut w, t));
            }
            ShareMsg::Offer { to, id, offer } => {
                w.write_u8(2);
                w.write_u32(*to);
                w.write_u16(*id);
                w.write_u8(offer.kind as u8);
                w.write_u32(offer.item);
                w.write_u32(offer.amount);
            }
            ShareMsg::Answer { to, id, reply } => {
                w.write_u8(3);
                w.write_u32(*to);
                w.write_u16(*id);
                w.write_u8(*reply as u8);
            }
            ShareMsg::Take { owner, id } => {
                w.write_u8(4);
                w.write_u32(*owner);
                w.write_u16(*id);
            }
            ShareMsg::Taken { by, id } => {
                w.write_u8(5);
                w.write_u32(*by);
                w.write_u16(*id);
            }
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() <= HEADER
            || buf[0..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_SHARE, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let peer_id = r.read_u32()?;
        let seq = r.read_u16()?;
        let msg = match r.read_u8()? {
            1 => {
                let kind = ThingKind::from_u8(r.read_u8()?)?;
                let count = usize::from(r.read_u8()?);
                if count > MAX_THINGS || r.remaining() != count * THING_SIZE {
                    return None;
                }
                let things = (0..count).map(|_| read_thing(&mut r)).collect::<Option<_>>()?;
                ShareMsg::Things { kind, things }
            }
            2 => ShareMsg::Offer {
                to: r.read_u32()?,
                id: r.read_u16()?,
                offer: Offer {
                    kind: OfferKind::from_u8(r.read_u8()?)?,
                    item: r.read_u32()?,
                    amount: r.read_u32()?,
                },
            },
            3 => ShareMsg::Answer {
                to: r.read_u32()?,
                id: r.read_u16()?,
                reply: match r.read_u8()? {
                    0 => Reply::No,
                    1 => Reply::Yes,
                    2 => Reply::Failed,
                    _ => return None,
                },
            },
            4 => ShareMsg::Take { owner: r.read_u32()?, id: r.read_u16()? },
            5 => ShareMsg::Taken { by: r.read_u32()?, id: r.read_u16()? },
            _ => return None,
        };
        (peer_id != 0 && r.remaining() == 0).then_some(Self { peer_id, seq, msg })
    }
}

fn write_thing(w: &mut WireWriter, t: &Thing) {
    w.write_u16(t.id);
    w.write_u8(t.flags & THING_FLAGS);
    w.write_u64(t.model);
    t.pos.iter().for_each(|v| w.write_f32(*v));
    t.turn.iter().for_each(|v| w.write_i16(quantize_angle_i16(*v)));
    t.vel.iter().for_each(|v| w.write_i16(quantize_vel_i16(*v)));
    w.write_u32(t.item);
    w.write_u16(t.amount);
    t.colours.iter().for_each(|c| w.write_bytes(c));
}

fn read_thing(r: &mut WireReader<'_>) -> Option<Thing> {
    let id = r.read_u16()?;
    let flags = r.read_u8()? & THING_FLAGS;
    let model = r.read_u64()?;
    let pos = [r.read_f32()?, r.read_f32()?, r.read_f32()?];
    let mut three = || Some([r.read_i16()?, r.read_i16()?, r.read_i16()?]);
    let turn = three()?.map(dequantize_angle_i16);
    let vel = three()?.map(dequantize_vel_i16);
    let item = r.read_u32()?;
    let amount = r.read_u16()?;
    let colours = [r.read_fixed::<3>()?, r.read_fixed::<3>()?];
    (id != 0 && is_valid_pos3(pos))
        .then_some(Thing { id, flags, model, pos, turn, vel, item, amount, colours })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use alloc::vec;

    fn list(count: usize) -> SharePacket {
        let one = |i: usize| Thing {
            id: i as u16 + 1,
            flags: THING_COLOUR | THING_DRIVEN,
            model: 0x1234_5678_9ABC_DEF0 + i as u64,
            pos: [100.0 + i as f32, -200.5, 12.25],
            turn: [90.0, -5.0, 2.0],
            vel: [1.5, 0.0, -0.5],
            item: 7,
            amount: 30,
            colours: [[1, 2, 3], [4, 5, 6]],
        };
        let msg = ShareMsg::Things { kind: ThingKind::Vehicle, things: (0..count).map(one).collect() };
        SharePacket { peer_id: 9, seq: 3, msg }
    }

    fn all_messages() -> Vec<SharePacket> {
        let of = |msg| SharePacket { peer_id: 9, seq: 3, msg };
        let mut all = vec![
            list(0),
            list(1),
            list(MAX_THINGS),
            of(ShareMsg::Answer { to: 5, id: 2, reply: Reply::Yes }),
            of(ShareMsg::Answer { to: 5, id: 2, reply: Reply::Failed }),
            of(ShareMsg::Take { owner: 5, id: 2 }),
            of(ShareMsg::Taken { by: 5, id: 2 }),
        ];
        all.extend(OfferKind::ALL.map(|kind| {
            of(ShareMsg::Offer { to: 5, id: 2, offer: Offer { kind, item: 0xABCD, amount: 5_000 } })
        }));
        all
    }

    #[test]
    fn each_message_is_read_back_as_it_was_and_fits_a_relay_sealed() {
        for p in all_messages() {
            let bytes = p.encode();
            let sealed = bytes.len() + leonida_invite::SEALING;
            assert!(sealed <= MAX_RELAY_INNER_PAYLOAD, "{sealed} bytes");
            let read = SharePacket::decode(&bytes).expect("its own bytes");
            assert_eq!(read.encode(), bytes);
            assert_eq!(MycpPacket::decode(&bytes), Some(MycpPacket::Share(read.clone())));
            if !matches!(p.msg, ShareMsg::Things { .. }) {
                assert_eq!(read, p);
            }
        }
        let ShareMsg::Things { kind, things } = SharePacket::decode(&list(2).encode()).unwrap().msg else {
            panic!("a list");
        };
        assert_eq!((kind, things.len(), things[1].id, things[1].model), (ThingKind::Vehicle, 2, 2, 0x1234_5678_9ABC_DEF1));
        assert!((things[0].turn[0] - 90.0).abs() < 0.01 && (things[0].vel[2] + 0.5).abs() < 0.02);
        assert_eq!((things[0].pos, things[0].colours), ([100.0, -200.5, 12.25], [[1, 2, 3], [4, 5, 6]]));
    }

    /// The decoders of the protocol as it was before this packet, each given its bytes: every one
    /// looks at the kind first and has nothing for this one.
    #[test]
    fn an_engine_without_this_packet_drops_it() {
        for p in all_messages() {
            let b = p.encode();
            assert!(!(1..=10).contains(&b[5]), "a kind the protocol has");
            assert!(CoopStatePacket::decode(&b).is_none() && CoopEvent::decode(&b).is_none());
            assert!(WorldSyncPacket::decode(&b).is_none() && StateBagPacket::decode(&b).is_none());
            assert!(StorySyncPacket::decode(&b).is_none() && PartySyncPacket::decode(&b).is_none());
            assert!(ChatPacket::decode(&b).is_none() && KillNoticePacket::decode(&b).is_none());
            assert!(RelayMessage::decode(&b).is_none());
        }
    }

    #[test]
    fn a_wrong_packet_is_refused_whole() {
        for p in all_messages() {
            let good = p.encode();
            for len in 0..good.len() {
                assert!(SharePacket::decode(&good[..len]).is_none(), "cut at {len}");
            }
            let mut longer = good.clone();
            longer.push(0);
            assert!(SharePacket::decode(&longer).is_none(), "something after its end");
        }
        let with = |at: usize, value: &[u8]| {
            let mut b = list(2).encode();
            b[at..at + value.len()].copy_from_slice(value);
            SharePacket::decode(&b)
        };
        assert!(with(5, &[PKT_SHARE]).is_some());
        assert!(with(7, &[2]).is_none(), "another version");
        assert!(with(8, &[0; 4]).is_none(), "from nobody");
        assert!(with(14, &[9]).is_none() && with(15, &[9]).is_none(), "a kind not known");
        assert!(with(16, &[1]).is_none() && with(16, &[255]).is_none(), "another count");
        assert!(with(17, &[0, 0]).is_none(), "a thing without a number");
        for bad in [f32::NAN, f32::INFINITY, -f32::INFINITY, 1.0e30] {
            assert!(with(28, &bad.to_le_bytes()).is_none(), "{bad} is no place");
        }
        assert!(with(28, &50.0f32.to_le_bytes()).is_some());
        let mut answer = all_messages()[3].encode();
        *answer.last_mut().unwrap() = 3;
        assert!(SharePacket::decode(&answer).is_none(), "no answer there is");
    }
}
