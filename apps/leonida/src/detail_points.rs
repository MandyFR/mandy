//! The points a vehicle's level of detail goes by stay as many as their reader has room for
//! (`leonida_game::hooks::DetailPoints`, `LEONIDA_DETAIL_POINTS`).
//!
//! Every frame the title adds points to a list of a vehicle's, without a look at how many there are or whether the same
//! one is there. Every half to whole second another function of its copies the vehicle's distance to each of them, up to
//! seven floats a point (one a camera), into 256 floats on its stack, again without a look, and empties the list. While
//! the game is paused that function rests and the first goes on: after some seconds of the pause menu at 144 pictures a
//! second the list has a thousand points, and the copy writes over the function's way back and its callers'. The game
//! ends as it leaves the menu. At the console's 30 pictures a second it takes far longer.
//!
//! Before a point is added to a list that has [`MOST`] the list is brought down to the latest different ones, one fewer
//! than the reader has room for ([`shortened`]). A list that is not that long is not looked at.
//!
//! On by default: a shorter list is as the title has it. `LEONIDA_DETAIL_POINTS=0` (or `off`) leaves the title's code.
//! Nothing is placed unless all the code the table names is there.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::atomic::{AtomicU64, Ordering};

use leonida_game::hooks::DetailPoints;

/// The floats on the reader's stack, and the most a point takes: its distance to the player's camera and to six others,
/// as many as the title has room for.
const FLOATS: usize = 256;
const A_POINT: usize = 7;
/// The points of a list that fit behind the vehicle's own.
const MOST: usize = FLOATS / A_POINT - 1;

/// A point: its place, its scale and a mark, which are [`SAID`] bytes, and padding nobody writes.
type Point = [u8; 32];
const SAID: usize = 21;

/// Lists brought down.
static SHORTENED: AtomicU64 = AtomicU64::new(0);

/// Brings `points` down to the latest `most` different ones, in their order: how many there are then.
fn shortened(points: &mut [Point], most: usize) -> usize {
    let mut kept: [Point; MOST] = [[0; 32]; MOST];
    let most = most.min(MOST);
    let mut n = 0;
    for point in points.iter().rev() {
        if n == most {
            break;
        }
        if !kept[..n].iter().any(|k| k[..SAID] == point[..SAID]) {
            kept[n] = *point;
            n += 1;
        }
    }
    kept[..n].reverse();
    points[..n].copy_from_slice(&kept[..n]);
    n
}

/// Makes room for one more point in the list of `owner`, which has [`MOST`] or more.
unsafe extern "system" fn make_room(owner: *mut u8) {
    // SAFETY: the title's object, whose list this thread is about to add to: its count and its points, 16-byte aligned.
    unsafe {
        let count = owner.add(DetailPoints::COUNT).cast::<u32>();
        let points = owner.add(DetailPoints::POINTS).cast::<*mut Point>().read();
        if !points.is_null() {
            let points = std::slice::from_raw_parts_mut(points, count.read() as usize);
            count.write(shortened(points, MOST - 1) as u32);
        }
    }
    SHORTENED.fetch_add(1, Ordering::Relaxed);
}

/// In place of `mov eax, [rbp + COUNT]` and `cmp eax, [rbp + ROOM]`, whose flags the title's next jump reads. The title
/// has its stack on 16 bytes here, and of the registers a call may change it needs `rdx` alone.
#[unsafe(naked)]
unsafe extern "system" fn room() {
    core::arch::naked_asm!(
        "mov eax, dword ptr [rbp + {count}]",
        "cmp eax, {most}",
        "jb 2f",
        "push rdx",
        "sub rsp, 0x20",
        "mov rcx, rbp",
        "call {make_room}",
        "add rsp, 0x20",
        "pop rdx",
        "mov eax, dword ptr [rbp + {count}]",
        "2:",
        "cmp eax, dword ptr [rbp + {room}]",
        "ret",
        count = const DetailPoints::COUNT,
        room = const DetailPoints::ROOM,
        most = const MOST,
        make_room = sym make_room,
    )
}

/// What there is to say since the last time: the first, then each doubling. For the one thread that asks now and then.
pub fn notice() -> Option<String> {
    static TOLD: AtomicU64 = AtomicU64::new(0);
    let (told, n) = (TOLD.load(Ordering::Relaxed), SHORTENED.load(Ordering::Relaxed));
    if n == told || n < 2 * told {
        return None;
    }
    TOLD.store(n, Ordering::Relaxed);
    Some(format!(
        "detail points: a vehicle's list was as long as its reader has room for, and was brought down; {n} times \
         (LEONIDA_DETAIL_POINTS)"
    ))
}

