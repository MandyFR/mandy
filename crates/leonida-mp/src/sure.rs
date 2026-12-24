//! What must arrive: a hit, a word in the chat, who has a vehicle. Leonida's own packet of the `MYCP` protocol, like
//! [`share`](crate::share). Written for Leonida.
//!
//! Where a player stands is said again thirty times a second, and a packet of it that is lost is missed by nobody. What
//! is said once was sent two or three times over, a twentieth of a second apart: one in a thousand never came on a bad
//! line, and all three went on a good one. Here each is numbered for the one it is for ([`Sure::say`]), goes at once,
//! ahead of whatever else there is to send, and goes again until they say it came or it is too old to matter
//! ([`Sure::due`]). It is read once, however often it comes ([`Sure::hear`]).
//!
//! Nothing waits for one that is missing: each stands alone, and they may come in another order.

use alloc::vec::Vec;

use crate::wire::{COOP_MAGIC, COOP_PROTO_VER, MAX_UDP_PAYLOAD, WireReader, WireWriter};

/// The packet's kind, beside those of [`share`](crate::share) and [`time`](crate::time).
pub const PKT_SURE: u8 = 0xA5;
const MARK: u8 = b'M';
const VERSION: u8 = 1;
const HEAD: usize = 32;
/// The longest packet inside: what is left of a relay's frame once all is sealed.
pub const MAX_INSIDE: usize = 1_096;

/// The most that wait for an answer; the oldest is given up first.
const WAITING: usize = 64;
/// Sent again this soon the first time, whatever the line: it may be lost as well as late.
const AGAIN_MS: u32 = 40;
/// Never more often than this after that, nor less.
const LEAST_MS: u32 = 60;
const MOST_MS: u32 = 500;
/// How far behind the newest number one is still told apart from those that came.
const TOLD_APART: u16 = 64;

/// One of these packets: what the sender heard, and something they say if there is any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurePacket {
    pub peer_id: u32,
    /// Whom it is for: a host passes it on.
    pub to: u32,
    /// Which count of the sender's `number` is one of, and which of `to`'s `heard` is: who was taken for gone and comes
    /// back is counted anew, by one of the two only.
    pub count: u16,
    pub heard_count: u16,
    /// The newest number the sender heard from `to`, and which of the 64 before it came: bit 0 is the one just before.
    /// Number 0 is none.
    pub heard: u16,
    pub before: u64,
    /// The number of what is inside; 0 for nothing.
    pub number: u16,
    /// A whole packet of the protocol.
    pub inside: Vec<u8>,
}

impl SurePacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = WireWriter::with_capacity(HEAD + self.inside.len());
        w.write_bytes(&COOP_MAGIC);
        w.write_bytes(&[COOP_PROTO_VER, PKT_SURE, MARK, VERSION]);
        w.write_u32(self.peer_id);
        w.write_u32(self.to);
        w.write_u16(self.count);
        w.write_u16(self.heard_count);
        w.write_u16(self.heard);
        w.write_u16(self.number);
        w.write_u64(self.before);
        w.write_bytes(&self.inside);
        w.into_vec()
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEAD
            || buf.len() > MAX_UDP_PAYLOAD.min(HEAD + MAX_INSIDE)
            || buf[..4] != COOP_MAGIC
            || buf[4..8] != [COOP_PROTO_VER, PKT_SURE, MARK, VERSION]
        {
            return None;
        }
        let mut r = WireReader::new(&buf[8..HEAD]);
        let (peer_id, to) = (r.read_u32()?, r.read_u32()?);
        let (count, heard_count) = (r.read_u16()?, r.read_u16()?);
        let (heard, number, before) = (r.read_u16()?, r.read_u16()?, r.read_u64()?);
        let inside = buf[HEAD..].to_vec();
        // Something has a number, and nothing has none; a packet of this kind holds none like it.
        let whole = (number == 0) == inside.is_empty()
            && (inside.is_empty() || (inside.len() > 5 && inside[..4] == COOP_MAGIC))
            && inside.get(5) != Some(&PKT_SURE);
        (peer_id != 0 && to != 0 && peer_id != to && whole).then_some(Self {
            peer_id,
            to,
            count,
            heard_count,
            heard,
            before,
            number,
            inside,
        })
    }
}

#[derive(Clone, Debug)]
struct Waiting {
    number: u16,
    inside: Vec<u8>,
    born_ms: u32,
    lives_ms: u32,
    next_ms: u32,
    wait_ms: u32,
}

