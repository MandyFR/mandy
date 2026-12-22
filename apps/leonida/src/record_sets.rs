//! The title's record sets, kept from growing past what their 16-bit sizes
//! hold (`leonida_game::hooks::RecordSets`, `LEONIDA_RECORD_SET_GUARD`).
//!
//! The title keeps some of an object's state as a set of records of a few
//! dozen bytes, newest first, in one block that grows with them. The set's
//! sizes are 16-bit, but a new capacity is worked out in 32 bits and cut when
//! it is stored: a set that would need 0x10000 bytes is given a capacity of
//! 0, and the next records are written up to 64 KiB before its block. Sets
//! stay small because a record of a kind already there takes the place of the
//! old one; one kind (0x1A, 48 bytes) is left out of that, so a set that is
//! given one again and again reaches the limit after some 1,360 of them, in a
//! long session, and whatever lies before the block is overwritten.
//!
//! Before each record of that kind goes in, the set's size is looked at. One
//! about to pass [`NEAR`] first loses the oldest of its records of that kind,
//! down to [`KEEP`], by the title's own function for dropping a record (it
//! gives back what the record holds) and its own for closing the gaps, on the
//! thread that is adding the record: the title runs both of them there itself
//! when a set is full. A set whose records do not add up is left alone.
//!
//! On by default: until then a push costs one comparison, and what is dropped
//! is what the overflow would have lost with other memory.
//! `LEONIDA_RECORD_SET_GUARD=0` (or `off`) leaves the title's code. Nothing is
//! placed unless the code the table names is there.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use leonida_game::hooks::RecordSets;
use leonida_loader::callhook::{Regs, hook_entry};

/// The most bytes of records a set may hold with the new one. A capacity
/// grows by 0x100 or to what is needed, whichever is more, so 0x10000 is
/// asked for only past 0xFF00; the rest is room for records of other kinds.
const NEAR: usize = 0xFC00;
/// What a set that reached [`NEAR`] keeps.
const KEEP: usize = 0x8000;
/// The kind that is never replaced, and its record's bytes.
const KIND: u8 = 0x1A;
const SIZE: usize = 0x30;
/// In a record: its bytes, and its kind (0: dropped). A record's head is
/// [`HEAD`] bytes.
const SIZE_AT: usize = 0xE;
const KIND_AT: usize = 0xF;
const HEAD: usize = 0x10;
/// In a set: its block, records, bytes used (at the block's end) and
/// capacity.
const BLOCK_AT: usize = 0x8;
const COUNT_AT: usize = 0x24;
const USED_AT: usize = 0x26;
const CAPACITY_AT: usize = 0x28;

struct At {
    drop_record: usize,
    close_gaps: usize,
}

static AT: OnceLock<At> = OnceLock::new();
/// Sets relieved, and the records they lost.
static RELIEVED: AtomicU64 = AtomicU64::new(0);
static LOST: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// Whether this thread is relieving a set (plain data: no destructor).
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

/// A set's fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Set {
    block: usize,
    count: usize,
    used: usize,
    capacity: usize,
}

impl Set {
    /// # Safety
    /// `at` is a live set.
    unsafe fn read(at: usize) -> Self {
        // SAFETY: the caller's set; its fields are aligned.
        unsafe {
            let short = |offset: usize| usize::from(((at + offset) as *const u16).read());
            Self {
                block: ((at + BLOCK_AT) as *const usize).read(),
                count: short(COUNT_AT),
                used: short(USED_AT),
                capacity: short(CAPACITY_AT),
            }
        }
    }

    /// The records' bytes, newest first; `None` for sizes that do not hold
    /// together.
    fn bytes(&self) -> Option<std::ops::Range<usize>> {
        let end = self.block.checked_add(self.capacity)?;
        (self.block != 0 && self.used <= self.capacity && self.count * HEAD <= self.used).then(|| end - self.used..end)
    }
}

