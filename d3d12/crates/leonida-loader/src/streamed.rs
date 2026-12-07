//! The title's streaming pager, heard (`LEONIDA_STREAMED_FINALS=1`, off by default): where its streamed resources'
//! physical chunks are placed and where they go back, so that the runtime knows which title memory the title will not
//! write again.
//!
//! Only RVAs and the first bytes of three functions, for the 1.0.2.1 executable, as the other detours here.
//!
//! Three functions of the title are hooked, each by a detour that runs the function as it was after saying what it
//! does (`detour.rs`: the build's hash and the entry's bytes are compared before anything is written):
//! - `xmem_pager_writeback_ranges_if_unaliased_q(map)`, the end of every store's place function: the map's physical
//!   chunks are placed. (It is not replaced whole; the title's own function still runs, so a console's cache-line
//!   write-back, if the pager's two windows are one, is done as before.)
//! - `xmem_stream_free_single_chunk_q(address, size, is_physical)`: a physical chunk goes back to the pager.
//! - `xmem_resource_map_release_q(manager, map)`: a map's chunks go back, those under 0x801 bytes to the tiny slab
//!   one by one and all of a map with a page count at +2 (neither through the function above).
//!
//! The events go to a sink the runtime sets ([`set_sink`]: `leonida-gpu` is not a dependency of this crate), which
//! keeps the registry of final ranges. The map is read as it was found: byte +0 the count of virtual chunks, byte +1
//! the count of physical ones, chunks of 24 bytes `{source, destination, size}` from +16, the physical ones after
//! the virtual ones. The releases are hooked first: a placement hooked without them would leave ranges final after
//! they went back, so the placement is only hooked once both releases are.
//!
//! Off: no detour, nothing read of the title. If a function's first bytes are not the ones named: nothing is
//! placed for that function, a line says so, and the runtime goes on as without the switch.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// `LEONIDA_STREAMED_FINALS=1`: the title's streamed chunks are heard as final ranges.
pub const STREAMED_FINALS_ENV: &str = "LEONIDA_STREAMED_FINALS";

/// A function of the build (1.0.2.1): its offset in the image and its first whole instructions, which the detour
/// displaces, with the offsets in them of the 32-bit displacements of RIP-relative operands.
struct Function {
    rva: usize,
    entry: &'static [u8],
    rip_relative: &'static [usize],
}

/// `xmem_pager_writeback_ranges_if_unaliased_q`: the load of window A's base (RIP-relative), then the compare
/// with window B's, a short branch and a return.
const PLACE: Function = Function {
    rva: 0x50F_75C0,
    entry: &[0x48, 0x8B, 0x05, 0xF9, 0x64, 0xD2, 0x04],
    rip_relative: &[3],
};
/// `xmem_stream_free_single_chunk_q`: the frame's allocation.
const RELEASE: Function = Function {
    rva: 0x4F8_EB60,
    entry: &[0x48, 0x81, 0xEC, 0x98, 0x00, 0x00, 0x00],
    rip_relative: &[],
};
/// `xmem_resource_map_release_q`: five pushes.
const RELEASE_MAP: Function = Function {
    rva: 0x4F8_EA40,
    entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53],
    rip_relative: &[],
};
/// The three functions that write the vertices of a vertex-buffer editor copy, each `fn(owner, ...)` of at most four
/// integer arguments: `gbuf_vertex_copy_fill_q`, `gbuf_vertex_copy_fill_from_editor_q`, `gbuf_vertex_copy_fill_b_q`.
/// The copy's memory is an allocation in the pager's windows that its vertex buffer uses in place (made before any
/// vertex is written); the bytes are final when the function returns, with the copy at owner +32 and its vertex
/// buffer object at copy +32. Each begins with four pushes (r15, r14, r13, r12).
const VERTEX_COPY_FILLS: [Function; 3] = [
    Function { rva: 0x9B_1CC0, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], rip_relative: &[] },
    Function { rva: 0xF8_33E0, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], rip_relative: &[] },
    Function { rva: 0x336_1680, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], rip_relative: &[] },
];
/// The video player's statement that a decoded frame is complete, which the texture events (`leonida_gpu`
/// `texevents`) hear for the movie's planes: the decoder writes them through pointers it keeps, with no lock.
/// `tex_bink_writeback_frame_planes(player)`: called at the end of `tex_bink_decode_frame` after the decode was waited
/// for; it covers every present plane of the set just decoded (CLWB), and does nothing unless the player has plane
/// textures of its own and plays. One argument in rcx. push rsi, rdi, rbx; sub rsp, 20h.
const VIDEO_WRITEBACK: Function =
    Function { rva: 0x532_F140, entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] };
