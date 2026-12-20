//! A bound on the title's append to its fixed array of instance records
//! (`leonida_game::hooks::InstanceList`), with `LEONIDA_INSTANCE_LIST_GUARD`.
//!
//! The append writes one 32-byte record where the next-record pointer says
//! and moves the pointer on, without looking at where the array ends. With
//! more instances than the array holds (far views dense with objects), it
//! writes past the end, over the pointer itself and what lies after it, and
//! the title faults later in what was overwritten.
//!
//! The append goes through a detour that first reads the pointer. It calls
//! the title's function only while the pointer is on a record of the array
//! with at least [`HELD_BACK`] records after it; otherwise the instance is
//! left out of the list for that frame (both known callers ignore what the
//! append returns) and the skip is counted. The records held back are for
//! the appends already past the check on other threads: at most
//! [`HELD_BACK`] are let through at once, the others are left out too.
//!
//! Off by default: it cannot undo what an overflow before it was placed
//! wrote, and it assumes the append is the only writer that moves the
//! pointer forward. Nothing is placed unless the function's first bytes are
//! those the table names and the array lies whole in the image.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use leonida_game::hooks::InstanceList;

/// The bytes of one record.
const STRIDE: usize = 32;
/// The records the array has, as measured in the image the table is for.
const RECORDS: usize = 47_500;
/// Records kept free for the appends let through at the same time, and the
/// most let through at once.
const HELD_BACK: usize = 256;
/// The skips said after the first: every this many.
const SAY_EVERY: u64 = 1_000;

/// The array as mapped: its first record, the first record held back, and
/// the next-record pointer (right after the last record).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bounds {
    append: usize,
    first: usize,
    held: usize,
    next_at: usize,
}

impl Bounds {
    /// The table's places in the image at `base` of `size` bytes, if the
    /// function's first bytes and the whole array with its pointer lie in
    /// the image, aligned, of the size measured.
    fn of(base: usize, size: usize, table: &InstanceList) -> Option<Bounds> {
        let end = base.checked_add(size)?;
        let append = base.checked_add(table.append.rva)?;
        let first = base.checked_add(table.first)?;
        let next_at = base.checked_add(table.next_at)?;
        let bytes = next_at.checked_sub(first)?;
        let fits = base != 0
            && append.checked_add(table.append.entry.len())? <= end
            && next_at.checked_add(size_of::<usize>())? <= end
            && first.is_multiple_of(align_of::<usize>())
            && next_at.is_multiple_of(align_of::<AtomicUsize>())
            && bytes == RECORDS * STRIDE;
        fits.then(|| Bounds { append, first, held: next_at - HELD_BACK * STRIDE, next_at })
    }

    /// Whether an append may write at `next` (the pointer as read).
    fn admits(&self, next: usize) -> Result<(), Skip> {
        if (self.first..self.held).contains(&next) && (next - self.first).is_multiple_of(STRIDE) {
            Ok(())
        } else if (self.held..=self.next_at).contains(&next) && (next - self.held).is_multiple_of(STRIDE) {
            Err(Skip::Full)
        } else {
            Err(Skip::Pointer)
        }
    }
}

/// Why an append was left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Skip {
    /// The array has only the records held back left.
    Full,
    /// The pointer is on no record of the array (already overwritten).
    Pointer,
    /// [`HELD_BACK`] appends are under way on other threads.
    Busy,
}

/// One append let through: counted in `inside` until it returns.
struct Inside<'a>(&'a AtomicUsize);

