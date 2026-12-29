//! How the host's cars, boats and aircraft are turned besides where they head: an aircraft that banks, a car on its roof.
//! Leonida's own packet of the `MYCP` protocol, like [`named`](crate::named). Written for Leonida.
//!
//! A place of the streets ([`streets`](crate::streets)) has a heading and nothing more, which is enough for whatever
//! stands on its wheels: the ground and the springs of the guest's own game do the rest. Only what is turned otherwise is
//! in here, and once it is not any more it is said flat. It comes with each list too, be it empty, so that a guest knows
//! that this host says it.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`named`](crate::named) and the others.
pub const PKT_TURNED: u8 = 0xAF;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEAD: usize = 18;
const EACH: usize = 8;
pub const TURNED_MOST: usize = 120;
/// The angles are said in hundredths of a degree, half a turn at the most.
const HALF_A_TURN: i16 = 18_000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Turned {
    pub net_id: u32,
    /// Its nose up, and then its roll, in degrees.
    pub lean: [f32; 2],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnedPacket {
    pub host_peer_id: u32,
    /// The host's time of it: of two words on one vehicle the later counts, whichever comes last.
    pub at_ms: u32,
    pub things: Vec<Turned>,
}

impl TurnedPacket {
    pub fn encode(&self) -> Vec<u8> {
        let things = &self.things[..self.things.len().min(TURNED_MOST)];
        let mut w = WireWriter::with_capacity(HEAD + EACH * things.len());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_TURNED, MARK, VERSION]);
        w.write_u32(self.host_peer_id);
        w.write_u32(self.at_ms);
        w.write_u16(things.len() as u16);
        for one in things {
            w.write_u32(one.net_id);
            for angle in one.lean {
                // (What is no number is said flat.)
                let half = f32::from(HALF_A_TURN);
                let said = if angle.is_finite() { (angle * 100.0).clamp(-half, half) as i16 } else { 0 };
                w.write_u16(said as u16);
            }
        }
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_TURNED, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (host_peer_id, at_ms, count) = (r.read_u32()?, r.read_u32()?, usize::from(r.read_u16()?));
        if host_peer_id == 0 || count > TURNED_MOST || buf.len() != HEAD + EACH * count {
            return None;
        }
        let angle = |r: &mut WireReader<'_>| {
            let said = r.read_u16()? as i16;
            (-HALF_A_TURN..=HALF_A_TURN).contains(&said).then(|| f32::from(said) / 100.0)
        };
        let things = (0..count)
            .map(|_| Some(Turned { net_id: r.read_u32()?, lean: [angle(&mut r)?, angle(&mut r)?] }))
            .collect::<Option<Vec<_>>>()?;
        Some(Self { host_peer_id, at_ms, things })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::myrl::MAX_RELAY_INNER_PAYLOAD;

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let one = |net_id, lean| Turned { net_id, lean };
        let some = TurnedPacket {
            host_peer_id: 3,
            at_ms: 123_456,
            things: alloc::vec![one(5, [12.5, -30.25]), one(6, [0.0, 180.0]), one(7, [-90.0, 0.0])],
        };
        for packet in [some.clone(), TurnedPacket { things: Vec::new(), ..some.clone() }] {
            let bytes = packet.encode();
            assert_eq!(TurnedPacket::decode(&bytes), Some(packet));
            (0..bytes.len()).for_each(|n| assert_eq!(TurnedPacket::decode(&bytes[..n]), None));
            assert_eq!(TurnedPacket::decode(&[&bytes[..], &[0]].concat()), None);
        }
        let full = TurnedPacket { things: alloc::vec![one(1, [1.0, 2.0]); 300], ..some.clone() };
        assert!(full.encode().len() <= MAX_RELAY_INNER_PAYLOAD);
        assert_eq!(TurnedPacket::decode(&full.encode()).map(|p| p.things.len()), Some(TURNED_MOST));
        assert_eq!(TurnedPacket::decode(&TurnedPacket { host_peer_id: 0, ..some }.encode()), None);
    }

    /// Two of them written at the same time in two places had one number: one was never read, and an empty one was taken for
    /// the other.
    #[test]
    fn each_packet_of_leonidas_has_a_number_of_its_own() {
        use crate::{
            able, blows, burns, busy, cars, clothes, doors, heard, holds, lives, looks, named, pins, riders, share, story_at, sure, time,
        };
        let all = [
            sure::PKT_SURE,
            time::PKT_TIME,
            share::PKT_SHARE,
            looks::PKT_LOOKS,
            doors::PKT_DOORS,
            burns::PKT_BURNS,
            named::PKT_NAMED,
            named::PKT_COLOURS,
            named::PKT_ROOM,
            lives::PKT_LIVES,
            PKT_TURNED,
            blows::PKT_BLOWS,
            holds::PKT_HOLDS,
            cars::PKT_CARS,
            cars::PKT_ASKS,
            clothes::PKT_CLOTHES,
            busy::PKT_BUSY,
            pins::PKT_PINS,
            heard::PKT_HEARD,
            able::PKT_ABLE,
            story_at::PKT_STORY_AT,
            riders::PKT_RIDERS,
        ];
        for (i, one) in all.iter().enumerate() {
            assert!(!all[..i].contains(one), "{one:#x} twice");
        }
        let empty = TurnedPacket { host_peer_id: 3, at_ms: 123_456, things: Vec::new() }.encode();
        assert!(matches!(crate::mycp::MycpPacket::decode(&empty), Some(crate::mycp::MycpPacket::Turned(_))));
        assert_eq!(lives::LivesPacket::decode(&empty), None);
    }

    #[test]
    fn an_angle_that_is_none_is_flat_and_one_beyond_half_a_turn_is_not_read() {
        let strange = Turned { net_id: 1, lean: [f32::NAN, 400.0] };
        let mut bytes = TurnedPacket { host_peer_id: 3, at_ms: 1, things: alloc::vec![strange] }.encode();
        assert_eq!(TurnedPacket::decode(&bytes).unwrap().things[0].lean, [0.0, 180.0]);
        let last = bytes.len() - 2;
        bytes[last..].copy_from_slice(&20_000i16.to_le_bytes());
        assert_eq!(TurnedPacket::decode(&bytes), None);
    }
}