/// Offsets in the player: a byte that is 0 when the player has plane textures of its own (1: none, nothing is
/// decoded), the state byte and its value while playing (the only state in which frames are decoded), the set just
/// decoded (a dword, Bink's `FrameNum`), and the sets' planes: plane `p` of set `i` at `sets_at + set_stride * i +
/// plane_stride * p`, its pointer (window A) at +0 and, present when not 0, its `Allocate` dword at +8; the sets and
/// planes a set the player has at most.
struct VideoPlanes {
    no_textures_at: usize,
    state_at: usize,
    playing: u8,
    set_at: usize,
    sets_at: usize,
    set_stride: usize,
    plane_stride: usize,
    sets: u32,
    planes: u32,
}
const VIDEO_PLANES: VideoPlanes = VideoPlanes {
    no_textures_at: 408,
    state_at: 452,
    playing: 9,
    set_at: 108,
    sets_at: 112,
    set_stride: 80,
    plane_stride: 16,
    sets: 3,
    planes: 5,
};
/// The title's globals of the pager: window A's base (the CPU's), the windows' size, window B's base (the GPU's).
const WINDOW_GLOBALS_RVA: [usize; 3] = [0x9E1_DAC0, 0x9E1_DAC8, 0x9E1_DAD0];

/// A chunk under this many bytes goes back to the tiny slab, not through the pager's function.
const TINY: usize = 0x801;

/// The pager's windows as `[cpu, size, gpu]`.
pub type Windows = [usize; 3];

/// What the runtime does with the title's events.
#[derive(Clone, Copy)]
pub struct Sink {
    /// The map's physical chunks (address in window A, bytes) are placed.
    pub placed: fn(Windows, &[(usize, usize)]),
    /// The physical chunk at that address of window A, that many bytes, goes back; `true` for one a map's release
    /// frees other than through `xmem_stream_free_single_chunk_q`.
    pub released: fn(Windows, usize, usize, bool),
    /// The title finished writing a vertex copy whose vertex buffer is that many bytes at that address (0 if the
    /// owner has no copy).
    pub filled: fn(Windows, usize, usize),
    /// The video player wrote back a decoded set: the player, the set, and its present planes (index in the set,
    /// pointer in window A).
    pub video_written: fn(Windows, usize, u32, &[(u32, usize)]),
    /// The video player's write-back did nothing, and why.
    pub video_skipped: fn(VideoSkip),
}

/// Why the video player's write-back did nothing.
#[derive(Clone, Copy, Debug)]
pub enum VideoSkip {
    /// The player has no plane textures of its own.
    NoTextures,
    /// The player is not playing.
    NotPlaying,
    /// The set index is past the sets a player has.
    SetIndex,
}

static SINK: OnceLock<Sink> = OnceLock::new();
/// The title's functions as they were, and where its globals for the pager's windows are.
static PLACE_AS_WAS: AtomicUsize = AtomicUsize::new(0);
static RELEASE_AS_WAS: AtomicUsize = AtomicUsize::new(0);
static RELEASE_MAP_AS_WAS: AtomicUsize = AtomicUsize::new(0);
static WINDOW_GLOBALS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
static VERTEX_FILLS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
/// `tex_bink_writeback_frame_planes` as it was.
static WRITEBACK: AtomicUsize = AtomicUsize::new(0);

