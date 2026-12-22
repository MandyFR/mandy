//! Room for more of the title's 48-byte draw records, and a place to write
//! one when there is none left (`leonida_game::hooks::DrawRecordRoom`,
//! `LEONIDA_DRAW_RECORDS`).
//!
//! The title keeps one 48-byte record for each set of resources a draw
//! names (`gpupool_record48_rebuild_q` writes them), from a pool of 20,000
//! made once at start. With all of them taken, its allocator (title+0x4F3FAD0)
//! returns null and the caller writes the record there: an access violation
//! writing at title+0x4F3FC13, in dense scenes, on every thread that asks for
//! a record at that moment. The pool and its allocator are the title's; the
//! layer only lays out the memory they live in.
//!
//! Two changes, both placed before the title runs:
//! - Right after the title lays its frame heaps out, the pool's size is
//!   raised to [`RECORDS`] records. The pool is the last thing of a region
//!   the title reserves and commits whole, and the rest of that region is
//!   unused: no memory is added. The title builds the pool, its free list
//!   and the card's view of it from that size later. Twice the title's count
//!   is the most: the list of records given back in a frame has 40,000
//!   places and no bound check.
//! - Where the allocator hands a record out, a null record is turned into
//!   the index of the record that stands for none (which the title never
//!   gives back) and a scratch record of the calling thread's own, so the
//!   write lands in memory nobody reads. The draw may lack its textures until
//!   the title rebuilds the record; one WARN line says the first such record
//!   and then each power of two.
//!
//! On by default: it only fixes a crash and costs nothing (the room is
//! already committed). `LEONIDA_DRAW_RECORDS=0` (or `off`) leaves the title's
//! pool and allocator as they are; a number asks for that many records
//! (bounded by the title's limit and the region). Nothing is placed unless
//! the bytes the table names are there.

use std::cell::UnsafeCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use leonida_game::hooks::DrawRecordRoom;

/// The records asked for by default: twice the title's 20,000.
const RECORDS: usize = 40_000;

/// The table and image the layout's callback reads.
struct Room {
    base: usize,
    table: DrawRecordRoom,
    records: usize,
}

static ROOM: OnceLock<Room> = OnceLock::new();

/// A record written to with the pool full: one per thread, since the
/// allocator has released its lock before its caller writes the 48 bytes.
/// Plain data, so the thread-local has no destructor (a destructor would make
/// the loader register a thread-exit callback the title then cannot).
#[repr(C, align(64))]
struct Scratch(UnsafeCell<[u8; 64]>);

const _: () = assert!(!std::mem::needs_drop::<Scratch>());

thread_local! {
    static SCRATCH: Scratch = const { Scratch(UnsafeCell::new([0; 64])) };
}

/// Records asked for with the pool full.
static FULL: AtomicU64 = AtomicU64::new(0);

/// Whether the `n`th record asked for with the pool full (from 1) is said.
fn said(n: u64) -> bool {
    n.is_power_of_two()
}

/// Called by the stub with the pool full: the calling thread's scratch record.
extern "system" fn pool_full() -> *mut u8 {
    let n = FULL.fetch_add(1, Ordering::Relaxed) + 1;
    if said(n) {
        tracing::warn!(
            "draw records: the pool is full; {n} records written to scratch so far, their draws may lack textures \
             until the title rebuilds them (LEONIDA_DRAW_RECORDS)"
        );
    }
    SCRATCH.with(|s| s.0.get().cast())
}

