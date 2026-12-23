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
            while !ours.stop.load(Ordering::Acquire) {
                let mut heard = false;
                for socket in &sockets {
                    for _ in 0..TURN {
                        let Ok((n, from)) = socket.recv_from(&mut buf) else { break };
                        heard = true;
                        let packet = Packet { from, at: now(), data: buf[..n].into() };
                        keep(&mut ours.queue.lock().unwrap_or_else(|e| e.into_inner()), packet, KEPT);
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
    fn the_oldest_go_when_too_many_wait() {
        let from = "127.0.0.1:9".parse().unwrap();
        let mut queue = VecDeque::new();
        for at in 0..10 {
            keep(&mut queue, Packet { from, at, data: Box::new([]) }, 4);
        }
        assert_eq!(queue.iter().map(|p| p.at).collect::<Vec<_>>(), [6, 7, 8, 9]);
    }
}