/// Whether the switch asks for the pager to be heard.
pub fn asked() -> bool {
    crate::heap_events::asked() || std::env::var_os(STREAMED_FINALS_ENV).is_some_and(|v| v != "0")
}

/// Sets what the runtime does with the events (once; later calls are ignored). Events before it are not heard: a
/// chunk placed then is simply not final.
pub fn set_sink(sink: Sink) {
    let _ = SINK.set(sink);
}

/// The pager's windows as the title's globals hold them now; `None` before the hooks are armed.
fn windows() -> Option<Windows> {
    let at: Vec<usize> = WINDOW_GLOBALS.iter().map(|g| g.load(Relaxed)).collect();
    if at.contains(&0) {
        return None;
    }
    // SAFETY: the title's globals, eight bytes each, in its mapped image (their addresses were stored before any
    // detour could run).
    let read = |i: usize| unsafe { (at[i] as *const usize).read_volatile() };
    let w = [read(0), read(1), read(2)];
    // A global not set yet (the pager starts later): nothing is heard.
    w.iter().all(|&v| v != 0).then_some(w)
}

/// The physical chunks of a resource map's bytes (the header and the chunks its counts say): `(destination,
/// size)` of each. A map that is shorter than its counts say gives the chunks it holds.
fn physical_chunks(map: &[u8]) -> Vec<(usize, usize)> {
    let (virtuals, physicals) = match map {
        [v, p, ..] => (usize::from(*v), usize::from(*p)),
        _ => return Vec::new(),
    };
    let word = |at: usize| {
        map.get(at..at + 8)
            .map(|b| u64::from_le_bytes(b.try_into().expect("eight bytes")) as usize)
    };
    (virtuals..virtuals + physicals)
        .filter_map(|i| {
            let chunk = 16 + 24 * i;
            Some((word(chunk + 8)?, word(chunk + 16)?))
        })
        .collect()
}

/// The bytes of the resource map at `map`, as far as its header says it goes (at most 255 chunks of each kind).
///
/// # Safety
/// `map` is a resource map the title passed to one of its functions, alive for the call.
unsafe fn map_bytes<'a>(map: *const u8) -> &'a [u8] {
    if map.is_null() {
        return &[];
    }
    // SAFETY: by the contract, the header and the chunks it counts.
    unsafe {
        let (virtuals, physicals) = (usize::from(map.read()), usize::from(map.add(1).read()));
        std::slice::from_raw_parts(map, 16 + 24 * (virtuals + physicals))
    }
}

/// In place of `xmem_pager_writeback_ranges_if_unaliased_q(map)`: the map's physical chunks are final, then the
/// function as it was. (It returns what its register holds: the window's address or its loop's counter; passed
/// back as it comes.)
extern "system" fn chunks_placed(map: *const u8) -> u64 {
    // SAFETY: the function as it was, set before the detour was written.
    let original: extern "system" fn(*const u8) -> u64 =
        unsafe { std::mem::transmute(PLACE_AS_WAS.load(Relaxed)) };
    if let (Some(sink), Some(windows)) = (SINK.get(), windows()) {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        // SAFETY: the map the title passed, alive for this call.
        let chunks = physical_chunks(unsafe { map_bytes(map) });
        (sink.placed)(windows, &chunks);
    }
    original(map)
}

/// In place of `xmem_stream_free_single_chunk_q(address, size, is_physical)`: a physical chunk stops being final,
/// then the function gives it back (from then on it can be handed out again).
extern "system" fn chunk_released(address: u64, size: u64, is_physical: u64) -> u64 {
    // SAFETY: the function as it was, set before the detour was written; three arguments.
    let original: extern "system" fn(u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(RELEASE_AS_WAS.load(Relaxed)) };
    // A byte, in the low byte of its register.
    if is_physical & 0xff != 0
        && let (Some(sink), Some(windows)) = (SINK.get(), windows())
    {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        (sink.released)(windows, address as usize, size as usize, false);
    }
    original(address, size, is_physical)
}