/// What is said for sure between this player and one other.
#[derive(Clone, Debug, Default)]
pub struct Sure {
    /// This count, by when it began (0: not yet), and theirs.
    count: u16,
    their_count: u16,
    last: u16,
    waiting: Vec<Waiting>,
    heard: u16,
    before: u64,
    /// Something came that they have not been told of.
    owes: bool,
}

/// `a` came after `b`, for numbers that begin again.
fn after(a: u16, b: u16) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000
}

fn passed(now: u32, at: u32) -> bool {
    now.wrapping_sub(at) as i32 >= 0
}

/// Whether the one `ago` numbers before the newest is among `before`.
fn is_among(before: u64, ago: u16) -> bool {
    (1..=TOLD_APART).contains(&ago) && (before >> (ago - 1)) & 1 == 1
}

impl Sure {
    fn begins(&mut self, now_ms: u32) {
        if self.count == 0 {
            self.count = now_ms as u16 | 1;
        }
    }

    fn packet(&mut self, (me, to): (u32, u32), number: u16, inside: Vec<u8>) -> Vec<u8> {
        self.owes = false;
        SurePacket {
            peer_id: me,
            to,
            count: self.count,
            heard_count: self.their_count,
            heard: self.heard,
            before: self.before,
            number,
            inside,
        }
        .encode()
    }

    /// `inside`, a packet of the protocol, to be sent now; it goes again until they have it or `lives_ms` are over.
    /// `None`: too long to go this way.
    pub fn say(
        &mut self,
        between: (u32, u32),
        inside: &[u8],
        now_ms: u32,
        lives_ms: u32,
    ) -> Option<Vec<u8>> {
        if inside.len() <= 5 || inside.len() > MAX_INSIDE {
            return None;
        }
        self.begins(now_ms);
        self.last = self.last.wrapping_add(1).max(1);
        if self.waiting.len() >= WAITING {
            self.waiting.remove(0);
        }
        self.waiting.push(Waiting {
            number: self.last,
            inside: inside.to_vec(),
            born_ms: now_ms,
            lives_ms,
            next_ms: now_ms.wrapping_add(AGAIN_MS),
            wait_ms: 0,
        });
        Some(self.packet(between, self.last, inside.to_vec()))
    }

    /// The packets to send in this update: what goes again, on a line where a word takes `rtt_ms` there and back, or
    /// only what came, if something did.
    pub fn due(&mut self, between: (u32, u32), now_ms: u32, rtt_ms: u32) -> Vec<Vec<u8>> {
        self.begins(now_ms);
        self.waiting
            .retain(|w| now_ms.wrapping_sub(w.born_ms) <= w.lives_ms);
        let mut again = Vec::new();
        for w in &mut self.waiting {
            if passed(now_ms, w.next_ms) {
                w.wait_ms = if w.wait_ms == 0 {
                    (rtt_ms + rtt_ms / 4 + 30).clamp(LEAST_MS, MOST_MS)
                } else {
                    (w.wait_ms * 2).min(MOST_MS)
                };
                w.next_ms = now_ms.wrapping_add(w.wait_ms);
                again.push((w.number, w.inside.clone()));
            }
        }
        let mut out: Vec<_> = again
            .into_iter()
            .map(|(number, inside)| self.packet(between, number, inside))
            .collect();
        if self.owes {
            out.push(self.packet(between, 0, Vec::new()));
        }
        out
    }

    /// A packet of theirs: what is inside, if it is new.
    pub fn hear(&mut self, packet: SurePacket) -> Option<Vec<u8>> {
        self.hear_if(packet, |_| true)
    }

    /// The same, where `takes` says of what is new whether it can be taken now. What cannot has not come: they are not
    /// told that it did, and say it again.
    pub fn hear_if(&mut self, packet: SurePacket, takes: impl FnOnce(&[u8]) -> bool) -> Option<Vec<u8>> {
        let SurePacket {
            count,
            heard_count,
            heard,
            before,
            number,
            inside,
            ..
        } = packet;
        if heard != 0 && heard_count == self.count {
            self.waiting.retain(|w| {
                let ago = heard.wrapping_sub(w.number);
                ago != 0 && !is_among(before, ago)
            });
        }
        if number == 0 {
            return None;
        }
        if count != self.their_count {
            (self.their_count, self.heard, self.before) = (count, 0, 0);
        }
        let ago = self.heard.wrapping_sub(number);
        let is_newest = self.heard == 0 || after(number, self.heard);
        // (Too old to tell: it was given up long ago.)
        if !is_newest && (ago == 0 || ago > TOLD_APART || is_among(self.before, ago)) {
            self.owes = true;
            return None;
        }
        if !takes(&inside) {
            return None;
        }
        self.owes = true;
        if is_newest {
            let ahead = number.wrapping_sub(self.heard);
            self.before = match ahead {
                _ if self.heard == 0 => 0,
                1..=TOLD_APART => {
                    self.before.checked_shl(ahead.into()).unwrap_or(0) | 1 << (ahead - 1)
                }
                _ => 0,
            };
            self.heard = number;
            return Some(inside);
        }
        self.before |= 1 << (ago - 1);
        Some(inside)
    }

