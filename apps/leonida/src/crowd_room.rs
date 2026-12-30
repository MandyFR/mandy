//! More places for the people and vehicles a session makes (`LEONIDA_CROWD_ROOM`).
//!
//! The title keeps the parts of people and vehicles in tables, and makes nobody it is asked for while one of some twenty has fewer than ten places left. The
//! smallest have 100 to 190: its own streets hardly take any, for only what is near the player has such parts. All that a session makes has them. So a
//! guest saw at most some 145 of a host's vehicles and 142 of its people, and fewer of those that stand farther off: in a session of players over half
//! of who was 50 to 150 metres away was missing, while everybody nearer was there (`leonida_places.rs` shares out what there is).
//!
//! The title asks one small function how many places a table has, by a number for each, and asks it again for whatever goes with a table. That function
//! is ours here, with the same answers but for these tables: they have 400 places at the least. Some 35 MiB of the PC's memory, none of the card's.
//!
//! `LEONIDA_CROWD_ROOM=0`: the title's numbers; another number: so many places.
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// `(table, buckets, which, otherwise) -> how many`, whole, and its first instructions.
const ASKED: (usize, Code) = (0x50c_ef40, Code::new(50, 0x5ed7_7d0d_35e2_ea5f));
const BEGINS: [u8; 7] = [0x85, 0xd2, 0x74, 0x2a, 0x41, 0x89, 0xd2];

/// So many places, and the most that may be asked for.
const PLACES: u32 = 400;
const MOST: u32 = 2000;

/// The tables, each by its number: the ten of vehicles, the two of people and the eleven of their parts that `leonida_places.rs` looks after, in its order.
const TABLES: [u32; 23] = [
    0x69c9_b4cf, 0xe806_f218, 0xb82e_df62, 0xb6ca_0c94, 0xc21b_9b87, 0xa449_ac7d, 0x2d38_9282, 0x21b2_178e, 0x436b_79ba, 0xd541_2988,
    0x3924_fd3a, 0x82b1_295c,
    0xf3b2_27dc, 0x561a_0866, 0x3b8a_bd91, 0xe83e_1908, 0x931d_9bba, 0xed67_fe5f, 0xbc3c_af19, 0x7cfe_3eb8, 0xb820_4649, 0xa0be_bb44, 0x9c2b_a349,
];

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
    WANTED.store(places, Relaxed);
    // SAFETY: as above, and no title code runs yet; ours does all that the title's does.
    match unsafe { leonida_loader::replace(base + ASKED.0, &BEGINS, asked as *const () as usize) } {
        Ok(()) => tracing::info!("crowd: {} tables of the title's have {places} places at the least (LEONIDA_CROWD_ROOM)", TABLES.len()),
        Err(e) => tracing::warn!("crowd: the title's room stays: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_these_tables_grow_and_none_shrinks() {
        assert_eq!([150, 0, 399, 400, 700].map(|many| room(TABLES[0], many, 400)), [400, 0, 400, 400, 700]);
        assert_eq!(room(0x1234_5678, 150, 400), 150);
        assert!(TABLES.iter().enumerate().all(|(i, t)| !TABLES[..i].contains(t)));
    }

    #[test]
    fn the_variable_is_read() {
        let says = |value| wanted(Some(value));
        assert_eq!((wanted(None), says("1"), says("on"), says("0"), says("off"), says(" 600 "), says("99999")), (400, 400, 400, 0, 0, 600, 2000));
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
