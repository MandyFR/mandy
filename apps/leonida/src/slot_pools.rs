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
//! The functions that take are the layer's here: the lowest free slot, its own bit cleared. With none free they wait a
//! moment for one, where the title went on with a slot that is none, and then there is one of the layer's own, made as it
//! is needed and kept for the next time ([`Spare`]). Waiting on is no way: a batch can hold its event while it waits for a
//! job that starts a batch itself, and a lock is held for as long as what it guards is there. So the functions that give
//! back are the layer's too: the title's would take the address of one of ours for a slot, and free another's.
//!
//! A new event of ours is one that a wait takes back down, as the title's are. A new lock is a copy of the title's first as
//! that is taken for the first time, so nothing here says how the title lays a lock out.
//!
//! On by default: it only replaces a fault. `LEONIDA_SLOT_POOLS=0` (or `off`) leaves the title's code. Nothing is placed
//! unless the code the table names is there, whole.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use leonida_game::hooks::SlotPool;

const POOLS: [SlotPool; 2] = leonida_game::hooks::SLOT_POOLS;

/// Where the image is.
static BASE: AtomicUsize = AtomicUsize::new(0);
/// Slots asked for with none free.
static WAITED: AtomicU64 = AtomicU64::new(0);

/// How often the word is looked at for a free slot before there is one of the layer's: well under a millisecond, far more
/// than a slot that is about to come back takes.
const LOOKS: u32 = 1024;

/// A slot of the layer's, as large as the larger of the title's and on its boundary.
#[derive(Default)]
#[repr(C, align(32))]
struct Own([AtomicU64; 4]);

/// The layer's own slots of a pool: every one made, never let go of, and those that are free, by their addresses.
struct Spare {
    made: Vec<usize>,
    free: Vec<usize>,
}

static SPARE: [Mutex<Spare>; 2] = [const { Mutex::new(Spare { made: Vec::new(), free: Vec::new() }) }; 2];
/// The title's first lock as it was when it was taken for the first time.
static LOCK: OnceLock<[u64; 4]> = OnceLock::new();
/// The pool of locks among [`POOLS`]; the other is that of events.
const LOCKS: usize = 1;

fn spare(pool: usize) -> MutexGuard<'static, Spare> {
    SPARE[pool].lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a new slot of `pool` holds: an event's handle, or the title's lock as nobody has it. `None`: the system makes no
/// event, or no lock was taken yet.
fn fresh(pool: usize) -> Option<[u64; 4]> {
    if pool == LOCKS {
        return LOCK.get().copied();
    }
    // SAFETY: an event without a name, with the security of the process.
    let event = unsafe { windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
    (!event.is_null()).then_some([event as u64, 0, 0, 0])
}

/// A slot of the layer's for `pool`.
fn own(pool: usize) -> Option<usize> {
    let mut spare = spare(pool);
    if let Some(at) = spare.free.pop() {
        return Some(at);
    }
    let at = std::ptr::from_ref(Box::leak(Box::new(Own(fresh(pool)?.map(AtomicU64::new))))) as usize;
    spare.made.push(at);
    Some(at)
}

/// Takes the lowest free slot of the `count` whose bits `free` has, and whether it was waited for; `None` where none came
/// free within [`LOOKS`].
fn take(free: &AtomicU64, count: u32) -> Option<(usize, bool)> {
    let all = (1u64 << count) - 1;
    let mut looks = 0u32;
    let mut word = free.load(Ordering::Acquire);
    loop {
        let there = word & all;
        if there == 0 {
            looks += 1;
            match looks {
                0..64 => std::hint::spin_loop(),
                64..LOOKS => std::thread::yield_now(),
                _ => return None,
            }
            word = free.load(Ordering::Acquire);
            continue;
        }
        let slot = there.trailing_zeros();
        match free.compare_exchange_weak(word, word & !(1 << slot), Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return Some((slot as usize, looks != 0)),
            Err(now) => word = now,
        }
    }
}

/// In place of the title's take from pool `POOL`: no arguments, the slot's address.
extern "system" fn slot<const POOL: usize>() -> usize {
    let (base, pool) = (BASE.load(Ordering::Relaxed), &POOLS[POOL]);
    // SAFETY: the pool's word in the mapped image, on its boundary, which the title changes with atomic instructions.
    let free = unsafe { AtomicU64::from_ptr((base + pool.free) as *mut u64) };
    let taken = loop {
        if let Some((slot, waited)) = take(free, pool.count) {
            break (base + pool.slots + slot * pool.stride, waited, false);
        }
        if let Some(own) = own(POOL) {
            break (own, true, true);
        }
        // Neither: only a slot given back helps.
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    let (at, waited, ours) = taken;
    if POOL == LOCKS && !ours {
        // SAFETY: a lock of the title's, in the mapped image and this thread's alone since its bit is cleared.
        LOCK.get_or_init(|| unsafe { (at as *const [u64; 4]).read() });
    }
    if waited {
        let n = WAITED.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::warn!(
                "slot pools: all {} slots of one of the title's pools were taken; {n} times so far, with {} more made \
                 (LEONIDA_SLOT_POOLS)",
                pool.count,
                spare(POOL).made.len()
            );
        }
    }
    at
}

/// In place of the title's giving back to pool `POOL`: the slot's address.
extern "system" fn give<const POOL: usize>(at: usize) {
    let (base, pool) = (BASE.load(Ordering::Relaxed), &POOLS[POOL]);
    let into = at.wrapping_sub(base + pool.slots);
    if into < pool.count as usize * pool.stride {
        // SAFETY: as in `slot`.
        let free = unsafe { AtomicU64::from_ptr((base + pool.free) as *mut u64) };
        // Release: what the giver wrote in the slot is there for the next to take it.
        free.fetch_or(1 << (into / pool.stride), Ordering::Release);
        return;
    }
    let mut spare = spare(POOL);
    if spare.made.contains(&at) && !spare.free.contains(&at) {
        spare.free.push(at);
        return;
    }
    drop(spare);
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| tracing::warn!("slot pools: {at:#x} is given back and is no slot in use (said once)"));
}

