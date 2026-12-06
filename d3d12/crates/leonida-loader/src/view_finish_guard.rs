// Portions copied from larp (https://github.com/gamingwithhomie/larp), commit 459db13, GPL-3.0-or-later, by its contributors; modified 2026-12-06 for Mandy.

//! The title's view finish job kept from turning for ever (`LEONIDA_VIEW_FINISH_GUARD=1`, off by default).
//!
//! The job looks up each object of a view's list in the frame's instance map with a probe that never stops at an
//! empty group: it goes on to the next group until it finds the key. One listed object the map does not hold
//! keeps the job (and with it the frame) turning: no frame begins, and the title's watchdog ends the process (or,
//! with the watchdog quieted, the game stays frozen). Seen in another port right after a story scene of the first
//! chapter: one frame, one view, 16 of 610 objects not in the map; the scene went on normally without them.
//! Whether the objects are missing because of that port's host or of the title is not known: this is a guard.
//!
//! A detour of the job asks the map for every listed object first, the way the job will, but stopping at an empty
//! group as the map's inserter does. When every object is held (the normal case) the job runs on the title's list
//! as it was; otherwise the job reads a list of ours without the missing entries (their objects are not drawn in
//! that view that frame), the title's list is put back when it returns, and each case is logged (the first 32,
//! then at powers of two). Cost: one hash probe per listed object per view.
//!
//! The heap feed's detour of the same job (`heapfeed.rs`, not on this branch) can run its job through
//! [`without_unheld`]; if both are placed, the second one placed finds the entry changed and refuses (logged).
//! Only offsets and short byte signatures of the build are here (asset policy).

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// `LEONIDA_VIEW_FINISH_GUARD=1`: listed objects the frame's instance map lacks are left out of the view finish
/// job's list for that frame.
pub const VIEW_FINISH_GUARD_ENV: &str = "LEONIDA_VIEW_FINISH_GUARD";

/// The view finish job, `fn(vis) -> u64`: `push r15; push r14; push r13`.
const VIEW_FINISH: usize = 0x3_1890;
const VIEW_FINISH_ENTRY: [u8; 6] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55];

/// Where the build keeps what the job reads (offsets in the image or in the title's structures).
struct Layout {
    /// The view's id (an i32) in `vis`.
    view_at: usize,
    /// The per-view lists: `list_stride` bytes apart, a u32 count at `count_at`, the entries' address at
    /// `entries_at`.
    lists: usize,
    list_stride: usize,
    count_at: usize,
    entries_at: usize,
    /// An entry's size, where it holds its object and its entity.
    entry: usize,
    entry_object_at: usize,
    entry_entity_at: usize,
    /// The job passes over an entity whose byte at `skip_at` has `skip_bit`.
    skip_at: usize,
    skip_bit: u8,
    /// The map: a u32 count of groups (a power of two), then the groups' address at `map + 8`. A group is
    /// `map_group` bytes: 16 control bytes (the hash's low 7 bits, 0x80 empty), then 16 slots of 8 bytes whose
    /// u32 key comes first.
    map: usize,
    map_group: usize,
    /// The object's pool index is the byte at `pool_at`; the pools' descriptors are eight bytes apart from
    /// `pools`, each with the pool's base at 0, its u32 stride at `pool_stride_at` and the address of its u32
    /// generations at `pool_generations_at`.
    pool_at: usize,
    pools: usize,
    pool_stride_at: usize,
    pool_generations_at: usize,
}

const LAYOUT: Layout = Layout {
    view_at: 0x184,
    lists: 0x856_3F08,
    list_stride: 16,
    count_at: 4,
    entries_at: 8,
    entry: 24,
    entry_object_at: 0,
    entry_entity_at: 8,
    skip_at: 0x33C,
    skip_bit: 4,
    map: 0x876_FC48,
    map_group: 0x90,
    pool_at: 0x30,
    pools: 0xABB_E7C0,
    pool_stride_at: 8,
    pool_generations_at: 0x28,
};

/// More entries than this in one view's list is not a list the title made: the guard steps aside.
const MOST_ENTRIES: usize = 1 << 16;
/// The key of an entry without an object.
const NO_OBJECT_KEY: u32 = 0x1FFFF;

