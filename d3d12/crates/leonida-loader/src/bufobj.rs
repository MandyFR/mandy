//! The title's buffer object events heard (`LEONIDA_BUFOBJ_FINALS=1`, off by default): creations, write locks,
//! unlocks and releases of buffer objects, told to the GPU layer (`leonida_gpu::bufobj`), which makes a buffer the
//! CPU writes only between a lock and its unlock a final range between two unlocks.
//!
//! Four functions of the 1.0.2.1 image are hooked, each by a detour that runs the function as it was:
//! - `gbuf_create_resource(buffer, init) -> bool`: after it, a buffer whose memory it allocated is told created,
//!   with whether `init` carried initial data;
//! - `tex_lock(lock) -> bool`: after it, a lock that succeeded is told opened (the title writes after the return);
//! - `tex_unlock(lock)`: before it (it may clear the lock), the lock is told closing;
//! - `gbuf_release_parts(parts)`: before it, memory a buffer owned is told going back.
//!
//! What is read of the title's records (1.0.2.1): a buffer object has its element count at +8 (dword), its stride
//! in the low 12 bits of the word at +0xC, its bind flags at +0xE (word), its memory flags at +0x10 (word: the CPU
//! kind in bits 0-1, bit 2 for memory the creation allocated, `& 0x1F80 == 0x980` for a texture) and its memory at
//! +0x18. A lock has its pointer at +0, its size at +0x18 (dword), its resource at +0x30 and its mode at +0x3C (1
//! read, 2 write, 3 read-write, 4 discard, 5 no-overwrite). A release's parts have the CPU kind at +0x10 (byte) and
//! the memory at +0x18. An `init` record has its source at +0 and, when the caller gives the memory, that at +0x10.
//!
//! The loader does not know the GPU layer: its entries are given with [`set_sink`]. The build's hash and all four
//! entries' bytes are compared before anything is written; for any other build, or with the switch off, nothing is
//! placed and no buffer object is final.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::detour::EntryHash;

/// `LEONIDA_BUFOBJ_FINALS=1`: buffer objects written between a lock and its unlock are final between unlocks.
pub const BUFOBJ_FINALS_ENV: &str = "LEONIDA_BUFOBJ_FINALS";

/// A buffer object as the title holds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buffer {
    pub memory: usize,
    /// count x stride.
    pub len: usize,
    pub bind: u16,
    pub mem_flags: u16,
}

/// A lock as the title holds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lock {
    pub ptr: usize,
    pub size: usize,
    pub mode: u8,
    /// `None` for a null resource.
    pub buffer: Option<Buffer>,
}

/// What the layer does with the events.
#[derive(Clone, Copy)]
pub struct Sink {
    /// A creation allocated the buffer's memory; `true` with initial data copied in.
    pub created: fn(Buffer, bool),
    /// A lock succeeded; the title may write through it from now on.
    pub locked: fn(Lock),
    /// A lock is being closed.
    pub unlocking: fn(Lock),
    /// Memory a buffer owned goes back (memory, CPU kind).
    pub released: fn(usize, u8),
}

static SINK: OnceLock<Sink> = OnceLock::new();

/// A function of the build: its offset and its first whole instructions (displaced by the detour, none
/// RIP-relative), known by their length and hash.
struct Function {
    what: &'static str,
    rva: usize,
    entry: EntryHash,
}

