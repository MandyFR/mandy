//! Films the player does not want to see (docs/PC_SYSTEM.md, "Films"): the one before the menu, and the moving pictures of the menu.
//!
//! The library opens a film as ever. One that is left out is put on its last picture before its first one is shown, and none of it is unpacked: the
//! engine sees that it is over and goes on. Only the functions the engine calls for an open film are ours, and all of them take the film first and
//! three plain arguments at the most, so four are handed on as they are. Once the world is there every film plays: a mission waits for its own.
//!
//! The one before the menu is the first of a run. While a saved game loads, before the world is drawn, the televisions in it open films of their own
//! that play once as well. Left out, those were never unpacked, and their screens showed what nothing looks like: green. So one that is left out is
//! black: the engine shows it for a frame before it sees that it is over.
//! From an earlier port's `bink.rs` by C-GDev (GPL-3.0-or-later).
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering::*};

use super::tasks::lock;

/// 0: all play; 1: the first is left out, if it plays once; 2: those that begin again as well.
static WHICH: AtomicU8 = AtomicU8::new(0);

pub(crate) fn skip_films(which: u8) {
    WHICH.store(which, Relaxed);
}

/// How the library's description of an open film begins.
#[repr(C)]
struct Film {
    width: u32,
    height: u32,
    pictures: u32,
    /// The one it shows, from 1; and the one before.
    now: u32,
    last: u32,
    _rate: [u32; 2],
    _error: u32,
    flags: u32,
    _more: [u32; 35],
    /// Where its pictures go, once the engine has said so.
    room: *const Room,
}
const _: () = assert!(std::mem::offset_of!(Film, flags) == 0x20 && std::mem::offset_of!(Film, room) == 0xb0);

/// The engine's room for the pictures of a film: up to three, of which one is shown.
#[repr(C)]
struct Room {
    pictures: u32,
    /// Width and height of what is bright and dark (and of what is seen through), and of the two for the colour.
    light: [u32; 2],
    colour: [u32; 2],
    shown: u32,
    /// Of each picture: light, red, blue, what is seen through, and how bright it may be.
    planes: [[Plane; 5]; 3],
}
const _: () = assert!(std::mem::offset_of!(Room, planes) == 0x18 && size_of::<Room>() == 0x108);

#[repr(C)]
#[derive(Clone, Copy)]
struct Plane {
    at: *mut u8,
    there: u32,
    /// From one row to the next.
    row: u32,
}
/// It begins again after its last picture.
const AGAIN: u32 = 0x80;

type Call = extern "system" fn(*mut Film, usize, usize, usize) -> usize;

/// The library's functions, ours in their place, and theirs.
const NAMES: [&str; 9] =
    ["BinkClose", "BinkWait", "BinkShouldSkip", "BinkDoFrame", "BinkDoFrameAsync", "BinkDoFrameAsyncMulti", "BinkDoFrameAsyncWait", "BinkNextFrame", "BinkGoto"];
// (There is no picture to wait for, to pass over or to go to; and what is begun is done.)
const OURS: [Call; 9] = [close, of::<1, 0>, of::<2, 0>, of::<3, 0>, of::<4, 1>, of::<5, 1>, of::<6, 1>, of::<7, 0>, of::<8, 0>];
/// Those that have a picture unpacked.
const UNPACK: std::ops::Range<usize> = 3..6;
static THEIRS: [AtomicUsize; 9] = [const { AtomicUsize::new(0) }; 9];

/// Whoever is to be called for the library's function `name`, which is at `at`.
pub(super) fn instead(name: &str, at: usize) -> usize {
    let Some(i) = NAMES.iter().position(|&n| n == name) else { return at };
    THEIRS[i].store(at, Release);
    OURS[i] as usize
}

/// What is done with an open film.
#[derive(Clone, Copy, PartialEq)]
enum Fate {
    Played,
    LeftOut,
    /// Left out, and its pictures are black.
    Black,
}

/// The open films that were looked at.
static OPEN: Mutex<Option<HashMap<usize, Fate>>> = Mutex::new(None);
/// One was looked at in this run.
static SEEN: AtomicBool = AtomicBool::new(false);

fn left_out(which: u8, again: bool, pictures: u32, in_the_world: bool, first: bool) -> bool {
    pictures > 0 && !in_the_world && if again { which == 2 } else { which != 0 && first }
}