/// How many of the newest records of [`KIND`] in `records` (a set's bytes,
/// `count` records) stay for the rest to take [`KEEP`] bytes or less with
/// what is not of that kind; `None` when none has to go, or when the records
/// do not end where the set does.
fn stay(records: &[u8], count: usize) -> Option<usize> {
    let (mut at, mut others, mut ours) = (0, 0, 0);
    for _ in 0..count {
        let head = records.get(at..at + HEAD)?;
        let size = usize::from(head[SIZE_AT]);
        if size < HEAD {
            return None;
        }
        match head[KIND_AT] {
            0 => {}
            KIND if size == SIZE => ours += 1,
            _ => others += size,
        }
        at += size;
    }
    if at != records.len() || others + ours * SIZE + SIZE <= NEAR {
        return None;
    }
    let stay = KEEP.saturating_sub(others) / SIZE;
    (stay < ours).then_some(stay)
}

/// Drops the oldest records of [`KIND`] of the set at `at` when one more
/// would take it past [`NEAR`], then closes the gaps. Returns how many went.
///
/// # Safety
/// `at` is a live set only this thread uses now; `drop_record` marks the
/// record given to it dropped (its kind 0) without moving any, and
/// `close_gaps` takes dropped records out of the set given to it.
unsafe fn relieve(at: usize, drop_record: impl Fn(usize), close_gaps: impl FnOnce(usize)) -> usize {
    // SAFETY: the caller's set.
    let set = unsafe { Set::read(at) };
    if set.used + SIZE <= NEAR {
        return 0;
    }
    let Some(range) = set.bytes() else { return 0 };
    // SAFETY: the records lie in the set's own block, at its end; the slice is let go before any changes.
    let stay = stay(unsafe { std::slice::from_raw_parts(range.start as *const u8, range.len()) }, set.count);
    let mut lost = 0;
    if let Some(stay) = stay {
        let (mut record, mut seen) = (range.start, 0);
        for _ in 0..set.count {
            // SAFETY: `stay` found every record whole inside the block, and dropping one moves none.
            let (size, kind) = unsafe { (((record + SIZE_AT) as *const u8).read(), ((record + KIND_AT) as *const u8).read()) };
            if kind == KIND && usize::from(size) == SIZE {
                seen += 1;
                if seen > stay {
                    drop_record(record);
                    lost += 1;
                }
            }
            record += usize::from(size);
        }
        close_gaps(at);
    }
    lost
}

/// Runs before the title adds a record of [`KIND`] to the set in rcx.
unsafe extern "C" fn before_push(regs: *mut Regs) {
    // SAFETY: the thunk's saved registers; rcx is the set the title is about to write to.
    let set = unsafe { (*regs).rcx } as usize;
    // SAFETY: as above.
    if unsafe { ((set + USED_AT) as *const u16).read() } as usize + SIZE <= NEAR || BUSY.get() {
        return;
    }
    let Some(to) = AT.get() else { return };
    BUSY.set(true);
    type OfTitle = unsafe extern "system" fn(usize);
    // SAFETY: the title's own two functions (their code was compared), each of one pointer, on the thread that owns
    // the set now.
    let lost = unsafe {
        let drop_record: OfTitle = std::mem::transmute(to.drop_record);
        let close_gaps: OfTitle = std::mem::transmute(to.close_gaps);
        relieve(set, |record| drop_record(record), |set| close_gaps(set))
    };
    BUSY.set(false);
    if lost > 0 {
        let all = LOST.fetch_add(lost as u64, Ordering::Relaxed) + lost as u64;
        let n = RELIEVED.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::warn!(
                "record sets: a set about to pass its 16-bit size lost its {lost} oldest records instead of writing \
                 over other memory; {n} sets, {all} records so far (LEONIDA_RECORD_SET_GUARD)"
            );
        }
    }
}