const CREATE: Function = Function { what: "gbuf_create_resource", rva: 0x6_DC20, entry: EntryHash { len: 5, hash: [0xd3, 0x05, 0x49, 0x88, 0x05, 0x78, 0x27, 0x11, 0x27, 0x89, 0x26, 0x2b, 0x7a, 0x10, 0xbc, 0x61] } };
const LOCK: Function = Function { what: "tex_lock", rva: 0x512_1690, entry: EntryHash { len: 6, hash: [0x3d, 0x55, 0xbb, 0xea, 0xa9, 0x1b, 0x99, 0xfa, 0x1f, 0x77, 0xdc, 0x37, 0x60, 0xe1, 0x63, 0x41] } };
const UNLOCK: Function = Function { what: "tex_unlock", rva: 0x4E8_ABE0, entry: EntryHash { len: 7, hash: [0xe3, 0xa9, 0x1d, 0x0e, 0xd5, 0x4a, 0x32, 0x13, 0x7e, 0x52, 0xc2, 0xd5, 0xae, 0xa7, 0xe1, 0x0d] } };
const RELEASE: Function = Function { what: "gbuf_release_parts", rva: 0x4FA_FE10, entry: EntryHash { len: 5, hash: [0x68, 0x8a, 0x42, 0x27, 0x07, 0x09, 0x69, 0x42, 0x4c, 0x75, 0xf0, 0xa2, 0x55, 0x32, 0xa4, 0x98] } };

/// The functions as they were: create, lock, unlock, release.
static AS_WAS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

/// Whether the switch asks for the hooks.
pub fn asked() -> bool {
    std::env::var_os(BUFOBJ_FINALS_ENV).is_some_and(|v| v != "0")
}

/// Sets what the layer does with the events (once). Events before it are not heard: nothing is final for them.
pub fn set_sink(sink: Sink) {
    let _ = SINK.set(sink);
}

/// # Safety
/// `at` is readable for `T`.
unsafe fn get<T: Copy>(at: usize) -> T {
    // SAFETY: by the contract.
    unsafe { (at as *const T).read_unaligned() }
}

/// The buffer object at `at`.
///
/// # Safety
/// `at` is a live buffer object of the title's (its first 0x20 bytes readable).
unsafe fn buffer_at(at: usize) -> Buffer {
    // SAFETY: by the contract.
    unsafe {
        let count = get::<u32>(at + 8) as usize;
        let stride = usize::from(get::<u16>(at + 0xC) & 0xFFF);
        Buffer { memory: get::<u64>(at + 0x18) as usize, len: count * stride, bind: get(at + 0xE), mem_flags: get(at + 0x10) }
    }
}

/// The lock at `at`.
///
/// # Safety
/// `at` is a lock the title passed, its first 0x40 bytes readable; its resource, if not null, is alive.
unsafe fn lock_at(at: usize) -> Lock {
    // SAFETY: by the contract.
    unsafe {
        let resource = get::<u64>(at + 0x30) as usize;
        Lock {
            ptr: get::<u64>(at) as usize,
            size: get::<u32>(at + 0x18) as usize,
            mode: get(at + 0x3C),
            buffer: (resource != 0).then(|| buffer_at(resource)),
        }
    }
}

/// The function as it was, as `F`.
///
/// # Safety
/// `F` is the function's own type; [`AS_WAS`]`[i]` was set before the detour was written.
unsafe fn as_was<F: Copy>(i: usize) -> F {
    let at = AS_WAS[i].load(Ordering::Acquire);
    // SAFETY: by the contract (a function pointer is a word).
    unsafe { std::mem::transmute_copy(&at) }
}

/// Whether a creation with `init` allocates the buffer's memory, and whether it copies initial data in.
///
/// # Safety
/// `init` is null or the title's init record, its first 0x18 bytes readable.
unsafe fn creation_of(init: usize) -> (bool, bool) {
    if init == 0 {
        return (true, false);
    }
    // SAFETY: by the contract.
    unsafe { (get::<u64>(init + 0x10) == 0, get::<u64>(init) != 0) }
}

extern "system" fn create(buffer: usize, init: usize) -> u64 {
    // SAFETY: the function's own type.
    let original: extern "system" fn(usize, usize) -> u64 = unsafe { as_was(0) };
    // SAFETY: the record the title passed, alive for this call.
    let (allocates, data) = unsafe { creation_of(init) };
    let result = original(buffer, init);
    if result & 0xff != 0
        && allocates
        && buffer != 0
        && let Some(sink) = SINK.get()
    {
        // SAFETY: the buffer the title passed, alive for this call, just made.
        (sink.created)(unsafe { buffer_at(buffer) }, data);
    }
    result
}

