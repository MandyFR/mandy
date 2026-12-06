//! Title memory kept by the title's own announcements instead of by watching its pages
//! (`LEONIDA_EVENT_MEMORY`, read once at the start; off by default).
//!
//! `LEONIDA_EVENT_MEMORY=1`: each class of title memory a module here covers is kept from the
//! moments the title states a range of it written, and the watching of its pages is left out for
//! it. `=check` is the same, and in diagnostics builds each module also compares title memory
//! with what it sent and says what differs. Any other value, or unset: nothing here runs.
//!
//! The classes covered so far: the title's graphics heap (`crate::fedheap`).

use std::sync::OnceLock;

/// What the switch asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    Off,
    On,
    Check,
}

/// The switch's value, as `LEONIDA_EVENT_MEMORY` reads.
pub(crate) fn parse(value: Option<&str>) -> Asked {
    match value.map(str::trim) {
        Some("1") => Asked::On,
        Some(v) if v.eq_ignore_ascii_case("check") => Asked::Check,
        _ => Asked::Off,
    }
}

fn asked() -> Asked {
    static ASKED: OnceLock<Asked> = OnceLock::new();
    *ASKED.get_or_init(|| parse(std::env::var("LEONIDA_EVENT_MEMORY").ok().as_deref()))
}

/// Whether the switch is on (`1` or `check`).
pub(crate) fn on() -> bool {
    asked() != Asked::Off
}

/// Whether the switch asks for the check (`check`).
#[cfg(feature = "diagnostics")]
pub(crate) fn check() -> bool {
    asked() == Asked::Check
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_one_and_check_and_nothing_else() {
        assert_eq!(parse(Some("1")), Asked::On);
        assert_eq!(parse(Some(" check ")), Asked::Check);
        assert_eq!(parse(Some("CHECK")), Asked::Check);
        for off in [None, Some(""), Some("0"), Some("2"), Some("on"), Some("true")] {
            assert_eq!(parse(off), Asked::Off, "{off:?}");
        }
    }
}
