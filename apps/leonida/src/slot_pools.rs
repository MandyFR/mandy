//! The title's two small pools of slots (`leonida_game::hooks::SlotPool`, `LEONIDA_SLOT_POOLS`): the events its batches
//! of jobs are waited for with, 40 of them, and 16 locks.
//!
//! A pool is a 64-bit word with a bit for each free slot. The title takes the lowest one, but clears its bit with a
//! mask made in 32 bits. Taking the 32nd slot so clears every bit above it too: those slots are never free again. Taking
//! one above it clears another bit than its own: two batches then wait with one event. And with no bit left it takes
//! slot 64, which lies past the pool: the batch is not waited for at all, its owner takes its memory back, and a worker
//! calls a job that is gone (`0xc0000005`, executing address 0). A PC meets this where many batches are out at once:
//! with more processors than the console has, or with the workers held up for a moment.
//!
//! Both functions are the layer's here: the lowest free slot, its own bit cleared. With none free they wait for one,
//! where the title went on with a slot that is none. The title gives slots back as before, with a mask made in 64 bits.
//!
//! On by default: it only replaces a fault. `LEONIDA_SLOT_POOLS=0` (or `off`) leaves the title's code. Nothing is placed
//! unless the code the table names is there, whole.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use leonida_game::hooks::SlotPool;

const POOLS: [SlotPool; 2] = leonida_game::hooks::SLOT_POOLS;

/// Where the image is.
static BASE: AtomicUsize = AtomicUsize::new(0);
/// Slots asked for with none free.
static WAITED: AtomicU64 = AtomicU64::new(0);

/// Takes the lowest free slot of the `count` whose bits `free` has, and whether it was waited for.
fn take(free: &AtomicU64, count: u32) -> (usize, bool) {
    let all = (1u64 << count) - 1;
    let mut looks = 0u32;
    let mut word = free.load(Ordering::Acquire);
    loop {
        let there = word & all;
        if there == 0 {
            looks = looks.saturating_add(1);
            match looks {
                0..64 => std::hint::spin_loop(),
                64..1024 => std::thread::yield_now(),
                _ => std::thread::sleep(std::time::Duration::from_millis(1)),
            }
            word = free.load(Ordering::Acquire);
            continue;
        }
        let slot = there.trailing_zeros();
        match free.compare_exchange_weak(word, word & !(1 << slot), Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return (slot as usize, looks != 0),
            Err(now) => word = now,
        }
    }
}

/// In place of the title's take from pool `POOL`: no arguments, the slot's address.
extern "system" fn slot<const POOL: usize>() -> usize {
    let (base, pool) = (BASE.load(Ordering::Relaxed), &POOLS[POOL]);
    // SAFETY: the pool's word in the mapped image, on its boundary, which the title changes with atomic instructions.
    let free = unsafe { AtomicU64::from_ptr((base + pool.free) as *mut u64) };
    let (slot, waited) = take(free, pool.count);
    if waited {
        let n = WAITED.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::warn!(
                "slot pools: all {} slots of one of the title's pools were taken, and it waited for one; {n} times so far \
                 (LEONIDA_SLOT_POOLS)",
                pool.count
            );
        }
    }
    base + pool.slots + slot * pool.stride
}

