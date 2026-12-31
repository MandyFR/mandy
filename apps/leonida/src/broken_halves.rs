//! What was fixed to an object that breaks in two goes over to its other half only by bones that are there
//! (`leonida_game::hooks::BrokenHalves`, `LEONIDA_BROKEN_HALVES`).
//!
//! The thing keeps the number of the bone it is fixed to. The title asks the first half for that bone's name, and the
//! other half for the bone of that name. A skeleton is made of up to 48 pieces, each with some of the bones, and is put
//! together anew when the object breaks, often of fewer pieces. The pieces left out are given back, but their addresses
//! stay in the skeleton, and the question does not look how many pieces or bones there are: a number from before walks
//! on into a piece that is gone (`0xc0000005`, reading at title+0x4da10d5). Everywhere else the title compares the
//! number with the count first.
//!
//! This one question compares it now. A number the skeleton has no bone for is answered with the name the title itself
//! takes there for a thing that is fixed to no bone. A half without a skeleton has no bone of any name, and the title
//! goes on to the next thing, as it does for a name that half does not know.
//!
//! The title asks the same as it makes what moves one part of an object (a door, a wheel): there it looks whether the
//! object's kind has such a part, and not whether its skeleton still has the bone. A part whose bone is gone is not made
//! now. The title has that answer itself, for a part the kind does not have, and goes on without it.
//!
//! Many other places ask it with a number nobody compared: one kept from before, or one of the object's kind. Where the
//! caller has a word for "none" (a bone without a name, or with nothing below it) it gets that, and everywhere else the
//! first bone, which every skeleton has. Not there: the poses of people and cars, whose skeletons do not shrink and which
//! ask thousands of times a frame, and one function that counts from the answer to its neighbours.
//!
//! Two more places take a number for granted, both seen in games with several players. One finds a bone by its name in one
//! half and notes something for the bone of the same number in the other: with no such bone there, nothing is noted now (a
//! number that is there may still be another bone, as before). The other puts the places of all bones into a table on its
//! stack, as long as the skeleton has bones, and reads it by numbers kept in a list: one that is too large becomes the first
//! bone's before the table is read.
//!
//! The log says who asked, by where in the title, for which number, and how many bones and pieces there are: a person's, a
//! car's and an object's are asked for in different places.
//!
//! On by default: a bone that is there is asked for as before. `LEONIDA_BROKEN_HALVES=0` (or `off`) leaves the title's
//! code. Nothing is placed unless the code the table names is there.

use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};

use leonida_game::hooks::BrokenHalves;

/// The title's two questions, what makes a part's, and whose skeleton that takes.
static BONE: AtomicUsize = AtomicUsize::new(0);
static NAMED: AtomicUsize = AtomicUsize::new(0);
static PART: AtomicUsize = AtomicUsize::new(0);
static SKELETON: AtomicUsize = AtomicUsize::new(0);
static NOTED: AtomicUsize = AtomicUsize::new(0);
static PLACES: AtomicUsize = AtomicUsize::new(0);
/// Answers given here.
static MISSING: AtomicU64 = AtomicU64::new(0);
/// Where the title is mapped, and how long its code and data are at most: an address in it is told by its offset.
static BASE: AtomicUsize = AtomicUsize::new(0);
const TITLE: usize = 0xC00_0000;

/// `(skeleton, number, out) -> the bone's record`; `out` gets a number the title does not use here.
type Bone = unsafe extern "system" fn(*const u8, i32, *mut u32) -> *const u8;
/// `(skeleton, out, name) -> found`: `out` gets whether, then the bone's number.
type Named = unsafe extern "system" fn(*const u8, *mut u8, u32) -> u8;
/// `(part, object, number, kind) -> made`.
type Part = unsafe extern "system" fn(*mut u8, *const u8, u32, *const u8) -> u8;
/// `(skeleton, number)`.
type Noted = unsafe extern "system" fn(*const u8, i32);
/// `(skeleton, 1, table, who has the list, 0)`.
type Places = unsafe extern "system" fn(*const u8, usize, *const Table, *mut u8, usize);
/// `(the object's, its own) -> skeleton`.
type Skeleton = unsafe extern "system" fn(usize, usize) -> *const u8;

