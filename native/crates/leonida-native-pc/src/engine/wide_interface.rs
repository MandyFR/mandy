//! The interface on a picture that is wider than 16:9.
//!
//! The engine can draw its interface into a picture as wide as the output ([`super::budget`] makes the room, the settings ask for it). Two things of it still
//! go by 16:9:
//!
//! - It lays the interface into the middle 16:9 of its picture, and what stands beside something in the world ends up too close to the middle: at 32:9
//!   at half the distance it should have. (It works out such places for the whole picture.) Now all of its picture is the interface's.
//! - Its full-screen films, the pictures of the loading screen among them, are made for 16:9 and fill what they are given: on a wide picture they are
//!   enlarged until their top and bottom are gone. Now they are shown whole in the middle, and nothing of them beside it.
//!
//! Who found both is in NOTICE.md.
//!
//! A picture narrower than 16:9 can have an interface of its shape as well. The engine gives that all of its picture by itself; only what fills the
//! whole of it would lose its sides, and is shown whole too.
//!
//! What the engine lays out, draws and shows for 16:9 besides (the HUD, menus and pages, films, title cards, the mini-games) goes to the edges of a
//! wider picture then, or is stretched over it. `leonida-wide` puts it where it is at 16:9 ([`keep_shapes`]).
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::Acquire;

use leonida_native_game::hooks::Function;
use leonida_wide::{Loader, Picture};

/// Where the engine passes over the narrowing if the interface's picture is no wider than 16:9: `jbe`, and where it goes stays.
const NARROWS: usize = 0x032B_E289;

/// Lays a film out in the place it was given.
const LAYS_OUT: Function = Function {
    rva: 0x013C_C090,
    entry: &[
        0x56, 0x57, 0x55, 0x53, // push rsi, rdi, rbp, rbx
        0x48, 0x81, 0xEC, 0xC8, 0, 0, 0, // sub rsp, 0C8h
    ],
    rip_relative: &[],
};
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

/// A film's place in the picture and the part of it that is drawn at all, each left, top, width and height; whether that part counts; and how the film
/// is fitted into its place.
const PLACE: usize = 0xB0;
const PART: usize = 0xC0;
const FLAGS: usize = 0xD0;
const FIT: usize = 0xF0;
/// Of the flags: only [`PART`] is drawn.
const IN_PART: u32 = 4;
/// Of the ways to fit: all of the film is seen; all of the place is filled.
const WHOLE: u32 = 1;
const FILLS: u32 = 3;

/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet; the interface's picture is as wide as the output's.
pub(crate) unsafe fn install(base: usize) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared. The hook takes what the function takes, a film.
    unsafe {
        super::change(base, NARROWS, &[0x76, 0x2C], &[0xEB, 0x2C], "the interface's part of a wide picture")?;
        super::before(base, &LAYS_OUT, lays_out as *const () as usize, &ORIGINAL, "the films of a wide picture")?;
    }
    tracing::info!("the engine: its interface has all of the wide picture");
    Ok(())
}

const LOADER: Loader = Loader {
    // SAFETY (all three): as the callers have it, which is what these ask for.
    call_site: |site, old, ours| unsafe { leonida_native_loader::call_site(site, old, ours) }.map_err(|e| e.to_string()),
    call_stub: |at, old, code| unsafe { leonida_native_loader::call_stub(at, old, code) }.map_err(|e| e.to_string()),
    detour: |at, entry, ours, original| unsafe { leonida_native_loader::detour(at, entry, &[], ours, original) }.map_err(|e| e.to_string()),
};

/// What the engine makes for 16:9 keeps its place and its shape on a picture of the size `output`, whose interface has the size `interface`. `edges`:
/// what is in the HUD and the menus stands at the picture's edges and not in its 16:9 middle. What does not fit the program is left as the engine has
/// it, and so is everything on a picture that is not wider than 16:9.
///
/// # Safety
/// As [`install`], which was called.
pub(crate) unsafe fn keep_shapes(base: usize, output: (u32, u32), interface: (u32, u32), edges: bool) {
    // SAFETY: by contract.
    for (part, done) in unsafe { leonida_wide::install(base, &LOADER, &Picture { output, interface, edges }) } {
        match done {
            Ok(()) => tracing::info!("the engine: {part}"),
            Err(why) => tracing::warn!("the engine: not so that {part}: {why}"),
        }
    }
}

