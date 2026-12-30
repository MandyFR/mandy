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
//! On by default: a bone that is there is asked for as before. `LEONIDA_BROKEN_HALVES=0` (or `off`) leaves the title's
//! code. Nothing is placed unless the code the table names is there.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use leonida_game::hooks::BrokenHalves;

/// The title's two questions, what makes a part's, and whose skeleton that takes.
static BONE: AtomicUsize = AtomicUsize::new(0);
static NAMED: AtomicUsize = AtomicUsize::new(0);
static PART: AtomicUsize = AtomicUsize::new(0);
static SKELETON: AtomicUsize = AtomicUsize::new(0);
/// Answers given here.
static MISSING: AtomicU64 = AtomicU64::new(0);

/// `(skeleton, number, out) -> the bone's record`; `out` gets a number the title does not use here.
type Bone = unsafe extern "system" fn(*const u8, i32, *mut u32) -> *const u8;
/// `(skeleton, out, name) -> found`: `out` gets whether, then the bone's number.
type Named = unsafe extern "system" fn(*const u8, *mut u8, u32) -> u8;
/// `(part, object, number, kind) -> made`.
type Part = unsafe extern "system" fn(*mut u8, *const u8, u32, *const u8) -> u8;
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

fn missing() {
    let n = MISSING.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::warn!(
            "broken halves: a bone was asked for that is gone since the object broke, which the title dies of at times; \
             {n} so far (LEONIDA_BROKEN_HALVES)"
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
    missing();
    // SAFETY: by the contract.
    unsafe { out.write(0) };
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
        missing();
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
    missing();
    // SAFETY: by the contract: not found, as the title's function says it.
    unsafe {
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
    }
    missing();
    0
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
    BONE.store(base + table.bone.target, Ordering::Relaxed);
    NAMED.store(base + table.named.target, Ordering::Relaxed);
    PART.store(base + table.part.target, Ordering::Relaxed);
    SKELETON.store(base + table.skeleton.rva, Ordering::Relaxed);
    let sites = [
        (table.bone, bone as *const () as usize),
        (table.named, named as *const () as usize),
        (table.part, part as *const () as usize),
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