/// Puts both in place in the image at `base` if there is a table for its build and the switch has not turned it off.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_SLOT_POOLS") {
        tracing::info!("slot pools: off (LEONIDA_SLOT_POOLS)");
        return;
    }
    let Some(pools) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.slot_pools) else {
        return;
    };
    // SAFETY: mapped code of this image (the table is for its hash), read before anything is written.
    if pools.iter().any(|pool| unsafe { pool.whole.read(base + pool.take.rva) }.is_none()) {
        tracing::warn!("slot pools: the title's code is not the one the table names; left as it is");
        return;
    }
    BASE.store(base, Ordering::Relaxed);
    for (pool, hook) in pools.iter().zip([slot::<0> as *const () as usize, slot::<1> as *const () as usize]) {
        // SAFETY: the start of a function of this exact image (compared whole) whose entry is one whole instruction; the
        // hook has its signature and does all it did; no title code runs yet.
        match unsafe { leonida_loader::replace(base + pool.take.rva, &pool.take.entry, hook) } {
            Ok(()) => tracing::info!(
                site = format_args!("{:#x}", pool.take.rva),
                slots = pool.count,
                "hook: a slot of the title's pool is taken by its own bit (LEONIDA_SLOT_POOLS)"
            ),
            Err(e) => tracing::warn!("slot pools: title+{:#x} left as it is: {e}", pool.take.rva),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 40 slots one after the other, each once, and then none but those given back. (With the title's mask of 32
    /// bits, the 32nd took the eight above it with it.)
    #[test]
    fn every_slot_is_taken_once() {
        let free = AtomicU64::new((1 << 40) - 1);
        for slot in 0..40 {
            assert_eq!(take(&free, 40), (slot, false));
            assert_eq!(free.load(Ordering::Relaxed), (1u64 << 40) - (2 << slot), "its own bit alone");
        }
        for slot in [37, 31, 5] {
            free.fetch_or(1 << slot, Ordering::Relaxed);
            assert_eq!(take(&free, 40), (slot, false));
        }
        assert_eq!(free.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn with_none_free_one_is_waited_for() {
        // A bit past the slots is none of them.
        let free = AtomicU64::new(1 << 40);
        std::thread::scope(|threads| {
            let taken = threads.spawn(|| take(&free, 40));
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert!(!taken.is_finished());
            free.fetch_or(1 << 33, Ordering::Release);
            assert_eq!(taken.join().unwrap(), (33, true));
        });
        assert_eq!(free.load(Ordering::Relaxed), 1 << 40);
    }

    /// Eight threads, more slots wanted than there are: no slot is anyone else's while it is held.
    #[test]
    fn no_slot_is_two_threads_at_once() {
        let free = AtomicU64::new((1 << 16) - 1);
        let held: [std::sync::atomic::AtomicBool; 16] = Default::default();
        std::thread::scope(|threads| {
            for _ in 0..8 {
                threads.spawn(|| {
                    for _ in 0..2000 {
                        let mine = [take(&free, 16).0];
                        for slot in mine {
                            assert!(!held[slot].swap(true, Ordering::AcqRel));
                            held[slot].store(false, Ordering::Release);
                            free.fetch_or(1 << slot, Ordering::Release);
                        }
                    }
                });
            }
        });
        assert_eq!(free.load(Ordering::Relaxed), (1 << 16) - 1);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: each function is whole, with
    /// its `ret` last, and works on the pool the table says.
    #[test]
    fn the_pools_are_the_titles() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind};
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        for pool in &POOLS {
            let there = leonida_core::title_code::in_file(&file, pool.take.rva, pool.whole.length()).expect("in the file");
            assert!(pool.whole.is(there), "title+{:#x}", pool.take.rva);
            let mut decoder = Decoder::with_ip(64, there, pool.take.rva as u64, DecoderOptions::NONE);
            let code: Vec<_> = decoder.iter().collect();
            assert_eq!((code[0].len(), code[0].mnemonic()), (pool.take.entry.length(), Mnemonic::Mov));
            assert_eq!(code[0].memory_displacement64(), pool.free as u64);
            assert_eq!(code.last().unwrap().mnemonic(), Mnemonic::Ret);
            let leas = code.iter().filter(|i| i.mnemonic() == Mnemonic::Lea);
            let slots = leas.fold(0, |sum, i| sum + i.memory_displacement64());
            assert_eq!(slots, pool.slots as u64, "where the first slot is");
            let shift = code.iter().find(|i| i.mnemonic() == Mnemonic::Shl);
            let scale = code.iter().rev().find(|i| i.mnemonic() == Mnemonic::Lea).unwrap().memory_index_scale();
            let stride = shift.map_or(scale as usize, |shl| {
                assert_eq!(shl.op1_kind(), OpKind::Immediate8);
                1 << shl.immediate8()
            });
            assert_eq!(stride, pool.stride);
        }
    }
}
