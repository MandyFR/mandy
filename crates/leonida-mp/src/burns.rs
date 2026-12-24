//! What a player threw and set on fire: the things of theirs that fly or lie there, the fires that burn in their game,
//! the smoke and the gas they threw, and whether they burn themselves; and the host's, which of its streets' cars and
//! people burn. Leonida's own packet of the `MYCP` protocol, like [`share`](crate::share). Written for Leonida.
//!
//! A player says all they have of a kind, again and again: what is not in the last list is over, and who comes later
//! hears of the fires that still burn. An engine that does not know the packet's kind drops it.
//!
//! Decoding is strict: a wrong length, a place outside the world or a kind not known here refuses the whole packet.

use alloc::vec::Vec;

use crate::wire::{
    COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter, dequantize_angle_i16, dequantize_vel_i16,
    is_valid_pos3, quantize_angle_i16, quantize_vel_i16,
};

/// The packet's kind, beside those of [`share`](crate::share), [`looks`](crate::looks) and the others.
pub const PKT_BURNS: u8 = 0xAA;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEADER: usize = 16;
const FIRE_SIZE: usize = 15;
const THROWN_SIZE: usize = 41;
const CLOUD_SIZE: usize = 17;
/// The most of each a player has: one packet holds them, inside a relay's and sealed.
pub const MAX_FIRES: usize = 48;
pub const MAX_THROWN: usize = 12;
pub const MAX_CLOUDS: usize = 8;
pub const MAX_STREETS: usize = 48;

/// A fire on the ground.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fire {
    /// Its number, its player's own; never 0.
    pub id: u16,
    pub pos: [f32; 3],
    /// How big it is, in tenths of the title's own measure.
    pub size: u8,
}

/// It holds on to something: a charge on a wall, a grenade that came to rest.
pub const THROWN_RESTS: u8 = 1 << 0;
/// It falls as it flies: a rocket does not.
pub const THROWN_FALLS: u8 = 1 << 1;
const THROWN_FLAGS: u8 = THROWN_RESTS | THROWN_FALLS;

/// A thing that was thrown, or fired and is seen flying.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Thrown {
    /// Its number, its player's own; never 0.
    pub id: u16,
    pub flags: u8,
    /// The title's 64-bit key of its model.
    pub model: u64,
    pub weapon: u32,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    /// Heading, pitch and roll, in degrees.
    pub turn: [f32; 3],
}

