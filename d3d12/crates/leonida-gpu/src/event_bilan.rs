//! The one line that says what `LEONIDA_EVENT_MEMORY=1` gave back: written at most once a second, at info level.
//!
//! - **Megabytes given back**: the content of arena pages given up to the system ([`given_up`]), by the way the
//!   system took them back (a discard, or a reset where the discard was refused), and the bytes it refused.
//! - **Textures sent at the place**: loaded textures put on the card when the title placed them, not at their
//!   first draw ([`sent_at_place`]).
//! - **The blocks' memory on the card**: the streamed textures' (the host textures' heaps and the kept mip textures) and
//!   the pieces' buffers (`crate::hostmem` account, `crate::texheap`).
//! - The arena's committed bytes, to read against the process's private memory.
//!
//! Nothing is written with the switch off, or while none of these has anything to say.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

static DISCARDED: AtomicU64 = AtomicU64::new(0);
static RESET: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static SENT: AtomicU64 = AtomicU64::new(0);
static SENT_BYTES: AtomicU64 = AtomicU64::new(0);

/// Pages' content given up: bytes taken back by a discard, by a reset, and bytes the system refused both ways.
pub(crate) fn given_up(discarded: u64, reset: u64, refused: u64) {
    DISCARDED.fetch_add(discarded, Relaxed);
    RESET.fetch_add(reset, Relaxed);
    REFUSED.fetch_add(refused, Relaxed);
}

/// A loaded texture of `bytes` bytes was put on the card when the title placed it.
pub(crate) fn sent_at_place(bytes: u64) {
    SENT.fetch_add(1, Relaxed);
    SENT_BYTES.fetch_add(bytes, Relaxed);
}

/// Bytes given back since the start.
pub(crate) fn given_back_bytes() -> u64 {
    DISCARDED.load(Relaxed) + RESET.load(Relaxed)
}

static LAST: OnceLock<Instant> = OnceLock::new();
static SAID: AtomicU64 = AtomicU64::new(0);

/// The frame line's turn (`Host`): the bilan, at most once a second.
pub(crate) fn line() {
    if !crate::event_memory::on() {
        return;
    }
    let start = *LAST.get_or_init(Instant::now);
    let now = start.elapsed();
    let said = SAID.load(Relaxed);
    if now < Duration::from_millis(said) + Duration::from_secs(1) {
        return;
    }
    SAID.store(now.as_millis() as u64, Relaxed);
    let (back, refused, sent) = (given_back_bytes(), REFUSED.load(Relaxed), SENT.load(Relaxed));
    let committed = crate::pager::committed();
    if back == 0 && refused == 0 && sent == 0 && committed == 0 {
        return;
    }
    let mb = |b: u64| b as f64 / (1 << 20) as f64;
    // The blocks' memory on the card: the streamed textures' pool (the host textures' heaps and what they hold) and the
    // pieces' buffers.
    let account = crate::hostmem::now();
    let card = crate::hostmem::Place::Card as usize;
    let streamed = account.pools[crate::hostmem::Pool::Streamed as usize][card] + account.streamed_free;
    let pieces = account.pools[crate::hostmem::Pool::Geometry as usize][card];
    tracing::info!(
        "event memory (LEONIDA_EVENT_MEMORY) since the start: {:.1} MB given back to the system ({:.1} MB by a discard, \
         {:.1} MB by a reset), {} pages abandoned (given_up; {} more pages of 4 KiB refused by the system), {sent} \
         textures sent at the place ({:.1} MB); on the card the streamed textures hold {:.1} MB ({:.1} MB of it kept mip textures)          and the pieces' buffers {:.1} MB; the streaming arena holds {:.1} MB committed",
        mb(back),
        mb(DISCARDED.load(Relaxed)),
        mb(RESET.load(Relaxed)),
        back / 4096,
        refused / 4096,
        mb(SENT_BYTES.load(Relaxed)),
        mb(streamed),
        mb(crate::mips::kept_bytes()),
        mb(pieces),
        mb(committed),
    );
}