/// The image's base, once placed.
static IMAGE: AtomicUsize = AtomicUsize::new(0);
/// The job as it was.
static AS_WAS: AtomicUsize = AtomicUsize::new(0);
/// How many entries were left out since the start.
static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

/// Whether the switch asks for the guard.
pub fn asked(switch: Option<&str>) -> bool {
    switch.is_some_and(|value| !value.trim().is_empty() && value.trim() != "0")
}

/// A field of a title structure.
///
/// # Safety
/// `address` is readable for a `T`.
unsafe fn load<T: Copy>(address: usize) -> T {
    // SAFETY: by the contract.
    unsafe { (address as *const T).read_unaligned() }
}

/// A title global other threads may store meanwhile (one aligned load).
///
/// # Safety
/// `address` is a global of the title's image, aligned for a `T`.
unsafe fn global<T: Copy>(address: usize) -> T {
    // SAFETY: by the contract.
    unsafe { (address as *const T).read_volatile() }
}

/// The map's hash of `key` (a 32-bit finalizer).
fn mix(key: u32) -> u32 {
    let mut h = key ^ key >> 16;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^ h >> 16
}

/// An object's key: its index in its pool (17 bits), the pool's index (5 bits) above it, and the index's
/// generation in the top ten bits.
fn key_of(index: u32, pool: u32, generation: u32) -> u32 {
    (index & 0x1FFFF) | (pool & 0x1F) << 17 | (generation << 5) & 0xFFC0_0000
}

/// The key of `object` as the job forms it with the pool index `pool`; `None` when the pool has no descriptor
/// (the job would fault there, it does not turn).
///
/// # Safety
/// `object` is 0 or an object a view's list names, in the image at `image`.
unsafe fn instance_key(image: usize, object: usize, pool: usize) -> Option<u32> {
    if object == 0 {
        return Some(NO_OBJECT_KEY);
    }
    let l = &LAYOUT;
    // SAFETY: by the contract: the pools' table is the title's, a descriptor's fields read only when it is not 0.
    unsafe {
        let descriptor: usize = global(image + l.pools + size_of::<u64>() * (pool & 0x1F));
        if descriptor == 0 {
            return None;
        }
        let base: usize = load(descriptor);
        let stride = load::<u32>(descriptor + l.pool_stride_at) as usize;
        let generations: usize = load(descriptor + l.pool_generations_at);
        if stride == 0 || generations == 0 || object < base {
            return None;
        }
        let index = ((object - base) / stride) as u32 & 0x1FFFF;
        let generation: u32 = load(generations + size_of::<u32>() * index as usize);
        Some(key_of(index, pool as u32, generation))
    }
}

/// Whether the map whose `groups_n` groups of `group` bytes start at `groups` holds `key`, probed as its inserter
/// probes it: a group with an empty control byte ends the search, and no group is visited twice.
///
/// # Safety
/// `groups` is 0 or `groups_n * group` readable bytes.
unsafe fn holds(groups: usize, groups_n: u32, group: usize, key: u32) -> bool {
    if groups_n == 0 || groups == 0 || !groups_n.is_power_of_two() {
        return false;
    }
    let h = mix(key);
    let tag = (h & 0x7F) as u8;
    let mut at_group = (h >> 7) & (groups_n - 1);
    for _ in 0..groups_n {
        let at = groups + group * at_group as usize;
        let mut empty = false;
        for i in 0..16 {
            // SAFETY: inside the group, by the contract.
            let control: u8 = unsafe { load(at + i) };
            // SAFETY: as above.
            if control == tag && unsafe { load::<u32>(at + 16 + 8 * i) } == key {
                return true;
            }
            empty |= control == 0x80;
        }
        if empty {
            return false;
        }
        at_group = (at_group + 1) & (groups_n - 1);
    }
    false
}

/// [`holds`] for the frame's map in the image at `image`.
///
/// # Safety
/// The map's globals are the title's, in the image at `image`.
unsafe fn map_holds(image: usize, key: u32) -> bool {
    // SAFETY: the map's count and groups' address, as the title keeps them.
    unsafe {
        let groups_n = global::<u32>(image + LAYOUT.map);
        let groups: usize = global(image + LAYOUT.map + size_of::<u64>());
        holds(groups, groups_n, LAYOUT.map_group, key)
    }
}