/// Smoke or gas that hangs in the air.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cloud {
    /// Its number, its player's own; never 0.
    pub id: u16,
    /// The title's own kind of it.
    pub kind: u8,
    pub pos: [f32; 3],
    /// How long it goes on still, in seconds; said in tenths, up to an hour and three quarters.
    pub left_s: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BurnsMsg {
    Fires(Vec<Fire>),
    Thrown(Vec<Thrown>),
    /// Whether the player's own character burns.
    Alight(bool),
    Clouds(Vec<Cloud>),
    /// The cars and the people of the host's streets that burn, by the numbers they go by in its word of the streets.
    Streets(Vec<u32>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct BurnsPacket {
    pub peer_id: u32,
    /// When it was so, by its player's clock.
    pub at_ms: u32,
    pub msg: BurnsMsg,
}

impl BurnsPacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(HEADER + 2 + 4 * THROWN_SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_BURNS, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u32(self.at_ms);
        match &self.msg {
            BurnsMsg::Fires(all) => {
                let all = &all[..all.len().min(MAX_FIRES)];
                w.write_bytes(&[1, all.len() as u8]);
                for f in all {
                    w.write_u16(f.id);
                    f.pos.iter().for_each(|v| w.write_f32(*v));
                    w.write_u8(f.size);
                }
            }
            BurnsMsg::Thrown(all) => {
                let all = &all[..all.len().min(MAX_THROWN)];
                w.write_bytes(&[2, all.len() as u8]);
                for t in all {
                    w.write_u16(t.id);
                    w.write_u8(t.flags & THROWN_FLAGS);
                    w.write_u64(t.model);
                    w.write_u32(t.weapon);
                    t.pos.iter().for_each(|v| w.write_f32(*v));
                    t.vel.iter().for_each(|v| w.write_i16(quantize_vel_i16(*v)));
                    t.turn.iter().for_each(|v| w.write_i16(quantize_angle_i16(*v)));
                    w.write_u16(0);
                }
            }
            BurnsMsg::Alight(burns) => w.write_bytes(&[3, u8::from(*burns)]),
            BurnsMsg::Streets(all) => {
                let all = &all[..all.len().min(MAX_STREETS)];
                w.write_bytes(&[5, all.len() as u8]);
                all.iter().for_each(|id| w.write_u32(*id));
            }
            BurnsMsg::Clouds(all) => {
                let all = &all[..all.len().min(MAX_CLOUDS)];
                w.write_bytes(&[4, all.len() as u8]);
                for c in all {
                    w.write_u16(c.id);
                    w.write_u8(c.kind);
                    c.pos.iter().for_each(|v| w.write_f32(*v));
                    // (No number, and one too large, are held within what it can say.)
                    w.write_u16((c.left_s * 10.0) as u16);
                }
            }
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEADER + 2
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_BURNS, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, at_ms) = (r.read_u32()?, r.read_u32()?);
        let (kind, count) = (r.read_u8()?, usize::from(r.read_u8()?));
        let whole = |most: usize, each: usize| count <= most && buf.len() == HEADER + 2 + count * each;
        let msg = match kind {
            1 if whole(MAX_FIRES, FIRE_SIZE) => {
                BurnsMsg::Fires((0..count).map(|_| read_fire(&mut r)).collect::<Option<_>>()?)
            }
            2 if whole(MAX_THROWN, THROWN_SIZE) => {
                BurnsMsg::Thrown((0..count).map(|_| read_thrown(&mut r)).collect::<Option<_>>()?)
            }
            // (Nothing follows.)
            3 if count <= 1 && buf.len() == HEADER + 2 => BurnsMsg::Alight(count == 1),
            4 if whole(MAX_CLOUDS, CLOUD_SIZE) => {
                BurnsMsg::Clouds((0..count).map(|_| read_cloud(&mut r)).collect::<Option<_>>()?)
            }
            5 if whole(MAX_STREETS, 4) => {
                let id = |r: &mut WireReader<'_>| r.read_u32().filter(|id| *id != 0);
                BurnsMsg::Streets((0..count).map(|_| id(&mut r)).collect::<Option<_>>()?)
            }
            _ => return None,
        };
        (peer_id != 0).then_some(Self { peer_id, at_ms, msg })
    }
}

fn read_place(r: &mut WireReader<'_>) -> Option<[f32; 3]> {
    Some([r.read_f32()?, r.read_f32()?, r.read_f32()?]).filter(|pos| is_valid_pos3(*pos))
}

fn read_fire(r: &mut WireReader<'_>) -> Option<Fire> {
    let (id, pos, size) = (r.read_u16()?, read_place(r)?, r.read_u8()?);
    (id != 0).then_some(Fire { id, pos, size })
}

fn read_cloud(r: &mut WireReader<'_>) -> Option<Cloud> {
    let (id, kind, pos) = (r.read_u16()?, r.read_u8()?, read_place(r)?);
    let left_s = f32::from(r.read_u16()?) / 10.0;
    (id != 0).then_some(Cloud { id, kind, pos, left_s })
}

fn read_thrown(r: &mut WireReader<'_>) -> Option<Thrown> {
    let (id, flags) = (r.read_u16()?, r.read_u8()?);
    let (model, weapon) = (r.read_u64()?, r.read_u32()?);
    let pos = read_place(r)?;
    let mut three = || Some([r.read_i16()?, r.read_i16()?, r.read_i16()?]);
    let (vel, turn) = (three()?.map(dequantize_vel_i16), three()?.map(dequantize_angle_i16));
    let _ = r.read_u16()?;
    (id != 0 && model != 0 && flags <= THROWN_FLAGS)
        .then_some(Thrown { id, flags, model, weapon, pos, vel, turn })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use alloc::vec;

    fn fires(count: usize) -> BurnsPacket {
        let one = |i: usize| Fire { id: i as u16 + 1, pos: [100.0 + i as f32, -200.5, 12.25], size: 10 };
        BurnsPacket { peer_id: 9, at_ms: 77, msg: BurnsMsg::Fires((0..count).map(one).collect()) }
    }

    fn thrown(count: usize) -> BurnsPacket {
        let one = |i: usize| Thrown {
            id: i as u16 + 1,
            flags: THROWN_RESTS,
            model: 0x1234_5678_9ABC_DEF0,
            weapon: 0xABCD,
            pos: [1.0, 2.0, 3.0],
            vel: [12.5, 0.0, 6.25],
            turn: [90.0, 0.0, -45.0],
        };
        BurnsPacket { peer_id: 9, at_ms: 77, msg: BurnsMsg::Thrown((0..count).map(one).collect()) }
    }

    fn alight(burns: bool) -> BurnsPacket {
        BurnsPacket { peer_id: 9, at_ms: 77, msg: BurnsMsg::Alight(burns) }
    }

    fn clouds(count: usize) -> BurnsPacket {
        let one = |i: usize| Cloud { id: i as u16 + 1, kind: 14, pos: [100.0, 7.5, 12.25], left_s: 18.5 };
        BurnsPacket { peer_id: 9, at_ms: 77, msg: BurnsMsg::Clouds((0..count).map(one).collect()) }
    }

    fn streets(count: usize) -> BurnsPacket {
        let all = (0..count).map(|i| 0x4000_0001 + i as u32).collect();
        BurnsPacket { peer_id: 9, at_ms: 77, msg: BurnsMsg::Streets(all) }
    }

    fn all() -> Vec<BurnsPacket> {
        let lists = vec![fires(0), fires(1), fires(MAX_FIRES), thrown(0), thrown(1), thrown(MAX_THROWN)];
        [lists, vec![alight(false), alight(true), clouds(0), clouds(MAX_CLOUDS), streets(0), streets(MAX_STREETS)]].concat()
    }

    #[test]
    fn each_list_is_read_back_as_it_was_and_fits_a_relay_sealed() {
        for p in all() {
            let bytes = p.encode();
            assert!(bytes.len() + leonida_invite::SEALING <= MAX_RELAY_INNER_PAYLOAD, "{} bytes", bytes.len());
            let read = BurnsPacket::decode(&bytes).expect("its own bytes");
            assert_eq!(read.encode(), bytes);
            assert_eq!(MycpPacket::decode(&bytes), Some(MycpPacket::Burns(read)));
        }
        assert_eq!(BurnsPacket::decode(&fires(2).encode()), Some(fires(2)));
        assert_eq!(BurnsPacket::decode(&alight(true).encode()), Some(alight(true)));
        assert_eq!(BurnsPacket::decode(&clouds(2).encode()), Some(clouds(2)));
        assert_eq!(BurnsPacket::decode(&streets(2).encode()), Some(streets(2)));
        let BurnsMsg::Thrown(all) = BurnsPacket::decode(&thrown(1).encode()).unwrap().msg else { panic!("what flies") };
        assert!((all[0].vel[2] - 6.25).abs() < 0.01 && (all[0].turn[2] + 45.0).abs() < 0.01);
        // More than a player has are not said.
        let BurnsMsg::Fires(most) = BurnsPacket::decode(&fires(MAX_FIRES + 9).encode()).unwrap().msg else { panic!("fires") };
        assert_eq!(most.len(), MAX_FIRES);
    }

    /// The version two friends played with before this packet looks at the kind first, and has nothing for this one.
    #[test]
    fn an_engine_without_this_packet_drops_it() {
        for p in all() {
            let b = p.encode();
            let known = [
                crate::share::PKT_SHARE,
                crate::looks::PKT_LOOKS,
                crate::sure::PKT_SURE,
                crate::time::PKT_TIME,
            ];
            assert!(!(1..=10).contains(&b[5]) && !known.contains(&b[5]));
            assert!(CoopStatePacket::decode(&b).is_none() && CoopEvent::decode(&b).is_none());
            assert!(WorldSyncPacket::decode(&b).is_none() && StateBagPacket::decode(&b).is_none());
            assert!(StorySyncPacket::decode(&b).is_none() && PartySyncPacket::decode(&b).is_none());
            assert!(ChatPacket::decode(&b).is_none() && KillNoticePacket::decode(&b).is_none());
            assert!(SharePacket::decode(&b).is_none() && crate::looks::LooksPacket::decode(&b).is_none());
            assert!(crate::sure::SurePacket::decode(&b).is_none() && crate::time::TimePacket::decode(&b).is_none());
            assert!(RelayMessage::decode(&b).is_none());
        }
    }

    #[test]
    fn a_wrong_packet_is_refused_whole() {
        for p in all() {
            let good = p.encode();
            for len in 0..good.len() {
                assert!(BurnsPacket::decode(&good[..len]).is_none(), "cut at {len}");
            }
            assert!(BurnsPacket::decode(&[&good[..], &[0]].concat()).is_none(), "something after its end");
        }
        let with = |p: BurnsPacket, at: usize, value: &[u8]| {
            let mut b = p.encode();
            b[at..at + value.len()].copy_from_slice(value);
            BurnsPacket::decode(&b)
        };
        assert!(with(fires(2), 5, &[PKT_BURNS]).is_some());
        assert!(with(fires(2), 7, &[2]).is_none(), "another version");
        assert!(with(fires(2), 8, &[0; 4]).is_none(), "from nobody");
        assert!(with(fires(2), 16, &[2]).is_none() && with(fires(2), 16, &[9]).is_none(), "a kind not known");
        assert!(with(fires(2), 16, &[3]).is_none() && with(alight(true), 17, &[2]).is_none(), "another kind's");
        assert!(with(fires(2), 17, &[1]).is_none() && with(fires(2), 17, &[255]).is_none(), "another count");
        assert!(with(fires(2), 18, &[0, 0]).is_none() && with(thrown(1), 18, &[0, 0]).is_none(), "without a number");
        assert!(with(clouds(1), 18, &[0, 0]).is_none() && with(clouds(1), 17, &[2]).is_none());
        assert!(with(streets(1), 18, &[0; 4]).is_none() && with(streets(2), 17, &[3]).is_none());
        assert!(with(thrown(1), 21, &[0; 8]).is_none(), "without a model");
        for bad in [f32::NAN, f32::INFINITY, 1.0e30] {
            assert!(with(fires(2), 20, &bad.to_le_bytes()).is_none(), "{bad} is no place");
        }
    }
}
