//! The engine's root shader resource view setters heard (`LEONIDA_ROOT_SIZES=1`, off by default): the address each
//! stores for the coming bind and the view's size go to the GPU layer (`leonida_gpu::rootsize`).
//!
//! Two functions of the 1.0.2.1 image are hooked, each by a detour that runs the function as it was first:
//! - `gctx_set_root_srv(context, address, size) -> size`, the graphics context's setter;
//! - `cctx_set_root_srv(context, address, size) -> size`, the compute context's.
//!
//! Each stores the address it will bind (moved to the GPU's window where the title does that) and the size, a dword,
//! in its context. The detour reads the address back from the context after the function returned, so the layer is
//! told exactly the address the bind will carry, whatever the function did to it.
//!
//! The loader does not know the GPU layer: the layer's entry is given with [`set_sink`] by the crate that knows both.
//! The build's hash and both entries' bytes are compared before anything is written; for any other build, or with
//! the switch off, nothing is placed and every root view is refreshed as before.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::detour::EntryHash;

/// `LEONIDA_ROOT_SIZES=1`: the setters are heard (the layer's switch is the same).
pub const ROOT_SIZES_ENV: &str = "LEONIDA_ROOT_SIZES";

/// A function of the build: its offset, its first whole instructions (displaced by the detour) known by their length
/// and hash, and the offsets in them of RIP-relative displacements.
struct Function {
    what: &'static str,
    rva: usize,
    entry: EntryHash,
    rip_relative: &'static [usize],
    /// Where in the recording context the function stores the address for the bind.
    address_at: usize,
}

/// `gctx_set_root_srv`.
const GRAPHICS: Function = Function {
    what: "gctx_set_root_srv",
    rva: 0x4F8_0240,
    entry: EntryHash { len: 7, hash: [0xb5, 0xf3, 0x50, 0x94, 0x4d, 0x52, 0x2a, 0x79, 0x31, 0xd9, 0x0c, 0xcf, 0x29, 0x58, 0x67, 0x93] },
    rip_relative: &[],
    address_at: 0xDA40,
};
/// `cctx_set_root_srv`: its first instruction has a RIP-relative displacement.
const COMPUTE: Function = Function {
    what: "cctx_set_root_srv",
    rva: 0x248_FF90,
    entry: EntryHash { len: 7, hash: [0xdf, 0x8a, 0xcb, 0xc1, 0x40, 0xf5, 0x33, 0x65, 0xfa, 0xc6, 0x58, 0xdd, 0x7f, 0x98, 0x39, 0x71] },
    rip_relative: &[3],
    address_at: 0xDAC0,
};

/// The layer's entry (`fn(compute, address, size)`), 0 until [`set_sink`].
static SINK: AtomicUsize = AtomicUsize::new(0);
/// The layer's "both hooks are in" entry (`fn()`), 0 until [`set_sink`].
static HOOKED: AtomicUsize = AtomicUsize::new(0);
/// Both detours are placed.
static PLACED: AtomicBool = AtomicBool::new(false);
/// The functions as they were: graphics, compute.
static AS_WAS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

/// Whether the switch asks for the hooks.
pub fn asked() -> bool {
    std::env::var_os(ROOT_SIZES_ENV).is_some_and(|v| v != "0")
}

/// Gives the entry the detours tell a stored view to (compute or graphics, the address as stored, the size), and
/// the one told once both detours are placed (at once if they already are).
pub fn set_sink(sink: fn(bool, u64, u64), hooked: fn()) {
    SINK.store(sink as usize, Ordering::Release);
    HOOKED.store(hooked as usize, Ordering::Release);
    if PLACED.load(Ordering::Acquire) {
        hooked();
    }
}

/// Both detours are placed: the layer is told, if its entry is given yet.
fn now_placed() {
    PLACED.store(true, Ordering::Release);
    let hooked = HOOKED.load(Ordering::Acquire);
    if hooked != 0 {
        // SAFETY: stored by `set_sink` from a `fn()`.
        let hooked: fn() = unsafe { std::mem::transmute(hooked) };
        hooked();
    }
}

/// Runs the setter as it was, then tells the sink what it stored.
///
/// # Safety
/// `context` is the title's recording context the setter was called with; the setter at `AS_WAS[kind]` is set.
unsafe fn heard(compute: bool, context: usize, address: u64, size: u64) -> u64 {
    let f = if compute { &COMPUTE } else { &GRAPHICS };
    // SAFETY: the function as it was, stored before the detour was written; three arguments.
    let original: extern "system" fn(usize, u64, u64) -> u64 =
        unsafe { std::mem::transmute(AS_WAS[usize::from(compute)].load(Ordering::Acquire)) };
    let result = original(context, address, size);
    let sink = SINK.load(Ordering::Acquire);
    if sink != 0 && context != 0 {
        // SAFETY: the context the title passed, alive for this call; the setter just wrote this field.
        let stored = unsafe { ((context + f.address_at) as *const u64).read_unaligned() };
        // SAFETY: stored by `set_sink` from a `fn(bool, u64, u64)`.
        let sink: fn(bool, u64, u64) = unsafe { std::mem::transmute(sink) };
        // The size is a dword.
        sink(compute, stored, u64::from(size as u32));
    }
    result
}

