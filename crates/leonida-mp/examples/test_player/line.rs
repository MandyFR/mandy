//! A bad line between this pretend player and the game, for a game that runs on the same PC: what a
//! packet takes to get there, by how much that varies, and how many never come; and a line that is cut for a while.

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

/// There and back, how much more a packet may take, and how many of a hundred are lost.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Quality {
    pub ping_ms: u32,
    pub jitter_ms: u32,
    pub loss_pct: u32,
    /// Cut both ways for so long, in seconds, once in every [`WHOLE_S`] and that; 0: never.
    pub cut_s: u32,
}

/// So long the line is whole before it is cut, and between two cuts.
pub const WHOLE_S: u32 = 30;

/// A packet on its way: when it is there, from or to where.
type Late = (Instant, SocketAddr, Vec<u8>);

pub struct Line {
    sock: UdpSocket,
    quality: Quality,
    dice: u64,
    out: Vec<Late>,
    here: Vec<Late>,
    began: Instant,
    was_cut: bool,
}

impl Line {
    pub fn new(sock: UdpSocket, quality: Quality) -> Self {
        Self {
            sock,
            quality,
            dice: 0x9E37_79B9_7F4A_7C15,
            out: Vec::new(),
            here: Vec::new(),
            began: Instant::now(),
            was_cut: false,
        }
    }

    pub fn is_cut(&self, now: Instant) -> bool {
        let every = WHOLE_S + self.quality.cut_s;
        self.quality.cut_s > 0 && now.saturating_duration_since(self.began).as_secs_f32() % every as f32 >= WHOLE_S as f32
    }

    /// That it is cut, or whole again, once.
    pub fn changed(&mut self, now: Instant) -> Option<bool> {
        let is = self.is_cut(now);
        (std::mem::replace(&mut self.was_cut, is) != is).then_some(is)
    }

    /// The same numbers at every start.
    fn dice(&mut self, below: u32) -> u32 {
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 7;
        self.dice ^= self.dice << 17;
        (self.dice >> 33) as u32 % below.max(1)
    }

    /// When a packet that leaves now is there; `None`: never.
    fn arrives(&mut self, now: Instant) -> Option<Instant> {
        let q = self.quality;
        if self.is_cut(now) || self.dice(100) < q.loss_pct {
            return None;
        }
        let ms = q.ping_ms / 2
            + if q.jitter_ms > 0 {
                self.dice(q.jitter_ms + 1)
            } else {
                0
            };
        Some(now + Duration::from_millis(ms.into()))
    }

    pub fn send_to(&mut self, bytes: &[u8], to: SocketAddr, now: Instant) -> io::Result<()> {
        if self.quality == Quality::default() {
            return self.sock.send_to(bytes, to).map(drop);
        }
        if let Some(at) = self.arrives(now) {
            self.out.push((at, to, bytes.to_vec()));
        }
        self.step(now)
    }

    /// Lets go what is due; call it often.
    pub fn step(&mut self, now: Instant) -> io::Result<()> {
        let mut went = Ok(());
        for (_, to, bytes) in due(&mut self.out, now) {
            went = went.and(self.sock.send_to(&bytes, to).map(drop));
        }
        went
    }

    /// The next packet that is there: `WouldBlock` when there is none.
    pub fn recv_from(&mut self, now: Instant) -> io::Result<(Vec<u8>, SocketAddr)> {
        let mut buf = [0u8; leonida_mp::MAX_UDP_PAYLOAD + 64];
        if self.quality == Quality::default() {
            return self
                .sock
                .recv_from(&mut buf)
                .map(|(n, from)| (buf[..n].to_vec(), from));
        }
        loop {
            match self.sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    if let Some(at) = self.arrives(now) {
                        self.here.push((at, from, buf[..n].to_vec()));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        let next = (0..self.here.len())
            .min_by_key(|i| self.here[*i].0)
            .filter(|i| self.here[*i].0 <= now);
        let (_, from, bytes) = self.here.remove(next.ok_or(io::ErrorKind::WouldBlock)?);
        Ok((bytes, from))
    }
}

/// Takes out of `all` what is due, the earliest first.
fn due(all: &mut Vec<Late>, now: Instant) -> Vec<Late> {
    let (mut there, waits): (Vec<_>, Vec<_>) =
        std::mem::take(all).into_iter().partition(|p| p.0 <= now);
    *all = waits;
    there.sort_by_key(|p| p.0);
    there
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn a_line_is_cut_and_whole_again() {
        let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut line = Line::new(sock, Quality { cut_s: 15, ..Quality::default() });
        let at = |s: f32| line.began + Duration::from_secs_f32(s);
        let times = [1.0, 29.0, 31.0, 44.0, 46.0, 74.0, 76.0].map(at);
        let there = SocketAddr::from((Ipv4Addr::LOCALHOST, 9));
        let mut arrives = Vec::new();
        for now in times {
            arrives.push(line.arrives(now).is_some());
            assert_eq!(line.is_cut(now), !arrives[arrives.len() - 1]);
            let _ = line.send_to(&[1], there, now);
        }
        assert_eq!(arrives, [true, true, false, false, true, true, false]);
        assert_eq!([times[1], times[2], times[3], times[4]].map(|now| line.changed(now)), [None, Some(true), None, Some(false)]);
    }

    #[test]
    fn a_bad_line_delays_mixes_and_loses() {
        let sock = || {
            let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            s.set_nonblocking(true).unwrap();
            s
        };
        let there = sock();
        let to = there.local_addr().unwrap();
        let quality = Quality {
            ping_ms: 100,
            jitter_ms: 40,
            loss_pct: 10,
            cut_s: 0,
        };
        let (mut line, now) = (Line::new(sock(), quality), Instant::now());
        for i in 0..200u8 {
            line.send_to(&[i], to, now).unwrap();
        }
        let mut buf = [0; 8];
        assert!(there.recv(&mut buf).is_err(), "nothing is there at once");
        line.step(now + Duration::from_millis(49)).unwrap();
        assert!(
            there.recv(&mut buf).is_err(),
            "nor before half the way there and back"
        );
        line.step(now + Duration::from_millis(91)).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let came: Vec<u8> =
            std::iter::from_fn(|| there.recv(&mut buf).ok().map(|_| buf[0])).collect();
        assert!(
            (165..195).contains(&came.len()),
            "{} of 200 came",
            came.len()
        );
        assert!(!came.is_sorted(), "not in the order they left");
        // And back: the same delays.
        there
            .send_to(&[1], line.sock.local_addr().unwrap())
            .unwrap();
        std::thread::sleep(Duration::from_millis(20));
        line.quality.loss_pct = 0;
        assert!(line.recv_from(now).is_err());
        assert!(line.recv_from(now + Duration::from_millis(91)).is_ok());
    }
}