/// Keeps the lists short in the image at `base` if there is a table for its build and the switch has not turned it off.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_DETAIL_POINTS") {
        tracing::info!("detail points: off (LEONIDA_DETAIL_POINTS)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.detail_points) else {
        return;
    };
    // SAFETY: mapped code of this image (the table is for its hash), read before anything is written.
    if [&table.reader, &table.around].iter().any(|code| !unsafe { code.stands(base) }) {
        tracing::warn!("detail points: the title's code is not the one the table names; left as it is");
        return;
    }
    // SAFETY: two whole instructions of this exact image, entered at the first alone; what stands in for them does what
    // they did and leaves what the title needs; no title code runs yet.
    match unsafe {
        leonida_loader::call_stub(base + table.room.rva, &table.room.entry, &crate::hooks::jump_to(room as *const () as usize))
    } {
        Ok(()) => tracing::info!("hook: a vehicle's points of detail stay as many as their reader has room for (LEONIDA_DETAIL_POINTS)"),
        Err(e) => tracing::warn!("detail points: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(n: usize) -> Point {
        let mut p = [0xEE; 32];
        p[..8].copy_from_slice(&n.to_le_bytes());
        p
    }

    /// The object, as far as the title's code here reads it.
    #[repr(C, align(16))]
    struct Owner([u8; DetailPoints::POINTS + 8]);

    impl Owner {
        fn new(points: &mut [Point]) -> Self {
            let mut owner = Owner([0; DetailPoints::POINTS + 8]);
            owner.0[DetailPoints::ROOM..][..4].copy_from_slice(&(points.len() as u32).to_le_bytes());
            owner.0[DetailPoints::POINTS..][..8].copy_from_slice(&(points.as_mut_ptr() as usize).to_le_bytes());
            owner
        }

        fn count(&self) -> u32 {
            u32::from_le_bytes(self.0[DetailPoints::COUNT..][..4].try_into().unwrap())
        }

        fn set(&mut self, count: u32) {
            self.0[DetailPoints::COUNT..][..4].copy_from_slice(&count.to_le_bytes());
        }

        /// Runs what stands in for the title's two instructions: `eax`, whether the list is full, and `rdx` after it.
        #[cfg(windows)]
        fn look(&mut self) -> (u32, bool, u64) {
            let (count, full, rdx): (u32, u8, u64);
            // SAFETY: the test's own code, entered as the title's site enters it.
            unsafe {
                std::arch::asm!(
                    "push rbp",
                    "push rbx",
                    "mov rbp, {owner}",
                    "mov rbx, rsp",
                    "and rsp, -16",
                    "call {code}",
                    "mov rsp, rbx",
                    "pop rbx",
                    "pop rbp",
                    "sete r8b",
                    owner = in(reg) self.0.as_mut_ptr(),
                    code = in(reg) room as *const () as usize,
                    out("eax") count,
                    inout("rdx") 0x1234_5678_9ABC_u64 => rdx,
                    out("r8b") full,
                    out("rcx") _, out("r9") _, out("r10") _, out("r11") _,
                    out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _, out("xmm4") _, out("xmm5") _,
                );
            }
            (count, full != 0, rdx)
        }
    }

    /// A pause of the game: the same three points every frame, a thousand frames, with the reader at rest. (The title's
    /// list had 3000 points then, for the 35 its reader has room for.)
    #[test]
    #[cfg(windows)]
    fn a_list_nobody_reads_stays_within_its_reader_s_room() {
        let mut points = vec![point(0); 64];
        let mut owner = Owner::new(&mut points);
        for n in 0..3000 {
            let (count, full, rdx) = owner.look();
            assert_eq!((count, full, rdx), (owner.count(), false, 0x1234_5678_9ABC));
            points[count as usize] = point(n % 3);
            owner.set(count + 1);
            assert!((1 + owner.count() as usize) * A_POINT <= FLOATS);
        }
        assert!(notice().is_some_and(|said| said.contains("brought down")));
        // A list with no room left says so, as the title's compare does.
        owner.set(20);
        owner.0[DetailPoints::ROOM..][..4].copy_from_slice(&20u32.to_le_bytes());
        assert_eq!(owner.look().1, true);
    }

    #[test]
    fn the_latest_different_points_stay_in_their_order() {
        let mut points: Vec<Point> = [1, 2, 3, 2, 4, 4].map(point).to_vec();
        points[5][SAID] = 0; // (Padding: the same point.)
        assert_eq!(shortened(&mut points, 3), 3);
        assert_eq!([points[0], points[1], points[2]].map(|p| p[0]), [3, 2, 4]);
        let mut all: Vec<Point> = (0..1000).map(point).collect();
        assert_eq!(shortened(&mut all, MOST - 1), MOST - 1);
        assert_eq!(all[MOST - 2], point(999));
        assert_eq!(all[0], point(1000 - (MOST - 1)));
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_code_is_where_the_table_says() {
        let table = leonida_game::hooks::hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.detail_points)
            .expect("the build's entry");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        for f in [&table.reader, &table.around, &table.room] {
            let code = leonida_core::title_code::in_file(&file, f.rva, f.entry.length()).expect("in the file");
            assert!(f.entry.is(code), "{:#x}", f.rva);
        }
        let room = leonida_core::title_code::in_file(&file, table.room.rva, 12).unwrap();
        assert_eq!(room[2..6], (DetailPoints::COUNT as u32).to_le_bytes());
        assert_eq!(room[8..12], (DetailPoints::ROOM as u32).to_le_bytes());
    }
}
