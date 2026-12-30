//! More places for the people and vehicles a session makes (`LEONIDA_CROWD_ROOM`).
//!
//! The title keeps the parts of people and vehicles in tables, and makes nobody it is asked for while one of some twenty has fewer than ten places left. The
//! smallest have 100 to 190: its own streets hardly take any, for only what is near the player has such parts. All that a session makes has them. So a
//! guest saw at most some 145 of a host's vehicles and 142 of its people, and fewer of those that stand farther off: in a session of players over half
//! of who was 50 to 150 metres away was missing, while everybody nearer was there (`leonida_places.rs` shares out what there is).
//!
//! The title asks one small function how many places a table has, by a number for each, and asks it again for whatever goes with a table. That function
//! is ours here, with the same answers but for these tables: they have 300 places at the least. More the title cannot take: it shares the vehicles out to
//! six lists of fifty each frame, and with 400 places it wrote past them.
//!
//! The tables, and lists the title makes as long as they are, come out of one heap of its own, which its start leaves nearly full: with the tables larger
//! and the heap as it was, the title stopped while it loaded. So the heap is made larger by more than they take, 48 MiB of the PC's memory, none of the
//! card's. Its size is a number in the title's data for each console. Where one of them is not what it should be, the tables stay the title's too.
//!
//! `LEONIDA_CROWD_ROOM=0`: the title's numbers; another number: so many places, 300 at the most.
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// `(table, buckets, which, otherwise) -> how many`, whole, and its first instructions.
const ASKED: (usize, Code) = (0x50c_ef40, Code::new(50, 0x5ed7_7d0d_35e2_ea5f));
const BEGINS: [u8; 7] = [0x85, 0xd2, 0x74, 0x2a, 0x41, 0x89, 0xd2];

/// So many places, and the most that may be asked for.
const PLACES: u32 = 300;
const MOST: u32 = 300;

/// The tables, each by its number: the ten of vehicles, the two of people and the eleven of their parts that `leonida_places.rs` looks after, in its order.
const TABLES: [u32; 23] = [
    0x69c9_b4cf, 0xe806_f218, 0xb82e_df62, 0xb6ca_0c94, 0xc21b_9b87, 0xa449_ac7d, 0x2d38_9282, 0x21b2_178e, 0x436b_79ba, 0xd541_2988,
    0x3924_fd3a, 0x82b1_295c,
    0xf3b2_27dc, 0x561a_0866, 0x3b8a_bd91, 0xe83e_1908, 0x931d_9bba, 0xed67_fe5f, 0xbc3c_af19, 0x7cfe_3eb8, 0xb820_4649, 0xa0be_bb44, 0x9c2b_a349,
];

/// The size of that heap, for each console, and what may stand there: the title's own two (the Native engine gives the smaller console the larger one's).
const HEAP: [usize; 2] = [0x618_6280, 0x618_62d0];
const HEAP_IS: [u64; 2] = [0x1020_0000, 0x2540_0000];
/// It is made of pages of 2 MiB.
const PAGE: u64 = 2 << 20;
/// What a place more in every table takes, and what goes with it: more than was ever seen.
const EACH: u64 = 160 << 10;

static WANTED: AtomicU32 = AtomicU32::new(0);

/// An entry of the title's table of sizes: which, how many (-1: nobody says), and the next of its bucket.
#[repr(C)]
struct Entry {
    which: u32,
    many: u32,
    next: *const Entry,
}

/// What the title's function answers.
///
/// # Safety
/// `table` is the title's table of `buckets` lists, as it gives them.
unsafe fn title_says(table: *const *const Entry, buckets: u32, which: u32, otherwise: u32) -> u32 {
    if buckets == 0 {
        return otherwise;
    }
    // SAFETY: by contract; each entry leads to the next or to nothing.
    unsafe {
        let mut at = *table.add((which % buckets) as usize);
        while let Some(entry) = at.as_ref() {
            if entry.which == which {
                return if entry.many == u32::MAX { otherwise } else { entry.many };
            }
            at = entry.next;
        }
    }
    otherwise
}

/// How many places a table gets that has `many`: a table without any stays so.
fn room(which: u32, many: u32, wanted: u32) -> u32 {
    if many != 0 && many < wanted && TABLES.contains(&which) { wanted } else { many }
}

/// In place of the title's function.
extern "system" fn asked(table: *const *const Entry, buckets: u32, which: u32, otherwise: u32) -> u32 {
    // SAFETY: the title's own arguments.
    let many = unsafe { title_says(table, buckets, which, otherwise) };
    room(which, many, WANTED.load(Relaxed))
}

/// What the variable says: nothing leaves [`PLACES`], a number is one.
fn wanted(value: Option<&str>) -> u32 {
    match value.map(str::trim) {
        None | Some("" | "1" | "on" | "true" | "yes") => PLACES,
        Some(value) => value.parse().unwrap_or(0).min(MOST),
    }
}

/// What the heap gets more for so many places.
fn more(places: u32) -> u64 {
    (u64::from(places) * EACH).next_multiple_of(PAGE)
}

