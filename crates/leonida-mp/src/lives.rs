//! How whole the engine, the tank and the body of a player's vehicle still are. Leonida's own packet of the `MYCP`
//! protocol, like [`looks`](crate::looks). Written for Leonida.
//!
//! The marks of a vehicle's harm (`EVT_VEH_DAMAGE`) say what burns, what is off and that it is a wreck, and nothing of an
//! engine that smokes, for a while, before that. It is said when it changes and every two seconds, to everybody: one that
//! is lost is made good by the next. A packet of its own: an earlier version drops it, and hears all the others as before.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, WireReader, WireWriter};

/// The packet's kind, beside those of [`looks`](crate::looks), [`named`](crate::named) and the others.
pub const PKT_LIVES: u8 = 0xAE;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const SIZE: usize = 18;

/// Nothing is wrong with it.
pub const WHOLE: u8 = 200;
/// The vehicle has none, or its game does not say.
pub const NOT_KNOWN: u8 = 255;

/// Each from 0, nothing left, to [`WHOLE`]; or [`NOT_KNOWN`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lives {
    pub engine: u8,
    pub tank: u8,
    pub body: u8,
}

impl Lives {
    pub const fn all(self) -> [u8; 3] {
        [self.engine, self.tank, self.body]
    }

    pub const fn of([engine, tank, body]: [u8; 3]) -> Self {
        Self { engine, tank, body }
    }
}

/// A life as the title has it, from 0 to 1, in a packet's measure; and back.
pub fn said(life: Option<f32>) -> u8 {
    life.filter(|l| *l <= 1.001).map_or(NOT_KNOWN, |l| (l.clamp(0.0, 1.0) * f32::from(WHOLE) + 0.5) as u8)
}

pub fn meant(life: u8) -> Option<f32> {
    (life <= WHOLE).then(|| f32::from(life) / f32::from(WHOLE))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LivesPacket {
    pub peer_id: u32,
    /// One more at each packet: an older one that comes later says nothing.
    pub seq: u16,
    /// Of the vehicle they drive, or left last.
    pub lives: Lives,
}

impl LivesPacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(SIZE);
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_LIVES, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u16(self.seq);
        w.write_bytes(&self.lives.all());
        w.write_u8(0);
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() != SIZE
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_LIVES, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..]);
        let (peer_id, seq) = (r.read_u32()?, r.read_u16()?);
        let all = [r.read_u8()?, r.read_u8()?, r.read_u8()?];
        let is = |life: &u8| *life <= WHOLE || *life == NOT_KNOWN;
        (peer_id != 0 && all.iter().all(is)).then_some(Self { peer_id, seq, lives: Lives::of(all) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mycp::MycpPacket;

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let one = LivesPacket { peer_id: 7, seq: 65_535, lives: Lives { engine: 0, tank: WHOLE, body: NOT_KNOWN } };
        let bytes = one.encode();
        assert_eq!(LivesPacket::decode(&bytes), Some(one));
        assert_eq!(MycpPacket::decode(&bytes), Some(MycpPacket::Lives(one)));
        for n in 0..bytes.len() {
            assert_eq!(LivesPacket::decode(&bytes[..n]), None);
        }
        assert_eq!(LivesPacket::decode(&[&bytes[..], &[0]].concat()), None);
        assert_eq!(LivesPacket::decode(&LivesPacket { peer_id: 0, ..one }.encode()), None);
        let odd = Lives { engine: WHOLE + 1, ..one.lives };
        assert_eq!(LivesPacket::decode(&LivesPacket { lives: odd, ..one }.encode()), None);
        // An earlier version knows the one of the lamps, and not this.
        assert_eq!(crate::looks::LooksPacket::decode(&bytes), None);
    }

    #[test]
    fn a_life_is_told_to_half_a_hundredth_and_what_is_none_is_not() {
        for life in [0.0, 0.004, 0.33, 0.5, 0.995, 1.0] {
            assert!((meant(said(Some(life))).unwrap() - life).abs() <= 0.0026, "{life}");
        }
        // (The title answers 2 for a part a vehicle has not.)
        assert_eq!([said(None), said(Some(2.0)), said(Some(f32::NAN))], [NOT_KNOWN; 3]);
        assert_eq!((said(Some(-0.4)), meant(NOT_KNOWN)), (0, None));
    }
}