/// The code put in place of the allocator's `mov [rsi],eax; mov rax,rdi`:
/// the same two moves, after a null record (rdi) has become `full()`'s
/// scratch and eax the index at `none`. Called from the allocator, so the
/// stack is 16-byte aligned plus the return address; rcx and the other
/// volatile registers are not read again by the allocator's last lines.
fn taken_stub(full: usize, none: usize) -> Vec<u8> {
    let mut code = Vec::with_capacity(48);
    code.extend([0x48, 0x85, 0xFF]); // test rdi, rdi
    code.extend([0x75, 0x00]); // jnz .store (distance set below)
    let skip_from = code.len();
    code.extend([0x48, 0x83, 0xEC, 0x28]); // sub rsp, 28h (shadow space, alignment)
    code.extend([0x48, 0xB8]); // mov rax, full
    code.extend((full as u64).to_le_bytes());
    code.extend([0xFF, 0xD0]); // call rax
    code.extend([0x48, 0x83, 0xC4, 0x28]); // add rsp, 28h
    code.extend([0x48, 0x89, 0xC7]); // mov rdi, rax
    code.extend([0x48, 0xB9]); // mov rcx, none
    code.extend((none as u64).to_le_bytes());
    code.extend([0x8B, 0x01]); // mov eax, [rcx]
    code[skip_from - 1] = (code.len() - skip_from) as u8;
    code.extend([0x89, 0x06]); // .store: mov [rsi], eax
    code.extend([0x48, 0x89, 0xF8]); // mov rax, rdi
    code.push(0xC3); // ret
    code
}

/// `LEONIDA_DRAW_RECORDS`: the records to make room for, `None` to leave
/// the title's pool. Unset or empty: [`RECORDS`]; `0`, `off`, `false`, `no`:
/// `None`; a number: that many; anything else: [`RECORDS`], with a warning.
fn asked(value: Option<&str>) -> Option<usize> {
    let Some(text) = value.map(str::trim).filter(|t| !t.is_empty()) else {
        return Some(RECORDS);
    };
    if matches!(text.to_ascii_lowercase().as_str(), "off" | "false" | "no") {
        return None;
    }
    match text.parse::<usize>() {
        Ok(0) => None,
        Ok(n) => Some(n),
        Err(_) => {
            tracing::warn!(
                "draw records: LEONIDA_DRAW_RECORDS={text:?} is not a count; {RECORDS} records"
            );
            Some(RECORDS)
        }
    }
}

/// The pool's new size in bytes for `records`, from its extent as the title
/// laid it out (address, bytes) and its region's (address, bytes): what
/// `records` take, bounded by the title's limit and the region's end, in
/// whole records. `None` when that is not more than the title's, or when the
/// extent is not one the title's layout makes (outside the region, empty, not
/// whole records).
fn grown(
    table: &DrawRecordRoom,
    records: usize,
    pool: (usize, usize),
    region: (usize, usize),
) -> Option<usize> {
    let end = region.0.checked_add(region.1)?;
    let pool_end = pool.0.checked_add(pool.1)?;
    if pool.0 < region.0 || pool.1 == 0 || !pool.1.is_multiple_of(table.record) || pool_end > end {
        return None;
    }
    let wanted = records
        .min(table.most)
        .checked_mul(table.record)?
        .min(end - pool.0);
    let wanted = wanted - wanted % table.record;
    (wanted > pool.1).then_some(wanted)
}

/// After the frame heaps' layout: raises the pool's size it wrote.
fn laid_out(_: usize, _: usize) {
    let Some(Room {
        base,
        table,
        records,
    }) = ROOM.get()
    else {
        return;
    };
    // SAFETY: globals of the image the table is for, just written by this
    // thread; the title makes the pool from them later on this thread.
    unsafe {
        let global = |at: usize| ((base + at) as *const usize).read_volatile();
        let size = (base + table.bytes) as *mut u32;
        let was = size.read_volatile() as usize;
        let pool = (global(table.records), was);
        let region = (global(table.region), global(table.region_size));
        match grown(table, *records, pool, region) {
            Some(now) => {
                size.write_volatile(now as u32);
                tracing::info!(
                    "draw records: room for {} records, the title's {} (LEONIDA_DRAW_RECORDS)",
                    now / table.record,
                    was / table.record
                );
            }
            None => tracing::info!(
                "draw records: the title's {} records kept",
                was / table.record
            ),
        }
    }
}

