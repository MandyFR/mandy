//! What the title's software occlusion costs its threads
//! (`leonida_game::hooks::Occlusion`, `LEONIDA_OCCLUSION_STATS=1`, off by
//! default).
//!
//! The title draws simple stand-ins of its large objects on the processor,
//! in a picture of twelve small tiles, and asks that picture what they hide.
//! Three of its functions do the work, on its job workers: one puts the
//! triangles of a mesh in the tiles, two fill a tile, with the small
//! triangles put in it and with the large ones. With the switch on each is
//! called between two reads of the time stamp, with its arguments and its
//! result as they are.
//!
//! Every 5 s one line says the time a frame, all threads together, and what
//! it was spent on. It is a sum: the frame is shorter by a part of it only
//! where the title waits for these jobs. A thread that loses its processor
//! inside one of the functions counts the time it was away.
//!
//! Without the switch nothing is placed. Nor is it on another build, or if
//! any of the three is not the code the table names.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::*};
use std::time::{Duration, Instant};

use leonida_game::hooks::Occlusion;

/// Between two lines.
const EVERY: Duration = Duration::from_secs(5);
/// The meshes between two looks at the clock for the next line.
const LOOK_EVERY: u64 = 64;

/// The functions as they were, and what was counted of each: `bin_mesh`,
/// `small`, `large`.
static ORIGINALS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
static COUNTS: [Counts; 3] = [const { Counts::new() }; 3];
const BIN_MESH: usize = 0;
const SMALL: usize = 1;
const LARGE: usize = 2;

/// Apart from the others': several threads count at once.
#[repr(align(64))]
struct Counts {
    ticks: AtomicU64,
    calls: AtomicU64,
    triangles: AtomicU64,
}

/// The [`Counts`] of a while.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Sum {
    ticks: u64,
    calls: u64,
    triangles: u64,
}

impl Counts {
    const fn new() -> Self {
        Self {
            ticks: AtomicU64::new(0),
            calls: AtomicU64::new(0),
            triangles: AtomicU64::new(0),
        }
    }

    /// Runs `call`, which is for `triangles`, and counts it; how many calls were counted before.
    fn time<R>(&self, triangles: usize, call: impl FnOnce() -> R) -> (R, u64) {
        let from = ticks();
        let result = call();
        self.ticks.fetch_add(ticks().saturating_sub(from), Relaxed);
        // (A 32-bit count, of which the title takes one below zero for none.)
        self.triangles
            .fetch_add(u64::try_from(triangles as i32).unwrap_or(0), Relaxed);
        (result, self.calls.fetch_add(1, Relaxed))
    }

    fn take(&self) -> Sum {
        Sum {
            ticks: self.ticks.swap(0, Relaxed),
            calls: self.calls.swap(0, Relaxed),
            triangles: self.triangles.swap(0, Relaxed),
        }
    }
}

/// The processor's time stamp.
#[inline]
fn ticks() -> u64 {
    // SAFETY: every x86-64 processor has it.
    unsafe { core::arch::x86_64::_rdtsc() }
}

// In place of the three functions. Every argument is passed on whole, whatever part of it is read.

extern "system" fn bin_mesh(
    picture: usize,
    vertices: usize,
    indices: usize,
    count: usize,
    vertex_count: usize,
    clip: usize,
) -> usize {
    type Original = extern "system" fn(usize, usize, usize, usize, usize, usize) -> usize;
    // SAFETY: the function as it was, with its signature.
    let original: Original = unsafe { std::mem::transmute(ORIGINALS[BIN_MESH].load(Acquire)) };
    let triangles = count as i32 / 3;
    let (result, before) = COUNTS[BIN_MESH].time(triangles as usize, || {
        original(picture, vertices, indices, count, vertex_count, clip)
    });
    if before % LOOK_EVERY == 0 {
        say_when_due();
    }
    result
}

type Fill = extern "system" fn(usize, usize, usize, usize, usize) -> usize;