/// In place of `xmem_resource_map_release_q(manager, map)`: the map's physical chunks that go back other than
/// through `xmem_stream_free_single_chunk_q` (under 0x801 bytes, to the tiny slab; all of a map with a page count
/// at +2) stop being final, then the function releases the map.
extern "system" fn map_released(manager: usize, map: *const u8) -> u64 {
    // SAFETY: the function as it was, set before the detour was written; two arguments.
    let original: extern "system" fn(usize, *const u8) -> u64 =
        unsafe { std::mem::transmute(RELEASE_MAP_AS_WAS.load(Relaxed)) };
    if let (Some(sink), Some(windows)) = (SINK.get(), windows()) {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        // SAFETY: the map the title passed, alive for this call.
        let bytes = unsafe { map_bytes(map) };
        for (address, size) in leaving_in_map(bytes) {
            (sink.released)(windows, address, size, true);
        }
    }
    original(manager, map)
}

extern "system" fn vertex_copy_filled_0(owner: u64, b: u64, c: u64, d: u64) -> u64 {
    vertex_copy_filled::<0>(owner, b, c, d)
}

extern "system" fn vertex_copy_filled_1(owner: u64, b: u64, c: u64, d: u64) -> u64 {
    vertex_copy_filled::<1>(owner, b, c, d)
}

extern "system" fn vertex_copy_filled_2(owner: u64, b: u64, c: u64, d: u64) -> u64 {
    vertex_copy_filled::<2>(owner, b, c, d)
}

/// In place of one of the three functions that write the vertices of a vertex-buffer editor copy (`fn(owner, ...)`):
/// the function itself, then the bytes of the vertex buffer of the copy the owner now shows are final
/// (`leonida_gpu::streamed::filled`). The buffer has no resource of the API (bind 9: `gbuf_wants_d3d_resource` is
/// false), so its range is read from the title's buffer object.
fn vertex_copy_filled<const N: usize>(owner: u64, b: u64, c: u64, d: u64) -> u64 {
    // SAFETY: the function as it was; it takes at most four integer arguments and its `rax` is passed back as it
    // comes.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(VERTEX_FILLS[N].load(Relaxed)) };
    let result = original(owner, b, c, d);
    // SAFETY: the owner the title passed, alive for this call: its current copy at +32 (null if none was made), the
    // copy's vertex buffer object at +32 (null if its creation failed), which the copy keeps alive.
    let (memory, len) = unsafe {
        let copy = (owner as *const u8).add(32).cast::<usize>().read_unaligned();
        let buffer = if copy == 0 { 0 } else { (copy as *const u8).add(32).cast::<usize>().read_unaligned() };
        if buffer == 0 {
            (0, 0)
        } else {
            let buffer = crate::wcheap_events::resource_at(buffer as *const u8);
            (buffer.memory, buffer.len)
        }
    };
    if let (Some(sink), Some(windows)) = (SINK.get(), windows()) {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        (sink.filled)(windows, memory, len);
    }
    result
}