/// Runs the job `original` for `vis`, without the entries of its view's list whose object the frame's instance
/// map does not hold (see the module). With the guard not placed it is `original(vis)`.
///
/// # Safety
/// `vis` is the view the title passed to its finish job, at the job's entry, and `original` is the job.
pub unsafe fn without_unheld(vis: usize, original: extern "system" fn(usize) -> u64) -> u64 {
    let image = IMAGE.load(Ordering::Acquire);
    if image == 0 || vis == 0 {
        return original(vis);
    }
    let l = &LAYOUT;
    // SAFETY: the view the title passed and its list, which only its job reads while it runs; each entry, object
    // and entity as the job reads them; the list's globals written back before the return.
    unsafe {
        let view = load::<i32>(vis + l.view_at);
        if view < 0 {
            return original(vis);
        }
        let list = image + l.lists + l.list_stride * view as usize;
        let count = global::<u32>(list + l.count_at) as usize;
        let entries: usize = global(list + l.entries_at);
        if entries == 0 || count == 0 || count > MOST_ENTRIES {
            return original(vis);
        }
        let unheld = |i: usize| -> Option<(usize, u32, usize)> {
            let entry = entries + l.entry * i;
            let entity: usize = load(entry + l.entry_entity_at);
            if entity != 0 && load::<u8>(entity + l.skip_at) & l.skip_bit != 0 {
                return None;
            }
            let object: usize = load(entry + l.entry_object_at);
            let pool = if object == 0 {
                0
            } else {
                load::<u8>(object + l.pool_at) as usize
            };
            let key = instance_key(image, object, pool)?;
            (!map_holds(image, key)).then_some((object, key, pool))
        };
        let Some(first) = (0..count).find(|&i| unheld(i).is_some()) else {
            return original(vis);
        };
        // Eight-byte words, as aligned as the title's entries.
        let words = l.entry / size_of::<u64>();
        let mut kept: Vec<u64> = Vec::with_capacity(count * words);
        let mut left = 0;
        for i in 0..count {
            let entry = entries + l.entry * i;
            if i >= first
                && let Some((object, key, pool)) = unheld(i)
            {
                left += 1;
                let n = LEFT_OUT.fetch_add(1, Ordering::Relaxed) + 1;
                if n <= 32 || n.is_power_of_two() {
                    tracing::warn!(
                        "view finish: the frame's instance map lacks the object of entry {i} of view {view}'s \
                         {count} (object {object:#x}, pool {pool}, key {key:#010x}); left out this frame so the \
                         job does not turn for ever (case {n})"
                    );
                }
                continue;
            }
            kept.extend_from_slice(std::slice::from_raw_parts(entry as *const u64, words));
        }
        let entries_at = (list + l.entries_at) as *mut usize;
        let count_at = (list + l.count_at) as *mut u32;
        entries_at.write_volatile(kept.as_ptr() as usize);
        count_at.write_volatile((count - left) as u32);
        let result = original(vis);
        entries_at.write_volatile(entries);
        count_at.write_volatile(count as u32);
        result
    }
}

/// In place of the view finish job.
extern "system" fn view_finished(vis: usize) -> u64 {
    // SAFETY: the job as it was, stored before the detour was written.
    let original: extern "system" fn(usize) -> u64 =
        unsafe { std::mem::transmute(AS_WAS.load(Ordering::Acquire)) };
    // SAFETY: the view the title passed, at the entry of its job.
    unsafe { without_unheld(vis, original) }
}

