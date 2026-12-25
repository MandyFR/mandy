//! The title's list of the instances a frame sees, kept within its room
//! (`leonida_game::hooks::InstanceList`), with `LEONIDA_INSTANCE_LIST_GUARD`
//! (on).
//!
//! The list is a fixed array of 47,500 records of 32 bytes, with the pointer
//! to the next free one right behind the last. The title adds to it in two
//! places, one record at a time and what one visibility job found at once (up
//! to 320), and looks at where the array ends in neither. With more instances
//! than it holds (far views dense with objects) the record past the end lands
//! on the pointer itself, the next goes where that says, and the title faults
//! later in what was overwritten. The list of the jobs' batches, 5,500 places
//! with their count right behind, is as unguarded: a batch past its end looks
//! for a free place on the count, and never finds one.
//!
//! Both functions are entered here first. A record that has no room is left
//! out, and a batch is cut to the room left; what is left out is not drawn in
//! that frame. Below the limits nothing changes. (What the first function
//! returns is dropped by both its callers; the batch is on its caller's own
//! stack, which is done with it at the return.)
//!
//! The places a call needs are counted as taken before it reads how full the
//! list is, until it returns: whichever of several threads reads last thus
//! counts all the others, and no place of the list is kept free for them.
//!
//! Nothing is placed unless both functions begin with the code the table names
//! and the lists lie whole in the image. Adapted from GPL-3.0-or-later ports
//! (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed, Ordering::SeqCst};

use leonida_game::hooks::InstanceList;

/// The bytes of one record, and of one batch's place.
const RECORD: usize = 32;
const BATCH: usize = 16;
/// The records and the batches there is room for, as measured in the image the
/// table is for.
const RECORDS: usize = 47_500;
const BATCHES: usize = 5_500;
/// In a job's batch: where the number of its records is (u32).
const FOUND_AT: usize = 4;

/// The two lists as mapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Lists {
    /// The first record, the next-record pointer right after the last, and how
    /// many there are.
    first: usize,
    next_at: usize,
    records: usize,
    /// The count (u32) of the batches, and the most there are.
    batches_at: usize,
    batches: usize,
    /// In a job's settings, the pointer to the next-record pointer of the list
    /// the job adds to.
    settings_next_at: usize,
}

impl Lists {
    /// The table's lists in the image at `base` of `size` bytes, if they and
    /// the beginnings of the two functions lie in it, aligned, and each list is
    /// of the size measured.
    fn of(base: usize, size: usize, table: &InstanceList) -> Option<Lists> {
        let end = base.checked_add(size)?;
        let inside = |rva: usize, len: usize| {
            let at = base.checked_add(rva)?;
            (at.checked_add(len)? <= end).then_some(at)
        };
        for function in [&table.append, &table.batch] {
            inside(function.rva, function.entry.length())?;
        }
        let (first, next_at) = (inside(table.first, 0)?, inside(table.next_at, size_of::<usize>())?);
        let (batches, batches_at) = (inside(table.batches, 0)?, inside(table.batches_used, size_of::<u32>())?);
        let sound = base != 0
            && first.is_multiple_of(align_of::<usize>())
            && next_at.is_multiple_of(align_of::<AtomicUsize>())
            && batches_at.is_multiple_of(align_of::<AtomicU32>())
            && next_at.checked_sub(first)? == RECORDS * RECORD
            && batches_at.checked_sub(batches)? == BATCHES * BATCH;
        sound.then_some(Lists {
            first,
            next_at,
            records: RECORDS,
            batches_at,
            batches: BATCHES,
            settings_next_at: table.settings_next_at,
        })
    }

    /// How many records are in the list whose next goes to `next`. A pointer
    /// that is on none of its places (it was written over) counts as full.
    fn used(&self, next: usize) -> usize {
        match next.checked_sub(self.first) {
            Some(bytes) if bytes.is_multiple_of(RECORD) => (bytes / RECORD).min(self.records),
            _ => self.records,
        }
    }