extern "system" fn lock(lock: usize) -> u64 {
    // SAFETY: the function's own type.
    let original: extern "system" fn(usize) -> u64 = unsafe { as_was(1) };
    let result = original(lock);
    if result & 0xff != 0
        && lock != 0
        && let Some(sink) = SINK.get()
    {
        // SAFETY: the lock the title passed, alive for this call.
        (sink.locked)(unsafe { lock_at(lock) });
    }
    result
}

extern "system" fn unlock(lock: usize) -> u64 {
    // SAFETY: the function's own type.
    let original: extern "system" fn(usize) -> u64 = unsafe { as_was(2) };
    if lock != 0
        && let Some(sink) = SINK.get()
    {
        // SAFETY: the lock the title passed, alive for this call.
        (sink.unlocking)(unsafe { lock_at(lock) });
    }
    original(lock)
}

extern "system" fn release(parts: usize) -> u64 {
    // SAFETY: the function's own type.
    let original: extern "system" fn(usize) -> u64 = unsafe { as_was(3) };
    if parts != 0
        && let Some(sink) = SINK.get()
    {
        // SAFETY: the record the title passed, alive for this call.
        let (memory, kind) = unsafe { (get::<u64>(parts + 0x18) as usize, get::<u8>(parts + 0x10)) };
        if memory != 0 {
            (sink.released)(memory, kind);
        }
    }
    original(parts)
}

