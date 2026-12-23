//! The clock of a session. In the tests that put two engines face to face it is set by hand, and so are the packets
//! that go between them: minutes of play pass in a second, the same each time.

use std::time::Instant;

/// Now, for a session.
#[inline]
pub(crate) fn now() -> Instant {
    #[cfg(test)]
    if let Some(at) = by_hand::now() {
        return at;
    }
    Instant::now()
}

#[cfg(test)]
pub(crate) mod by_hand {
    use std::net::SocketAddr;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// The start of a clock set by hand, and what it shows, in milliseconds.
    static CLOCK: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    /// What the engine sends while packets are carried by hand.
    static SENT: Mutex<Option<Vec<(SocketAddr, Vec<u8>)>>> = Mutex::new(None);

    pub(super) fn now() -> Option<Instant> {
        let clock = CLOCK.lock().unwrap_or_else(|e| e.into_inner());
        clock.map(|(start, ms)| start + Duration::from_millis(ms))
    }

    /// Sets the clock of this process, from now on by hand.
    pub(crate) fn set(ms: u64) {
        let mut clock = CLOCK.lock().unwrap_or_else(|e| e.into_inner());
        let start = clock.map_or_else(Instant::now, |c| c.0);
        *clock = Some((start, ms));
    }

    /// Nothing goes to a socket from now on: [`take`] has it.
    pub(crate) fn carry() {
        *SENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
    }

    pub(crate) fn take() -> Vec<(SocketAddr, Vec<u8>)> {
        SENT.lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Whether a packet to `dst` is carried by hand; then it is kept.
    pub(crate) fn keeps(dst: SocketAddr, bytes: &[u8]) -> bool {
        let mut sent = SENT.lock().unwrap_or_else(|e| e.into_inner());
        sent.as_mut()
            .map(|s| s.push((dst, bytes.to_vec())))
            .is_some()
    }
}