    /// Up to `wanted` records of the list, at least one.
    fn claim_records<'a>(&self, taken: &'a Taken, wanted: usize) -> Option<Claim<'a>> {
        Claim::take(&taken.records, self.records, wanted, || {
            // SAFETY: the aligned pointer in the image ([`Lists::of`]), which
            // the title changes whole.
            self.used(unsafe { AtomicUsize::from_ptr(self.next_at as *mut usize) }.load(SeqCst))
        })
    }

    /// One place among the batches.
    fn claim_batch<'a>(&self, taken: &'a Taken) -> Option<Claim<'a>> {
        Claim::take(&taken.batches, self.batches, 1, || {
            // SAFETY: as in [`Self::claim_records`].
            unsafe { AtomicU32::from_ptr(self.batches_at as *mut u32) }.load(SeqCst) as usize
        })
    }

    /// One record added by `add`, if there is room for it.
    fn one(&self, taken: &Taken, add: impl FnOnce() -> usize) -> Option<usize> {
        let _claim = self.claim_records(taken, 1)?;
        Some(add())
    }

    /// The batch `found` of `job` added by `add`, cut to the room there is. How
    /// many of its records were left out, and what `add` returned.
    ///
    /// # Safety
    /// `job` and `batch` are what the title gives its function: the first word
    /// of `job` is the address of its settings, and `batch` is the caller's own,
    /// with its count at [`FOUND_AT`].
    unsafe fn batch(&self, taken: &Taken, job: *const usize, batch: *mut u8, add: impl FnOnce() -> usize) -> (u32, usize) {
        let count = batch.wrapping_add(FOUND_AT).cast::<u32>();
        // SAFETY: this function's contract; the title's function reads the
        // same words.
        let (list, found) = unsafe { (*((*job).wrapping_add(self.settings_next_at) as *const usize), *count) };
        if list != self.next_at || found == 0 {
            // (Another list, or nothing.)
            return (0, add());
        }
        let place = self.claim_batch(taken);
        let records = place.as_ref().and_then(|_| self.claim_records(taken, found as usize));
        let kept = records.as_ref().map_or(0, |claim| claim.places as u32);
        if kept < found {
            // SAFETY: as above. With none, the function does nothing.
            unsafe { *count = kept };
        }
        (found - kept, add())
    }
}

/// The places the calls under way have taken.
struct Taken {
    records: AtomicUsize,
    batches: AtomicUsize,
}

impl Taken {
    const fn none() -> Taken {
        Taken { records: AtomicUsize::new(0), batches: AtomicUsize::new(0) }
    }
}

/// Places of a list taken by one call, until it is over.
struct Claim<'a> {
    taken: &'a AtomicUsize,
    places: usize,
}

impl<'a> Claim<'a> {
    /// Up to `wanted` places of a list of `most`, at least one. `used` says how
    /// many are in it; it is asked once this call's own are counted, so a call
    /// that is over is in the list, and one under way in `taken` (or in both,
    /// which only leaves more out).
    fn take(taken: &'a AtomicUsize, most: usize, wanted: usize, used: impl Fn() -> usize) -> Option<Claim<'a>> {
        let mut places = wanted;
        while places != 0 {
            let others = taken.fetch_add(places, SeqCst);
            let claim = Claim { taken, places };
            let room = most.saturating_sub(others.saturating_add(used()));
            if room >= places {
                return Some(claim);
            }
            drop(claim);
            places = room;
        }
        None
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.taken.fetch_sub(self.places, SeqCst);
    }
}

static LISTS: OnceLock<Lists> = OnceLock::new();
static TAKEN: Taken = Taken::none();
/// The title's functions as they were.
static APPEND: AtomicUsize = AtomicUsize::new(0);
static ADD_BATCH: AtomicUsize = AtomicUsize::new(0);

/// Whether the count of what was left out, `before` and now `after`, is said:
/// at the first, then each time it has doubled.
fn said(before: u64, after: u64) -> bool {
    before.checked_ilog2() != after.checked_ilog2()
}

#[cold]
fn left_out(records: u32) {
    static LEFT_OUT: AtomicU64 = AtomicU64::new(0);
    let before = LEFT_OUT.fetch_add(u64::from(records), Relaxed);
    let after = before + u64::from(records);
    if said(before, after) {
        tracing::warn!(
            "instance list: the title's list is full; {after} instances left out so far instead of written past its end, \
             not drawn in their frames (a shorter draw distance needs fewer)"
        );
    }
}

extern "system" fn append(instance: usize) -> usize {
    // SAFETY: stored by the detour ahead of any call, the function as it was,
    // with this signature.
    let original: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(APPEND.load(Acquire)) };
    let Some(lists) = LISTS.get() else { return original(instance) };
    lists.one(&TAKEN, || original(instance)).unwrap_or_else(|| {
        left_out(1);
        0
    })
}