/// Puts all four in place in the image at `base` if there is a table for its build and the switch has not turned it off.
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
    if pools.iter().any(|pool| unsafe {
        pool.whole.read(base + pool.take.rva).is_none() || pool.give_whole.read(base + pool.give.rva).is_none()
    }) {
        tracing::warn!("slot pools: the title's code is not the one the table names; left as it is");
        return;
    }
    BASE.store(base, Ordering::Relaxed);
    // The givers first: they serve the title's own takers as well, should one of those not be replaced.
    let gives = [give::<0> as *const () as usize, give::<1> as *const () as usize];
    let takes = [slot::<0> as *const () as usize, slot::<1> as *const () as usize];
    let gives = pools.iter().map(|pool| pool.give).zip(gives);
    for (function, hook) in gives.chain(pools.iter().map(|pool| pool.take).zip(takes)) {
        // SAFETY: the start of a function of this exact image (compared whole) whose entry is one whole instruction; the
        // hook has its signature and does all it did; no title code runs yet.
        if let Err(e) = unsafe { leonida_loader::replace(base + function.rva, &function.entry, hook) } {
            tracing::warn!("slot pools: title+{:#x} left as it is: {e}", function.rva);
            return;
        }
    }
    tracing::info!("hook: a slot of the title's pools is taken by its own bit, and none runs out (LEONIDA_SLOT_POOLS)");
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
            assert_eq!(take(&free, 40), Some((slot, false)));
            assert_eq!(free.load(Ordering::Relaxed), (1u64 << 40) - (2 << slot), "its own bit alone");
        }
        for slot in [37, 31, 5] {
            free.fetch_or(1 << slot, Ordering::Relaxed);
            assert_eq!(take(&free, 40), Some((slot, false)));
        }
        assert_eq!(free.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn with_none_free_one_is_waited_for() {
        // A bit past the slots is none of them.
        let free = AtomicU64::new(1 << 40);
        std::thread::scope(|threads| {
            let taken = threads.spawn(|| std::iter::repeat_with(|| take(&free, 40)).flatten().next());
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert!(!taken.is_finished());
            free.fetch_or(1 << 33, Ordering::Release);
            assert!(matches!(taken.join().unwrap(), Some((33, _))));
        });
        assert_eq!(free.load(Ordering::Relaxed), 1 << 40);
        assert_eq!(take(&free, 40), None, "not waited for without end");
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
                        let mine = [std::iter::repeat_with(|| take(&free, 16)).flatten().next().unwrap().0];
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

    /// Memory laid out as the title's pools are, all slots free: where the title's image would be, as if it began there.
    fn laid_out() -> usize {
        let [events, locks] = &POOLS;
        let from = events.slots;
        let words = (locks.free + 8 - from) / 8;
        let memory: &'static [Own] = Vec::leak((0..=words / 4).map(|_| Own::default()).collect());
        let base = (memory.as_ptr() as usize).wrapping_sub(from);
        for pool in &POOLS {
            // SAFETY: inside the memory above.
            unsafe { AtomicU64::from_ptr((base + pool.free) as *mut u64) }.store((1 << pool.count) - 1, Ordering::Relaxed);
        }
        base
    }

    /// With all of the title's taken there are more, each its own and each as the title's are; given back, they free none
    /// of the title's and are taken again. (The one test that sets where the pools are.)
    #[test]
    fn past_the_last_slot_there_are_more() {
        use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{SetEvent, WaitForSingleObject};
        let base = laid_out();
        let at = |pool: usize, n: usize| base + POOLS[pool].slots + n * POOLS[pool].stride;
        // SAFETY: a slot of the memory above, or one of the layer's.
        let words = |at: usize| unsafe { (at as *const [u64; 4]).read() };
        for n in 0..16 {
            // SAFETY: as above: locks as the title's set-up leaves them.
            unsafe { (at(LOCKS, n) as *mut [u64; 4]).write([7, 0, 9, 0]) };
        }
        BASE.store(base, Ordering::Relaxed);

        let events: Vec<usize> = (0..40).map(|_| slot::<0>()).collect();
        assert_eq!(events, (0..40).map(|n| at(0, n)).collect::<Vec<_>>());
        let more = [slot::<0>(), slot::<0>()];
        assert!(more[0] != more[1] && more.iter().all(|slot| !events.contains(slot)));
        for slot in more {
            let event = words(slot)[0] as *mut _;
            // SAFETY: an event of the layer's.
            unsafe {
                assert_eq!(WaitForSingleObject(event, 0), WAIT_TIMEOUT);
                assert_ne!(SetEvent(event), 0);
                assert_eq!((WaitForSingleObject(event, 0), WaitForSingleObject(event, 0)), (WAIT_OBJECT_0, WAIT_TIMEOUT));
            }
        }
        // SAFETY: the pool's word in the memory above.
        let free = unsafe { AtomicU64::from_ptr((base + POOLS[0].free) as *mut u64) };
        give::<0>(more[0]);
        give::<0>(more[0]);
        let none = at(0, 64);
        give::<0>(none);
        assert_eq!(free.load(Ordering::Relaxed), 0, "nobody's slot 0");
        assert_eq!(slot::<0>(), more[0]);
        let third = slot::<0>();
        assert!(third != more[0] && third != none, "given back twice, had once; and what is no slot is not handed out");
        give::<0>(at(0, 35));
        assert_eq!((free.load(Ordering::Relaxed), slot::<0>()), (1 << 35, at(0, 35)));

        for n in 0..16 {
            let lock = slot::<LOCKS>();
            assert_eq!(lock, at(LOCKS, n));
            // SAFETY: as above: its holder uses it.
            unsafe { (lock as *mut u64).write(77) };
        }
        let lock = slot::<LOCKS>();
        assert!(lock.is_multiple_of(32) && !(0..16).any(|n| lock == at(LOCKS, n)));
        assert_eq!(words(lock), [7, 0, 9, 0], "as the title's first was");
        give::<LOCKS>(lock);
        assert_eq!(slot::<LOCKS>(), lock);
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

            // What gives back names the same first slot and the same word, and is whole too.
            let there = leonida_core::title_code::in_file(&file, pool.give.rva, pool.give_whole.length()).expect("in the file");
            assert!(pool.give_whole.is(there), "title+{:#x}", pool.give.rva);
            let code: Vec<_> = Decoder::with_ip(64, there, pool.give.rva as u64, DecoderOptions::NONE).iter().collect();
            assert_eq!((code[0].len(), code[0].mnemonic()), (pool.give.entry.length(), Mnemonic::Lea));
            let ahead = if pool.stride == 32 { 0x140 } else { 0 };
            assert_eq!(code[0].memory_displacement64() + ahead, pool.slots as u64);
            assert_eq!(code.last().unwrap().mnemonic(), Mnemonic::Ret);
            let set = code.iter().find(|i| i.mnemonic() == Mnemonic::Or).expect("sets the bit");
            assert!(set.has_lock_prefix() && set.memory_displacement64() == pool.free as u64);
        }
    }
}
