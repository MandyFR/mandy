//! A table's constant view filled once a list for the same bytes
//! (`LEONIDA_TABLE_CONSTANTS_ONCE`, off by default): the constants a view
//! reads from the list's scratch memory are copied there from title memory
//! when the list is submitted (or at its close), so two fills of the same
//! title bytes with no title write between them in the list's order copy
//! the same bytes. The second draw reads the first one's scratch bytes:
//! no scratch taken, no fill step, and the raw view of them is found again
//! (`LEONIDA_TABLE_RAW_CACHE`).
//!
//! The places are forgotten whenever the list's order of fills and title
//! writes moves on: the list's refresh key ([`HostList::refresh_key`],
//! its number, taken anew at every reset, and its epoch, moved at every
//! title copy and every deferred work that may write title memory), another
//! host list (a cut), the list's run and its reset. Ported from a GPL-3.0
//! port (see docs/credits.md).

use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::HostList;

static FOUND: AtomicU64 = AtomicU64::new(0);
static FILLED: AtomicU64 = AtomicU64::new(0);

/// Whether the switch is on (read once).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = switch_of(std::env::var("LEONIDA_TABLE_CONSTANTS_ONCE").ok().as_deref());
        if on {
            tracing::info!("perf: table constant views filled once a list for the same bytes (LEONIDA_TABLE_CONSTANTS_ONCE)");
        }
        on
    })
}

fn switch_of(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| ["1", "on", "true", "yes"].iter().any(|w| v.eq_ignore_ascii_case(w)))
}

/// With `LEONIDA_PHASE_STATS=1`, with its line: the fills found again and
/// made, a frame.
pub(crate) fn report(frames: u64) {
    let found = FOUND.swap(0, Ordering::Relaxed);
    let filled = FILLED.swap(0, Ordering::Relaxed);
    if !on() || frames == 0 {
        return;
    }
    let n = frames as f64;
    tracing::info!(
        "table constants once (LEONIDA_TABLE_CONSTANTS_ONCE), per frame over {frames} frames: {:.1} fills avoided, {:.1} \
         made",
        found as f64 / n,
        filled as f64 / n,
    );
}

/// What the places were filled under: the host list and its refresh key.
pub(super) type Key = (usize, (u64, u64));

/// Places of a list's tables' constants, by title address and bytes, while
/// their key stands: `B` the buffer they are in.
pub(super) struct Places<B> {
    key: Option<Key>,
    places: crate::host::FastMap<(u64, u32), (B, u64)>,
}

impl<B> Default for Places<B> {
    fn default() -> Self {
        Self { key: None, places: crate::host::FastMap::default() }
    }
}

impl<B: Clone> Places<B> {
    /// Forgets every place (the list's reset, its run).
    pub(super) fn clear(&mut self) {
        self.key = None;
        crate::host::Reuse::reuse(&mut self.places);
    }

    /// Forgets the places if they were filled under another key than `key`.
    fn at(&mut self, key: Key) {
        if self.key != Some(key) {
            self.places.clear();
            self.key = Some(key);
        }
    }

    /// The place of `size` bytes of title memory at `address` filled under
    /// `key`, if one was.
    pub(super) fn find_at(&mut self, key: Key, address: u64, size: u32) -> Option<(B, u64)> {
        self.at(key);
        self.places.get(&(address, size)).cloned()
    }

    /// Notes the place a fill of `size` bytes at `address` made under `key`.
    pub(super) fn note_at(&mut self, key: Key, address: u64, size: u32, buffer: &B, offset: u64) {
        self.at(key);
        self.places.insert((address, size), (buffer.clone(), offset));
    }
}

/// The list's scratch places of its tables' constants.
pub(super) type ConstantsOnce = Places<ID3D12Resource>;

impl ConstantsOnce {
    /// The place in `list`'s scratch memory where a fill already put the
    /// `size` bytes of title memory at `address`, with nothing between in
    /// the list's order that writes title memory.
    pub(super) fn find(&mut self, list: &HostList, address: u64, size: u32) -> Option<(ID3D12Resource, u64)> {
        let found = self.find_at(key_of(list), address, size);
        if found.is_some() {
            FOUND.fetch_add(1, Ordering::Relaxed);
        }
        found
    }

    /// Notes that a fill of `list` put those bytes at `offset` of `buffer`.
    pub(super) fn note(&mut self, list: &HostList, address: u64, size: u32, buffer: &ID3D12Resource, offset: u64) {
        FILLED.fetch_add(1, Ordering::Relaxed);
        self.note_at(key_of(list), address, size, buffer, offset);
    }
}

pub(super) fn key_of(list: &HostList) -> Key {
    (std::ptr::from_ref(list) as usize, list.refresh_key())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_is_off_unless_asked() {
        assert!(!switch_of(None));
        assert!(!switch_of(Some("")));
        assert!(!switch_of(Some("0")));
        assert!(!switch_of(Some("off")));
        assert!(switch_of(Some("1")));
        assert!(switch_of(Some(" On ")));
        assert!(switch_of(Some("yes")));
    }

    #[test]
    fn found_under_the_same_key_only() {
        // A stand-in for the buffer.
        let b = 9u32;
        let mut once = Places::<u32>::default();
        let key = (1, (7, 0));
        assert!(once.find_at(key, 0x1000, 256).is_none());
        once.note_at(key, 0x1000, 256, &b, 512);
        // The same bytes: found.
        assert_eq!(once.find_at(key, 0x1000, 256).map(|(_, at)| at), Some(512));
        // Other bytes, or as many from elsewhere: not.
        assert!(once.find_at(key, 0x1000, 128).is_none());
        assert!(once.find_at(key, 0x1100, 256).is_none());
        // A title write in the list's order (the epoch moved): forgotten,
        // and not found again under the old key either.
        assert!(once.find_at((1, (7, 1)), 0x1000, 256).is_none());
        assert!(once.find_at(key, 0x1000, 256).is_none());
        // A reset (another number) and another host list: forgotten.
        once.note_at(key, 0x1000, 256, &b, 512);
        assert!(once.find_at((1, (8, 0)), 0x1000, 256).is_none());
        once.note_at(key, 0x1000, 256, &b, 512);
        assert!(once.find_at((2, (7, 0)), 0x1000, 256).is_none());
        // Cleared (the list ran, or was reset): forgotten.
        once.note_at(key, 0x1000, 256, &b, 512);
        once.clear();
        assert!(once.find_at(key, 0x1000, 256).is_none());
    }
}
