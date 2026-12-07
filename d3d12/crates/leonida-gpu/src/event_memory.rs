//! Title memory kept by the title's own announcements instead of by watching its pages
//! (`LEONIDA_EVENT_MEMORY`, read once at the start; off by default).
//!
//! `LEONIDA_EVENT_MEMORY=1`: each class of title memory a module here covers is kept from the moments the title
//! states a range of it written, and the watching of its pages is left out for it. `=check` is the same, and in
//! diagnostics builds each module also compares title memory with what it sent and says what differs. Any other
//! value, or unset: nothing here runs.
//!
//! The classes covered so far: the title's graphics heap (`crate::heapfeed`).
//!
//! The loader's view finish guard (`LEONIDA_VIEW_FINISH_GUARD`) detours the same title job as the heap events;
//! with this switch on the guard is not placed (both sides say so).

use std::sync::OnceLock;

/// The switch's name.
pub const EVENT_MEMORY_ENV: &str = "LEONIDA_EVENT_MEMORY";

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
    *ASKED.get_or_init(|| parse(std::env::var(EVENT_MEMORY_ENV).ok().as_deref()))
}

/// Whether the switch is on (`1` or `check`).
pub fn on() -> bool {
    #[cfg(test)]
    if ON_IN_TEST.get() {
        return true;
    }
    asked() != Asked::Off
}

#[cfg(test)]
thread_local! {
    /// The switch on for this thread's calls, in a test.
    pub(crate) static ON_IN_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    /// Bisection cuts on for this thread's calls, in a test ([`cut`], in every build).
    pub(crate) static CUT_IN_TEST: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether the switch asks for the check (`check`).
pub(crate) fn checking() -> bool {
    asked() == Asked::Check
}

/// Bisection only (test branch, not for merging): `LEONIDA_EVM_CUT=<part>[,<part>...]` sends one part of the pager
/// family back to the path without it while the rest stays on. Parts: `pieces` (no piece is made: buffer objects in
/// the arena are served from title memory), `kept` (the mips store answers nothing and keeps nothing: every change
/// reads its own levels), `remake_creation` (the title slots made null from a mip handle's creation view are made
/// again when a texture of the handle is sent, with the slots showing the handle: `Host::mips_send`), `finals` (no
/// range of title memory is made final, `crate::finals::cut`: `crate::finals::asked` is false, and host copies ask the
/// write watch about the streamed chunks' bytes as without final ranges; the loader's pager hooks stay, as they also
/// serve the pieces' vertex fills and the video planes), `arena_watch` (the layer's pager tells the write watch of the
/// arena's map changes as the title's pager's mappings do: `crate::watch::title_memory_unmapping` before a
/// decommit, `crate::watch::title_memory_remapped` after a commit, `crate::pager`), `handle_now` (a title slot whose
/// view names a mip handle is made of the registry's texture at once, also where it is not made for a draw: the title's
/// write, the drain, a handle's exchange, `crate::descriptor::host` `HostHeap::mirror`; and the heap texture pass makes
/// such a slot through the registry instead of judging it by the memory mapped at the handle, `crate::draw`).
/// Diagnostics builds only; release builds ignore it.
pub(crate) fn cut(part: &str) -> bool {
    #[cfg(test)]
    if CUT_IN_TEST.with_borrow(|parts| parts.contains(&part)) {
        return true;
    }
    #[cfg(feature = "diagnostics")]
    {
        static CUT: OnceLock<Vec<String>> = OnceLock::new();
        let parts = CUT.get_or_init(|| {
            let parts: Vec<String> = std::env::var("LEONIDA_EVM_CUT")
                .unwrap_or_default()
                .split(',')
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty())
                .collect();
            if !parts.is_empty() {
                tracing::warn!(?parts, "LEONIDA_EVM_CUT: bisection cut of the event pager family (test build)");
            }
            parts
        });
        parts.iter().any(|p| p == part)
    }
    #[cfg(not(feature = "diagnostics"))]
    {
        let _ = part;
        false
    }
}

/// Whether `LEONIDA_HEAP_TWIN` keeps the graphics heap, which excludes feeding it (for the start's line).
pub fn twin_keeps_heap() -> bool {
    crate::heap_twin::asked()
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