/// Offsets in a skeleton: how many pieces it has, their addresses, how many bones; in a piece: how many bones.
const PIECES_AT: usize = 0x14;
const PIECE_AT: usize = 0x18;
const BONES_AT: usize = 0x1D4;
const PIECE_BONES_AT: usize = 0x6C;
const PIECE_RECORDS_AT: usize = 0x28;
/// In an object: the two its skeleton is looked for with.
const OBJECTS_AT: usize = 0x170;
const OWN_AT: usize = 0x1A0;
const MOST_PIECES: u32 = 48;
/// In who has it: how long the list is and where; in one of its entries, which are so long: the bone's number.
const LIST_LENGTH_AT: usize = 0x154;
const LIST_AT: usize = 0x158;
const LISTED: usize = 0x18;
const LISTED_NUMBER_AT: usize = 0x12;

/// The table for the places of a skeleton's bones, and how many it has room for.
#[repr(C)]
struct Table {
    at: *mut u8,
    length: u32,
}

/// A bone's record is 80 bytes, its name 1Ch in it. This one's name is 0, the title's for no bone.
#[repr(C, align(16))]
struct Record([u8; 80]);
static NO_BONE: Record = Record([0; 80]);

/// Whether the skeleton has a bone of this number.
///
/// # Safety
/// `skeleton` is null or one of the title's, and its pieces up to its count are there.
unsafe fn has(skeleton: *const u8, number: i32) -> bool {
    if skeleton.is_null() {
        return false;
    }
    // SAFETY: by the contract.
    unsafe {
        let (pieces, bones) = (skeleton.add(PIECES_AT).cast::<u32>().read(), skeleton.add(BONES_AT).cast::<i32>().read());
        if !(1..=MOST_PIECES).contains(&pieces) || !(0..bones).contains(&number) {
            return false;
        }
        let mut left = number as u32;
        for i in 0..pieces as usize {
            let piece = skeleton.add(PIECE_AT + 8 * i).cast::<*const u8>().read();
            if piece.is_null() {
                return false;
            }
            let bones = u32::from(piece.add(PIECE_BONES_AT).cast::<u16>().read());
            if left < bones {
                return !piece.add(PIECE_RECORDS_AT).cast::<*const u8>().read().is_null();
            }
            left -= bones;
        }
    }
    false
}

/// How many pieces and bones a skeleton says it has.
///
/// # Safety
/// As [`has`].
unsafe fn counts(skeleton: *const u8) -> (u32, i32) {
    if skeleton.is_null() {
        return (0, 0);
    }
    // SAFETY: by the contract.
    unsafe { (skeleton.add(PIECES_AT).cast::<u32>().read(), skeleton.add(BONES_AT).cast::<i32>().read()) }
}

/// The places in the title among `frames`, the nearest first, as offsets.
fn in_title(frames: &[*mut std::ffi::c_void], base: usize) -> Vec<String> {
    let offsets = frames.iter().filter_map(|&at| (at as usize).checked_sub(base).filter(|&at| at < TITLE));
    offsets.map(|at| format!("title+{at:#x}")).collect()
}

/// Counts an answer given here, and says so at the first, second, fourth, and so on.
///
/// # Safety
/// As [`has`].
unsafe fn missing(what: &str, skeleton: *const u8, number: i32) {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    let n = MISSING.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        let mut frames = [std::ptr::null_mut(); 12];
        // SAFETY: fills at most so many return addresses.
        let there = unsafe { RtlCaptureStackBackTrace(0, frames.len() as u32, frames.as_mut_ptr(), std::ptr::null_mut()) };
        let asked = in_title(&frames[..usize::from(there)], BASE.load(Ordering::Relaxed));
        // SAFETY: by the contract.
        let (pieces, bones) = unsafe { counts(skeleton) };
        tracing::warn!(
            "broken halves: a bone was asked for that is gone since the object broke, which the title dies of at times; \
             {n} so far (LEONIDA_BROKEN_HALVES); {what} {number} of {bones} bones in {pieces} pieces, asked at {}",
            asked.join(" < ")
        );
    }
}