impl<'a> Inside<'a> {
    fn enter(inside: &'a AtomicUsize) -> Result<Inside<'a>, Skip> {
        inside
            .fetch_update(Ordering::Acquire, Ordering::Relaxed, |n| (n < HELD_BACK).then_some(n + 1))
            .map(|_| Inside(inside))
            .map_err(|_| Skip::Busy)
    }
}

impl Drop for Inside<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// Calls `append` for `instance` if the array has room past the records
/// held back. The pointer is read only after this append is counted in
/// `inside`, so the appends that could each move it on are at most those
/// counted.
fn guarded(
    bounds: &Bounds,
    inside: &AtomicUsize,
    next: impl FnOnce() -> usize,
    append: impl FnOnce(usize) -> usize,
    instance: usize,
) -> Result<usize, Skip> {
    let _inside = Inside::enter(inside)?;
    bounds.admits(next())?;
    Ok(append(instance))
}

/// Whether the `n`th skip (from 1) is said.
fn said(n: u64) -> bool {
    n == 1 || (n != 0 && n.is_multiple_of(SAY_EVERY))
}

static BOUNDS: OnceLock<Bounds> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static INSIDE: AtomicUsize = AtomicUsize::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);

fn skipped(why: Skip) -> usize {
    let n = SKIPPED.fetch_add(1, Ordering::Relaxed) + 1;
    if said(n) {
        tracing::warn!(
            ?why,
            "instance list: an instance was left out of the title's full list instead of being written past its end; \
             {n} so far"
        );
    }
    0
}

extern "system" fn append(instance: usize) -> usize {
    let (Some(bounds), original) = (BOUNDS.get(), ORIGINAL.load(Ordering::Acquire)) else { return 0 };
    if original == 0 {
        return 0;
    }
    // SAFETY: stored by the detour, the function as it was, with this signature.
    let original: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(original) };
    guarded(
        bounds,
        &INSIDE,
        // SAFETY: the pointer-sized, aligned next-record pointer inside the
        // image (`Bounds::of`); the title moves it on with plain stores.
        || unsafe { AtomicUsize::from_ptr(bounds.next_at as *mut usize) }.load(Ordering::Acquire),
        |instance| original(instance),
        instance,
    )
    .unwrap_or_else(skipped)
}

