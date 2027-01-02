//! No memory of the card's for the notes of the console's own builder of ray structures (`docs/PC_RENDER.md`, "Structures for rays").
//!
//! The engine keeps a buffer of 64 MiB (40 on the smaller console) for what that builder notes while it works, rays on or off, and hands its address to the
//! two functions that build: on the graphics queue and on the compute queue. Ours stand in place of both, whatever the settings are ([`super::rays`]), and take
//! their notes elsewhere. Nothing else of the engine's asks where the buffer is. So it stays what it is to the engine, an object with an address, and that
//! address has its place in a window as ever, with nothing behind it: what is read there is noughts, and what is written is gone (tiled resources tier 2, [`super::card`]).
//!
//! It is known by where the engine keeps it, and has to look as it always does; else it gets memory like any other. Whatever else should lie at these addresses has
//! memory of its own account. `LEONIDA_NATIVE_RAY_NOTES=0`: this one has some, too. (Origin: NOTICE.md.)
use std::sync::OnceLock;

use super::super::buffers::Buffers;
use super::super::space::Space;
use super::listening;
use crate::title::get;

/// The engine's pointer to the buffer. (It is written before the buffer gets its memory, for the engine puts such buffers on a list first. Should it make one at once, the
/// place says something else yet, and the buffer has memory.)
const POINTER: usize = 0x0842_07B0;
/// How large it is, by console (the engine's function at 0x7_5420).
const SIZES: [u64; 2] = [64 << 20, 40 << 20];
/// Words of four bytes that programs only write, in memory that is the card's alone.
const STRIDE: u16 = 4;
const BIND: u16 = 0x80;
const FLAGS: u16 = 0x1381;

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::super::stays_on("LEONIDA_NATIVE_RAY_NOTES"))
}

/// Whether the buffer the engine has just made is that one and is left without memory. Else it is to get some like any other.
pub(super) fn taken(object: usize) -> bool {
    let mut is = false;
    if on() {
        // SAFETY: a variable of the engine's, and the buffer it has just made, alive for the call.
        listening("the notes of the console's builder", |s| is = unsafe { take(object, get(s.base + POINTER), &s.r.space, &s.buffers) });
    }
    is
}

/// Its bytes, if everything about the object is as it always is.
///
/// # Safety
/// `object` is a buffer object of the engine's, alive for the call.
unsafe fn looks_right(object: usize) -> Option<(u64, u64)> {
    // SAFETY: the caller's.
    unsafe {
        let stride = get::<u16>(object + 0xc) & 0xfff;
        let len = u64::from(get::<u32>(object + 8)) * u64::from(stride);
        let right = stride == STRIDE && SIZES.contains(&len) && get::<u16>(object + 0xe) == BIND && get::<u16>(object + 0x10) == FLAGS;
        right.then(|| (get(object + 0x18), len))
    }
}

/// `kept`: the one the engine has for the notes.
///
/// # Safety
/// As [`looks_right`].
unsafe fn take(object: usize, kept: usize, space: &Space, buffers: &Buffers) -> bool {
    if object != kept {
        return false;
    }
    // SAFETY: the caller's.
    let why = match unsafe { looks_right(object) } {
        None => "does not look as it always does",
        Some((address, len)) if !Space::holds(address, len) => "lies where no window is",
        Some((address, _)) if space.in_arena(address) => "lies in the frames' data",
        Some((address, len)) if space.any_shown(address, len) => "lies where the card sees the processor's memory",
        Some((address, len)) => {
            // (What the object was before is over, as when any buffer is made again.)
            buffers.released(object);
            tracing::info!("PC renderer: {} MiB of the card's memory spared: the notes of the console's builder of ray structures at {address:#x}, which nobody writes here", len >> 20);
            return true;
        }
    };
    tracing::info!("PC renderer: the buffer for the notes of the console's builder of ray structures {why}, and has memory like any other");
    false
}

#[cfg(test)]
#[path = "ray_notes_tests.rs"]
mod tests;
