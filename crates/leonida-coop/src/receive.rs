//! A session's packets are read on a thread of their own, each with the time it came.
//!
//! The engine read them in the title's update, once a frame, and took that moment for their arrival: at 17 frames
//! a second a packet seemed up to 59 ms later than it was, the next one early, and the play-out delay, which
//! follows that unevenness, went to its most. Nothing is decoded, checked or answered here: who may be heard is still
//! told in the update (`leonida_door.rs`, `leonida_rx.rs`), and sending stays there.
// Adapted: see docs/credits.md.

use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// The most packets kept for the update: about a second and a half of eight players. The oldest goes first.
const KEPT: usize = 1_024;
/// Packets read from one socket before the other has its turn.
const TURN: usize = 64;
const PACKET_MAX: usize = 2_048;
const WATCH_MS: u64 = 8;

struct Packet {
    from: SocketAddr,
    at: u64,
    data: Box<[u8]>,
}

/// The packets of one turn: what `next` gives until there is no more. One that cannot be read holds nobody else's back:
/// Windows says an error of a packet longer than the buffer, and of one sent earlier to a friend who has gone. How many
/// those were, with the last error.
fn one_turn(
    mut next: impl FnMut() -> io::Result<(usize, SocketAddr)>,
    mut each: impl FnMut(usize, SocketAddr),
) -> (usize, Option<(u32, io::Error)>) {
    let (mut read, mut unread) = (0, None);
    for _ in 0..TURN {
        match next() {
            Ok((n, from)) => {
                read += 1;
                each(n, from);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) => unread = Some((unread.map_or(1, |u: (u32, io::Error)| u.0 + 1), e)),
        }
    }
    (read, unread)
}

/// The packets that could not be read, for the log: once a minute at the most.
#[derive(Default)]
struct Unread {
    count: u32,
    said_ms: Option<u64>,
}

impl Unread {
    /// The number to say now, if it is time.
    fn add(&mut self, more: u32, now_ms: u64) -> Option<u32> {
        self.count = self.count.saturating_add(more);
        if self.said_ms.is_some_and(|at| now_ms.saturating_sub(at) < 60_000) {
            return None;
        }
        self.said_ms = Some(now_ms);
        Some(std::mem::take(&mut self.count))
    }
}

fn keep(queue: &mut VecDeque<Packet>, packet: Packet, most: usize) {
    while queue.len() >= most {
        queue.pop_front();
    }
    queue.push_back(packet);
}

#[derive(Default)]
struct Shared {
    queue: Mutex<VecDeque<Packet>>,
    stop: AtomicBool,
}

/// The reader of a session's sockets; dropped, it has let go of them.
pub(crate) struct Receiver {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Receiver {
    /// Reads `main` and `paired`, both non-blocking, from now on; `now` is the clock of the session, and `watch` is called
    /// every few ms, packets or none.
    pub(crate) fn start(
        main: &UdpSocket,
        paired: Option<&UdpSocket>,
        now: fn() -> u64,
        watch: fn(),
    ) -> io::Result<Self> {
        let sockets: Vec<UdpSocket> =
            std::iter::once(main).chain(paired).map(UdpSocket::try_clone).collect::<io::Result<_>>()?;
        for socket in &sockets {
            socket.set_nonblocking(true)?;
        }
        let shared = Arc::new(Shared::default());
        let ours = shared.clone();
        let worker = thread::Builder::new().name("online receive".into()).spawn(move || {
            let mut buf = [0u8; PACKET_MAX];
            let mut watched = now();
            let mut unread = Unread::default();
            while !ours.stop.load(Ordering::Acquire) {
                let mut heard = false;
                for socket in &sockets {
                    let buf = std::cell::RefCell::new(&mut buf);
                    let next = || socket.recv_from(&mut buf.borrow_mut()[..]);
                    let (read, errors) = one_turn(next, |n, from| {
                        let packet = Packet { from, at: now(), data: buf.borrow()[..n].into() };
                        keep(&mut ours.queue.lock().unwrap_or_else(|e| e.into_inner()), packet, KEPT);
                    });
                    heard |= read > 0;
                    if let Some((count, last)) = errors
                        && let Some(count) = unread.add(count, now())
                    {
                        tracing::info!("online: {count} packets could not be read (the last: {last})");
                    }
                }
                if now().saturating_sub(watched) >= WATCH_MS {
                    watched = now();
                    watch();
                }
                if !heard {
                    thread::park_timeout(Duration::from_millis(1));
                }
            }
        })?;
        Ok(Self { shared, worker: Some(worker) })
    }

    /// One that reads no socket: [`Self::give`] brings the packets.
    #[cfg(test)]
    pub(crate) fn by_hand() -> Self {
        Self { shared: Arc::default(), worker: None }
    }