/// Places both changes for the image at `base` if there is a table for its
/// build. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let Some(records) = asked(std::env::var("LEONIDA_DRAW_RECORDS").ok().as_deref()) else {
        tracing::info!("draw records: off (LEONIDA_DRAW_RECORDS), the title's pool");
        return;
    };
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.draw_record_room)
    else {
        return;
    };
    if ROOM
        .set(Room {
            base,
            table,
            records,
        })
        .is_err()
    {
        return;
    }
    // SAFETY: the table names a call of this exact image (its bytes are
    // compared) to a function that returns; no title code runs yet.
    if let Err(e) = unsafe {
        leonida_loader::call_after(
            base + table.laid_out.rva,
            &table.laid_out.bytes(),
            laid_out,
            0,
        )
    } {
        tracing::warn!("draw records: the pool's size not raised ({e})");
    }
    let stub = taken_stub(pool_full as *const () as usize, base + table.none);
    // SAFETY: two whole instructions of this exact image (compared), entered
    // only at the first; the stub does what they did and keeps what the
    // allocator's last lines read (rsi, rdi, the stack); no title code runs yet.
    if let Err(e) =
        unsafe { leonida_loader::call_stub(base + table.taken.rva, &table.taken.entry, &stub) }
    {
        tracing::warn!("draw records: a full pool not caught ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> DrawRecordRoom {
        leonida_game::hooks::hooks(
            "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
        )
        .and_then(|h| h.draw_record_room)
        .expect("a table for the retail build")
    }

    /// The region and pool as the title lays them out (Series X profile).
    const REGION: (usize, usize) = (0x4EBD_0000, 49_283_072);
    const POOL: (usize, usize) = (0x50FD_0000, 20_000 * 48);

    #[test]
    fn the_pool_grows_into_its_region_up_to_the_titles_limit() {
        let t = table();
        assert_eq!(grown(&t, RECORDS, POOL, REGION), Some(40_000 * 48));
        assert_eq!(grown(&t, 30_000, POOL, REGION), Some(30_000 * 48));
        for records in [40_001, 100_000, usize::MAX] {
            assert_eq!(
                grown(&t, records, POOL, REGION),
                Some(40_000 * 48),
                "{records}"
            );
        }
        // The region's end bounds it, in whole records.
        let short = (REGION.0, POOL.0 - REGION.0 + 25_000 * 48 + 13);
        assert_eq!(grown(&t, RECORDS, POOL, short), Some(25_000 * 48));
    }

    #[test]
    fn the_pool_never_shrinks_and_odd_extents_are_left_alone() {
        let t = table();
        assert_eq!(grown(&t, 20_000, POOL, REGION), None);
        assert_eq!(grown(&t, 1_000, POOL, REGION), None);
        assert_eq!(
            grown(&t, RECORDS, POOL, (REGION.0, POOL.0 - REGION.0 + POOL.1)),
            None
        );
        for pool in [
            (0, 0),
            (POOL.0, 0),
            (POOL.0, 100),
            (REGION.0 - 48, POOL.1),
            (REGION.0 + REGION.1, 48),
            (usize::MAX - 8, 48),
        ] {
            assert_eq!(grown(&t, RECORDS, pool, REGION), None, "{pool:x?}");
        }
        assert_eq!(grown(&t, RECORDS, POOL, (0, 0)), None);
        assert_eq!(grown(&t, RECORDS, POOL, (usize::MAX - 5, 10)), None);
    }

    #[test]
    fn the_variable_asks_for_a_count_or_turns_it_off() {
        assert_eq!(asked(None), Some(RECORDS));
        assert_eq!(asked(Some("")), Some(RECORDS));
        assert_eq!(asked(Some(" 0 ")), None);
        assert_eq!(asked(Some("OFF")), None);
        assert_eq!(asked(Some("no")), None);
        assert_eq!(asked(Some("32000")), Some(32_000));
        assert_eq!(asked(Some("lots")), Some(RECORDS));
    }

    #[test]
    fn full_records_are_said_at_powers_of_two() {
        let said_at: Vec<u64> = (1..=70).filter(|&n| said(n)).collect();
        assert_eq!(said_at, [1, 2, 4, 8, 16, 32, 64]);
        assert!(!said(0));
    }

    #[test]
    fn the_stub_ends_with_the_two_moves_it_replaces() {
        let stub = taken_stub(0x1122_3344_5566_7788, 0x99AA_BBCC_DDEE_FF00);
        assert!(table().taken.entry.is(&stub[stub.len() - 6..stub.len() - 1]));
        assert_eq!(stub.last(), Some(&0xC3));
        // It fits a slot of `leonida_loader::call_stub` (48 bytes).
        assert!(stub.len() <= 48, "{}", stub.len());
        // The jnz lands on the store.
        let store = 5 + stub[4] as usize;
        assert_eq!(&stub[store..store + 2], &[0x89, 0x06]);
    }

    static NONE: u32 = 77;
    type Allocator = extern "system" fn(&mut u32, *mut u8, u32) -> *mut u8;

    /// Runs the stub as the allocator reaches it: rsi the caller's index,
    /// rdi the record or null, eax its index.
    #[cfg(windows)]
    fn with_stub(test: impl FnOnce(Allocator)) {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn VirtualAlloc(at: *const u8, bytes: usize, kind: u32, protect: u32) -> *mut u8;
            fn VirtualFree(at: *mut u8, bytes: usize, kind: u32) -> i32;
        }
        const MEM_COMMIT_RESERVE: u32 = 0x3000;
        const MEM_RELEASE: u32 = 0x8000;
        const PAGE_EXECUTE_READWRITE: u32 = 0x40;
        let stub = taken_stub(pool_full as *const () as usize, &raw const NONE as usize);
        // push rsi; push rdi; sub rsp,28h; mov rsi,rcx; mov rdi,rdx; mov eax,r8d; call stub;
        // add rsp,28h; pop rdi; pop rsi; ret: the stack at the call as the allocator's.
        let mut code = vec![
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCE, 0x48, 0x89, 0xD7, 0x44, 0x89,
            0xC0,
        ];
        code.extend([0xE8, 7, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0x5F, 0x5E, 0xC3]);
        code.extend(&stub);
        // SAFETY: our code in a page of its own, called with the signature it
        // is written for, released after.
        unsafe {
            let page = VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT_RESERVE,
                PAGE_EXECUTE_READWRITE,
            );
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page, code.len());
            test(std::mem::transmute::<*mut u8, Allocator>(page));
            assert_ne!(VirtualFree(page, 0, MEM_RELEASE), 0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_record_passes_through_and_a_full_pool_gets_scratch_and_none() {
        with_stub(|run| {
            let mut index = 0;
            let mut record = [0u8; 48];
            assert_eq!(run(&mut index, record.as_mut_ptr(), 5), record.as_mut_ptr());
            assert_eq!(index, 5);
            let scratch = run(&mut index, std::ptr::null_mut(), 0xDEAD);
            assert_eq!(scratch, SCRATCH.with(|s| s.0.get().cast()));
            assert_eq!(index, NONE);
        });
    }

    #[cfg(windows)]
    #[test]
    fn each_thread_writes_its_own_scratch_record() {
        const THREADS: usize = 8;
        let all_in = std::sync::Barrier::new(THREADS);
        with_stub(|run| {
            std::thread::scope(|scope| {
                let workers: Vec<_> = (1..=THREADS as u8)
                    .map(|fill| {
                        let all_in = &all_in;
                        scope.spawn(move || {
                            let mut index = 0;
                            let at = run(&mut index, std::ptr::null_mut(), 0xDEAD);
                            // Every thread's scratch alive before addresses are compared.
                            all_in.wait();
                            assert_eq!(index, NONE);
                            assert_eq!(at, SCRATCH.with(|s| s.0.get().cast()));
                            assert!(at.addr().is_multiple_of(64));
                            // SAFETY: this thread's own 64-byte scratch, checked above.
                            unsafe {
                                at.write_bytes(fill, 48);
                                assert_eq!(at.cast::<[u8; 48]>().read(), [fill; 48]);
                            }
                            at.addr()
                        })
                    })
                    .collect();
                let distinct: std::collections::HashSet<usize> =
                    workers.into_iter().map(|w| w.join().unwrap()).collect();
                assert_eq!(distinct.len(), THREADS);
            });
        });
    }
}
