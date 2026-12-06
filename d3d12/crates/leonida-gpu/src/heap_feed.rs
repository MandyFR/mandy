//! The fed graphics heap (`LEONIDA_HEAP_FEED=1`, off by default): the title's graphics heap as one buffer in the
//! card's memory, fed from the title's own announcements of the ranges it wrote instead of the write watch.
//!
//! The loader hears the title's announcements (`leonida_loader::heapfeed`, and `xmem_cache_writeback_range` in
//! `leonida_loader::heapevents`) and tells [`heard`] each call. This step only counts them per frame, with the frame
//! line; [`hooked`] is told once every detour is in. Nothing is fed yet.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// `LEONIDA_HEAP_FEED=1` (read by the loader, which places the hooks, and by the layer).
pub const HEAP_FEED_ENV: &str = "LEONIDA_HEAP_FEED";

/// The hooks the loader numbers (`leonida_loader::heapfeed::Hook`), short, for the line.
const HOOKS: [&str; 17] = [
    "flip",
    "enqueue lists",
    "enqueue batch",
    "discard",
    "kick",
    "async kick",
    "end of phase",
    "material create",
    "material param",
    "material copy",
    "material texture",
    "material rebuild",
    "material bind",
    "record rebuild",
    "draw record",
    "view finish",
    "write-back",
];

/// Calls per hook since the last line.
static CALLS: [AtomicU64; HOOKS.len()] = [const { AtomicU64::new(0) }; HOOKS.len()];

/// Every detour of the loader is in.
static HOOKED: AtomicBool = AtomicBool::new(false);

/// A call of hook `hook` (title threads: an atomic only).
pub fn heard(hook: usize) {
    if let Some(calls) = CALLS.get(hook) {
        calls.fetch_add(1, Relaxed);
    }
}

/// Every detour of the loader is in: the title's announcements will all come.
pub fn hooked() {
    if !HOOKED.swap(true, Relaxed) {
        tracing::info!("{HEAP_FEED_ENV}: every hook of the graphics heap's announcements is in");
    }
}

/// Whether every hook is in.
pub(crate) fn all_hooked() -> bool {
    HOOKED.load(Relaxed)
}

/// The calls per frame of each hook that was called, as "name n".
fn calls_line(calls: &[u64], frames: f64) -> String {
    let f = frames.max(1.0);
    calls
        .iter()
        .zip(HOOKS)
        .filter(|(n, _)| **n != 0)
        .map(|(n, name)| format!("{name} {:.1}", *n as f64 / f))
        .collect::<Vec<_>>()
        .join(", ")
}

/// With the frame line: the announcements heard per frame.
pub(crate) fn line(frames: f64) {
    let calls: Vec<u64> = CALLS.iter().map(|c| c.swap(0, Relaxed)).collect();
    if calls.iter().all(|&n| n == 0) {
        return;
    }
    let all = if all_hooked() { "all hooks in" } else { "not all hooks in" };
    tracing::info!("graphics heap announcements ({HEAP_FEED_ENV}, {all}), calls per frame: {}", calls_line(&calls, frames));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_names_the_hooks_called_per_frame() {
        let mut calls = [0u64; HOOKS.len()];
        calls[0] = 2;
        calls[16] = 300;
        assert_eq!(calls_line(&calls, 2.0), "flip 1.0, write-back 150.0");
        assert_eq!(calls_line(&[0; HOOKS.len()], 2.0), "");
    }

    #[test]
    fn a_hook_number_out_of_range_is_ignored() {
        heard(HOOKS.len());
        heard(usize::MAX);
    }
}
