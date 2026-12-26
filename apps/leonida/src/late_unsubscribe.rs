//! A subscriber that leaves a registry while it is being destroyed (`leonida_game::hooks::Unsubscribe`,
//! `LEONIDA_LATE_UNSUBSCRIBE`).
//!
//! An entry of one of the title's registries of subscribers names its registry. To leave, the title reads that name,
//! then takes the lock of the entry's list and walks the registry's arrays of records. The registry's destructor takes
//! every entry out under the same lock, clears the name in each, and frees the arrays after it, without the lock. An
//! entry that leaves on another thread can read the name before the destructor clears it and get the lock after: it
//! then walks arrays that are gone, and the title dies with `0xc0000005`. The race is in the title's own
//! code; how often it is met depends on the machine.
//!
//! Both unsubscribes are the layer's here: what the title's do, in the same order, with one more test under the lock:
//! an entry that no longer names the registry has been taken out already, and nothing is walked for it. While the
//! entry does name it, the destructor has not had its turn under the lock, so the arrays are whole.
//!
//! On by default: it only replaces a crash. `LEONIDA_LATE_UNSUBSCRIBE=0` (or `off`) leaves the title's code. Nothing
//! is placed unless the code the table names is there, whole.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use leonida_game::hooks::Unsubscribe;

/// Unsubscribes that came after the registry's destructor.
static LATE: AtomicU64 = AtomicU64::new(0);

/// The two lists' offsets, those of the build there is a table for.
const LISTS: [Unsubscribe; 2] = leonida_game::hooks::UNSUBSCRIBES;

/// Offsets in an entry: the next of its list, its registry, its key.
const REGISTRY_AT: usize = 8;
const ENTRY_KEY_AT: usize = 0x10;

/// Takes `entry` out of `registry`'s list `l`, its key out of the arrays, and clears its first two words; whether it
/// was still in it.
///
/// # Safety
/// `registry` is a registry of the title's whose list `l` is laid out as the table says, and `entry` an entry that
/// was in it, both as the title passes them.
unsafe fn leave(registry: *mut u8, entry: *mut u8, l: &Unsubscribe) -> bool {
    // SAFETY: the registry's lock word, which the title takes with the same atomic exchange.
    let lock = unsafe { AtomicU32::from_ptr(registry.add(l.lock_at).cast()) };
    while lock.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire) == Err(1) {
        while lock.load(Ordering::Relaxed) == 1 {
            std::hint::spin_loop();
        }
    }
    // SAFETY: under the lock, an entry that names the registry is in its list, whose links and arrays are whole; the
    // offsets are the table's.
    let there = unsafe { entry.add(REGISTRY_AT).cast::<*mut u8>().read() == registry };
    if there {
        // SAFETY: as above.
        unsafe { take_out(registry, entry, l) };
    }
    lock.store(0, Ordering::Release);
    there
}

/// The walk of [`leave`], as the title's.
///
/// # Safety
/// As [`leave`], under the list's lock, with `entry` still in the list.
unsafe fn take_out(registry: *mut u8, entry: *mut u8, l: &Unsubscribe) {
    let word = |at: usize| registry.wrapping_add(at).cast::<u32>();
    // SAFETY: by the contract.
    unsafe {
        let mut link = registry.add(l.first_at).cast::<*mut u8>();
        while !(*link).is_null() {
            if *link == entry {
                *link = entry.cast::<*mut u8>().read();
                break;
            }
            link = (*link).cast();
        }
        let key = entry.add(ENTRY_KEY_AT).cast::<u32>().read();
        let records = registry.add(l.records_at).cast::<*mut u8>().read();
        let (mut count, mut i) = (word(l.records_count_at).read() as usize, 0);
        while i < count {
            let record = records.add(i * Unsubscribe::RECORD);
            if record.add(Unsubscribe::KEY_AT).cast::<u32>().read() != key {
                i += 1;
                continue;
            }
            count -= 1;
            if i != count {
                std::ptr::copy_nonoverlapping(records.add(count * Unsubscribe::RECORD), record, Unsubscribe::RECORD);
            }
            word(l.records_count_at).write(count as u32);
        }
        let marked = registry.add(l.marked_at).cast::<*mut u8>().read();
        for i in 0..word(l.marked_count_at).read() as usize {
            let at = marked.add(i * l.marked_size + l.marked_key_at).cast::<u32>();
            if at.read() == key {
                at.write(u32::MAX);
            }
        }
        entry.cast::<[u64; 2]>().write([0; 2]);
    }
}