/// Places the four detours for the image mapped at `base` whose original BLAKE3 is `hash`, when the switch asks and
/// the build is 1.0.2.1. Returns whether all four were placed. The release and the lock go first: a creation or an
/// unlock heard without them would leave memory final after it went back or while the title writes it.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked() {
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{BUFOBJ_FINALS_ENV}: not the 1.0.2.1 executable; no buffer object is final");
        return false;
    }
    let hooks: [(&Function, usize, usize); 4] = [
        (&RELEASE, release as *const () as usize, 3),
        (&LOCK, lock as *const () as usize, 1),
        (&UNLOCK, unlock as *const () as usize, 2),
        (&CREATE, create as *const () as usize, 0),
    ];
    let mut entries = Vec::with_capacity(hooks.len());
    for (f, ..) in &hooks {
        // SAFETY: the function's first bytes, in the image mapped at `base`.
        let Some(bytes) = (unsafe { crate::detour::entry_bytes(base + f.rva, &f.entry) }) else {
            tracing::warn!(
                what = f.what,
                rva = format_args!("{:#x}", f.rva),
                "{BUFOBJ_FINALS_ENV}: the bytes are not the expected ones; nothing is hooked, no buffer object is final"
            );
            return false;
        };
        entries.push(bytes);
    }
    for ((f, hook, i), entry) in hooks.into_iter().zip(&entries) {
        // SAFETY: the table is for this image (its hash), mapped at `base`; the entry's bytes are compared by
        // `detour` before it writes; no title code runs yet.
        if let Err(e) = unsafe { crate::detour::detour(base + f.rva, entry, &[], hook, &AS_WAS[i]) } {
            tracing::warn!(
                what = f.what,
                rva = format_args!("{:#x}", f.rva),
                "{BUFOBJ_FINALS_ENV}: hook not placed: {e}; no buffer object is made final"
            );
            // What is placed runs the title's function as it was. Without the creation and the unlock nothing is
            // ever made final; with them and without this one, see the order above.
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn the_entries_are_whole_prologues_of_five_bytes_or_more() {
        for f in [&CREATE, &LOCK, &UNLOCK, &RELEASE] {
            assert!((5..=15).contains(&f.entry.len), "{}", f.what);
        }
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        // SAFETY: the switch is off in tests or the hash is refused first; nothing is read or written.
        assert!(!unsafe { place(0x1000, &blake3::hash(b"another build")) });
    }

    /// A buffer object's bytes, laid out as the title's.
    fn buffer_bytes(memory: u64, count: u32, stride: u16, bind: u16, mem_flags: u16) -> [u8; 0x20] {
        let mut b = [0u8; 0x20];
        b[8..12].copy_from_slice(&count.to_le_bytes());
        b[0xC..0xE].copy_from_slice(&(stride | 0x7000).to_le_bytes()); // high bits are not the stride
        b[0xE..0x10].copy_from_slice(&bind.to_le_bytes());
        b[0x10..0x12].copy_from_slice(&mem_flags.to_le_bytes());
        b[0x18..0x20].copy_from_slice(&memory.to_le_bytes());
        b
    }

    #[test]
    fn a_buffer_and_a_lock_are_read_at_their_offsets() {
        let buffer = buffer_bytes(0xA000, 10, 16, 0x8, 0x5);
        // SAFETY: a buffer of the test's.
        let b = unsafe { buffer_at(buffer.as_ptr() as usize) };
        assert_eq!(b, Buffer { memory: 0xA000, len: 160, bind: 0x8, mem_flags: 0x5 });
        let mut lock = [0u8; 0x40];
        lock[0..8].copy_from_slice(&0xA010u64.to_le_bytes());
        lock[0x18..0x1C].copy_from_slice(&0x40u32.to_le_bytes());
        lock[0x30..0x38].copy_from_slice(&(buffer.as_ptr() as u64).to_le_bytes());
        lock[0x3C] = 2;
        // SAFETY: a lock of the test's, its resource alive.
        let l = unsafe { lock_at(lock.as_ptr() as usize) };
        assert_eq!(l, Lock { ptr: 0xA010, size: 0x40, mode: 2, buffer: Some(b) });
        lock[0x30..0x38].fill(0);
        // SAFETY: as above, no resource.
        assert_eq!(unsafe { lock_at(lock.as_ptr() as usize) }.buffer, None);
    }

    #[test]
    fn a_creation_allocates_without_given_memory_and_has_data_with_a_source() {
        // SAFETY: null or records of the test's.
        unsafe {
            assert_eq!(creation_of(0), (true, false));
            let mut init = [0u8; 0x18];
            assert_eq!(creation_of(init.as_ptr() as usize), (true, false));
            init[0..8].copy_from_slice(&0x5000u64.to_le_bytes());
            assert_eq!(creation_of(init.as_ptr() as usize), (true, true));
            init[0x10..0x18].copy_from_slice(&0x9000u64.to_le_bytes());
            assert_eq!(creation_of(init.as_ptr() as usize), (false, true));
        }
    }

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    extern "system" fn ok_one(_a: usize) -> u64 {
        HEARD.lock().unwrap().push("original".into());
        1
    }

    /// The lock is told after a successful lock and before the unlock, as the detours run without a title.
    #[test]
    fn the_lock_is_told_after_it_succeeds_and_the_unlock_before_it_runs() {
        set_sink(Sink {
            created: |_, _| HEARD.lock().unwrap().push("created".into()),
            locked: |l| HEARD.lock().unwrap().push(format!("locked {}", l.mode)),
            unlocking: |l| HEARD.lock().unwrap().push(format!("unlocking {}", l.mode)),
            released: |m, _| HEARD.lock().unwrap().push(format!("released {m:x}")),
        });
        for i in [1, 2, 3] {
            AS_WAS[i].store(ok_one as *const () as usize, Ordering::Release);
        }
        let mut l = [0u8; 0x40];
        l[0x3C] = 2;
        let mut parts = [0u8; 0x20];
        parts[0x18..0x20].copy_from_slice(&0xB000u64.to_le_bytes());
        HEARD.lock().unwrap().clear();
        assert_eq!(lock(l.as_ptr() as usize), 1);
        assert_eq!(unlock(l.as_ptr() as usize), 1);
        assert_eq!(release(parts.as_ptr() as usize), 1);
        assert_eq!(
            *HEARD.lock().unwrap(),
            ["original", "locked 2", "unlocking 2", "original", "released b000", "original"]
        );
    }
}