/// `unpacks`: the engine wants the film's picture unpacked.
fn is_left_out(film: *mut Film, unpacks: bool) -> bool {
    if film.is_null() {
        return false;
    }
    let mut open = lock(&OPEN);
    let fate = open.get_or_insert_default().entry(film as usize).or_insert_with(|| {
        // SAFETY: the film the library opened for the engine.
        let Film { width, height, pictures, flags, .. } = unsafe { film.read_unaligned() };
        let again = flags & AGAIN != 0;
        // (Other tests of this process draw worlds of theirs.)
        let in_the_world = !cfg!(test) && crate::render::frames::world_drawn();
        let out = left_out(WHICH.load(Relaxed), again, pictures, in_the_world, !SEEN.swap(true, Relaxed));
        let what = if out { "left out" } else { "played" };
        tracing::info!("films: one of {width}x{height} with {pictures} pictures{} is {what}", if again { ", over and over," } else { "" });
        if out { Fate::LeftOut } else { Fate::Played }
    });
    if *fate == Fate::Played {
        return false;
    }
    // (Only now: the engine keeps the room while a picture is unpacked into it, and may give it back at any other time.)
    // SAFETY: as above, with the room the engine gave it.
    if unpacks && *fate == Fate::LeftOut && unsafe { blacken(&film.read_unaligned()) } {
        *fate = Fate::Black;
    }
    // SAFETY: as above; the engine reads these, and the library does nothing with this film any more but close it.
    unsafe { ((*film).now, (*film).last) = ((*film).pictures, (*film).pictures) };
    true
}

/// Makes the pictures of a film that is left out black: the engine shows one before it sees that the film is over, and one nothing was written to is
/// green. Whether that is done: the engine may have no room for them yet.
///
/// # Safety
/// The film's room, if it has any, is as the engine gave it to the library.
unsafe fn blacken(film: &Film) -> bool {
    // SAFETY: by contract.
    let Some(room) = (unsafe { film.room.as_ref() }) else { return false };
    // (What is seen through and how bright it may be stay: nothing then, and as dark as that.)
    let sizes = [(room.light, 0), (room.colour, 0x80), (room.colour, 0x80)];
    let pictures = &room.planes[..room.planes.len().min(room.pictures as usize)];
    let planes = || pictures.iter().flat_map(|planes| planes.iter().zip(sizes)).filter(|(plane, _)| plane.there != 0);
    if planes().next().is_none() || planes().any(|(plane, ([width, _], _))| plane.at.is_null() || plane.row < width) {
        return false;
    }
    for (plane, ([width, height], what)) in planes() {
        for row in 0..height as usize {
            // SAFETY: by contract; the library writes its pictures to the same places.
            unsafe { plane.at.add(row * plane.row as usize).write_bytes(what, width as usize) };
        }
    }
    true
}

fn theirs(i: usize) -> Call {
    // SAFETY: ours is called only where `instead` put it, and that has theirs from then on.
    unsafe { std::mem::transmute::<usize, Call>(THEIRS[i].load(Acquire)) }
}

/// The function `I`, which answers `DONE` for a film that is left out.
extern "system" fn of<const I: usize, const DONE: usize>(film: *mut Film, a: usize, b: usize, c: usize) -> usize {
    if is_left_out(film, UNPACK.contains(&I)) { DONE } else { theirs(I)(film, a, b, c) }
}

