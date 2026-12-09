//! Fixes that other ports of the title made for AMD cards, kept here on AMD's cards only unless asked.
//!
//! A switch of this kind is on where the host card is AMD's (PCI vendor 0x1002) and its variable is unset,
//! off elsewhere; `0` turns it off on any card, any other value on. The card is the one the host device is
//! made on ([`crate::host::host_card_vendor`]: the card it will be asked of before the device is made, the
//! card it is on after); where it is not known, the card counts as not AMD's.

use std::ffi::OsStr;

/// AMD's PCI vendor id.
pub(crate) const AMD: u32 = 0x1002;

/// Whether a switch with `value` is on for a card of `vendor`: `0` off, another value on, unset on AMD's
/// cards only. Pure, for testing.
pub(crate) fn decide(value: Option<&OsStr>, vendor: Option<u32>) -> bool {
    match value {
        Some(v) => v != "0",
        None => vendor == Some(AMD),
    }
}

/// The host card's vendor ([`crate::host::host_card_vendor`]; `None` where it is not known).
#[cfg(windows)]
pub(crate) fn host_vendor() -> Option<u32> {
    crate::host::host_card_vendor()
}

/// Whether switch `name` is on for this card ([`decide`]). Callers keep the answer in a `OnceLock` of their
/// own, read where the host is made.
#[cfg(windows)]
pub(crate) fn on(name: &str) -> bool {
    let on = decide(std::env::var_os(name).as_deref(), host_vendor());
    tracing::info!(name, on, vendor = ?host_vendor(), "AMD fix: on by default on AMD cards only");
    on
}

#[cfg(test)]
mod tests {
    use super::{AMD, decide};
    use std::ffi::OsStr;

    const NVIDIA: u32 = 0x10de;
    const INTEL: u32 = 0x8086;

    #[test]
    fn unset_is_on_for_amd_cards_only() {
        assert!(decide(None, Some(AMD)));
        assert!(!decide(None, Some(NVIDIA)));
        assert!(!decide(None, Some(INTEL)));
        assert!(!decide(None, None));
    }

    #[test]
    fn zero_is_off_and_any_other_value_on_for_every_card() {
        for vendor in [Some(AMD), Some(NVIDIA), Some(INTEL), None] {
            assert!(!decide(Some(OsStr::new("0")), vendor));
            assert!(decide(Some(OsStr::new("1")), vendor));
            assert!(decide(Some(OsStr::new("yes")), vendor));
        }
    }
}