fn fill<const WHICH: usize>(
    list: usize,
    count: usize,
    triangles: usize,
    depth: usize,
    place: usize,
) -> usize {
    // SAFETY: the function as it was, with its signature.
    let original: Fill = unsafe { std::mem::transmute(ORIGINALS[WHICH].load(Acquire)) };
    COUNTS[WHICH]
        .time(count, || original(list, count, triangles, depth, place))
        .0
}

extern "system" fn small(
    list: usize,
    count: usize,
    triangles: usize,
    depth: usize,
    place: usize,
) -> usize {
    fill::<SMALL>(list, count, triangles, depth, place)
}

extern "system" fn large(
    list: usize,
    count: usize,
    triangles: usize,
    depth: usize,
    place: usize,
) -> usize {
    fill::<LARGE>(list, count, triangles, depth, place)
}

/// When a line was last said: the clock, the time stamp and the frame then.
static LAST: Mutex<Option<(Instant, u64, u64)>> = Mutex::new(None);

fn say_when_due() {
    // Another thread that looks says it.
    let Ok(mut last) = LAST.try_lock() else {
        return;
    };
    let now = (Instant::now(), ticks(), leonida_gpu::frame::current());
    let Some((at, ticks, frame)) = *last else {
        *last = Some(now);
        return;
    };
    let elapsed = now.0 - at;
    if elapsed < EVERY {
        return;
    }
    *last = Some(now);
    let sums = COUNTS.each_ref().map(Counts::take);
    let ms_a_tick = elapsed.as_secs_f64() * 1e3 / now.1.saturating_sub(ticks).max(1) as f64;
    tracing::info!("{}", line(sums, now.2.saturating_sub(frame), ms_a_tick));
}

fn line(sums: [Sum; 3], frames: u64, ms_a_tick: f64) -> String {
    let frames = frames.max(1) as f64;
    let ms = |ticks: u64| ticks as f64 * ms_a_tick / frames;
    let part = |s: Sum| {
        let each = s.ticks as f64 * ms_a_tick * 1e6 / s.triangles.max(1) as f64;
        format!(
            "{:.3} ms, {:.0} triangles of {each:.0} ns",
            ms(s.ticks),
            s.triangles as f64 / frames
        )
    };
    format!(
        "occlusion stats per frame: {:.3} ms on all of the title's threads together, over {frames:.0} frames; {:.1} meshes put in \
         tiles {}; small ones in a tile {}; large ones in a tile {} (LEONIDA_OCCLUSION_STATS)",
        ms(sums.iter().map(|s| s.ticks).sum()),
        sums[BIN_MESH].calls as f64 / frames,
        part(sums[BIN_MESH]),
        part(sums[SMALL]),
        part(sums[LARGE]),
    )
}

/// Places the three, or none if one of them is not the code the table names.
///
/// # Safety
/// `base` is where the image the table is for is mapped, and no title code
/// runs yet.
unsafe fn place(table: &Occlusion, base: usize) -> Result<(), String> {
    let hooks = [
        (table.bin_mesh, bin_mesh as *const () as usize),
        (table.small, small as *const () as usize),
        (table.large, large as *const () as usize),
    ];
    // SAFETY: mapped code of this image, by contract.
    if let Some((f, _)) = hooks.iter().find(|(f, _)| !unsafe { f.stands(base) }) {
        return Err(format!(
            "the code at title+{:#x} is not the one the table names",
            f.rva
        ));
    }
    for ((f, hook), original) in hooks.iter().zip(&ORIGINALS) {
        // SAFETY: the table is for this exact image, its code compared; each replacement has the
        // function's signature, and no title code runs yet.
        unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, *hook, original) }
            .map_err(|e| {
                format!(
                    "title+{:#x}: {e}; what was placed before it is counted",
                    f.rva
                )
            })?;
    }
    Ok(())
}