/// In place of `tex_bink_writeback_frame_planes(player)`: the function itself (it only writes cache lines back), then,
/// as it decides, the present planes of the set just decoded are told to the texture events
/// (`leonida_gpu::texevents::video_written`) with their window-A pointers, or why it did nothing. Wrapped: one argument
/// in rcx, nothing read above its return address; the other argument registers are passed on as they come and `rax`
/// is passed back.
extern "system" fn planes_written_back(player: u64, b: u64, c: u64, d: u64) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(WRITEBACK.load(Relaxed)) };
    let result = original(player, b, c, d);
    let VideoPlanes { no_textures_at, state_at, playing, set_at, sets_at, set_stride, plane_stride, sets, planes } =
        VIDEO_PLANES;
    let p = player as *const u8;
    if p.is_null() {
        return result;
    }
    let (Some(sink), Some(windows)) = (SINK.get(), windows()) else { return result };
    let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
    // SAFETY: the player the title passed, alive through its own call; the offsets are the build's.
    let (no_textures, state) = unsafe { (p.add(no_textures_at).read(), p.add(state_at).read()) };
    if no_textures != 0 {
        (sink.video_skipped)(VideoSkip::NoTextures);
        return result;
    }
    if state != playing {
        (sink.video_skipped)(VideoSkip::NotPlaying);
        return result;
    }
    // SAFETY: as above.
    let set = unsafe { p.add(set_at).cast::<u32>().read_unaligned() };
    if set >= sets {
        (sink.video_skipped)(VideoSkip::SetIndex);
        return result;
    }
    let mut present = Vec::with_capacity(planes as usize);
    for plane in 0..planes as usize {
        // SAFETY: as above: the set's planes, 16 bytes each.
        let (buffer, allocate) = unsafe {
            let at = p.add(sets_at + set_stride * set as usize + plane_stride * plane);
            (at.cast::<u64>().read_unaligned(), at.add(8).cast::<u32>().read_unaligned())
        };
        if allocate != 0 && buffer != 0 {
            present.push((plane as u32, buffer as usize));
        }
    }
    (sink.video_written)(windows, player as usize, set, &present);
    result
}

/// Of a map's physical chunks, those that go back through the map's release and not through the pager's function:
/// all if the map has a page count at +2, else those under [`TINY`] bytes.
fn leaving_in_map(map: &[u8]) -> Vec<(usize, usize)> {
    let whole = map
        .get(2..4)
        .is_some_and(|b| u16::from_le_bytes([b[0], b[1]]) != 0);
    physical_chunks(map)
        .into_iter()
        .filter(|&(address, size)| address != 0 && (whole || size < TINY))
        .collect()
}

/// Whether the code at `at` starts with `entry`.
///
/// # Safety
/// `at` is in mapped code, `entry.len()` bytes readable.
unsafe fn prologue_is(at: usize, entry: &[u8]) -> bool {
    // SAFETY: by the contract.
    unsafe { std::slice::from_raw_parts(at as *const u8, entry.len()) == entry }
}

