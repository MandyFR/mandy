//! How long the card's memory has sat unused (`LEONIDA_PHASE_STATS=1`):
//! a statistic only, nothing here changes what the layer does.
//!
//! Each host texture keeps the number of the last frame ([`crate::frame::current`])
//! a list used it in ([`Stamp::touch`], called from `HostList::uses`, the
//! one place every texture a list names passes). Every five seconds, with
//! the frame line, [`report`] adds up the bytes of the live textures that
//! were not used for 60, 300 and 1 800 frames, by kind (the title's
//! textures, the layer's own, the streamed handles' textures).
//!
//! Off, a texture has no stamp and a use costs one test of an `Option`. On,
//! a use is one relaxed store of the frame number on the texture's own
//! atomic: no lock on the draw path. The table of stamps (weak, so a
//! released texture drops out) is locked only when a texture is made and
//! at the report.
//!
//! Not covered: buffers and the placement heaps (a buffer is named by an
//! address in a root table, not by a view the draw resolves), textures a
//! list never names through `HostList::uses`, and the heaps' free space.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

/// What a texture is, for the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A title texture's host copy.
    Title,
    /// A texture of the layer's own.
    Own,
    /// The texture of a streamed mip handle (`crate::mips`).
    Streamed,
}

const KINDS: usize = 3;
const NAMES: [&str; KINDS] = ["title", "own", "streamed"];

/// The ages (frames) the line counts.
pub(crate) const AGES: [u64; 3] = [60, 300, 1_800];

/// One texture's stamp: its bytes and the frame of its last use.
pub(crate) struct Stamp {
    kind: Kind,
    bytes: u64,
    last: AtomicU64,
}

impl Stamp {
    /// A list used the texture in the current frame.
    #[inline]
    pub(crate) fn touch(&self) {
        self.last.store(crate::frame::current(), Ordering::Relaxed);
    }
}

static TABLE: Mutex<Vec<Weak<Stamp>>> = Mutex::new(Vec::new());

/// A stamp for a texture of `bytes` bytes, made now (its first age counts
/// from here); `None` unless `LEONIDA_PHASE_STATS=1`, or for no bytes.
pub(crate) fn register(kind: Kind, bytes: u64) -> Option<Arc<Stamp>> {
    if bytes == 0 || !crate::phasestats::on() {
        return None;
    }
    let stamp = Arc::new(Stamp { kind, bytes, last: AtomicU64::new(crate::frame::current()) });
    TABLE.lock().unwrap_or_else(|e| e.into_inner()).push(Arc::downgrade(&stamp));
    Some(stamp)
}

/// The bytes alive and the bytes idle for each of [`AGES`], by kind.
#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) count: u64,
    pub(crate) live: [u64; KINDS],
    pub(crate) idle: [[u64; AGES.len()]; KINDS],
}

/// Ranks `items` (kind, bytes, last frame of use) by age at frame `now`:
/// idle for an age is `now - last >= age` (a frame ahead of `now` is age 0).
pub(crate) fn tally(items: impl IntoIterator<Item = (Kind, u64, u64)>, now: u64) -> Tally {
    let mut t = Tally::default();
    for (kind, bytes, last) in items {
        let k = kind as usize;
        let age = now.saturating_sub(last);
        t.count += 1;
        t.live[k] += bytes;
        for (slot, &limit) in t.idle[k].iter_mut().zip(&AGES) {
            if age >= limit {
                *slot += bytes;
            }
        }
    }
    t
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1u64 << 20) as f64
}

/// The line: `card_used`, the card's bytes in use, where the system says.
pub(crate) fn text(t: &Tally, now: u64, card_used: Option<u64>) -> String {
    let live: u64 = t.live.iter().sum();
    let idle = |a: usize| -> u64 { t.idle.iter().map(|k| k[a]).sum() };
    let part = |bytes: u64| if live == 0 { 0.0 } else { bytes as f64 * 100.0 / live as f64 };
    let ages = AGES
        .iter()
        .enumerate()
        .map(|(a, n)| format!("{n} frames {:.0} MiB ({:.0} %)", mib(idle(a)), part(idle(a))))
        .collect::<Vec<_>>()
        .join(", ");
    let kinds = (0..KINDS)
        .map(|k| {
            format!(
                "{} {:.0} MiB live, idle {:.0}/{:.0}/{:.0}",
                NAMES[k],
                mib(t.live[k]),
                mib(t.idle[k][0]),
                mib(t.idle[k][1]),
                mib(t.idle[k][2])
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let card = card_used.map_or(String::new(), |u| {
        format!(", card in use {:.0} MiB (textures here are {:.0} % of it)", mib(u), if u == 0 { 0.0 } else { live as f64 * 100.0 / u as f64 })
    });
    format!(
        "vram idle age (LEONIDA_PHASE_STATS, frame {now}): {} textures {:.0} MiB live, not used for {ages}{card}; {kinds} (buffers and heaps not counted)",
        t.count,
        mib(live)
    )
}

/// With the frame line, every five seconds.
pub(crate) fn report() {
    if !crate::phasestats::on() {
        return;
    }
    let now = crate::frame::current();
    let items: Vec<(Kind, u64, u64)> = {
        let mut table = TABLE.lock().unwrap_or_else(|e| e.into_inner());
        let mut items = Vec::with_capacity(table.len());
        table.retain(|w| match w.upgrade() {
            Some(s) => {
                items.push((s.kind, s.bytes, s.last.load(Ordering::Relaxed)));
                true
            }
            None => false,
        });
        items
    };
    let t = tally(items, now);
    tracing::info!("{}", text(&t, now, crate::cardmem::figures().map(|f| f.used)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_bytes_by_age() {
        let t = tally(
            [(Kind::Title, 100, 990), (Kind::Title, 200, 900), (Kind::Streamed, 400, 100), (Kind::Own, 800, 1_000)],
            1_000,
        );
        assert_eq!(t.count, 4);
        assert_eq!(t.live, [300, 800, 400]);
        // ages 10, 100, 900, 0
        assert_eq!(t.idle[Kind::Title as usize], [200, 0, 0]);
        assert_eq!(t.idle[Kind::Streamed as usize], [400, 400, 0]);
        assert_eq!(t.idle[Kind::Own as usize], [0, 0, 0]);
    }

    #[test]
    fn the_limit_counts_and_a_future_frame_is_fresh() {
        let t = tally([(Kind::Title, 5, 940), (Kind::Title, 7, 2_000)], 1_000);
        assert_eq!(t.idle[0], [5, 0, 0]);
        let t = tally([(Kind::Title, 5, 0)], 1_800);
        assert_eq!(t.idle[0], [5, 5, 5]);
    }

    #[test]
    fn the_line_names_the_share() {
        let t = tally([(Kind::Title, 3 << 20, 0), (Kind::Title, 1 << 20, 1_000)], 1_000);
        let s = text(&t, 1_000, Some(8 << 20));
        assert!(s.contains("2 textures 4 MiB live"), "{s}");
        assert!(s.contains("60 frames 3 MiB (75 %)"), "{s}");
        assert!(s.contains("card in use 8 MiB (textures here are 50 % of it)"), "{s}");
        assert!(text(&Tally::default(), 0, None).contains("0 textures 0 MiB live"));
    }

    #[test]
    fn no_stamp_when_stats_are_off() {
        // `LEONIDA_PHASE_STATS` is not set in the tests.
        if !crate::phasestats::on() {
            assert!(register(Kind::Title, 10).is_none());
        }
    }
}