/// In place of the question to the first half.
///
/// # Safety
/// Called by the title only, with the arguments of the function it stands for.
unsafe extern "system" fn bone(skeleton: *const u8, number: i32, out: *mut u32) -> *const u8 {
    // SAFETY: by the contract.
    if unsafe { has(skeleton, number) } {
        // SAFETY: the title's function, set before the hook was placed; its arguments as the title gave them.
        return unsafe { std::mem::transmute::<usize, Bone>(BONE.load(Ordering::Relaxed))(skeleton, number, out) };
    }
    // SAFETY: by the contract.
    unsafe {
        missing("number", skeleton, number);
        out.write(0);
    }
    NO_BONE.0.as_ptr()
}

/// In place of the question where nobody can be told "none": then it is the first bone.
///
/// # Safety
/// As [`bone`].
unsafe extern "system" fn bone_or_first(skeleton: *const u8, number: i32, out: *mut u32) -> *const u8 {
    // SAFETY: by the contract; the first bone is asked for where there is one.
    unsafe {
        if has(skeleton, number) || !has(skeleton, 0) {
            return bone(skeleton, number, out);
        }
        missing("number (the first given)", skeleton, number);
        std::mem::transmute::<usize, Bone>(BONE.load(Ordering::Relaxed))(skeleton, 0, out)
    }
}

/// In place of the question to the other half.
///
/// # Safety
/// As [`bone`].
unsafe extern "system" fn named(skeleton: *const u8, out: *mut u8, name: u32) -> u8 {
    if !skeleton.is_null() {
        // SAFETY: as in [`bone`].
        return unsafe { std::mem::transmute::<usize, Named>(NAMED.load(Ordering::Relaxed))(skeleton, out, name) };
    }
    // SAFETY: by the contract: not found, as the title's function says it.
    unsafe {
        missing("a name in a half without a skeleton, number", skeleton, -1);
        out.write(0);
        out.add(4).write(0);
    }
    0
}

/// In place of what makes a part's: not made if the skeleton has no such bone.
///
/// # Safety
/// As [`bone`].
unsafe extern "system" fn part(made: *mut u8, object: *const u8, number: u32, kind: *const u8) -> u8 {
    // SAFETY: the title's functions, set before the hook was placed; `object` is one of its objects, which it reads
    // these two of itself.
    unsafe {
        let of = std::mem::transmute::<usize, Skeleton>(SKELETON.load(Ordering::Relaxed));
        let skeleton = of(object.add(OBJECTS_AT).cast::<usize>().read(), object.add(OWN_AT).cast::<usize>().read());
        if i32::try_from(number).is_ok_and(|number| has(skeleton, number)) {
            return std::mem::transmute::<usize, Part>(PART.load(Ordering::Relaxed))(made, object, number, kind);
        }
        missing("a part's number", skeleton, number as i32);
    }
    0
}

/// In place of what notes something for a bone of the other half: not for one that half does not have.
///
/// # Safety
/// As [`bone`].
unsafe extern "system" fn noted(skeleton: *const u8, number: i32) {
    // SAFETY: by the contract; the title's function, set before the hook was placed.
    unsafe {
        if has(skeleton, number) {
            return std::mem::transmute::<usize, Noted>(NOTED.load(Ordering::Relaxed))(skeleton, number);
        }
        missing("noted by the other half's number", skeleton, number);
    }
}