    #[cfg(test)]
    pub(crate) fn give(&self, from: SocketAddr, at: u64, data: &[u8]) {
        let packet = Packet { from, at, data: data.into() };
        keep(&mut self.shared.queue.lock().unwrap_or_else(|e| e.into_inner()), packet, KEPT);
    }

    /// The next packet, as `UdpSocket::recv_from` gives it, with the time it came.
    pub(crate) fn recv(&self, out: &mut [u8]) -> io::Result<(usize, SocketAddr, u64)> {
        let next = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
        let packet = next.ok_or(io::ErrorKind::WouldBlock)?;
        let n = packet.data.len().min(out.len());
        out[..n].copy_from_slice(&packet.data[..n]);
        Ok((n, packet.from, packet.at))
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;
    use std::time::Instant;

    fn now() -> u64 {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_millis() as u64
    }

    #[test]
    fn packets_keep_their_order_and_the_time_they_came_while_the_update_is_late() {
        let ours = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = ours.local_addr().unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").unwrap();
        now();
        let receiver = Receiver::start(&ours, None, now, || {}).unwrap();
        for i in 0..4u8 {
            other.send_to(&[i; 8], addr).unwrap();
            thread::sleep(Duration::from_millis(40));
        }
        // The update comes once all four are there.
        let mut buf = [0u8; 64];
        let got: Vec<_> = (0..4).map(|_| receiver.recv(&mut buf).map(|(n, _, at)| (n, buf[0], at)).unwrap()).collect();
        assert_eq!(got.iter().map(|g| (g.0, g.1)).collect::<Vec<_>>(), [(8, 0), (8, 1), (8, 2), (8, 3)]);
        assert!(got.windows(2).all(|w| w[1].2 - w[0].2 >= 20), "each has its own time: {got:?}");
        assert!(receiver.recv(&mut buf).is_err());
        // The port is free again at once.
        drop(receiver);
        drop(ours);
        UdpSocket::bind(addr).unwrap();
    }

    #[test]
    fn a_packet_that_cannot_be_read_holds_no_other_back() {
        let from: SocketAddr = "127.0.0.1:9".parse().unwrap();
        // One too long, two answers of a port that is closed, and three friends' packets between them.
        let (too_long, gone) = (|| io::Error::from_raw_os_error(10040), || io::Error::from_raw_os_error(10054));
        let mut there =
            VecDeque::from([Err(too_long()), Ok((1, from)), Err(gone()), Err(gone()), Ok((2, from)), Ok((3, from))]);
        let mut came = Vec::new();
        let next = || there.pop_front().unwrap_or_else(|| Err(io::ErrorKind::WouldBlock.into()));
        let (read, errors) = one_turn(next, |n, _| came.push(n));
        assert_eq!((read, came), (3, vec![1, 2, 3]));
        assert_eq!(errors.map(|e| (e.0, e.1.raw_os_error())), Some((3, Some(10054))));
        // Nothing but errors, for ever: the turn ends all the same.
        assert_eq!(one_turn(|| Err(gone()), |_, _| {}).1.map(|e| e.0), Some(TURN as u32));
        // Said at once, then counted for a minute.
        let mut unread = Unread::default();
        assert_eq!(unread.add(3, 1_000), Some(3));
        assert_eq!((unread.add(5, 2_000), unread.add(7, 60_999)), (None, None));
        assert_eq!(unread.add(1, 61_000), Some(13));
    }

    #[test]
    fn a_packet_too_long_for_the_buffer_is_left_out_and_the_next_is_read() {
        let ours = UdpSocket::bind("127.0.0.1:0").unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").unwrap();
        other.send_to(&[1; PACKET_MAX + 500], ours.local_addr().unwrap()).unwrap();
        other.send_to(&[2; 20], ours.local_addr().unwrap()).unwrap();
        thread::sleep(Duration::from_millis(50));
        ours.set_nonblocking(true).unwrap();
        let mut buf = [0u8; PACKET_MAX];
        let mut came = Vec::new();
        let (read, _) = one_turn(|| ours.recv_from(&mut buf), |n, _| came.push(n));
        // (Elsewhere than on Windows it is read, cut short.)
        assert!(came.last() == Some(&20) && read >= 1, "{came:?}");
    }

    #[test]
    fn the_oldest_go_when_too_many_wait() {
        let from = "127.0.0.1:9".parse().unwrap();
        let mut queue = VecDeque::new();
        for at in 0..10 {
            keep(&mut queue, Packet { from, at, data: Box::new([]) }, 4);
        }
        assert_eq!(queue.iter().map(|p| p.at).collect::<Vec<_>>(), [6, 7, 8, 9]);
    }
}