/// Places the counters in the image at `base` if the switch asks for them.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on("LEONIDA_OCCLUSION_STATS") {
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.occlusion) else {
        tracing::warn!(
            "occlusion stats: nothing known of this build, nothing is counted (LEONIDA_OCCLUSION_STATS)"
        );
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::info!(
            "hook: the time of the title's software occlusion is counted (LEONIDA_OCCLUSION_STATS)"
        ),
        Err(e) => tracing::warn!("occlusion stats: {e} (LEONIDA_OCCLUSION_STATS)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hooks and their counts are the process's.
    static ALONE: Mutex<()> = Mutex::new(());

    extern "system" fn six(a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> usize {
        a ^ b << 8 ^ c << 16 ^ d << 24 ^ e << 32 ^ f << 40
    }

    extern "system" fn five(a: usize, b: usize, c: usize, d: usize, e: usize) -> usize {
        a ^ b << 8 ^ c << 16 ^ d << 24 ^ e << 32
    }

    #[test]
    fn every_argument_and_the_result_pass_through() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let wide = |n: usize| n << 56 | n;
        ORIGINALS[BIN_MESH].store(six as *const () as usize, Release);
        ORIGINALS[SMALL].store(five as *const () as usize, Release);
        ORIGINALS[LARGE].store(five as *const () as usize, Release);
        let _ = COUNTS.each_ref().map(Counts::take);
        assert_eq!(
            bin_mesh(wide(1), wide(2), wide(3), wide(37), wide(5), wide(6)),
            six(wide(1), wide(2), wide(3), wide(37), wide(5), wide(6))
        );
        assert_eq!(
            small(wide(1), wide(9), wide(3), wide(4), wide(5)),
            five(wide(1), wide(9), wide(3), wide(4), wide(5))
        );
        // A count below zero is none.
        assert_eq!(
            large(1, 0xFFFF_FFFF, 3, 4, 5),
            five(1, 0xFFFF_FFFF, 3, 4, 5)
        );
        let counted = COUNTS
            .each_ref()
            .map(|c| (c.calls.load(Relaxed), c.triangles.load(Relaxed)));
        assert_eq!(counted, [(1, 12), (1, 9), (1, 0)]);
    }

    #[test]
    fn the_line_is_per_frame_and_per_triangle() {
        let sums = [
            Sum {
                ticks: 2_000,
                calls: 30,
                triangles: 1_000,
            },
            Sum {
                ticks: 1_000,
                calls: 5,
                triangles: 500,
            },
            Sum {
                ticks: 7_000,
                calls: 5,
                triangles: 100,
            },
        ];
        // A tick is a microsecond.
        let said = line(sums, 10, 1e-3);
        assert!(
            said.starts_with("occlusion stats per frame: 1.000 ms on all"),
            "{said}"
        );
        assert!(
            said.contains("3.0 meshes put in tiles 0.200 ms, 100 triangles of 2000 ns;"),
            "{said}"
        );
        assert!(
            said.contains("small ones in a tile 0.100 ms, 50 triangles of 2000 ns;"),
            "{said}"
        );
        assert!(
            said.contains("large ones in a tile 0.700 ms, 10 triangles of 70000 ns "),
            "{said}"
        );
        // No frame and no triangle.
        assert!(line([Sum::default(); 3], 0, 1e-3).contains("0 triangles of 0 ns"));
    }

    #[test]
    fn a_function_that_is_not_the_tables_leaves_the_others_alone() {
        let table = leonida_game::hooks::hooks(
            "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
        )
        .and_then(|h| h.occlusion)
        .expect("the build's entry");
        let zeros = [0u8; 64];
        // Three places of ours, none of them the title's code.
        let mut table = table;
        for (n, f) in [&mut table.bin_mesh, &mut table.small, &mut table.large]
            .into_iter()
            .enumerate()
        {
            f.rva = n * 20;
        }
        // SAFETY: nothing runs there, and nothing is written: the comparison refuses it.
        let refused = unsafe { place(&table, zeros.as_ptr() as usize) };
        assert!(refused.is_err_and(|e| e.contains("not the one the table names")));
        assert!(zeros.iter().all(|&b| b == 0));
    }

    /// The title's own functions, run from the player's copy at `LEONIDA_GAME_DIR` (skipped
    /// without; it is only read, into memory), give the same bytes through the counters.
    #[test]
    fn the_titles_functions_give_the_same_through_the_counters() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        /// The picture's bytes: counts of large and of small triangles by tile, the matrix, the
        /// options, how many triangles, the tiles' lists and the triangles.
        const SMALL_COUNTS: usize = 0x30;
        const MATRIX: usize = 0x60;
        const DEPTH_SCALE: usize = 0xCC;
        const KEPT: usize = 0xF8;
        const LISTS: usize = 0xFC;
        const LIST: usize = 0xE00;
        const MOST: usize = 0x700;
        const TRIANGLES: usize = 0xA900;
        const SAMPLES: usize = 32 * 24 * 4;
        /// Where the title keeps the places of a tile's sixteen parts, made at the first call, and
        /// what says that they are made. The parts are 8 by 6 pixels.
        const PARTS: usize = 0x9E4_FF40;
        const PARTS_MADE: usize = 0x9E4_FF80;
        #[repr(C, align(64))]
        #[derive(Clone)]
        struct Picture([u8; TRIANGLES + MOST * 64]);
        #[repr(C, align(64))]
        struct Tile([f32; SAMPLES]);
        #[repr(C, align(16))]
        #[derive(Clone, Copy)]
        struct Four([f32; 4]);

        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        let table = leonida_game::hooks::hooks(
            "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
        )
        .and_then(|h| h.occlusion)
        .expect("the build's entry");
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3C);
        let (size, count, sections) = (
            word(pe + 24 + 56),
            word(pe + 6) & 0xFFFF,
            pe + 24 + (word(pe + 20) & 0xFFFF),
        );
        // SAFETY: memory of ours, freed below.
        let image = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                size,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_EXECUTE_READWRITE,
            )
        } as usize;
        assert_ne!(image, 0);
        for section in (0..count).map(|n| sections + n * 40) {
            let (at, len, from) = (word(section + 12), word(section + 16), word(section + 20));
            let bytes = &file[from..from + len.min(size - at)];
            // SAFETY: inside the image allocated above.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), (image + at) as *mut u8, bytes.len())
            };
        }
        for part in 0..16u32 {
            // SAFETY: as above.
            unsafe {
                ((image + PARTS) as *mut u32)
                    .add(part as usize)
                    .write(part / 4 * 6 * 32 + part % 4 * 8)
            };
        }
        // SAFETY: as above.
        unsafe { ((image + PARTS_MADE) as *mut i32).write(i32::MIN) };

        type Bin =
            extern "system" fn(*mut u8, *const Four, *const u8, usize, usize, usize) -> usize;
        type Fill =
            extern "system" fn(*const u16, usize, *const u8, *mut f32, *const Four) -> usize;
        // SAFETY: the three functions, mapped above with all they read and call.
        let (bin, small, large): (Bin, Fill, Fill) = unsafe {
            (
                std::mem::transmute::<usize, Bin>(image + table.bin_mesh.rva),
                std::mem::transmute::<usize, Fill>(image + table.small.rva),
                std::mem::transmute::<usize, Fill>(image + table.large.rva),
            )
        };
        // A few hundred meshes of 1 to 84 triangles, from under a pixel to larger than the picture.
        let draw = || {
            let mut seed = 0x9E37_79B9_7F4A_7C15u64;
            let mut next = |from: f32, to: f32| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                from + (seed >> 40) as f32 / (1u32 << 24) as f32 * (to - from)
            };
            let mut hash = blake3::Hasher::new();
            let (mut meshes, mut drawn, mut filled) = (0, 0, [0usize; 2]);
            let mut covered = 0usize;
            for round in 0..300 {
                let mut picture = Box::new(Picture([0; TRIANGLES + MOST * 64]));
                let mut put =
                    |at: usize, bytes: [u8; 4]| picture.0[at..at + 4].copy_from_slice(&bytes);
                (0..12).for_each(|t| put(SMALL_COUNTS + t * 4, (MOST as i32 - 1).to_le_bytes()));
                // x, y and z as they are; w grows a little with z.
                for (row, column) in [(0, 0), (1, 1), (2, 2), (3, 3)] {
                    put(MATRIX + (row * 4 + column) * 4, 1f32.to_le_bytes());
                }
                put(MATRIX + 11 * 4, 0.02f32.to_le_bytes());
                put(DEPTH_SCALE, 1f32.to_le_bytes());
                let across = [0.5, 3.0, 10.0, 40.0, 300.0][round % 5];
                let triangles = 1 + next(0.0, 84.0) as usize;
                let vertices: Vec<Four> = (0..triangles)
                    .flat_map(|_| {
                        let (x, y, z) = (next(-4.0, 132.0), next(-4.0, 76.0), next(1.0, 40.0));
                        let mut near =
                            |v: f32| (v + next(-across, across) / 2.0) * (1.0 + 0.02 * z);
                        [(); 3].map(|()| Four([near(x), near(y), z, 1.0]))
                    })
                    .collect();
                let indices: Vec<u8> = (0..vertices.len() as u8).collect();
                bin(
                    picture.0.as_mut_ptr(),
                    vertices.as_ptr(),
                    indices.as_ptr(),
                    indices.len(),
                    vertices.len(),
                    0,
                );
                (meshes, drawn) = (meshes + 1, drawn + triangles);
                hash.update(&picture.0);
                assert_ne!(
                    i32::from_le_bytes(picture.0[KEPT..KEPT + 4].try_into().unwrap()),
                    -1
                );
                for t in 0..12 {
                    let count = |at: usize| {
                        i32::from_le_bytes(
                            picture.0[at + t * 4..at + t * 4 + 4].try_into().unwrap(),
                        )
                    };
                    let (larges, last) = (count(0) as usize, count(SMALL_COUNTS));
                    let smalls = (MOST as i32 - 1 - last) as usize;
                    let place = Four([(t % 4 * 32) as f32, (t / 4 * 24) as f32, 0.0, 0.0]);
                    let mut tile = Box::new(Tile([0.0; SAMPLES]));
                    // SAFETY: the tile's list, large triangles from its start and small ones from its end.
                    let list: *const u16 =
                        unsafe { picture.0.as_ptr().add(LISTS + t * LIST) }.cast();
                    let data = picture.0[TRIANGLES..].as_ptr();
                    // As the title does, no call for no triangle.
                    if larges != 0 {
                        large(list, larges, data, tile.0.as_mut_ptr(), &place);
                    }
                    if smalls != 0 {
                        small(
                            list.wrapping_offset(last as isize + 1),
                            smalls,
                            data,
                            tile.0.as_mut_ptr(),
                            &place,
                        );
                    }
                    filled = [filled[0] + smalls, filled[1] + larges];
                    covered += tile.0.iter().filter(|&&d| d != 0.0).count();
                    for depth in &tile.0 {
                        hash.update(&depth.to_bits().to_le_bytes());
                    }
                }
            }
            assert!(covered > 100_000, "{covered}");
            (
                hash.finalize(),
                meshes,
                drawn as u64,
                filled.map(|n| n as u64),
            )
        };
        let stock = draw();
        // SAFETY: the image above, which nothing runs now.
        unsafe { place(&table, image) }.expect("the player's copy is the build's");
        let _ = COUNTS.each_ref().map(Counts::take);
        let counted = draw();
        assert_eq!(stock, counted);
        let sums = COUNTS.each_ref().map(Counts::take);
        assert_eq!(
            (sums[BIN_MESH].calls, sums[BIN_MESH].triangles),
            (counted.1, counted.2)
        );
        assert_eq!([sums[SMALL].triangles, sums[LARGE].triangles], counted.3);
        assert!(sums.iter().all(|s| s.ticks != 0));
        // SAFETY: nothing of it is called again.
        unsafe { VirtualFree(image as *mut _, 0, MEM_RELEASE) };
    }
}