/// Before [`LAYS_OUT`].
extern "system" fn lays_out(film: *mut u8) {
    // SAFETY: the engine's own film, which it is about to lay out on this thread, with its fields where the function itself has them; the original is
    // there before anything of the engine's runs.
    unsafe {
        let original: extern "system" fn(*mut u8) = std::mem::transmute(ORIGINAL.load(Acquire));
        fit(film, super::budget::narrow(), |film| original(film));
    }
}

/// `lay` is told to show a film whole that would fill a place wider than 16:9, or all of an interface of the size `narrow`.
///
/// # Safety
/// `film` has the fields above, and nobody else writes them now.
unsafe fn fit(film: *mut u8, narrow: Option<(u32, u32)>, lay: impl Fn(*mut u8)) {
    // SAFETY: by contract.
    unsafe {
        let (how, flags) = (film.add(FIT).cast::<u32>(), film.add(FLAGS).cast::<u32>());
        let middle = if how.read() == FILLS { middle(film.add(PLACE).cast::<[i32; 4]>().read(), narrow) } else { None };
        let Some(middle) = middle else { return lay(film) };
        film.add(PART).cast::<[i32; 4]>().write(middle);
        flags.write(flags.read() | IN_PART);
        how.write(WHOLE);
        lay(film);
        how.write(FILLS);
    }
}