extern "system" fn close(film: *mut Film, a: usize, b: usize, c: usize) -> usize {
    // (Another film may lie in its place.)
    if let Some(open) = lock(&OPEN).as_mut() {
        open.remove(&(film as usize));
    }
    theirs(0)(film, a, b, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn films_are_left_out_only_before_the_world() {
        assert_eq!([0, 1, 2].map(|which| left_out(which, false, 300, false, true)), [false, true, true]);
        assert_eq!([0, 1, 2].map(|which| left_out(which, true, 300, false, true)), [false, false, true]);
        assert!(!left_out(2, false, 300, true, true) && !left_out(2, false, 0, false, true));
    }

    /// A television's, while the saved game it stands in loads.
    #[test]
    fn only_the_first_of_those_that_play_once_is_left_out() {
        assert_eq!([0, 1, 2].map(|which| left_out(which, false, 987, false, false)), [false; 3]);
        assert!(left_out(2, true, 502, false, false), "the menu's own is not the first");
    }

    fn film(flags: u32, room: *const Room) -> Film {
        Film { width: 3840, height: 2160, pictures: 450, now: 1, last: 0, _rate: [30, 1], _error: 0, flags, _more: [0; 35], room }
    }

    /// Nothing written is green. The engine shows a picture of a film that is left out before it sees that it is over.
    #[test]
    fn a_film_left_out_is_black() {
        const ROW: usize = 24;
        let none = Plane { at: std::ptr::null_mut(), there: 0, row: 0 };
        let mut room = Room { pictures: 2, light: [16, 8], colour: [8, 4], shown: 0, planes: [[none; 5]; 3] };
        let mut memory = vec![[7u8; ROW * 8]; 10];
        for (i, plane) in memory.iter_mut().enumerate() {
            // (No room yet for the last one, as while the engine makes its textures.)
            room.planes[i / 5][i % 5] = Plane { at: if i == 7 { std::ptr::null_mut() } else { plane.as_mut_ptr() }, there: (i % 5 < 3).into(), row: ROW as u32 };
        }
        let mut one = film(0, &room);
        // SAFETY: the room above, and memory enough for each plane in it.
        assert!(!unsafe { blacken(&one) });
        assert!(memory[..5].iter().all(|plane| plane.iter().all(|&b| b == 7)), "not before there is room for all");
        room.planes[1][2].at = memory[7].as_mut_ptr();
        one.room = &room;
        // SAFETY: as above.
        assert!(unsafe { blacken(&one) });
        for (i, plane) in memory.iter().enumerate() {
            let ([width, height], filled) = [([16, 8], 0), ([8, 4], 128), ([8, 4], 128), ([0, 0], 0), ([0, 0], 0)][i % 5];
            for (n, &b) in plane.iter().enumerate() {
                let inside = n % ROW < width && n / ROW < height;
                assert_eq!(b, if inside { filled } else { 7 }, "plane {i}, byte {n}");
            }
        }
    }

    #[test]
    fn a_film_left_out_is_on_its_last_picture_and_the_others_are_the_librarys() {
        extern "system" fn library(_: *mut Film, a: usize, _: usize, c: usize) -> usize {
            a + c
        }
        let call = |name: &str| -> Call {
            // SAFETY: a function of this kind on both sides.
            unsafe { std::mem::transmute::<usize, Call>(instead(name, library as *const () as usize)) }
        };
        let [wait, begin, next, close] = ["BinkWait", "BinkDoFrameAsync", "BinkNextFrame", "BinkClose"].map(call);
        assert_eq!(instead("BinkOpen", 7), 7);
        let film = |flags| film(flags, std::ptr::null());
        let (mut once, mut over, mut later) = (film(0), film(AGAIN), film(0));
        let (mut light, none) = ([7u8; 4], Plane { at: std::ptr::null_mut(), there: 0, row: 0 });
        let mut room = Room { pictures: 1, light: [4, 1], colour: [2, 1], shown: 0, planes: [[none; 5]; 3] };
        room.planes[0][0] = Plane { at: light.as_mut_ptr(), there: 1, row: 4 };
        once.room = &room;
        skip_films(1);
        assert_eq!((wait(&mut once, 40, 0, 2), light), (0, [7; 4]), "nothing is written while no picture is asked for");
        assert_eq!((begin(&mut once, 40, 0, 2), light, next(&mut once, 0, 0, 0)), (1, [0; 4], 0));
        assert_eq!((once.now, once.last), (450, 450));
        assert_eq!((wait(&mut over, 40, 0, 2), over.now), (42, 1));
        assert_eq!((wait(&mut later, 40, 0, 2), begin(&mut later, 40, 0, 2), later.now), (42, 42, 1));
        // A film that is open stays as it was looked at; the next one in its place is looked at anew.
        skip_films(0);
        assert_eq!(wait(&mut once, 40, 0, 2), 0);
        assert_eq!(close(&mut once, 40, 0, 2), 42);
        assert_eq!(wait(&mut once, 40, 0, 2), 42);
        close(&mut once, 0, 0, 0);
        close(&mut over, 0, 0, 0);
        close(&mut later, 0, 0, 0);
    }
}