/// The heap's two sizes with `more` added, if both are known ones.
fn larger(sizes: [u64; 2], more: u64) -> Option<[u64; 2]> {
    sizes.iter().all(|size| HEAP_IS.contains(size)).then(|| sizes.map(|size| size + more))
}

/// Puts ours in place in the image at `base`, if it is the build it is for. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if blake3_hex != BUILD {
        return;
    }
    let places = wanted(std::env::var("LEONIDA_CROWD_ROOM").ok().as_deref());
    if places == 0 {
        tracing::info!("crowd: the title's room for people and vehicles (LEONIDA_CROWD_ROOM)");
        return;
    }
    // SAFETY: this exact image (its hash), mapped at `base`.
    if !ASKED.1.is(unsafe { std::slice::from_raw_parts((base + ASKED.0) as *const u8, ASKED.1.length()) }) {
        tracing::warn!("crowd: the title's room stays: +{:#x} is other code", ASKED.0);
        return;
    }
    // SAFETY: two numbers of this image's data, on their eight bytes.
    let sizes = HEAP.map(|at| unsafe { ((base + at) as *const u64).read() });
    let Some(new) = larger(sizes, more(places)) else {
        tracing::warn!("crowd: the title's room stays: its heap has another size ({:#x}, {:#x})", sizes[0], sizes[1]);
        return;
    };
    for n in 0..2 {
        // SAFETY: as above; compared with what was just read, and no title code runs yet.
        if let Err(e) = unsafe { leonida_loader::patch(base + HEAP[n], &sizes[n].to_le_bytes(), &new[n].to_le_bytes()) } {
            tracing::warn!("crowd: the title's room stays: the size of its heap at +{:#x}: {e}", HEAP[n]);
            return;
        }
    }
    WANTED.store(places, Relaxed);
    // SAFETY: as above, and no title code runs yet; ours does all that the title's does.
    match unsafe { leonida_loader::replace(base + ASKED.0, &BEGINS, asked as *const () as usize) } {
        Ok(()) => tracing::info!("crowd: {} tables of the title's have {places} places at the least, and their heap {} MiB more (LEONIDA_CROWD_ROOM)", TABLES.len(), more(places) >> 20),
        Err(e) => tracing::warn!("crowd: the title's room stays: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_these_tables_grow_and_none_shrinks() {
        assert_eq!([150, 0, 299, 300, 700].map(|many| room(TABLES[0], many, 300)), [300, 0, 300, 300, 700]);
        assert_eq!(room(0x1234_5678, 150, 300), 150);
        assert!(TABLES.iter().enumerate().all(|(i, t)| !TABLES[..i].contains(t)));
    }

    #[test]
    fn the_heap_grows_with_the_tables_or_neither_does() {
        assert_eq!((more(PLACES), more(1)), (48 << 20, PAGE));
        assert_eq!(larger(HEAP_IS, more(PLACES)), Some([0x1320_0000, 0x2840_0000]));
        assert_eq!(larger([HEAP_IS[1]; 2], PAGE), Some([0x2560_0000; 2]));
        assert_eq!(larger([HEAP_IS[0], 0], PAGE), None);
        // What stands in the title's data.
        use leonida_core::title_code::{in_file, player_copy};
        let Some(file) = player_copy() else { return };
        let there = HEAP.map(|at| u64::from_le_bytes(in_file(&file, at, 8).expect("in the file").try_into().unwrap()));
        assert_eq!(there, HEAP_IS);
    }

    #[test]
    fn the_variable_is_read() {
        let says = |value| wanted(Some(value));
        assert_eq!((wanted(None), says("1"), says("on"), says("0"), says("off"), says(" 200 "), says("99999")), (300, 300, 300, 0, 0, 200, 300));
    }

    #[test]
    fn ours_answers_as_the_titles_does() {
        let last = Entry { which: 9, many: u32::MAX, next: std::ptr::null() };
        let first = Entry { which: 5, many: 150, next: &raw const last };
        let table = [std::ptr::null(), &raw const first];
        // SAFETY: a table of our own.
        let says = |which, buckets| unsafe { title_says(table.as_ptr(), buckets, which, 7) };
        assert_eq!((says(5, 2), says(9, 2), says(11, 2), says(4, 2), says(5, 0)), (150, 7, 7, 7, 7));
        // The title's own code, on the same table.
        use leonida_core::title_code::{in_file, player_copy};
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
        let Some(file) = player_copy() else { return };
        let code = in_file(&file, ASKED.0, ASKED.1.length()).expect("in the file");
        assert!(ASKED.1.is(code) && code.starts_with(&BEGINS));
        // SAFETY: a page of our own with a function that calls nothing and reads the table alone.
        unsafe {
            let at = VirtualAlloc(std::ptr::null(), code.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!at.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), at.cast(), code.len());
            let theirs: unsafe extern "system" fn(*const *const Entry, u32, u32, u32) -> u32 = std::mem::transmute(at);
            for (which, buckets) in [(5, 2), (9, 2), (11, 2), (4, 2), (5, 0)] {
                assert_eq!(theirs(table.as_ptr(), buckets, which, 7), says(which, buckets), "{which} {buckets}");
            }
            VirtualFree(at, 0, MEM_RELEASE);
        }
    }
}