extern "system" fn add_batch(job: *const usize, batch: *mut u8) -> usize {
    // SAFETY: as in [`append`].
    let original: extern "system" fn(*const usize, *mut u8) -> usize = unsafe { std::mem::transmute(ADD_BATCH.load(Acquire)) };
    let Some(lists) = LISTS.get() else { return original(job, batch) };
    // SAFETY: the title's own arguments.
    let (left, returned) = unsafe { lists.batch(&TAKEN, job, batch, || original(job, batch)) };
    if left != 0 {
        left_out(left);
    }
    returned
}

/// Unless `LEONIDA_INSTANCE_LIST_GUARD` is off, detours the title's two
/// functions that add to its instance list in the image at `base` of `size`
/// bytes, if it is a build the table is for. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize, size: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_INSTANCE_LIST_GUARD") {
        tracing::info!("instance list: not bounded (LEONIDA_INSTANCE_LIST_GUARD)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.instance_list) else {
        tracing::warn!("instance list: no table for this build, not bounded");
        return;
    };
    let Some(lists) = Lists::of(base, size, &table) else {
        tracing::warn!("instance list: the table does not fit this image, not bounded");
        return;
    };
    let places = [
        (&table.append, append as *const () as usize, &APPEND),
        (&table.batch, add_batch as *const () as usize, &ADD_BATCH),
    ];
    for (function, ..) in &places {
        // SAFETY: inside the image ([`Lists::of`]); a read of its code.
        if !unsafe { function.stands(base) } {
            tracing::warn!("instance list: title+{:#x} is not the code the table names, not bounded", function.rva);
            return;
        }
    }
    if LISTS.set(lists).is_err() {
        return;
    }
    for (function, hook, original) in places {
        // SAFETY: the entry was compared above (whole instructions, no relative
        // operand); the hook has the function's signature; no title code runs
        // yet. (Each hook works without the other.)
        if let Err(e) =
            unsafe { leonida_loader::detour(base + function.rva, &function.entry, function.rip_relative, hook, original) }
        {
            tracing::warn!("instance list: title+{:#x} not detoured: {e}", function.rva);
            return;
        }
    }
    tracing::info!("instance list: bounded, {RECORDS} records in {BATCHES} batches (LEONIDA_INSTANCE_LIST_GUARD)");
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

    #[test]
    fn the_retail_table_is_two_lists_of_their_measured_sizes() {
        let t = table();
        let lists = Lists::of(BASE, SIZE, &t).expect("fits");
        assert_eq!((lists.first, lists.next_at), (BASE + t.first, BASE + t.next_at));
        assert_eq!((lists.records, lists.batches), (0xb98c, 0x157c));
        for function in [t.append, t.batch] {
            assert!(function.entry.length() >= 5 && function.rip_relative.is_empty());
        }
    }

    /// Both functions of the player's own copy (`LEONIDA_GAME_DIR`) begin with the code the table names.
    #[test]
    fn the_functions_are_the_titles() {
        use leonida_core::title_code::{in_file, player_copy};
        let Some(file) = player_copy() else { return };
        for function in [table().append, table().batch] {
            let len = function.entry.length();
            assert!(function.entry.is(in_file(&file, function.rva, len).unwrap()), "{:#x}", function.rva);
        }
    }

    #[test]
    fn a_table_that_does_not_fit_the_image_places_nothing() {
        let t = table();
        for (base, size) in [(0, SIZE), (BASE, SIZE - 1), (BASE, t.first), (usize::MAX - 7, SIZE), (BASE + 4, SIZE)] {
            assert_eq!(Lists::of(base, size, &t), None, "{base:#x}+{size:#x}");
        }
        let changed: [fn(&mut InstanceList); 8] = [
            |t| t.first += 8,
            |t| t.first -= RECORD,
            |t| t.first = usize::MAX,
            |t| t.next_at += 4,
            |t| t.batches += BATCH,
            |t| t.batches_used += 4,
            |t| t.append.rva = SIZE - 3,
            |t| t.batch.rva = SIZE - 3,
        ];
        for (n, change) in changed.into_iter().enumerate() {
            let mut t = t;
            change(&mut t);
            assert_eq!(Lists::of(BASE, SIZE, &t), None, "{n}");
        }
    }

    #[test]
    fn a_pointer_on_none_of_the_places_counts_as_full() {
        let l = Lists::of(BASE, SIZE, &table()).unwrap();
        assert_eq!((l.used(l.first), l.used(l.first + 3 * RECORD), l.used(l.next_at)), (0, 3, RECORDS));
        // What a record past the end leaves there is an object's address.
        for next in [0, 0x2_6728_2200, l.first - RECORD, l.first + 1, l.next_at + RECORD, usize::MAX] {
            assert_eq!(l.used(next), RECORDS, "{next:#x}");
        }
    }

    #[test]
    fn a_claim_takes_what_is_left_and_gives_it_back() {
        let taken = AtomicUsize::new(0);
        let take = |wanted, used| Claim::take(&taken, 100, wanted, move || used);
        let places = |wanted, used| take(wanted, used).map(|claim| claim.places);
        assert_eq!((places(20, 80), places(20, 81), places(20, 100), places(1, 99)), (Some(20), Some(19), None, Some(1)));
        // One under way counts, though none of its records is in the list yet.
        let (first, second) = (take(20, 70).unwrap(), take(20, 70).unwrap());
        assert_eq!((first.places, second.places), (20, 10));
        assert!(take(1, 70).is_none());
        drop((first, second));
        assert_eq!(taken.load(Relaxed), 0);
    }

    #[test]
    fn what_is_left_out_is_said_at_the_first_and_as_it_doubles() {
        for (before, after, says) in [(0, 1, true), (1, 2, true), (2, 3, false), (3, 400, true), (400, 500, false)] {
            assert_eq!(said(before, after), says, "{before} to {after}");
        }
    }

    /// Lists of a test's own, of 100 records and 7 batches, laid out as the title's, and what its two functions do to
    /// them: they add unchecked.
    struct Title {
        words: Vec<AtomicUsize>,
    }

    const SOME: usize = 100;
    const FEW: usize = 7;
    /// The words of the records and, behind them, the pointer, what a record past the end writes over, the batches'
    /// count and the settings.
    const NEXT: usize = SOME * RECORD / 8;
    const COUNT: usize = NEXT + 8;
    const SETTINGS: usize = COUNT + 1;

    impl Title {
        fn new() -> Title {
            let title = Title { words: (0..SETTINGS + 2).map(|_| AtomicUsize::new(0)).collect() };
            title.words[NEXT].store(title.at(0), Relaxed);
            title.words[SETTINGS + 1].store(title.at(NEXT), Relaxed);
            title
        }

        fn at(&self, word: usize) -> usize {
            self.words[word].as_ptr() as usize
        }

        fn lists(&self) -> Lists {
            Lists {
                first: self.at(0),
                next_at: self.at(NEXT),
                records: SOME,
                batches_at: self.at(COUNT),
                batches: FEW,
                settings_next_at: 8,
            }
        }

        fn write(&self, at: usize) {
            // (The title would write there whatever it is.)
            let word = at.wrapping_sub(self.at(0)) / 8;
            assert!(word < NEXT, "a record past the end");
            assert_eq!(self.words[word].swap(1, SeqCst), 0, "a record's place taken twice");
        }

        fn append(&self) -> usize {
            let at = self.words[NEXT].fetch_add(RECORD, SeqCst);
            self.write(at);
            at
        }

        fn add_batch(&self, batch: &[u32; 4]) -> usize {
            let found = batch[1] as usize;
            if found != 0 {
                let at = self.words[NEXT].fetch_add(found * RECORD, SeqCst);
                (0..found).for_each(|n| self.write(at + n * RECORD));
                assert!(self.words[COUNT].fetch_add(1, SeqCst) < FEW, "a batch past the end");
            }
            found
        }

        /// A batch of `found` records through the guard: how many were left out.
        fn guarded(&self, taken: &Taken, found: u32) -> u32 {
            let job = [self.at(SETTINGS)];
            let mut batch = [320, found, 0, 0];
            let at = batch.as_mut_ptr();
            // SAFETY: a job and a batch of this test's, as the title's are.
            let (left, added) =
                unsafe { self.lists().batch(taken, job.as_ptr(), at.cast(), || self.add_batch(&*at.cast::<[u32; 4]>())) };
            assert_eq!(added as u32 + left, found);
            left
        }
    }

    #[test]
    fn a_full_list_takes_no_more_and_a_batch_is_cut() {
        let (title, taken) = (Title::new(), Taken::none());
        let lists = title.lists();
        assert_eq!(lists.one(&taken, || title.append()), Some(title.at(0)));
        assert_eq!((title.guarded(&taken, 40), title.guarded(&taken, 0), title.guarded(&taken, 50)), (0, 0, 0));
        // Nine are left.
        assert_eq!((title.guarded(&taken, 20), title.guarded(&taken, 3)), (11, 3));
        assert_eq!(lists.one(&taken, || panic!("the title's function was called")), None);
        assert_eq!((title.words[NEXT].load(Relaxed), title.words[COUNT].load(Relaxed)), (title.at(NEXT), 3));
        assert_eq!((taken.records.load(Relaxed), taken.batches.load(Relaxed)), (0, 0));

        // More batches than there are places for, with room among the records.
        let title = Title::new();
        assert_eq!((0..FEW + 2).map(|_| title.guarded(&taken, 2)).collect::<Vec<_>>(), [0, 0, 0, 0, 0, 0, 0, 2, 2]);
        // A job of another list is the title's own business.
        let title = Title::new();
        title.words[SETTINGS + 1].store(title.at(COUNT), Relaxed);
        title.words[COUNT].store(0, Relaxed);
        let (job, mut batch) = ([title.at(SETTINGS)], [0u32, 9_000, 0, 0]);
        // SAFETY: as in `guarded`.
        assert_eq!(unsafe { title.lists().batch(&taken, job.as_ptr(), batch.as_mut_ptr().cast(), || 5) }, (0, 5));
        assert_eq!(batch[1], 9_000);
    }

    /// Several threads at the end of the list at once: every place is taken once, none past the end.
    #[test]
    fn threads_at_the_end_of_the_list_share_what_is_left() {
        let taken = Taken::none();
        for round in 0..300 {
            let title = Title::new();
            let left = AtomicUsize::new(0);
            let start = std::sync::Barrier::new(4);
            std::thread::scope(|s| {
                for thread in 0..4u32 {
                    let (title, taken, left, start) = (&title, &taken, &left, &start);
                    s.spawn(move || {
                        start.wait();
                        for n in 0..12u32 {
                            let out = if thread == 0 {
                                u32::from(title.lists().one(taken, || title.append()).is_none())
                            } else if n % 6 == 0 {
                                title.guarded(taken, 17 + (round + thread) % 5)
                            } else {
                                0
                            };
                            left.fetch_add(out as usize, Relaxed);
                        }
                    });
                }
            });
            let wanted: u32 = 12 + (1..4).map(|thread| 2 * (17 + (round + thread) % 5)).sum::<u32>();
            let written = (title.words[NEXT].load(Relaxed) - title.at(0)) / RECORD;
            assert_eq!(written + left.load(Relaxed), wanted as usize, "round {round}");
            assert!(written <= SOME && title.words[COUNT].load(Relaxed) <= FEW);
            assert_eq!((taken.records.load(Relaxed), taken.batches.load(Relaxed)), (0, 0));
        }
    }
}