/// Places the guard in the image mapped at `base` whose original BLAKE3 is `hash`, when the switch asks and the
/// build is 1.0.2.1. Returns whether it was placed.
///
/// # Safety
/// `base` is the mapped title executable whose original BLAKE3 is `hash`, and no title code runs yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked(std::env::var(VIEW_FINISH_GUARD_ENV).ok().as_deref())
        || !crate::hooks::is_build_1_0_2_1(hash)
    {
        return false;
    }
    // The title's graphics heap fed by its own statements (`LEONIDA_EVENT_MEMORY`) detours the same job: the
    // two exclude each other, and the guard gives way.
    if crate::heap_events::asked() {
        tracing::warn!(
            "{VIEW_FINISH_GUARD_ENV}: not placed, {} is on and detours the same job; the two exclude each other",
            crate::heap_events::EVENT_MEMORY_ENV
        );
        return false;
    }
    IMAGE.store(base, Ordering::Release);
    // SAFETY: the entry's bytes are compared before the write; no title code runs yet.
    match unsafe {
        crate::detour::detour(
            base + VIEW_FINISH,
            &VIEW_FINISH_ENTRY,
            &[],
            view_finished as *const () as usize,
            &AS_WAS,
        )
    } {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("{VIEW_FINISH_GUARD_ENV}: the view finish job not placed: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_unless_asked() {
        assert!(!asked(None));
        assert!(!asked(Some("0")));
        assert!(!asked(Some("")));
        assert!(asked(Some("1")));
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        let other = blake3::hash(b"another build");
        // SAFETY: nothing is read or written: off, or the hash is refused, first.
        assert!(!unsafe { place(0x1000, &other) });
    }

    #[test]
    fn the_entry_is_short() {
        assert!((5..=16).contains(&VIEW_FINISH_ENTRY.len()));
    }

    #[test]
    fn a_key_packs_index_pool_and_generation() {
        assert_eq!(key_of(5, 1, 0), 5 | 1 << 17);
        assert_eq!(key_of(0x3_FFFF, 0x3F, 0), 0x1FFFF | 0x1F << 17);
        assert_eq!(key_of(0, 0, 1 << 17), 1 << 22);
    }

    const GROUP: usize = 0x90;

    /// A map of `n` groups, every control byte `fill`.
    fn map(n: usize, fill: u8) -> Vec<u8> {
        let mut m = vec![0u8; n * GROUP];
        for g in 0..n {
            m[g * GROUP..g * GROUP + 16].fill(fill);
        }
        m
    }

    /// Puts `key` in the first slot of the group its hash names (or the next ones, as the inserter does).
    fn insert(m: &mut [u8], n: u32, key: u32) {
        let h = mix(key);
        let mut g = ((h >> 7) & (n - 1)) as usize;
        loop {
            let at = g * GROUP;
            if let Some(i) = (0..16).find(|&i| m[at + i] == 0x80) {
                m[at + i] = (h & 0x7F) as u8;
                m[at + 16 + 8 * i..at + 20 + 8 * i].copy_from_slice(&key.to_le_bytes());
                return;
            }
            g = (g + 1) & (n as usize - 1);
        }
    }

    #[test]
    fn a_held_key_is_found_and_a_missing_one_is_not() {
        let mut m = map(4, 0x80);
        insert(&mut m, 4, 0x1234);
        // SAFETY: our buffer of 4 groups.
        assert!(unsafe { holds(m.as_ptr() as usize, 4, GROUP, 0x1234) });
        // SAFETY: as above.
        assert!(!unsafe { holds(m.as_ptr() as usize, 4, GROUP, 0x4321) });
    }

    /// A map without an empty slot: the title's probe would turn for ever, ours visits each group once.
    #[test]
    fn a_full_map_ends_the_probe() {
        let m = map(8, 0x01);
        // SAFETY: our buffer of 8 groups.
        assert!(!unsafe { holds(m.as_ptr() as usize, 8, GROUP, 0xDEAD) });
    }

    #[test]
    fn a_map_that_is_not_a_power_of_two_holds_nothing() {
        let m = map(3, 0x80);
        // SAFETY: nothing is read.
        assert!(!unsafe { holds(m.as_ptr() as usize, 3, GROUP, 1) });
        // SAFETY: nothing is read.
        assert!(!unsafe { holds(0, 4, GROUP, 1) });
    }

    #[test]
    fn without_the_guard_placed_the_job_runs_as_it_was() {
        extern "system" fn job(vis: usize) -> u64 {
            vis as u64 + 1
        }
        // SAFETY: the guard is not placed in tests (no image), so `vis` is not read.
        assert_eq!(unsafe { without_unheld(41, job) }, 42);
    }
}