/// The 16:9 in the middle of a place, if that is wider (1366x768 and its like are 16:9 but for a pixel) or all of an interface of the size `narrow`,
/// which is narrower. (A small place in the interface may be narrow on purpose.)
fn middle([left, top, width, height]: [i32; 4], narrow: Option<(u32, u32)>) -> Option<[i32; 4]> {
    if narrow.is_some_and(|(w, h)| (i64::from(width), i64::from(height)) == (i64::from(w), i64::from(h))) {
        let low = i32::try_from(i64::from(width) * 9 / 16).ok()?;
        return Some([left, top + (height - low) / 2, width, low]);
    }
    let across = i32::try_from(i64::from(height) * 16 / 9).ok()?;
    (height > 0 && i64::from(across) * 101 < i64::from(width) * 100).then(|| [left + (width - across) / 2, top, across, height])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `LEONIDA_NATIVE_TEST_PROGRAM=<the game's exe>`: laid out in memory, where none of it runs, with every change of the engine's and those for a wide
    /// picture, in the order of a start. So each place has the bytes that whatever goes there expects, and no two want the same.
    #[test]
    #[ignore = "needs the game's program (LEONIDA_NATIVE_TEST_PROGRAM)"]
    fn all_of_a_wide_picture_fits_the_program_and_the_engines_other_changes() {
        let file = std::fs::read(std::env::var("LEONIDA_NATIVE_TEST_PROGRAM").unwrap()).unwrap();
        for (i, output) in [(5120, 1440), (3440, 1440), (2560, 1080), (3840, 1600), (3840, 1200), (3840, 1080), (5120, 2160), (3840, 2400)].into_iter().enumerate() {
            let base = laid_out(&file);
            let interface = crate::engine::budget::interface_size(output.0, output.1);
            // SAFETY: memory laid out like the program, of which nothing ever runs.
            unsafe {
                if i == 0 {
                    // (Some of these go in once in a process.)
                    crate::engine::install(base).unwrap();
                }
                crate::engine::budget::fit(base, output.0, output.1).unwrap();
                crate::engine::shapes::fit(base, output.0, output.1).unwrap();
                install(base).unwrap();
                let parts = leonida_wide::install(base, &LOADER, &Picture { output, interface, edges: i % 2 == 1 });
                assert_eq!(!parts.is_empty(), leonida_wide::wide(output), "{output:?}");
                parts.iter().for_each(|(part, done)| assert_eq!(done, &Ok(()), "{output:?}: {part}"));
                crate::engine::map_cursor::install(base, interface).unwrap();
            }
        }
    }

    /// The program in memory as Windows would lay it out, for good.
    fn laid_out(file: &[u8]) -> usize {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        const PREFERRED: u64 = 0x1_4000_0000;
        let info = leonida_native_pe::ImageInfo::parse(file).unwrap();
        // SAFETY: memory of the test's own, as large as the program says.
        let base = unsafe { VirtualAlloc(std::ptr::null(), info.size_of_image as usize, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE) } as usize;
        assert_ne!(base, 0);
        // SAFETY: the headers and the sections lie in the program.
        let put = |at: usize, bytes: &[u8]| unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + at) as *mut u8, bytes.len()) };
        let held = |s: &leonida_native_pe::SectionInfo| &file[s.file_offset as usize..][..s.file_size.min(s.virtual_size) as usize];
        put(0, &file[..0x400]);
        info.sections.iter().for_each(|s| put(s.rva as usize, held(s)));
        // Its own addresses, for where it lies now.
        let mut blocks = held(info.sections.iter().find(|s| s.name.starts_with(".reloc")).expect("it can be moved"));
        while let Some((head, rest)) = blocks.split_first_chunk::<8>() {
            let [page, bytes] = [0, 4].map(|at| u32::from_le_bytes(head[at..at + 4].try_into().unwrap()) as usize);
            if bytes < 8 {
                break;
            }
            for entry in rest[..bytes - 8].chunks_exact(2).map(|e| u16::from_le_bytes([e[0], e[1]])).filter(|e| e >> 12 == 10) {
                let place = (base + page + usize::from(entry & 0xFFF)) as *mut u64;
                // SAFETY: the table names places in the program.
                unsafe { place.write_unaligned(place.read_unaligned() - PREFERRED + base as u64) };
            }
            blocks = &rest[bytes - 8..];
        }
        base
    }

    #[test]
    fn a_film_that_fills_a_wide_place_is_shown_whole_in_its_middle() {
        assert_eq!(middle([0, 0, 7680, 2160], None), Some([1920, 0, 3840, 2160]));
        assert_eq!(middle([100, 20, 5160, 2160], None), Some([760, 20, 3840, 2160]));
        // An interface that is narrower: what has all of it, and nothing else that is as narrow.
        assert_eq!(middle([0, 0, 3840, 2400], Some((3840, 2400))), Some([0, 120, 3840, 2160]));
        assert_eq!(middle([0, 0, 3840, 2880], Some((3840, 2880))), Some([0, 360, 3840, 2160]));
        for not in [[0, 0, 3840, 2160], [0, 0, 1920, 1200], [40, 40, 300, 600]] {
            assert_eq!(middle(not, Some((3840, 2400))), None, "{not:?}");
        }
        for not in [[0, 0, 3840, 2160], [0, 0, 1366, 768], [0, 0, 2560, 1600], [0, 0, 0, 0], [0, 0, 1920, -1], [0, 0, i32::MAX, i32::MAX]] {
            assert_eq!(middle(not, None), None, "{not:?}");
        }
        // (place, how it is fitted) to (the part, the flags, how it is fitted while it is laid out)
        for (place, narrow, how, part, flags, during) in [
            ([0, 0, 7680, 2160], None, FILLS, [1920, 0, 3840, 2160], 9 | IN_PART, WHOLE),
            ([0, 0, 3840, 2160], None, FILLS, [0; 4], 9, FILLS),
            ([0, 0, 7680, 2160], None, 0, [0; 4], 9, 0),
            ([0, 0, 7680, 2160], None, 2, [0; 4], 9, 2),
            ([0, 0, 3840, 2400], Some((3840, 2400)), FILLS, [0, 120, 3840, 2160], 9 | IN_PART, WHOLE),
        ] {
            let mut film = [0u32; 64];
            film[PLACE / 4..PLACE / 4 + 4].copy_from_slice(&place.map(|v: i32| v as u32));
            (film[FLAGS / 4], film[FIT / 4]) = (9, how);
            let before = film;
            let seen = std::cell::Cell::new(None);
            // SAFETY: a film of the test's own, large enough for every field.
            unsafe { fit(film.as_mut_ptr().cast(), narrow, |f| seen.set(Some(f.add(FIT).cast::<u32>().read()))) };
            assert_eq!(seen.get(), Some(during));
            assert_eq!(film[PART / 4..PART / 4 + 4], part.map(|v: i32| v as u32));
            assert_eq!((film[FLAGS / 4], film[FIT / 4]), (flags, how));
            for i in (0..film.len()).filter(|i| !(PART / 4..=FLAGS / 4).contains(i)) {
                assert_eq!(film[i], before[i], "{i}");
            }
        }
    }
}