/// Numbers in the list for which the table has no room become the first bone's. The first of them, if there is one.
///
/// The title may write the right number at the same time (a list made anew has its numbers last): only the number that was
/// read is taken out, so that a right one stays.
///
/// # Safety
/// `of` is null or has such a list, whose entries are there up to its length and are not taken away meanwhile.
unsafe fn listed_within(of: *mut u8, room: u32) -> Option<u16> {
    if of.is_null() || room == 0 {
        return None;
    }
    let mut first = None;
    // SAFETY: by the contract.
    unsafe {
        let (length, list) = (of.add(LIST_LENGTH_AT).cast::<u32>().read(), of.add(LIST_AT).cast::<*mut u8>().read());
        if list.is_null() {
            return None;
        }
        for i in 0..length as usize {
            let number = AtomicU16::from_ptr(list.add(LISTED * i + LISTED_NUMBER_AT).cast::<u16>());
            let there = number.load(Ordering::Relaxed);
            if u32::from(there) >= room {
                let _ = number.compare_exchange(there, 0, Ordering::Relaxed, Ordering::Relaxed);
                first.get_or_insert(there);
            }
        }
    }
    first
}

/// In place of what fills the table of places: the numbers it is read by next are looked at first, and once more after it, for
/// the list may have been made anew meanwhile. (Between that and the title's own reading it still may.)
///
/// # Safety
/// As [`bone`]; `table` is the caller's, `of` as in [`listed_within`].
unsafe extern "system" fn places(skeleton: *const u8, one: usize, table: *const Table, of: *mut u8, none: usize) {
    // SAFETY: by the contract; the title's function, set before the hook was placed.
    unsafe {
        // (The length is asked for before: the title's function has the table for its own.)
        let room = (*table).length;
        if room == 0 {
            // The title's function asks for half a gigabyte of stack for no bones, before it looks at whether there is a list.
            return missing("listed for a table without places", skeleton, 0);
        }
        let before = listed_within(of, room);
        std::mem::transmute::<usize, Places>(PLACES.load(Ordering::Relaxed))(skeleton, one, table, of, none);
        if let Some(number) = before.or(listed_within(of, room)) {
            missing("listed for a table of places, number", skeleton, i32::from(number));
        }
    }
}