/// With `LEONIDA_INSTANCE_LIST_GUARD` on, detours the title's append to its
/// instance list in the image at `base` of `size` bytes, if it is a build
/// the table is for. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize, size: usize) {
    if !leonida_core::switch::on("LEONIDA_INSTANCE_LIST_GUARD") {
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.instance_list) else {
        tracing::warn!("instance list: no table for this build, LEONIDA_INSTANCE_LIST_GUARD does nothing");
        return;
    };
    let Some(bounds) = Bounds::of(base, size, &table) else {
        tracing::warn!("instance list: the table does not fit this image, nothing placed");
        return;
    };
    // SAFETY: inside the image (`Bounds::of`); a read of its code.
    let entry = unsafe { std::slice::from_raw_parts(bounds.append as *const u8, table.append.entry.len()) };
    if entry != table.append.entry {
        tracing::warn!("instance list: title+{:#x} is not the code the table names, nothing placed", table.append.rva);
        return;
    }
    if BOUNDS.set(bounds).is_err() {
        return;
    }
    // SAFETY: the entry was compared above (whole instructions, no relative
    // operand); `append` has the function's signature; no title code runs yet.
    match unsafe {
        leonida_loader::detour(
            bounds.append,
            table.append.entry,
            table.append.rip_relative,
            append as *const () as usize,
            &ORIGINAL,
        )
    } {
        Ok(()) => tracing::info!(
            "instance list: bounded ({RECORDS} records, the last {HELD_BACK} kept for appends under way) \
             (LEONIDA_INSTANCE_LIST_GUARD)"
        ),
        Err(e) => tracing::warn!("instance list: the append at title+{:#x} not detoured: {e}", table.append.rva),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RETAIL: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
    const BASE: usize = 0x7ff6_0000_0000;
    const SIZE: usize = 0x957_f178;

    fn table() -> InstanceList {
        leonida_game::hooks::hooks(RETAIL).and_then(|h| h.instance_list).expect("retail table")
    }

    fn bounds() -> Bounds {
        Bounds::of(BASE, SIZE, &table()).expect("fits")
    }

    #[test]
    fn the_retail_table_is_one_array_of_its_measured_size() {
        let t = table();
        assert_eq!(t.next_at - t.first, RECORDS * STRIDE);
        assert!(t.append.entry.len() >= 5);
        assert!(t.append.rip_relative.is_empty());
        let b = bounds();
        assert_eq!((b.first, b.next_at), (BASE + t.first, BASE + t.next_at));
        assert_eq!((b.held - b.first) / STRIDE, RECORDS - HELD_BACK);
    }

    #[test]
    fn a_table_that_does_not_fit_the_image_places_nothing() {
        let t = table();
        for (base, size) in [(0, SIZE), (BASE, SIZE - 1), (BASE, t.first), (usize::MAX - 7, SIZE), (BASE + 4, SIZE)] {
            assert_eq!(Bounds::of(base, size, &t), None, "{base:#x}+{size:#x}");
        }
        for first in [t.first + 8, t.first - STRIDE, t.first + STRIDE, t.next_at + STRIDE, usize::MAX] {
            assert_eq!(Bounds::of(BASE, SIZE, &InstanceList { first, ..t }), None, "{first:#x}");
        }
        for next_at in [t.next_at + 4, usize::MAX] {
            assert_eq!(Bounds::of(BASE, SIZE, &InstanceList { next_at, ..t }), None, "{next_at:#x}");
        }
        let mut far = t;
        far.append.rva = SIZE - 3;
        assert_eq!(Bounds::of(BASE, SIZE, &far), None);
    }

    #[test]
    fn only_a_record_before_those_held_back_is_written() {
        let b = bounds();
        for next in [b.first, b.first + STRIDE, b.held - STRIDE] {
            assert_eq!(b.admits(next), Ok(()), "{next:#x}");
        }
        for next in [b.held, b.held + STRIDE, b.next_at] {
            assert_eq!(b.admits(next), Err(Skip::Full), "{next:#x}");
        }
        for next in [0, b.first - STRIDE, b.first + 1, b.held - 1, b.held + 1, b.next_at + STRIDE, usize::MAX] {
            assert_eq!(b.admits(next), Err(Skip::Pointer), "{next:#x}");
        }
    }

    #[test]
    fn a_skipped_append_never_calls_the_title() {
        let b = bounds();
        let inside = AtomicUsize::new(0);
        for next in [0, b.held, b.next_at, usize::MAX] {
            let result = guarded(&b, &inside, || next, |_| panic!("the title's append was called"), 7);
            assert!(result.is_err());
            assert_eq!(skipped(result.unwrap_err()), 0);
            assert_eq!(inside.load(Ordering::Relaxed), 0);
        }
        assert_eq!(guarded(&b, &inside, || b.first, |i| i + 1, 41), Ok(42));
        assert_eq!(inside.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn at_most_the_records_held_back_are_under_way_at_once() {
        let b = bounds();
        let inside = AtomicUsize::new(0);
        let held: Vec<_> = (0..HELD_BACK).map(|_| Inside::enter(&inside).unwrap()).collect();
        // Refused before the pointer is read.
        assert_eq!(guarded(&b, &inside, || panic!("read"), |_| panic!("called"), 0), Err(Skip::Busy));
        drop(held);
        assert_eq!(inside.load(Ordering::Relaxed), 0);
        // An append the title makes from inside one is counted too.
        let nested = guarded(
            &b,
            &inside,
            || b.first,
            |i| {
                assert_eq!(inside.load(Ordering::Relaxed), 1);
                guarded(&b, &inside, || b.first, |j| j + 1, i).unwrap()
            },
            1,
        );
        assert_eq!(nested, Ok(2));
        assert_eq!(inside.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn the_first_skip_and_then_every_thousandth_are_said() {
        assert!(said(1));
        assert!(!said(0) && !said(2) && !said(999));
        assert!(said(1_000) && said(2_000));
    }
}
