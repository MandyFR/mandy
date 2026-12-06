//! The title's announcements of written graphics heap ranges, heard and counted (`LEONIDA_HEAP_EVENTS=1`, off by
//! default): the first step of feeding the title's graphics heap from its own writers instead of guarded pages.
//!
//! On the console the title writes its graphics heap through the CPU cache and then writes the lines back with
//! `xmem_cache_writeback_range(address, len)`: at that call `[address, address + len)` is what the GPU will read.
//! The frame heaps' write-back job calls it for the part of each frame heap filled so far, and the title's other
//! writers of cached heap memory do the same. This step places a detour on that function only: it tells the GPU
//! layer the range (`leonida_gpu::heapevents`, which counts calls and bytes per frame) and then runs the function as
//! it was. Nothing is refreshed, fed or skipped because of it yet.
//!
//! The build's hash and the entry's hash are compared before anything is written; for any other build, or with the
//! switch off, nothing is placed.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::detour::EntryHash;

/// `LEONIDA_HEAP_EVENTS=1`: the heap's write-back announcements are heard (and only counted).
pub const HEAP_EVENTS_ENV: &str = "LEONIDA_HEAP_EVENTS";

/// `xmem_cache_writeback_range` in the 1.0.2.1 image, and its first instruction (by length and hash).
const RVA: usize = 0x4E4_B670;
const ENTRY: EntryHash = EntryHash { len: 5, hash: [0xe7, 0xe5, 0xe4, 0x79, 0xa2, 0xac, 0x31, 0xc7, 0xb5, 0xee, 0x23, 0x9a, 0xb6, 0xa0, 0xf0, 0x9e] };

/// The layer's entry (`fn(address, len)`), 0 until [`set_sink`].
static SINK: AtomicUsize = AtomicUsize::new(0);
/// The function as it was.
static AS_WAS: AtomicUsize = AtomicUsize::new(0);

/// Whether the switch asks for the detour.
pub fn asked() -> bool {
    std::env::var_os(HEAP_EVENTS_ENV).is_some_and(|v| v != "0")
}

/// Gives the entry the detour tells an announced range to, before the title's function runs.
pub fn set_sink(sink: fn(u64, u64)) {
    SINK.store(sink as usize, Ordering::Release);
}

/// In place of `xmem_cache_writeback_range(address, len)`.
extern "system" fn written_back(address: u64, len: u64) -> u64 {
    let sink = SINK.load(Ordering::Acquire);
    if sink != 0 {
        // SAFETY: stored by `set_sink` from a `fn(u64, u64)`.
        let sink: fn(u64, u64) = unsafe { std::mem::transmute(sink) };
        sink(address, len);
    }
    // The fed heap's (`crate::heapfeed`, `LEONIDA_HEAP_FEED=1`; nothing without its sink).
    crate::heapfeed::written_back(address as usize, len as usize);
    // SAFETY: the function as it was, stored before the detour was written; two arguments.
    let original: extern "system" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(AS_WAS.load(Ordering::Acquire)) };
    original(address, len)
}

/// Places the detour for the image mapped at `base` whose original BLAKE3 is `hash`, when this switch or the fed
/// heap's (`crate::heapfeed`) asks and the build is 1.0.2.1. Returns whether it was placed.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked() && !crate::heapfeed::asked() {
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{HEAP_EVENTS_ENV}: not the 1.0.2.1 executable; the heap's write-backs are not heard");
        return false;
    }
    // SAFETY: the function's first bytes, in the image mapped at `base`.
    let Some(entry) = (unsafe { crate::detour::entry_bytes(base + RVA, &ENTRY) }) else {
        tracing::warn!("{HEAP_EVENTS_ENV}: xmem_cache_writeback_range at {:#x} is not the expected code; not placed", base + RVA);
        return false;
    };
    // SAFETY: as ours; the bytes are the ones whose hash matched, and `detour` compares them again before it writes.
    match unsafe { crate::detour::detour(base + RVA, &entry, &[], written_back as *const () as usize, &AS_WAS) } {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("{HEAP_EVENTS_ENV}: xmem_cache_writeback_range at {:#x} not placed: {e}", base + RVA);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn the_entry_is_one_whole_instruction_of_five_bytes() {
        assert_eq!(ENTRY.len, 5);
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        // SAFETY: the switch is off in tests or the hash is refused first; nothing is read or written.
        assert!(!unsafe { place(0x1000, &blake3::hash(b"another build")) });
    }

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    extern "system" fn original(address: u64, len: u64) -> u64 {
        HEARD.lock().unwrap().push(format!("original {address:x} {len:x}"));
        address + len - 1
    }

    #[test]
    fn the_range_is_told_before_the_function_runs_and_its_result_comes_back() {
        set_sink(|a, l| HEARD.lock().unwrap().push(format!("told {a:x} {l:x}")));
        AS_WAS.store(original as *const () as usize, Ordering::Release);
        HEARD.lock().unwrap().clear();
        assert_eq!(written_back(0x1000, 0x40), 0x103f);
        assert_eq!(*HEARD.lock().unwrap(), ["told 1000 40", "original 1000 40"]);
    }
}