/// In place of the title's unsubscribe from list `LIST`.
///
/// # Safety
/// Called by the title only, with the arguments of the function it stands for.
unsafe extern "system" fn unsubscribe<const LIST: usize>(registry: *mut u8, entry: *mut u8) {
    // SAFETY: by the contract.
    if unsafe { leave(registry, entry, &LISTS[LIST]) } {
        return;
    }
    let n = LATE.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::warn!(
            "late unsubscribe: a subscriber left a registry that was being destroyed, which the title dies of at times; \
             {n} so far (LEONIDA_LATE_UNSUBSCRIBE)"
        );
    }
}

/// Puts both in place in the image at `base` if there is a table for its build and the switch has not turned it off.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_LATE_UNSUBSCRIBE") {
        tracing::info!("late unsubscribe: off (LEONIDA_LATE_UNSUBSCRIBE)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.unsubscribes) else {
        return;
    };
    let hooks = [unsubscribe::<0> as *const () as usize, unsubscribe::<1> as *const () as usize];
    // SAFETY: mapped code of this image (the table is for its hash), read before anything is written.
    if table.iter().any(|l| unsafe { l.whole.read(base + l.function.rva) }.is_none()) {
        tracing::warn!("late unsubscribe: the title's code is not the one the table names; left as it is");
        return;
    }
    for (l, hook) in table.iter().zip(hooks) {
        // SAFETY: the start of a function of this exact image (compared whole) whose entry is two whole instructions;
        // the hook has its signature and does all it did; no title code runs yet.
        match unsafe { leonida_loader::replace(base + l.function.rva, &l.function.entry, hook) } {
            Ok(()) => tracing::info!(
                site = format_args!("{:#x}", l.function.rva),
                "hook: a subscriber that leaves a registry being destroyed walks nothing (LEONIDA_LATE_UNSUBSCRIBE)"
            ),
            Err(e) => tracing::warn!("late unsubscribe: title+{:#x} left as it is: {e}", l.function.rva),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A registry and its entries, laid out as list `l`'s.
    struct Made {
        registry: Vec<u64>,
        entries: Vec<[u64; 3]>,
        records: Vec<u8>,
        marked: Vec<u8>,
    }

    /// `keys` entries in the list, in order, with keys from 1 on; a record for each of `records` and `marked`, its key.
    fn made(l: &Unsubscribe, keys: u32, records: &[u32], marked: &[u32]) -> Box<Made> {
        let array = |keys: &[u32], size: usize, key_at: usize| {
            let mut bytes = vec![0u8; keys.len() * size];
            for (i, (key, record)) in keys.iter().zip(bytes.chunks_mut(size)).enumerate() {
                record.fill(0x10 + i as u8);
                record[key_at..key_at + 4].copy_from_slice(&key.to_le_bytes());
            }
            bytes
        };
        let mut m = Box::new(Made {
            registry: vec![0; 0x20],
            entries: (1..=u64::from(keys)).map(|key| [0, 0, key]).collect(),
            records: array(records, Unsubscribe::RECORD, Unsubscribe::KEY_AT),
            marked: array(marked, l.marked_size, l.marked_key_at),
        });
        let registry = m.registry.as_mut_ptr() as u64;
        let at: Vec<u64> = m.entries.iter_mut().map(|e| e.as_mut_ptr() as u64).collect();
        for (i, e) in m.entries.iter_mut().enumerate() {
            e[0] = at.get(i + 1).copied().unwrap_or(0);
            e[1] = registry;
        }
        let (first, a, b) = (at[0], m.records.as_ptr() as u64, m.marked.as_ptr() as u64);
        m.registry[l.first_at / 8] = first;
        m.registry[l.records_at / 8] = a;
        m.registry[l.marked_at / 8] = b;
        m.put(l.records_count_at, records.len() as u32);
        m.put(l.marked_count_at, marked.len() as u32);
        m
    }

    impl Made {
        fn put(&mut self, at: usize, value: u32) {
            // SAFETY: a dword of the registry.
            unsafe { self.registry.as_mut_ptr().cast::<u32>().add(at / 4).write(value) };
        }

        fn get(&self, at: usize) -> u32 {
            // SAFETY: as above.
            unsafe { self.registry.as_ptr().cast::<u32>().add(at / 4).read() }
        }

        fn leave(&mut self, entry: usize, l: &Unsubscribe) -> bool {
            let (registry, entry) = (self.registry.as_mut_ptr().cast(), self.entries[entry].as_mut_ptr().cast());
            // SAFETY: a registry and an entry made above.
            unsafe { leave(registry, entry, l) }
        }

        /// The keys of the entries in the list, in order.
        fn listed(&self, l: &Unsubscribe) -> Vec<u64> {
            let mut at = self.registry[l.first_at / 8];
            let mut keys = Vec::new();
            while at != 0 {
                let e = self.entries.iter().find(|e| e.as_ptr() as u64 == at).expect("an entry of ours");
                keys.push(e[2]);
                at = e[0];
            }
            keys
        }
    }

    fn keys_of(bytes: &[u8], count: usize, size: usize, key_at: usize) -> Vec<u32> {
        bytes.chunks(size).take(count).map(|r| u32::from_le_bytes(r[key_at..key_at + 4].try_into().unwrap())).collect()
    }

    /// An entry in the list goes out of it and of both arrays, the others as they were.
    #[test]
    fn an_entry_still_there_leaves() {
        for l in &LISTS {
            let mut m = made(l, 3, &[2, 1, 3, 2, 1, 2], &[3, 2, 1, 2]);
            assert!(m.leave(1, l));
            assert_eq!(m.listed(l), [1, 3]);
            assert_eq!(m.entries[1], [0, 0, 2]);
            assert_eq!(m.get(l.records_count_at), 3);
            assert_eq!(keys_of(&m.records, 3, Unsubscribe::RECORD, Unsubscribe::KEY_AT), [1, 1, 3]);
            // the record moved is whole: the fifth, its other bytes 0x14
            assert!(m.records[..Unsubscribe::KEY_AT].iter().all(|&b| b == 0x14));
            assert!(m.records[Unsubscribe::KEY_AT + 4..Unsubscribe::RECORD].iter().all(|&b| b == 0x14));
            assert_eq!(keys_of(&m.marked, 4, l.marked_size, l.marked_key_at), [3, u32::MAX, 1, u32::MAX]);
            assert_eq!(m.get(l.lock_at), 0, "the lock given back");
        }
    }

    /// An entry the destructor has taken out: the arrays, gone with their counts still there, are not read.
    #[test]
    fn an_entry_taken_out_already_walks_nothing() {
        for l in &LISTS {
            let mut m = made(l, 2, &[1, 2], &[2]);
            for at in [l.first_at, l.records_at, l.marked_at] {
                m.registry[at / 8] = 0;
            }
            m.entries[1] = [0, 0, 2];
            assert!(!m.leave(1, l));
            assert_eq!(m.get(l.records_count_at), 2);
            assert_eq!(m.entries[1], [0, 0, 2]);
            assert_eq!(m.get(l.lock_at), 0, "the lock given back");
        }
    }

    /// It waits for the lock: an entry whose name is cleared while it waits is a late one.
    #[test]
    fn a_name_cleared_while_it_waits_is_seen() {
        let l = LISTS[1];
        let mut m = made(&l, 1, &[1], &[]);
        m.put(l.lock_at, 1);
        let (registry, entry) = (m.registry.as_mut_ptr() as usize, m.entries[0].as_mut_ptr() as usize);
        let waits = std::thread::spawn(move || {
            // SAFETY: the registry and entry above, which outlive this thread (joined below).
            unsafe { leave(registry as *mut u8, entry as *mut u8, &l) }
        });
        std::thread::sleep(std::time::Duration::from_millis(20));
        // SAFETY: as the destructor does, under the lock this test holds; the thread reads both after it is given back.
        unsafe {
            (entry as *mut [u64; 2]).write_volatile([0; 2]);
            ((registry + l.records_at) as *mut u64).write_volatile(0);
            AtomicU32::from_ptr((registry + l.lock_at) as *mut u32).store(0, Ordering::Release);
        }
        assert!(!waits.join().unwrap());
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read, and no byte of it is said.
    #[test]
    fn the_title_has_both() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        for l in &LISTS {
            let there = |len| leonida_core::title_code::in_file(&file, l.function.rva, len).expect("in the file");
            assert!(l.whole.is(there(l.whole.length())), "title+{:#x}", l.function.rva);
            assert!(l.function.entry.is(there(l.function.entry.length())));
        }
    }
}