    /// What waits and is `old` news does not go again: something said since takes its place.
    pub fn forget(&mut self, old: impl Fn(&[u8]) -> bool) {
        self.waiting.retain(|w| !old(&w.inside));
    }

    /// How much waits for an answer.
    pub fn waits(&self) -> usize {
        self.waiting.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn word(n: u16) -> Vec<u8> {
        [
            COOP_MAGIC.as_slice(),
            &[COOP_PROTO_VER, 4],
            &n.to_le_bytes(),
        ]
        .concat()
    }

    fn read(bytes: &[u8]) -> SurePacket {
        SurePacket::decode(bytes).unwrap()
    }

    #[test]
    fn it_is_read_as_it_was_written_and_nothing_else_is() {
        let whole = SurePacket {
            peer_id: 7,
            to: 9,
            count: 5,
            heard_count: 6,
            heard: 65_535,
            before: u64::MAX,
            number: 3,
            inside: word(1),
        };
        let nothing = SurePacket {
            number: 0,
            inside: Vec::new(),
            ..whole.clone()
        };
        for p in [&whole, &nothing] {
            assert_eq!(SurePacket::decode(&p.encode()).as_ref(), Some(p));
        }
        for n in 0..HEAD {
            assert_eq!(SurePacket::decode(&whole.encode()[..n]), None);
        }
        let with = |change: &dyn Fn(&mut SurePacket)| {
            let mut p = whole.clone();
            change(&mut p);
            SurePacket::decode(&p.encode())
        };
        assert_eq!(with(&|p| p.to = 7), None);
        assert_eq!(with(&|p| p.peer_id = 0), None);
        assert_eq!(with(&|p| p.number = 0), None);
        assert_eq!(with(&|p| p.inside.clear()), None);
        assert_eq!(with(&|p| p.inside[5] = PKT_SURE), None);
        assert_eq!(with(&|p| p.inside = vec![1; 40]), None);
        assert_eq!(with(&|p| p.inside.resize(MAX_INSIDE + 1, 0)), None);
    }

    /// Two players say 200 things each to the other on a line that loses three packets of ten and mixes the others.
    #[test]
    fn everything_comes_once_on_a_line_that_loses_a_third() {
        const BEGINS: u32 = u32::MAX - 6_000;
        let (mut a, mut b) = (Sure::default(), Sure::default());
        let mut dice = 0x9E37_79B9_7F4A_7C15u64;
        let mut roll = move |of: u64| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice >> 20) % of
        };
        let mut way: Vec<(u32, bool, Vec<u8>)> = Vec::new();
        let (mut came_a, mut came_b) = (vec![0; 200], vec![0; 200]);
        for since in (0..16_000u32).step_by(20) {
            let now = BEGINS.wrapping_add(since);
            let mut out = Vec::new();
            if since.is_multiple_of(40) && since < 8_000 {
                let n = (since / 40) as u16;
                out.push((true, a.say((1, 2), &word(n), now, 5_000).unwrap()));
                out.push((false, b.say((2, 1), &word(n), now, 5_000).unwrap()));
            }
            out.extend(a.due((1, 2), now, 80).into_iter().map(|p| (true, p)));
            out.extend(b.due((2, 1), now, 80).into_iter().map(|p| (false, p)));
            for (from_a, p) in out {
                if roll(10) >= 3 {
                    way.push((now.wrapping_add(20 + roll(120) as u32), from_a, p));
                }
            }
            way.retain(|(there, from_a, p)| {
                if !passed(now, *there) {
                    return true;
                }
                let (to, came) = if *from_a {
                    (&mut b, &mut came_b)
                } else {
                    (&mut a, &mut came_a)
                };
                if let Some(inside) = to.hear(read(p)) {
                    came[usize::from(u16::from_le_bytes([inside[6], inside[7]]))] += 1;
                }
                false
            });
        }
        assert!(
            came_a.iter().chain(&came_b).all(|n| *n == 1),
            "{came_a:?} {came_b:?}"
        );
        assert_eq!((a.waits(), b.waits()), (0, 0));
    }

    #[test]
    fn on_a_good_line_it_goes_once_or_twice() {
        let (mut a, mut b) = (Sure::default(), Sure::default());
        let said = a.say((1, 2), &word(1), 1_000, 5_000).unwrap();
        assert!(b.hear(read(&said)).is_some());
        assert_eq!(a.due((1, 2), 1_035, 20).len(), 0);
        // Their answer comes with the next thing they say, or alone.
        let answers = b.due((2, 1), 1_036, 20);
        assert_eq!(answers.len(), 1);
        assert!(a.hear(read(&answers[0])).is_none());
        assert_eq!((a.waits(), a.due((1, 2), 1_300, 20).len()), (0, 0));
        assert_eq!(b.due((2, 1), 1_300, 20).len(), 0, "said once");
    }

    #[test]
    fn what_was_not_taken_is_said_again_and_what_was_is_not() {
        let (mut a, mut b) = (Sure::default(), Sure::default());
        let said: Vec<_> = (1..=3).map(|n| a.say((1, 2), &word(n), 1_000, 5_000).unwrap()).collect();
        // (The second is refused, and the third is taken before it comes again.)
        assert_eq!(b.hear(read(&said[0])), Some(word(1)));
        assert_eq!(b.hear_if(read(&said[1]), |_| false), None);
        assert_eq!(b.hear(read(&said[2])), Some(word(3)));
        for answer in b.due((2, 1), 1_001, 20) {
            a.hear(read(&answer));
        }
        assert_eq!(a.waits(), 1);
        let again = a.due((1, 2), 1_100, 20);
        assert_eq!(again.len(), 1);
        assert_eq!(b.hear_if(read(&again[0]), |inside| inside == word(2)), Some(word(2)));
        // What came once is not asked about again.
        assert_eq!(b.hear_if(read(&again[0]), |_| unreachable!()), None);
        for answer in b.due((2, 1), 1_101, 20) {
            a.hear(read(&answer));
        }
        assert_eq!(a.waits(), 0);
    }

    /// One of the two took the other for gone, and forgot all they said; the other forgot nothing.
    #[test]
    fn who_comes_back_is_heard_from_their_first_word_on() {
        let (mut a, mut b) = (Sure::default(), Sure::default());
        for n in 0..30 {
            let said = a.say((1, 2), &word(n), 1_000, 400).unwrap();
            assert!(b.hear(read(&said)).is_some());
            b.say((2, 1), &word(n), 1_000, 60_000).unwrap();
        }
        a = Sure::default();
        let first = a.say((1, 2), &word(77), 30_000, 5_000).unwrap();
        assert_eq!(b.hear(read(&first)), Some(word(77)));
        // What b heard before answers nothing of now.
        let mut c = Sure::default();
        let first = c.say((1, 2), &word(78), 60_000, 5_000).unwrap();
        for p in b.due((2, 1), 61_000, 20) {
            c.hear(read(&p));
        }
        assert_eq!(c.waits(), 1);
        assert_eq!(b.hear(read(&first)), Some(word(78)));
        for p in b.due((2, 1), 61_001, 20) {
            c.hear(read(&p));
        }
        assert_eq!(c.waits(), 0);
    }

    #[test]
    fn what_is_too_old_is_given_up_and_nothing_piles_up() {
        let mut a = Sure::default();
        a.say((1, 2), &word(1), 0, 400).unwrap();
        assert!(!a.due((1, 2), 60, 50).is_empty());
        assert!(a.due((1, 2), 401, 50).is_empty() && a.waits() == 0);
        for n in 0..500 {
            a.say((1, 2), &word(n), 1_000, 60_000).unwrap();
        }
        assert_eq!(a.waits(), WAITING);
        assert!(a.say((1, 2), &[0; MAX_INSIDE + 1], 0, 400).is_none());
    }

    #[test]
    fn a_number_from_long_ago_is_not_read_again() {
        let mut b = Sure::default();
        let of = |number| SurePacket {
            peer_id: 1,
            to: 2,
            count: 3,
            heard_count: 0,
            heard: 0,
            before: 0,
            number,
            inside: word(number),
        };
        assert!(b.hear(of(65_530)).is_some());
        assert!(b.hear(of(4)).is_some() && b.hear(of(65_535)).is_some());
        for again in [65_530, 65_535, 4] {
            assert!(b.hear(of(again)).is_none(), "{again}");
        }
        assert!(b.hear(of(200)).is_some());
        assert!(b.hear(of(100)).is_none(), "nobody knows whether it came");
        assert!(b.hear(of(199)).is_some() && b.hear(of(199)).is_none());
    }
}