/// Hooks the pager's placement and releases of the image mapped at `base` whose original BLAKE3 is `hash`, when
/// [`STREAMED_FINALS_ENV`] asks and the build is 1.0.2.1. Returns whether the placement is heard (and with it, the
/// releases): nothing is final otherwise.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked() {
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!(
            "{STREAMED_FINALS_ENV}: not the 1.0.2.1 executable; no streamed chunk is final"
        );
        return false;
    }
    for (slot, rva) in WINDOW_GLOBALS.iter().zip(WINDOW_GLOBALS_RVA) {
        slot.store(base + rva, Relaxed);
    }
    // The vertex copies' fills: without them a vertex copy's piece keeps the bytes it had when it was made
    // (`leonida_gpu::pieces::filled`).
    let fills = [
        ("gbuf_vertex_copy_fill_q", vertex_copy_filled_0 as *const () as usize),
        ("gbuf_vertex_copy_fill_from_editor_q", vertex_copy_filled_1 as *const () as usize),
        ("gbuf_vertex_copy_fill_b_q", vertex_copy_filled_2 as *const () as usize),
    ];
    for (((what, hook), f), as_was) in fills.into_iter().zip(&VERTEX_COPY_FILLS).zip(&VERTEX_FILLS) {
        // SAFETY: the table is for this image (its hash), mapped at `base`; the entry's bytes are compared by
        // `detour` before it writes; no title code runs yet.
        match unsafe { crate::detour::detour(base + f.rva, f.entry, f.rip_relative, hook, as_was) } {
            Ok(()) => tracing::debug!(what, rva = format_args!("{:#x}", f.rva), "{STREAMED_FINALS_ENV}: hooked"),
            Err(e) => tracing::warn!(
                what,
                rva = format_args!("{:#x}", f.rva),
                "{STREAMED_FINALS_ENV}: hook not placed: {e}; vertex copies it fills keep the bytes they were made with"
            ),
        }
    }
    // The video player's write-back of a decoded frame's planes: each plane of the set just decoded goes up whole
    // into the host textures at its window-B address (`leonida_gpu::texevents`). The windows are known from here (the
    // plane pointers are window-A addresses).
    let f = &VIDEO_WRITEBACK;
    // SAFETY: as above.
    match unsafe {
        crate::detour::detour(base + f.rva, f.entry, f.rip_relative, planes_written_back as *const () as usize, &WRITEBACK)
    } {
        Ok(()) => tracing::debug!(
            rva = format_args!("{:#x}", f.rva),
            "{STREAMED_FINALS_ENV}: tex_bink_writeback_frame_planes hooked (texture events)"
        ),
        Err(e) => tracing::warn!(
            rva = format_args!("{:#x}", f.rva),
            "{STREAMED_FINALS_ENV}: tex_bink_writeback_frame_planes not hooked: {e}; video planes get no statement of \
             their write-back (texture events)"
        ),
    }
    // The releases first: a placement hooked without them would leave ranges final after their release.
    let hooks = [
        (
            "xmem_stream_free_single_chunk_q",
            &RELEASE,
            chunk_released as *const () as usize,
            &RELEASE_AS_WAS,
        ),
        (
            "xmem_resource_map_release_q",
            &RELEASE_MAP,
            map_released as *const () as usize,
            &RELEASE_MAP_AS_WAS,
        ),
        (
            "xmem_pager_writeback_ranges_if_unaliased_q",
            &PLACE,
            chunks_placed as *const () as usize,
            &PLACE_AS_WAS,
        ),
    ];
    // All three prologues are compared before anything is written: "nothing placed" is then true.
    for (what, f, ..) in &hooks {
        // SAFETY: the function's first bytes, in the image mapped at `base`.
        if !unsafe { prologue_is(base + f.rva, f.entry) } {
            tracing::warn!(
                what,
                rva = format_args!("{:#x}", f.rva),
                "{STREAMED_FINALS_ENV}: the bytes are not the expected ones; nothing is hooked, no streamed chunk is final"
            );
            return false;
        }
    }
    for (what, f, hook, as_was) in hooks {
        // SAFETY: the table is for this image (its hash), mapped at `base`; the entry's bytes are compared by
        // `detour` before it writes; no title code runs yet.
        if let Err(e) =
            unsafe { crate::detour::detour(base + f.rva, f.entry, f.rip_relative, hook, as_was) }
        {
            tracing::warn!(
                what,
                rva = format_args!("{:#x}", f.rva),
                "{STREAMED_FINALS_ENV}: hook not placed: {e}; no streamed chunk is final, the runtime goes on as without it"
            );
            // Releases hooked and no placement: nothing is ever made final, so they say nothing that matters.
            return false;
        }
    }
    tracing::info!(
        "{STREAMED_FINALS_ENV}: the pager's placements and releases of streamed chunks are heard"
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A map: counts, a page count at +2, and chunks of 24 bytes `{source, destination, size}` from +16.
    fn map(virtuals: &[(u64, u64)], physicals: &[(u64, u64)], pages: u16) -> Vec<u8> {
        let mut bytes = vec![0u8; 16];
        bytes[0] = virtuals.len() as u8;
        bytes[1] = physicals.len() as u8;
        bytes[2..4].copy_from_slice(&pages.to_le_bytes());
        for &(destination, size) in virtuals.iter().chain(physicals) {
            bytes.extend_from_slice(&1u64.to_le_bytes());
            bytes.extend_from_slice(&destination.to_le_bytes());
            bytes.extend_from_slice(&size.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn the_physical_chunks_follow_the_virtual_ones() {
        let m = map(
            &[(0xA000, 0x10), (0xB000, 0x20)],
            &[(0xC000, 0x1000), (0xD000, 0x2000)],
            0,
        );
        assert_eq!(physical_chunks(&m), [(0xC000, 0x1000), (0xD000, 0x2000)]);
        assert_eq!(physical_chunks(&map(&[], &[], 0)), []);
        assert_eq!(physical_chunks(&[]), []);
    }

    #[test]
    fn a_map_shorter_than_its_counts_gives_the_chunks_it_holds() {
        let mut m = map(&[], &[(0xC000, 0x1000), (0xD000, 0x2000)], 0);
        m.truncate(16 + 24 + 10);
        assert_eq!(physical_chunks(&m), [(0xC000, 0x1000)]);
    }

    #[test]
    fn a_map_with_a_page_count_goes_back_whole_and_the_others_by_their_tiny_chunks() {
        let chunks = [(0xC000, 0x1000), (0xD000, 0x800), (0, 0x10)];
        let plain = map(&[], &chunks, 0);
        assert_eq!(
            leaving_in_map(&plain),
            [(0xD000, 0x800)],
            "only the tiny chunk, and not a null one"
        );
        let whole = map(&[], &chunks, 3);
        assert_eq!(leaving_in_map(&whole), [(0xC000, 0x1000), (0xD000, 0x800)]);
        // The limit is 0x801 bytes: that many is not tiny.
        assert_eq!(
            leaving_in_map(&map(&[], &[(0xE000, 0x801), (0xF000, 0x800)], 0)),
            [(0xF000, 0x800)]
        );
    }

    static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn heard_placed(w: Windows, chunks: &[(usize, usize)]) {
        EVENTS
            .lock()
            .unwrap()
            .push(format!("placed {w:x?} {chunks:x?}"));
    }

    fn heard_released(w: Windows, address: usize, size: usize, in_map: bool) {
        EVENTS
            .lock()
            .unwrap()
            .push(format!("released {w:x?} {address:x} {size:x} {in_map}"));
    }

    extern "system" fn original_place(_map: *const u8) -> u64 {
        EVENTS.lock().unwrap().push("original place".into());
        7
    }

    extern "system" fn original_release(_a: u64, _s: u64, _p: u64) -> u64 {
        EVENTS.lock().unwrap().push("original release".into());
        9
    }

    /// The hooks, without a title: the globals are ours, the originals are test functions, and every event is said
    /// before the function runs and the function's result comes back as it is.
    #[test]
    fn the_hooks_tell_the_sink_and_then_run_the_function_as_it_was() {
        static GLOBALS: [usize; 3] = [0x1_0000, 0x4000, 0x2_0000];
        for (slot, g) in WINDOW_GLOBALS.iter().zip(&GLOBALS) {
            slot.store(std::ptr::from_ref(g) as usize, Relaxed);
        }
        set_sink(Sink {
            placed: heard_placed,
            released: heard_released,
            filled: |_, _, _| {},
            video_written: |_, _, _, _| {},
            video_skipped: |_| {},
        });
        PLACE_AS_WAS.store(original_place as *const () as usize, Relaxed);
        RELEASE_AS_WAS.store(original_release as *const () as usize, Relaxed);
        EVENTS.lock().unwrap().clear();

        let m = map(&[], &[(0xC000, 0x1000)], 0);
        assert_eq!(chunks_placed(m.as_ptr()), 7);
        assert_eq!(chunk_released(0xC000, 0x1000, 1), 9);
        // A virtual chunk's release is not the sink's.
        assert_eq!(chunk_released(0xC000, 0x1000, 0x100), 9);

        let events = EVENTS.lock().unwrap().clone();
        assert_eq!(
            events,
            [
                "placed [10000, 4000, 20000] [(c000, 1000)]",
                "original place",
                "released [10000, 4000, 20000] c000 1000 false",
                "original release",
                "original release",
            ]
        );
        for slot in &WINDOW_GLOBALS {
            slot.store(0, Relaxed);
        }
        // Not armed: nothing is heard.
        assert_eq!(windows(), None);
    }
}