/// Places the guard in the image at `base` if there is a table for its
/// build and the switch has not turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_RECORD_SET_GUARD") {
        tracing::info!("record sets: not guarded (LEONIDA_RECORD_SET_GUARD)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.record_sets) else {
        return;
    };
    // SAFETY: mapped code of the image the table is for; no title code runs yet.
    let known = |f: &leonida_game::hooks::Function| unsafe { f.entry.read(base + f.rva) }.is_some();
    if !(table.code().iter().all(known) && known(&table.push)) {
        tracing::warn!("record sets: the title's code is not the one the table names; not guarded");
        return;
    }
    let _ = AT.set(At { drop_record: base + table.drop_record.rva, close_gaps: base + table.close_gaps.rva });
    // SAFETY: a function's entry of this exact image (compared): whole instructions, none of them relative, and no
    // branch enters them but at the first; no title code runs yet.
    match unsafe { hook_entry(base + table.push.rva, &table.push.entry, before_push) } {
        Ok(()) => tracing::info!("hook: the title's record sets are kept inside their 16-bit sizes (LEONIDA_RECORD_SET_GUARD)"),
        Err(e) => tracing::warn!("record sets: not guarded ({e})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    fn table() -> RecordSets {
        leonida_game::hooks::hooks(BUILD).and_then(|h| h.record_sets).expect("the build's entry")
    }

    /// A set of our own with a block of `capacity` bytes, and the title's two functions as they work on it.
    struct Fake {
        set: Box<[u64; 6]>,
        block: Vec<u8>,
    }

    impl Fake {
        /// Records from the newest to the oldest, as (size, kind); the first eight bytes of each say its place.
        fn new(capacity: usize, records: &[(u8, u8)]) -> Self {
            let mut block = vec![0xEEu8; capacity];
            let used: usize = records.iter().map(|r| usize::from(r.0)).sum();
            let mut at = capacity - used;
            for (i, &(size, kind)) in records.iter().enumerate() {
                block[at..at + 8].copy_from_slice(&(i as u64).to_le_bytes());
                block[at + SIZE_AT] = size;
                block[at + KIND_AT] = kind;
                at += usize::from(size);
            }
            let mut fake = Self { set: Box::new([0; 6]), block };
            fake.set[BLOCK_AT / 8] = fake.block.as_ptr() as u64;
            fake.write(records.len(), used, capacity);
            fake
        }

        fn write(&mut self, count: usize, used: usize, capacity: usize) {
            let at = self.set.as_mut_ptr() as usize;
            for (offset, value) in [(COUNT_AT, count), (USED_AT, used), (CAPACITY_AT, capacity)] {
                // SAFETY: fields of our own set.
                unsafe { ((at + offset) as *mut u16).write(value as u16) };
            }
        }

        fn at(&self) -> usize {
            self.set.as_ptr() as usize
        }

        /// The places of the records left, newest first, with their kinds.
        fn left(&self) -> Vec<(u64, u8)> {
            // SAFETY: our own set.
            let set = unsafe { Set::read(self.at()) };
            let mut at = set.capacity - set.used;
            (0..set.count)
                .map(|_| {
                    let found = (u64::from_le_bytes(self.block[at..at + 8].try_into().unwrap()), self.block[at + KIND_AT]);
                    at += usize::from(self.block[at + SIZE_AT]);
                    found
                })
                .collect()
        }

        fn relieve(&mut self) -> usize {
            let at = self.at();
            let this = std::cell::RefCell::new(self);
            let dropped = |record: usize| {
                let mut this = this.borrow_mut();
                let place = record - this.block.as_ptr() as usize;
                assert_eq!(this.block[place + KIND_AT], KIND);
                this.block[place + KIND_AT] = 0;
            };
            let close = |set: usize| {
                let mut this = this.borrow_mut();
                assert_eq!(set, this.at());
                // SAFETY: our own set.
                let set = unsafe { Set::read(set) };
                let (mut at, mut kept) = (set.capacity - set.used, Vec::new());
                let mut count = 0;
                for _ in 0..set.count {
                    let size = usize::from(this.block[at + SIZE_AT]);
                    if this.block[at + KIND_AT] != 0 {
                        kept.extend_from_slice(&this.block[at..at + size]);
                        count += 1;
                    }
                    at += size;
                }
                let from = set.capacity - kept.len();
                this.block[from..].copy_from_slice(&kept);
                this.write(count, kept.len(), set.capacity);
            };
            // SAFETY: our own set and block, used by this thread alone.
            unsafe { relieve(at, dropped, close) }
        }
    }

    #[test]
    fn a_set_with_room_is_left_as_it_is() {
        let records = vec![(SIZE as u8, KIND); (NEAR - SIZE) / SIZE];
        let mut fake = Fake::new(0xFFE0, &records);
        assert_eq!(fake.relieve(), 0);
        assert_eq!(fake.left().len(), records.len());
    }

    #[test]
    fn a_full_set_keeps_its_newest_records_and_every_other_kind() {
        // Another kind at the very end (the oldest) and in the middle; one record already dropped.
        let mut records = vec![(SIZE as u8, KIND); 1344];
        records[700] = (0x20, 0x05);
        records[701] = (SIZE as u8, 0);
        records.push((0x28, 0x0D));
        let mut fake = Fake::new(0xFFE0, &records);
        let ours = 1342;
        let lost = fake.relieve();
        let left = fake.left();
        assert_eq!(lost, ours - (KEEP - 0x20 - 0x28) / SIZE);
        assert_eq!(left.len(), ours - lost + 2);
        assert!(left.contains(&(700, 0x05)) && left.contains(&(1344, 0x0D)));
        // The newest of the kind stay, in their order.
        let kept: Vec<u64> = left.iter().filter(|r| r.1 == KIND).map(|r| r.0).collect();
        assert_eq!(kept, (0..(ours - lost) as u64).collect::<Vec<_>>());
        // SAFETY: our own set.
        assert!(unsafe { Set::read(fake.at()) }.used <= KEEP);
        assert_eq!(fake.relieve(), 0, "and there is room again");
    }

    #[test]
    fn a_set_whose_records_do_not_add_up_is_left_alone() {
        let records = vec![(SIZE as u8, KIND); 1344];
        // A record of no size, one that runs past the end, sizes that do not hold together.
        for broken in 0..4 {
            let mut fake = Fake::new(0xFFE0, &records);
            let first = 0xFFE0 - 1344 * SIZE;
            match broken {
                0 => fake.block[first + SIZE_AT] = 0,
                1 => fake.block[first + 5 * SIZE + SIZE_AT] = 0xFF,
                2 => fake.write(1344, 1344 * SIZE, 0x00E0),
                _ => fake.write(9999, 1344 * SIZE, 0xFFE0),
            }
            let before = fake.block.clone();
            assert_eq!(fake.relieve(), 0, "{broken}");
            assert!(fake.block == before, "{broken}");
        }
    }

    /// The limit and the title's growth: a capacity asked for is what is needed or 0x100 more than the last, and it
    /// is kept in 16 bits.
    #[test]
    fn a_capacity_never_wraps_below_the_limit() {
        let grown = |capacity: usize, needed: usize| needed.max(capacity + 0x100);
        for capacity in (0..=NEAR).step_by(0x10) {
            for needed in [capacity + 0x10, NEAR] {
                if needed > capacity && needed <= NEAR {
                    assert!(grown(capacity, needed) <= 0xFFFF, "{capacity:#x} {needed:#x}");
                }
            }
        }
        assert!(NEAR + 4 * SIZE <= 0xFF00, "room for records of other kinds");
        assert!(KEEP < NEAR);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read, and no byte of it is said:
    /// the code adds records of the kind and the size this module counts.
    #[test]
    fn the_guarded_function_adds_this_kind_and_size() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let t = table();
        for f in t.code().iter().chain([&t.push]) {
            let found = leonida_core::title_code::in_file(&file, f.rva, f.entry.length()).expect("in the file");
            assert!(f.entry.is(found), "title+{:#x}", f.rva);
        }
        let code = leonida_core::title_code::in_file(&file, t.push.rva, 0x20).expect("in the file");
        let mut set = std::collections::HashMap::new();
        for i in Decoder::with_ip(64, code, 0, DecoderOptions::NONE).iter() {
            if i.mnemonic() == Mnemonic::Mov && i.op_count() == 2 && i.op1_kind() == iced_x86::OpKind::Immediate8 {
                set.insert(i.op0_register(), i.immediate8());
            }
        }
        assert_eq!(set.get(&Register::R8L), Some(&KIND));
        assert_eq!(set.get(&Register::R9L).map(|&more| usize::from(more) + HEAD), Some(SIZE));
    }
}