/// Places all of them, or changes nothing.
///
/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn place(table: &BrokenHalves, base: usize) -> Result<(), String> {
    // SAFETY: mapped code of this image, read before anything is written.
    if [table.bone_code, table.named_code, table.part_code, table.skeleton].iter().any(|f| unsafe { f.entry.read(base + f.rva) }.is_none()) {
        return Err("the title's code is not the one the table names".into());
    }
    BASE.store(base, Ordering::Relaxed);
    BONE.store(base + table.bone.target, Ordering::Relaxed);
    NAMED.store(base + table.named.target, Ordering::Relaxed);
    PART.store(base + table.part.target, Ordering::Relaxed);
    SKELETON.store(base + table.skeleton.rva, Ordering::Relaxed);
    NOTED.store(base + table.noted.target, Ordering::Relaxed);
    PLACES.store(base + table.places.target, Ordering::Relaxed);
    let sites = [
        (table.bone, bone as *const () as usize),
        (table.named, named as *const () as usize),
        (table.part, part as *const () as usize),
        (table.noted, noted as *const () as usize),
        (table.places, places as *const () as usize),
    ];
    for (site, hook) in sites {
        // SAFETY: a direct call of this exact image (`call_site` compares it), of the function the hook stands in for; no
        // title code runs yet. (Each is good without the other.)
        unsafe { leonida_loader::call_site(base + site.rva, &site.bytes(), hook) }.map_err(|e| e.to_string())?;
    }
    for (sites, hook) in [
        (table.unsure, bone_or_first as *const () as usize),
        (table.unsure_or_none, bone as *const () as usize),
    ] {
        for &rva in sites {
            let site = leonida_game::mips::CallSite { rva, target: table.bone.target };
            // SAFETY: as above.
            unsafe { leonida_loader::call_site(base + rva, &site.bytes(), hook) }.map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Places them in the image at `base` if there is a table for its build and the switch has not turned it off.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_BROKEN_HALVES") {
        tracing::info!("broken halves: off (LEONIDA_BROKEN_HALVES)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.broken_halves) else {
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::info!("hook: what was fixed to a broken object goes by bones that are there (LEONIDA_BROKEN_HALVES)"),
        Err(e) => tracing::warn!("broken halves: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    /// Room on a boundary for a skeleton or a piece.
    #[repr(C, align(16))]
    struct Room([u8; 0x200]);

    impl Room {
        fn new() -> Self {
            Self([0; 0x200])
        }

        fn set(&mut self, at: usize, bytes: &[u8]) {
            self.0[at..at + bytes.len()].copy_from_slice(bytes);
        }
    }

    /// A piece with `bones` bones whose names begin at `first`; their records are kept by the caller.
    fn piece(bones: u16, first: u32) -> (Room, Vec<Record>) {
        let records: Vec<Record> = (0..u32::from(bones))
            .map(|i| {
                let mut record = Record([0; 80]);
                record.0[0x1C..0x20].copy_from_slice(&(first + i).to_le_bytes());
                record
            })
            .collect();
        let mut room = Room::new();
        room.set(PIECE_BONES_AT, &bones.to_le_bytes());
        room.set(PIECE_RECORDS_AT, &(records.as_ptr() as usize).to_le_bytes());
        (room, records)
    }

    /// The title's walk as it is: past the last piece it goes on to whatever address is behind.
    unsafe extern "system" fn title_s(skeleton: *const u8, number: i32, out: *mut u32) -> *const u8 {
        // SAFETY: the test's skeleton, asked for bones it has.
        unsafe {
            let (mut left, mut at) = (number as usize, PIECE_AT);
            loop {
                let piece = skeleton.add(at).cast::<*const u8>().read();
                let bones = usize::from(piece.add(PIECE_BONES_AT).cast::<u16>().read());
                if left < bones {
                    out.write(1);
                    return piece.add(PIECE_RECORDS_AT).cast::<*const u8>().read().add(left * 80);
                }
                (left, at) = (left - bones, at + 8);
            }
        }
    }

    /// Two pieces are left of three. The third one's address is still there, and what it leads to is not a piece any
    /// more: a bone of before is not looked for in it.
    #[test]
    fn a_bone_of_a_piece_that_is_gone_is_no_bone() {
        let (first, _kept) = piece(3, 100);
        let (second, _kept_too) = piece(2, 200);
        let mut skeleton = Room::new();
        skeleton.set(PIECES_AT, &2u32.to_le_bytes());
        for (i, address) in [first.0.as_ptr() as usize, second.0.as_ptr() as usize, 0x10].into_iter().enumerate() {
            skeleton.set(PIECE_AT + 8 * i, &address.to_le_bytes());
        }
        skeleton.set(BONES_AT, &5i32.to_le_bytes());
        BONE.store(title_s as *const () as usize, Ordering::Relaxed);
        let name = |skeleton: *const u8, number: i32| {
            let mut out = 9;
            // SAFETY: the skeleton above, or none; the record is one of the test's or `NO_BONE`.
            let name = unsafe { bone(skeleton, number, &mut out).add(0x1C).cast::<u32>().read() };
            (name, out)
        };
        let all = skeleton.0.as_ptr();
        assert_eq!([0, 2, 3, 4].map(|number| name(all, number)), [(100, 1), (102, 1), (200, 1), (201, 1)]);
        let before = MISSING.load(Ordering::Relaxed);
        assert_eq!([5, 7, -1].map(|number| name(all, number)), [(0, 0); 3]);
        assert_eq!(name(std::ptr::null(), 0), (0, 0));
        // (Another test counts there too.)
        assert!(MISSING.load(Ordering::Relaxed) >= before + 4);
        // Who has no word for none gets the first one.
        let or_first = |skeleton: *const u8, number: i32| {
            let mut out = 9;
            // SAFETY: as above.
            let name = unsafe { bone_or_first(skeleton, number, &mut out).add(0x1C).cast::<u32>().read() };
            (name, out)
        };
        assert_eq!([0, 4, 5, 7, -1].map(|number| or_first(all, number)), [(100, 1), (201, 1), (100, 1), (100, 1), (100, 1)]);
        assert_eq!(or_first(std::ptr::null(), 0), (0, 0));
        // A count that is none, and a piece that is not there.
        skeleton.set(PIECES_AT, &49u32.to_le_bytes());
        assert_eq!(name(skeleton.0.as_ptr(), 0), (0, 0));
        skeleton.set(PIECES_AT, &2u32.to_le_bytes());
        skeleton.set(PIECE_AT, &0usize.to_le_bytes());
        assert_eq!(name(skeleton.0.as_ptr(), 0), (0, 0));
    }

    /// Only what is in the title is told, by its offset, in the order of the calls.
    #[test]
    fn who_asked_is_told_by_its_place_in_the_title() {
        let base = 0x1_4000_0000;
        let frames = [0x7FF8_0000_1234usize, base + 0x10, base - 1, base + TITLE, base + 0x131_A8FF].map(|at| at as *mut std::ffi::c_void);
        assert_eq!(in_title(&frames, base), ["title+0x10", "title+0x131a8ff"]);
        // SAFETY: none.
        assert_eq!(unsafe { counts(std::ptr::null()) }, (0, 0));
    }

    /// Like [`title_s`], for what makes a part's: it is asked only for a bone that is there.
    unsafe extern "system" fn makes(_made: *mut u8, _object: *const u8, number: u32, _kind: *const u8) -> u8 {
        assert!(number < 3, "asked for a bone that is gone");
        1
    }

    unsafe extern "system" fn its_own(_objects: usize, own: usize) -> *const u8 {
        own as *const u8
    }

    #[test]
    fn a_part_whose_bone_is_gone_is_not_made() {
        let (first, _kept) = piece(3, 100);
        let mut skeleton = Room::new();
        skeleton.set(PIECES_AT, &1u32.to_le_bytes());
        skeleton.set(PIECE_AT, &(first.0.as_ptr() as usize).to_le_bytes());
        skeleton.set(PIECE_AT + 8, &0x10usize.to_le_bytes());
        skeleton.set(BONES_AT, &3i32.to_le_bytes());
        let mut object = Room::new();
        object.set(OWN_AT, &(skeleton.0.as_ptr() as usize).to_le_bytes());
        PART.store(makes as *const () as usize, Ordering::Relaxed);
        SKELETON.store(its_own as *const () as usize, Ordering::Relaxed);
        let null = std::ptr::null_mut();
        // SAFETY: the object above; neither function of the test's reads the other two.
        let made = |object: &Room, number: u32| unsafe { part(null, object.0.as_ptr(), number, null) };
        assert_eq!([0, 2, 3, 14, u32::MAX].map(|number| made(&object, number)), [1, 1, 0, 0, 0]);
        object.set(OWN_AT, &0usize.to_le_bytes());
        assert_eq!(made(&object, 0), 0, "an object without a skeleton");
    }

    static NOTES: AtomicU64 = AtomicU64::new(0);

    /// Something is noted for a bone the other half has, and for no other.
    #[test]
    fn nothing_is_noted_for_a_bone_the_other_half_lacks() {
        unsafe extern "system" fn notes(_: *const u8, number: i32) {
            NOTES.fetch_add(1 << (8 * number), Ordering::Relaxed);
        }
        let (first, _kept) = piece(3, 100);
        let mut skeleton = Room::new();
        skeleton.set(PIECES_AT, &1u32.to_le_bytes());
        skeleton.set(PIECE_AT, &(first.0.as_ptr() as usize).to_le_bytes());
        skeleton.set(PIECE_AT + 8, &0x10usize.to_le_bytes());
        skeleton.set(BONES_AT, &3i32.to_le_bytes());
        NOTED.store(notes as *const () as usize, Ordering::Relaxed);
        for number in [0, 2, 3, 192, -1] {
            // SAFETY: the skeleton above.
            unsafe { noted(skeleton.0.as_ptr(), number) };
        }
        // SAFETY: none.
        unsafe { noted(std::ptr::null(), 0) };
        assert_eq!(NOTES.load(Ordering::Relaxed), 0x01_0001);
    }

    static FILLED: AtomicU64 = AtomicU64::new(0);

    /// What the table is read by next is within it, a number nobody has set yet (0xFFFF) as well; the title's function gets
    /// everything as it was given.
    #[test]
    fn a_table_of_places_is_read_within_its_length() {
        unsafe extern "system" fn fills(_: *const u8, one: usize, table: *const Table, of: *mut u8, none: usize) {
            // SAFETY: the test's. (Another thread of the title's makes the list anew meanwhile.)
            unsafe {
                FILLED.store(((one as u64) << 32) | u64::from((*table).length) | (none as u64) << 48, Ordering::Relaxed);
                let list = of.add(LIST_AT).cast::<*mut u8>().read();
                assert_eq!(list.add(LISTED * 2 + LISTED_NUMBER_AT).cast::<u16>().read(), 0, "looked at before it");
                list.add(LISTED + LISTED_NUMBER_AT).cast::<u16>().write(300);
            }
        }
        let list = |numbers: &[u16]| {
            let mut list = vec![0x77u8; LISTED * numbers.len()];
            for (entry, number) in list.chunks_mut(LISTED).zip(numbers) {
                entry[LISTED_NUMBER_AT..LISTED_NUMBER_AT + 2].copy_from_slice(&number.to_le_bytes());
            }
            list
        };
        let numbers = |list: &[u8]| -> Vec<u16> {
            list.chunks(LISTED).map(|entry| u16::from_le_bytes([entry[LISTED_NUMBER_AT], entry[LISTED_NUMBER_AT + 1]])).collect()
        };
        PLACES.store(fills as *const () as usize, Ordering::Relaxed);
        let mut four = list(&[0, 6, 7, 0xFFFF, 11]);
        let mut of = Room::new();
        // (The last of them is behind the list's end.)
        of.set(LIST_LENGTH_AT, &4u32.to_le_bytes());
        of.set(LIST_AT, &(four.as_mut_ptr() as usize).to_le_bytes());
        let table = Table { at: std::ptr::null_mut(), length: 7 };
        // SAFETY: the test's list; no skeleton is looked at but for the log.
        unsafe { places(std::ptr::null(), 1, &table, of.0.as_mut_ptr(), 9) };
        assert_eq!(numbers(&four), [0, 0, 0, 0, 11], "and after it");
        assert_eq!(FILLED.load(Ordering::Relaxed), 9 << 48 | 1 << 32 | 7);
        assert!(four.chunks(LISTED).all(|entry| entry.iter().filter(|b| **b == 0x77).count() == LISTED - 2), "nothing else is written");
        // With no places at all the title's function is not called: it would end the game.
        FILLED.store(0, Ordering::Relaxed);
        // SAFETY: as above.
        unsafe { places(std::ptr::null(), 1, &Table { at: std::ptr::null_mut(), length: 0 }, of.0.as_mut_ptr(), 9) };
        assert_eq!(FILLED.load(Ordering::Relaxed), 0);
        // A number that fits stays.
        let mut fits = list(&[5, 9, 6]);
        of.set(LIST_LENGTH_AT, &3u32.to_le_bytes());
        of.set(LIST_AT, &(fits.as_mut_ptr() as usize).to_le_bytes());
        // SAFETY: the test's list.
        assert_eq!(unsafe { listed_within(of.0.as_mut_ptr(), 7) }, Some(9));
        assert_eq!(numbers(&fits), [5, 0, 6]);
        // Nobody with a list, a list that is nowhere, and a table without room, whose numbers cannot be made to fit.
        // SAFETY: as above.
        unsafe {
            assert_eq!(listed_within(std::ptr::null_mut(), 7), None);
            assert_eq!((listed_within(of.0.as_mut_ptr(), 0), listed_within(of.0.as_mut_ptr(), 7)), (None, None));
            of.set(LIST_AT, &0usize.to_le_bytes());
            assert_eq!(listed_within(of.0.as_mut_ptr(), 1), None);
        }
        assert!(table.at.is_null());
    }

    #[test]
    fn a_half_without_a_skeleton_knows_no_name() {
        let mut out = [0xFFu8; 8];
        // SAFETY: room for the answer; without a skeleton the title's function is not called.
        assert_eq!(unsafe { named(std::ptr::null(), out.as_mut_ptr(), 100) }, 0);
        assert_eq!((out[0], out[4]), (0, 0), "not found");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: what the offsets say is what
    /// the title's function reads, and the name is read where [`NO_BONE`] has its 0.
    #[test]
    fn the_questions_are_the_titles() {
        use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic};
        let t = leonida_game::hooks::hooks(BUILD).and_then(|h| h.broken_halves).expect("the build's entry");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let decode = |rva: usize, len: usize| -> Vec<Instruction> {
            let there = leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
            Decoder::with_ip(64, there, rva as u64, DecoderOptions::NONE).iter().collect()
        };
        for f in [t.bone_code, t.named_code, t.part_code, t.skeleton] {
            let there = leonida_core::title_code::in_file(&file, f.rva, f.entry.length()).expect("in the file");
            assert!(f.entry.is(there), "title+{:#x}", f.rva);
        }
        assert_eq!((t.bone_code.rva, t.named_code.rva, t.part_code.rva), (t.bone.target, t.named.target, t.part.target));
        let read: Vec<u64> = decode(t.bone.target, t.bone_code.entry.length()).iter().map(|i| i.memory_displacement64()).collect();
        for at in [PIECE_AT, PIECE_BONES_AT, PIECE_RECORDS_AT] {
            assert!(read.contains(&(at as u64)), "{at:#x}");
        }
        let site = decode(t.bone.rva, 8);
        assert_eq!(site[0].near_branch64(), t.bone.target as u64);
        assert_eq!((site[1].mnemonic(), site[1].memory_displacement64()), (Mnemonic::Mov, 0x1C));
        assert_eq!(decode(t.named.rva, 5)[0].near_branch64(), t.named.target as u64);
        assert_eq!(decode(t.part.rva, 5)[0].near_branch64(), t.part.target as u64);
        for call in [t.noted, t.places] {
            assert_eq!(decode(call.rva, 5)[0].near_branch64(), call.target as u64, "title+{:#x}", call.rva);
        }
        for &rva in t.unsure.iter().chain(t.unsure_or_none) {
            assert_eq!(decode(rva, 5)[0].near_branch64(), t.bone.target as u64, "title+{rva:#x}");
        }
        // What makes a part's reads the two of the object, asks for the skeleton, then for the bone.
        let makes = decode(t.part.target, t.part_code.entry.length());
        let calls: Vec<u64> = makes.iter().filter(|i| i.is_call_near()).map(|i| i.near_branch64()).collect();
        let place = |f: usize| calls.iter().position(|c| *c == f as u64).expect("called");
        assert!(place(t.skeleton.rva) < place(t.bone.target));
        for at in [OBJECTS_AT, OWN_AT] {
            assert!(makes.iter().any(|i| i.memory_displacement64() == at as u64), "{at:#x}");
        }
    }
}