extern "system" fn graphics_set(context: usize, address: u64, size: u64) -> u64 {
    // SAFETY: the title's call of the graphics setter.
    unsafe { heard(false, context, address, size) }
}

extern "system" fn compute_set(context: usize, address: u64, size: u64) -> u64 {
    // SAFETY: the title's call of the compute setter.
    unsafe { heard(true, context, address, size) }
}

/// Places both detours for the image mapped at `base` whose original BLAKE3 is `hash`, when the switch asks and the
/// build is 1.0.2.1. Returns whether both were placed (the layer only uses sizes then).
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked() {
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{ROOT_SIZES_ENV}: not the 1.0.2.1 executable; root views are refreshed whole as before");
        return false;
    }
    let hooks = [
        (&GRAPHICS, graphics_set as *const () as usize, &AS_WAS[0]),
        (&COMPUTE, compute_set as *const () as usize, &AS_WAS[1]),
    ];
    // Both entries are compared (by hash) before anything is written: "nothing placed" is then true.
    let mut entries = Vec::with_capacity(hooks.len());
    for (f, ..) in &hooks {
        // SAFETY: the function's first bytes, in the image mapped at `base`.
        let Some(bytes) = (unsafe { crate::detour::entry_bytes(base + f.rva, &f.entry) }) else {
            tracing::warn!(
                what = f.what,
                rva = format_args!("{:#x}", f.rva),
                "{ROOT_SIZES_ENV}: the bytes are not the expected ones; nothing is hooked, root views are refreshed whole"
            );
            return false;
        };
        entries.push(bytes);
    }
    for ((f, hook, as_was), entry) in hooks.into_iter().zip(&entries) {
        // SAFETY: the table is for this image (its hash), mapped at `base`; the entry's bytes are compared by
        // `detour` before it writes; no title code runs yet.
        if let Err(e) = unsafe { crate::detour::detour(base + f.rva, entry, f.rip_relative, hook, as_was) } {
            tracing::warn!(
                what = f.what,
                rva = format_args!("{:#x}", f.rva),
                "{ROOT_SIZES_ENV}: hook not placed: {e}; root views are refreshed whole"
            );
            // The graphics detour placed alone still runs the setter as it was and tells the sink; the layer is
            // not told the hooks are in, so no bind looks for a size.
            return false;
        }
    }
    now_placed();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn the_entries_are_whole_displaced_prologues_with_their_displacements_inside() {
        for f in [&GRAPHICS, &COMPUTE] {
            assert!((5..=15).contains(&f.entry.len), "{}", f.what);
            assert!(f.rip_relative.iter().all(|&at| at + 4 <= f.entry.len), "{}", f.what);
        }
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        // SAFETY: the switch is off in tests or the hash is refused first; nothing is read or written.
        assert!(!unsafe { place(0x1000, &blake3::hash(b"another build")) });
    }

    static HEARD: Mutex<Vec<(bool, u64, u64)>> = Mutex::new(Vec::new());

    fn sink(compute: bool, address: u64, size: u64) {
        HEARD.lock().unwrap().push((compute, address, size));
    }

    /// Stands for a setter: stores `address` moved by a window offset at the context's field, returns the size.
    extern "system" fn setter(context: usize, address: u64, size: u64) -> u64 {
        // SAFETY: the test's context, a buffer large enough for both fields.
        unsafe {
            ((context + GRAPHICS.address_at) as *mut u64).write_unaligned(address + 0x100);
            ((context + COMPUTE.address_at) as *mut u64).write_unaligned(address + 0x200);
        }
        size
    }

    #[test]
    fn the_sink_hears_the_address_the_setter_stored_and_the_size_as_a_dword() {
        set_sink(sink, || {});
        for slot in &AS_WAS {
            slot.store(setter as *const () as usize, Ordering::Release);
        }
        let context = vec![0u8; 0x1_0000];
        let at = context.as_ptr() as usize;
        HEARD.lock().unwrap().clear();
        assert_eq!(graphics_set(at, 0x5000, 0x1_0000_0040), 0x1_0000_0040);
        assert_eq!(compute_set(at, 0x6000, 0x80), 0x80);
        assert_eq!(*HEARD.lock().unwrap(), [(false, 0x5100, 0x40), (true, 0x6200, 0x80)]);
    }
}
