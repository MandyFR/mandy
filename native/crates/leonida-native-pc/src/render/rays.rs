//! Structures rays are traced through (`docs/PC_RENDER.md`, "Structures").
//!
//! The engine describes geometry, asks how big a structure of it gets, takes memory for it, and has it built, updated and made smaller by the
//! console's builder. Here the card's own builder does that, and the engine deals in the card's own addresses: the memory it takes for
//! structures is a [`Field`] of ours. So what it writes into its lists of instances, binds, compares and gives back is right as it stands, and
//! nothing is looked up or exchanged on the way.
//!
//! Three things a PC's builder does not know are done for it here and in the recorder's part ([`super::recorder`], `structures.rs`):
//!
//! * Triangles whose corners are packed in blocks and positions in 8 bytes are unpacked just before a build ([`Geometry`]).
//! * A structure that comes finished in one of the game's files is the console's own. The geometry it was made of comes with it, and it is
//!   built from that.
//! * A program that hit something reads the triangle's corners out of the console's structure. They are kept in a pool beside ours.
use std::collections::HashMap;
use std::hash::Hasher;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};
use windows::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc, VirtualFree};
use windows::core::{Interface, w};

use super::card::{Intel, Radeon};
use super::fast::Sum;
use super::field::{ALIGN, Field};
use super::first_drawn;
use super::mapper::Mapper;
use super::queues::Queue;
use super::suns_rays::suns;
use super::views::Mapped;
use crate::d3d::err;
use crate::title::get;

/// Addresses for structures; and for what is kept beside them, which programs reach by 32 bits.
const SPAN: u64 = 2 << 30;
const POOL: u64 = 4 << 30;
/// "Nowhere", where a program looks for the triangles it hit.
pub(super) const NOWHERE: u32 = u32::MAX;
/// For so many frames a list may be open on another thread ([`super::ends`]): what is recorded later than that runs behind it.
const OPEN: u64 = 3;
/// Frames after which every list that names a structure that was given back, or builds it, runs before the one that strikes it out ([`Rays::gone`]). (The address is
/// dealt out again after [`super::field::FRAMES`] at the earliest.)
const GOES: u64 = OPEN + 1;
const _: () = assert!(GOES < super::field::FRAMES && OPEN < super::field::FRAMES);
/// What the list of places says of a structure whose triangles are not kept. (Of memory without one it says [`NOWHERE`].)
/// (Beyond this one: like every word it has a number in its last eight bits, [`Rays::word`], which is never nought here.)
const UNKEPT: u32 = NOWHERE << 8;
/// So many numbers there are: none makes [`NOWHERE`] of a word.
const NUMBERS: u32 = 0xfe;

/// Kinds of structures, as the API numbers them: one of instances, one of geometry.
pub(super) const TOP: u32 = 0;
pub(super) const BOTTOM: u32 = 1;
pub(super) const ALLOW_UPDATE: u32 = 1;
pub(super) const ALLOW_COMPACTION: u32 = 2;
const FAST_TRACE: u32 = 4;
const FAST_BUILD: u32 = 8;
const PERFORM_UPDATE: u32 = 0x20;
/// The flags a PC has. (The engine's others are the console's own.)
const KNOWN: u32 = 0x3f;

/// Three equal corners, or a box as large as nothing: what stands where there is nothing to build. A point, with nothing in it that is no number: D3D12 calls such
/// a triangle degenerate, and no ray hits it. Of such a box its text promises less: rays may be told of it. (Nobody has seen the engine have boxes.) (DirectX-Specs, Raytracing, "Degenerate primitives and instances". The same text has "inactive" ones,
/// whose x is no number, and those stood here first. Of a structure with nothing but such Windows' software card makes an instance behind which it loses a real
/// one, in some 3 of 100 builds; with a point in none of 18000.)
const POINT: [u32; 12] = [0; 12];
/// The bytes of the counts of instances with nothing in them ([`Rays::left_out`]).
const LEFT: u64 = 20;

/// Formats the console has and a PC does not: numbers of corners packed in blocks (a PC's "16 bits of any kind"), positions in 8 bytes (a
/// PC's two floats).
const PACKED: u32 = 53;
const SMALL: u32 = 16;
const NUMBERS_16: u32 = 57;
const NUMBERS_32: u32 = 42;
const FLOATS_3: u32 = 6;
/// The bytes of a box: its least corner and its greatest.
const BOX: u64 = 24;
/// The bytes in front of positions in 8 bytes that say how to read them.
pub(super) const SMALL_HEAD: u64 = 32;
/// Words before a packed buffer's blocks, and the least it has behind them.
pub(super) const PACKED_HEAD: u64 = 12;

/// What a structure is made of: the API's description of it, as the engine has written it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Inputs {
    pub(super) kind: u32,
    pub(super) flags: u32,
    /// Geometries, or instances.
    pub(super) count: u32,
    /// Geometries: one behind the other (0), or an address for each.
    layout: u32,
    /// Where they are.
    pub(super) at: u64,
}

/// `LEONIDA_NATIVE_RENDER_TOP_BUILD=1` (a trial): structures of instances are built the way the engine asks for, fast to build.
fn as_asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LEONIDA_NATIVE_RENDER_TOP_BUILD").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("PC renderer: structures of instances are built as the engine asks");
        }
        on
    })
}

/// `LEONIDA_RT_FAST_UPDATES`, the classic renderer's switch: whether structures of geometry that are brought up to date later are built to be built
/// fast, not to be traced fast as the engine asks. By itself on Intel's cards but those of the first kind: an Arc B580 is reported to have stopped
/// updating one made to be traced fast. What rays hit is the same.
fn fast_updates() -> bool {
    static ASKED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    super::card::for_intel(ASKED.get_or_init(|| std::env::var("LEONIDA_RT_FAST_UPDATES").ok()).as_deref(), Intel::careful)
}

impl Inputs {
    /// A structure rays go through without hitting anything, of the kind that is asked for in its place: rays that begin in one of instances and
    /// find one of geometry there can take the card down.
    pub(super) fn of_nothing(kind: u32) -> Inputs {
        Inputs { kind, flags: FAST_TRACE, count: 0, layout: 0, at: 0 }
    }

    #[cfg(test)]
    pub(super) fn new(kind: u32, flags: u32, count: u32, at: u64) -> Inputs {
        Inputs { kind, flags, count, layout: 0, at }
    }

    /// The flags for the card's builder. Rays go through the structures of instances many times a frame, and they are small: they are built to
    /// be traced fast, not to be built fast. (The first build and each update ask here, so they agree, as D3D12 wants it.)
    pub(super) fn wanted(&self) -> u32 {
        let flags = self.flags & KNOWN & !PERFORM_UPDATE;
        if self.kind != TOP && flags & ALLOW_UPDATE != 0 && flags & FAST_TRACE != 0 && fast_updates() {
            return flags & !FAST_TRACE | FAST_BUILD;
        }
        if self.kind == TOP && flags & FAST_BUILD != 0 && !as_asked() { flags & !FAST_BUILD | FAST_TRACE } else { flags }
    }

    /// The geometries of a structure (none of one of instances).
    ///
    /// # Safety
    /// The engine's own, alive for the call.
    pub(super) unsafe fn geometries(&self) -> Vec<Geometry> {
        if self.kind == TOP || self.at == 0 {
            return Vec::new();
        }
        // SAFETY: the caller's: so many descriptions, or addresses of them, of seven words each.
        (0..self.count as usize)
            .map(|i| unsafe { Geometry(if self.layout == 0 { get(self.at as usize + 56 * i) } else { get(get::<usize>(self.at as usize + 8 * i)) }) })
            .collect()
    }

    /// A number for all that must be the same for a structure to be brought up to date and not built anew.
    pub(super) fn sum(&self, geometries: &[Geometry]) -> u64 {
        let mut sum = Sum::default();
        sum.write_u32(self.kind);
        sum.write_u32(self.wanted());
        // (Instances come and go: a structure of them is always built.)
        sum.write_u32(if self.kind == TOP { 0 } else { self.count });
        for g in geometries {
            let [kind, second, formats, counts, ..] = g.0;
            // (Whether triangles are moved; of boxes how many there are.)
            let second = if g.of_triangles() { u64::from(second != 0) } else { second };
            [kind, second, formats, counts].iter().for_each(|&w| sum.write_u64(w));
        }
        sum.finish()
    }
}

/// One geometry of a structure: the API's description with the console's formats in it. In words of 8 bytes: what it is and its flags; where
/// it is moved to (an address of 3 rows of 4 floats, or 0); the formats of the corners' numbers and of the corners; how many of each; where the
/// numbers are; where the corners are; from one to the next. Boxes have how many, where, and from one to the next from the second word on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Geometry(pub(super) [u64; 7]);

impl Geometry {
    /// (Everything else the API knows is boxes.)
    pub(super) fn of_triangles(&self) -> bool {
        self.0[0] as u32 == 0
    }
    pub(super) fn transform(&self) -> u64 {
        if self.of_triangles() { self.0[1] } else { 0 }
    }
    /// The formats of the corners' numbers and of the corners.
    fn formats(&self) -> (u32, u32) {
        (self.0[2] as u32, (self.0[2] >> 32) as u32)
    }
    /// How many numbers of corners and how many corners there are.
    pub(super) fn counts(&self) -> (u32, u32) {
        let (numbers, corners) = (self.0[3] as u32, (self.0[3] >> 32) as u32);
        (if self.formats().0 == 0 { 0 } else { numbers }, corners)
    }
    pub(super) fn numbers_at(&self) -> u64 {
        self.0[4]
    }
    /// Where the corners (or the boxes) are.
    pub(super) fn corners_at(&self) -> u64 {
        if self.of_triangles() { self.0[5] } else { self.0[2] }
    }
    /// Bytes from one corner (or box) to the next. (The highest of the 16 bits the console has for it says something else.)
    pub(super) fn stride(&self) -> u64 {
        if self.of_triangles() { self.0[6] & 0x7fff } else { self.0[3] }
    }
    /// A packed triangle's first and last corner change places.
    pub(super) fn turned(&self) -> bool {
        self.of_triangles() && self.0[6] & 0x8000 != 0
    }
    pub(super) fn packed(&self) -> bool {
        self.of_triangles() && self.formats().0 == PACKED
    }
    pub(super) fn small(&self) -> bool {
        self.of_triangles() && self.formats().1 == SMALL
    }

    /// A number for where the numbers of these geometries' corners are, and which way round they are read.
    pub(super) fn numbers_of(all: &[Geometry]) -> u64 {
        let mut sum = Sum::default();
        for g in all.iter().filter(|g| g.packed()) {
            sum.write_u64(g.numbers_at());
            sum.write_u32(g.turned().into());
        }
        sum.finish()
    }

    pub(super) fn triangles(&self) -> u32 {
        if !self.of_triangles() {
            return 0;
        }
        let (numbers, corners) = self.counts();
        (if self.formats().0 == 0 { corners } else { numbers }) / 3
    }

    /// The bytes its corners' numbers take when they are unpacked (two triangles at a time), and its corners.
    pub(super) fn unpacked(&self) -> [u64; 2] {
        let numbers = if self.packed() { 12 * u64::from(self.triangles().div_ceil(2)) } else { 0 };
        let corners = if self.small() { 12 * u64::from(self.counts().1) } else { 0 };
        [numbers, corners].map(|n| n.next_multiple_of(ALIGN))
    }

    /// The bytes of its corners' numbers and of its corners, as the engine has them, at least.
    pub(super) fn bytes(&self) -> [u64; 2] {
        let (numbers, corners) = self.counts();
        let of_numbers = match self.formats().0 {
            0 => 0,
            PACKED => PACKED_HEAD + 4 * u64::from(self.triangles()),
            NUMBERS_32 => 4 * u64::from(numbers),
            _ => 2 * u64::from(numbers),
        };
        // (Boxes may all lie at one place, with no byte from one to the next: D3D12's text says so.)
        let of_corners = if self.of_triangles() { u64::from(corners) * self.stride() } else { self.0[1].saturating_sub(1) * self.stride() + if self.0[1] != 0 { BOX } else { 0 } };
        [of_numbers, of_corners]
    }

    /// There is nothing to build of it: no whole triangle, or no box.
    pub(super) fn is_none(&self) -> bool {
        if self.of_triangles() { self.triangles() == 0 } else { self.0[1] == 0 }
    }

    /// The same without its triangles, where there are some and none of their corners has a byte (none of them, or none from one to the next), or where its
    /// corners have numbers and there are none. `None`: it is as it should be. (The recorder looks up no address for what has no bytes. With a nought in the
    /// corners' place the builder looks for them from address 0 on; with one in the numbers' it takes the corners as they come.)
    pub(super) fn without_corners(&self) -> Option<Geometry> {
        if !self.of_triangles() {
            return None;
        }
        let (numbers, corners) = self.counts();
        let unnumbered = self.formats().0 != 0 && numbers == 0;
        if (numbers, corners) == (0, 0) || self.bytes()[1] != 0 && !unnumbered {
            return None;
        }
        let mut none = *self;
        // (Neither numbers nor a format of theirs, nor a triangle that would be turned; the corners' format stays.)
        none.0[2] &= !0xffff_ffff;
        none.0[3] = 0;
        none.0[6] &= 0x7fff;
        Some(none)
    }

    /// What it lacks, for the log. `there`: the title has memory where its corners are said to be.
    pub(super) fn lacks(&self, there: bool) -> String {
        let ((numbers, corners), (of_numbers, of_corners)) = (self.counts(), self.formats());
        let what = match () {
            () if corners == 0 && there => "no corners are counted, but there is memory at their address: it may be a real one that rays miss now",
            () if corners == 0 => "no corners are counted, and there is no memory at their address",
            () if of_numbers != 0 && numbers == 0 => "its corners have numbers, and there are none",
            () => "its corners lie no byte apart",
        };
        let (triangles, numbers_at, corners_at, stride) = (self.triangles(), self.numbers_at(), self.corners_at(), self.stride());
        format!("{what}; {triangles} triangles, {numbers} numbers of format {of_numbers} at {numbers_at:#x}, {corners} corners of format {of_corners} at {corners_at:#x}, {stride} bytes from one to the next")
    }

    /// For the builder: as [`Self::for_card`], but where there is nothing to build one triangle or box that is a point, at `point` ([`POINT`]).
    /// (D3D12's text says nothing of a geometry with none, and one builder at least divides by how many there are. Its place among the others stays. In our
    /// own books it is empty: one that gets corners is built anew, and not brought up to date with another number of them.)
    pub(super) fn for_builder(&self, places: [u64; 3], point: u64) -> D3D12_RAYTRACING_GEOMETRY_DESC {
        if !self.is_none() {
            return self.for_card(places);
        }
        let mut one = *self;
        if self.of_triangles() {
            (one.0[2], one.0[3], one.0[6]) = (u64::from(FLOATS_3) << 32, 3 << 32, 12);
        } else {
            (one.0[1], one.0[3]) = (1, BOX);
        }
        one.for_card([0, 0, point])
    }

    /// For the card: `places` are where it is moved to, its corners' numbers and its corners (or boxes), the way the card takes them.
    pub(super) fn for_card(&self, places: [u64; 3]) -> D3D12_RAYTRACING_GEOMETRY_DESC {
        let [transform, numbers_at, corners_at] = places;
        let flags = D3D12_RAYTRACING_GEOMETRY_FLAGS((self.0[0] >> 32) as i32 & 3);
        if !self.of_triangles() {
            let boxes = D3D12_RAYTRACING_GEOMETRY_AABBS_DESC {
                AABBCount: self.0[1],
                AABBs: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: corners_at, StrideInBytes: self.stride() },
            };
            return D3D12_RAYTRACING_GEOMETRY_DESC {
                Type: D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS,
                Flags: flags,
                Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 { AABBs: boxes },
            };
        }
        let (numbers, corners) = self.counts();
        let (of_numbers, of_corners) = self.formats();
        let triangles = D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
            Transform3x4: transform,
            IndexFormat: DXGI_FORMAT(if self.packed() { NUMBERS_16 } else { of_numbers } as i32),
            VertexFormat: DXGI_FORMAT(self.corners_format() as i32),
            IndexCount: if self.packed() { 3 * self.triangles() } else { numbers },
            VertexCount: corners,
            IndexBuffer: numbers_at,
            VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: corners_at, StrideInBytes: if of_corners == SMALL { 12 } else { self.stride() } },
        };
        D3D12_RAYTRACING_GEOMETRY_DESC { Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES, Flags: flags, Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 { Triangles: triangles } }
    }

    /// The format of its corners on the card.
    pub(super) fn corners_format(&self) -> u32 {
        if self.small() { FLOATS_3 } else { self.formats().1 }
    }
    /// The bytes of one of its corners' numbers on the card.
    pub(super) fn number_bytes(&self) -> u32 {
        match self.formats().0 {
            0 => 0,
            NUMBERS_32 => 4,
            _ => 2,
        }
    }
}

/// Starts the program of ours for builds that is set: with its numbers, what it reads and what it writes. The root signature is one for all of them, and each place
/// of it is named here, also those that a program does not use (by any address that is good for it). What nobody names can be any address, and the
/// card may write there.
///
/// # Safety
/// `list` is open, with that root signature and one of those programs, and what lies at the addresses stays until it has run.
pub(super) unsafe fn starts(list: &ID3D12GraphicsCommandList7, words: &[u32], from: [u64; 2], to: [u64; 3], groups: u32) -> Result<(), String> {
    if let Some(n) = from.iter().chain(&to).position(|&at| at == 0) {
        return Err(format!("a program for builds without an address for its place {}: it is not started", n + 1));
    }
    // SAFETY: the caller's; at most 24 numbers.
    unsafe {
        list.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
        from.into_iter().zip(1..).for_each(|(at, n)| list.SetComputeRootShaderResourceView(n, at));
        to.into_iter().zip(3..).for_each(|(at, n)| list.SetComputeRootUnorderedAccessView(n, at));
        list.Dispatch(groups, 1, 1);
    }
    Ok(())
}

/// An entry of the list of places, what it is to say, and what it has to say now for that ([`NOWHERE`]: whatever it says).
pub(super) type Entry = [u32; 3];

/// What a structure was built as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Built {
    pub(super) flags: u32,
    /// See [`Inputs::sum`].
    pub(super) sum: u64,
    /// Made smaller since.
    pub(super) small: bool,
    /// Of instances: what rays may be traced through. One of geometry is only named by those.
    pub(super) top: bool,
}

/// What an update of a structure takes over from the build or the update before it. D3D12 lets an update move corners, and change nothing else of a geometry:
/// what it works in takes as much as was said at the build, and its triangles have the same corners. (Origin: NOTICE.md.)
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Stands {
    /// The bytes an update works in ([`Rays::sizes`]).
    pub(super) notes: u64,
    /// Where on the card the numbers of its triangles' corners lie unpacked, behind what is kept beside it, and what they were unpacked from
    /// ([`Geometry::numbers_of`]). `None`: nothing of it was packed, or there was no room.
    pub(super) numbers: Option<(u64, u64)>,
}

/// `LEONIDA_NATIVE_RAY_NUMBERS_STAY=0`: every update unpacks its triangles again, and the driver is asked each time how much a build takes.
pub(super) fn numbers_stay() -> bool {
    #[cfg(test)]
    if let Some(stay) = TEST_STAY.get() {
        return stay;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_RAY_NUMBERS_STAY"))
}

#[cfg(test)]
thread_local! {
    /// What that switch says, for this thread.
    pub(super) static TEST_STAY: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// So many answers of the driver's for structures of instances are kept: one for each number of them.
const ANSWERS: usize = 1024;

/// What a structure of one of the game's files is known by: the record of its geometry, and where its own bytes lie in the file. The engine may copy the
/// record; what it was copied from has the same bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct OfFile {
    pub(super) record: usize,
    pub(super) bytes: u64,
}

/// `LEONIDA_NATIVE_RAY_FILES_OWN=0`: whatever lies at the address an entry names is taken for the file's.
fn files_own() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_RAY_FILES_OWN"))
}

impl OfFile {
    fn is(self, other: OfFile) -> bool {
        self.record == other.record || self.bytes != 0 && self.bytes == other.bytes
    }
}

/// Memory of one structure.
#[derive(Clone, Copy, Debug, Default)]
struct Taken {
    len: u64,
    /// It was taken for one of a file's.
    file: Option<OfFile>,
    /// It lies in the stretch the engine deals out by itself.
    dealt: bool,
    /// It lies among all others in place of a piece of the stretch that begins there ([`Rays::instead_of_piece`]), and goes with that at the latest.
    instead: Option<u64>,
    /// The card is asked how small it could be, which takes so many bytes as it is ([`gauge`]). 0: it is not.
    gauged: u64,
    built: Option<Built>,
    /// What is kept beside it, in the pool: where, and how much.
    beside: Option<(u64, u64)>,
    /// What its next update finds.
    stands: Option<Stands>,
    /// What the list of places says of it once it is built.
    word: u32,
}

/// Given back, but still a structure for the card.
#[derive(Debug)]
struct Fading {
    since: u64,
    at: u64,
    len: u64,
    /// A structure was built there. (Else only its memory was somebody's.) And whether it was one of instances.
    built: bool,
    top: bool,
    /// Its word in the list of places, by which it is taken away. (No newer one at that place has it: [`Rays::word`].)
    word: u32,
    /// In which frame its time had come and the card was told so ([`Rays::gone`]); and in which it was told last, then or because something is built over it.
    gone: Option<u64>,
    told: u64,
}

impl Fading {
    /// The card is to be told that it goes: every list that names it is on its way before what is recorded now.
    fn goes(&self, now: u64) -> bool {
        self.gone.is_none() && self.since + GOES <= now
    }

    /// What takes its word away. (One of instances never had any, nor one that was not built.)
    fn taken_away(&self) -> Option<Entry> {
        (self.word != NOWHERE).then(|| [entry(self.at), NOWHERE, self.word])
    }
}

/// The list of places: for every [`ALIGN`] bytes of the structures' memory where in the pool the triangles of the one that begins there are, or that there is none.
/// The program that looks instances up reads it on the card.
enum Places {
    /// The processor writes it, as it records a build. The card may be a frame or two behind: until it has come so far it finds a structure there that it has
    /// not built yet.
    Processor(Mapped),
    /// The card writes it itself, behind the builds ([`Rays::say`]): a structure is there once it is built, and until something is built over it. By the switch
    /// alone ([`PLACES`]): rays may still read a structure when something is built over it, and nobody has counted whether the engine ever asks for that.
    Card(ID3D12Resource, u64),
}

/// Which way it is, whatever card there is: `1` the card's own. By itself no card has it.
pub(super) const PLACES: &str = "LEONIDA_NATIVE_RENDER_RAYS_PLACES";

#[cfg(test)]
thread_local! {
    /// As if the switch were on, for this thread.
    pub(super) static TEST_PLACES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Places {
    fn at(&self) -> u64 {
        match self {
            Places::Processor(places) => places.va,
            Places::Card(_, at) => *at,
        }
    }

    fn resource(&self) -> &ID3D12Resource {
        match self {
            Places::Processor(places) => &places.resource,
            Places::Card(places, _) => places,
        }
    }

    /// The card's own, which has to be filled at the start.
    fn of_the_card(&self) -> Option<&ID3D12Resource> {
        matches!(self, Places::Card(..)).then(|| self.resource())
    }
}

/// How many entries that list has.
pub(super) const ENTRIES: u32 = (SPAN / ALIGN) as u32;
/// The bytes of a piece of memory that is all ones, by which it is filled at the start.
const ONES: u64 = 1 << 20;
const _: () = assert!((4 * ENTRIES as u64).is_multiple_of(ONES));

/// The entry of the list of places for a structure that begins `at` bytes into the structures' memory.
fn entry(at: u64) -> u32 {
    (at / ALIGN) as u32
}

/// What a batch says, so that a program can write it all at once and in no order: one word for each entry that gets one, and old ones to be taken away. (One of those
/// may stand beside a new word of the same entry: that is never the old one.)
pub(super) fn in_no_order(says: Vec<Entry>) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::with_capacity(says.len());
    // (By the entry: where its word is, or the first old one that is to go.)
    let mut of: HashMap<u32, usize> = HashMap::with_capacity(says.len());
    for [entry, word, old] in says {
        match of.get(&entry).copied() {
            // The last word is the one.
            Some(i) if old == NOWHERE => all[i] = [entry, word, NOWHERE],
            // Taken away from a word of this very batch, if it is that one.
            Some(i) if all[i][2] == NOWHERE => {
                if all[i][1] == old {
                    all[i][1] = word;
                }
            }
            Some(_) if all.contains(&[entry, word, old]) => {}
            before => {
                if before.is_none() {
                    of.insert(entry, all.len());
                }
                all.push([entry, word, old]);
            }
        }
    }
    all
}

/// Programs of ours that run for builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Program {
    Triangles,
    Corners,
    /// Of the triangles of a geometry their corners are kept beside the structure, or one word each ([`Rays::keeps`]).
    Positions,
    Faces,
    Instances,
    Places,
}

const CODE: [&[u8]; 6] = [
    include_bytes!(concat!(env!("OUT_DIR"), "/rays_triangles.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/rays_corners.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/rays_positions.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/rays_faces.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/rays_instances.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/rays_places.dxil")),
];

/// Since the start.
#[derive(Default)]
pub(crate) struct Counts {
    pub(super) built: AtomicU64,
    pub(super) updated: AtomicU64,
    /// Those the engine wanted brought up to date, but there was nothing the same to start from.
    pub(super) anew: AtomicU64,
    pub(super) of_files: AtomicU64,
    pub(super) of_instances: AtomicU64,
    /// Of those: how many the engine had built with none in them.
    pub(super) of_none: AtomicU64,
    pub(super) instances: AtomicU64,
    /// Calls that asked for structures of geometry and of instances at once.
    pub(super) both_kinds: AtomicU64,
    pub(super) made_small: AtomicU64,
    /// Those of them that were copied whole ([`Rays::stays_whole`]).
    pub(super) whole: AtomicU64,
    pub(super) unpacked: AtomicU64,
    /// Those an update found as they were unpacked before ([`Stands`]).
    pub(super) stood: AtomicU64,
    pub(super) triangles: AtomicU64,
    /// The buffers builds work in, one of each recorder that has built, and their bytes. They stay. (Those of the compute queues' lists are counted in [`super::benches`].)
    pub(super) benches: AtomicU64,
    pub(super) bench_bytes: AtomicU64,
    /// Sizes the engine asked for; memory it took and gave back; what there was none for.
    asked: AtomicU64,
    taken: AtomicU64,
    given_back: AtomicU64,
    refused: AtomicU64,
    /// The most materials of what rays may hit in a frame, the most new structures of files, and frames with as many of those as may be.
    materials: AtomicU64,
    files_new: AtomicU64,
    files_full: AtomicU64,
    /// The most bytes the engine counted in a frame for its own structures, and how many it allows.
    counted: AtomicU64,
    allowed: AtomicU64,
    /// The structures that were left out of a frame for want of room, all of them so far, and the frames that left some out.
    left_out_bytes: AtomicU64,
    bytes_full: AtomicU64,
    /// Geometries with nothing to build, each time one is built or brought up to date: by the engine's record, and because they lack their corners.
    pub(super) empty: AtomicU64,
    pub(super) bare: AtomicU64,
    /// Structures with such a one beside others that have something, each time one is built or brought up to date.
    pub(super) beside_full: AtomicU64,
    /// Programs that were given one that has memory, but was never built: they get the one with nothing in it.
    pub(super) early: AtomicU64,
    /// Memory of a file's structure that was given back again, or that an entry still named when it was somebody else's or nobody's ([`Rays::is_of`]).
    pub(super) stale: AtomicU64,
    pub(super) renewed: AtomicU64,
    /// Rays traced where the program's table names no structure at all ([`Rays::nameless`]).
    nameless: AtomicU64,
}

/// Batches that wait behind the one being freed, at the most.
const DROPS_WAITING: usize = 4;

/// Frees what no list uses any more on a thread of its own: Windows can take long to take a big buffer's memory back, and here a frame ends.
struct Drops<T>(Option<(SyncSender<Vec<T>>, std::thread::JoinHandle<()>)>);

impl<T: Send + 'static> Drops<T> {
    /// `beside`: there is such a thread (`LEONIDA_NATIVE_RAYS_DROP=0`: none, and all is freed where it is handed over).
    fn new(beside: bool) -> Self {
        if !beside {
            return Drops(None);
        }
        let (send, receive) = sync_channel::<Vec<T>>(DROPS_WAITING);
        let worker = std::thread::Builder::new().name("pc-rays-drop".into()).spawn(move || receive.into_iter().for_each(drop));
        Drops(worker.inspect_err(|why| tracing::warn!("PC renderer: buffers of builds are not freed in the background: {why}")).ok().map(|worker| (send, worker)))
    }

    /// Never waits, and never keeps more than the queue has room for: what does not fit is freed here.
    fn release(&self, batch: Vec<T>) {
        if let Some((send, _)) = &self.0 {
            // (What comes back goes with the error.)
            let _ = send.try_send(batch);
        }
    }
}

impl<T> Drop for Drops<T> {
    /// Everything handed over is freed when this returns.
    fn drop(&mut self) {
        if let Some((send, worker)) = self.0.take() {
            drop(send);
            let _ = worker.join();
        }
    }
}

/// See the module.
pub(crate) struct Rays {
    device: ID3D12Device5,
    structures: Field,
    /// See [`apart`].
    _numbers: Option<Numbers>,
    /// Where the triangles of a structure's geometry are kept, and for one of instances where each instance's are.
    pool: Field,
    /// Of a triangle one word is kept, the way it faces, and not its three corners (`shaders/rays.hlsl`, `faces`). Said when this is made and never again: who reads
    /// them was made for the one or the other ([`super::pack::Pack::keeps_faces`]), and structures of both kinds beside each other would have no reader.
    faces: bool,
    places: Places,
    /// By their places. Each belongs to whoever took it, until it is given back.
    taken: Mutex<HashMap<u64, Taken>>,
    /// What the driver said a structure of instances takes, by its flags and how many there are.
    answers: Mutex<HashMap<(u32, u32), [u64; 3]>>,
    /// (Locked after `taken`, never before it.)
    fading: Mutex<Vec<Fading>>,
    /// The stretch the engine deals out by itself.
    dealt: Mutex<Vec<(u64, u64)>>,
    /// See [`Self::instead_of_piece`].
    among: bool,
    pub(super) gauge: Option<gauge::Gauge>,
    pub(super) signature: ID3D12RootSignature,
    programs: Vec<ID3D12PipelineState>,
    /// A structure with no instances, for programs whose own is not there.
    pub(super) nothing: u64,
    /// One of geometry with nothing but a point ([`POINT`]), for instances whose own is not there or that name none.
    nobody: u64,
    /// Their memory, where they have some of their own ([`empty_apart`]).
    _nothing: Option<[ID3D12Resource; 2]>,
    /// How many instances the card gave that one, as it counts them itself ([`Self::left_out`]), and where the processor reads it.
    left: ID3D12Resource,
    left_at: u64,
    seen: Seen,
    /// What the builder is told of where there is nothing to build ([`POINT`]).
    pub(super) point: Mapped,
    /// The bytes a structure without geometry takes.
    pub(super) least: u64,
    /// The card can build structures at all.
    builds: bool,
    /// Structures are built (else rays hit nothing: [`super::light::rays`]).
    on: bool,
    /// Flags a structure is not brought up to date with, though it was built with them.
    not_again: u32,
    /// See [`Self::stays_whole`].
    pub(super) whole: AtomicBool,
    /// One of AMD's cards: see [`Self::may_be_updated`] and [`Self::at_once`].
    radeon: Option<Radeon>,
    /// See [`Self::waits`] and [`Self::unnamed`].
    waits: AtomicBool,
    unnamed: bool,
    frame: AtomicU64,
    old: Mutex<Vec<(u64, ID3D12Resource)>>,
    /// What lists for the compute queues build in.
    pub(super) lent: Arc<super::benches::Benches>,
    drops: Drops<ID3D12Resource>,
    /// What became of each structure, if somebody looks at them ([`super::listing::follows_rays`]): when, what, its address, and a number.
    past: Mutex<Vec<(u64, &'static str, u64, u64)>>,
    pub(super) counts: Counts,
}

// SAFETY: D3D12 objects are free-threaded; the rest is atomics and mutexes.
unsafe impl Send for Rays {}
// SAFETY: as above.
unsafe impl Sync for Rays {}

/// Around builds there is the wait that names them as well ([`BEFORE`], [`BETWEEN`], [`AFTER`]). `LEONIDA_NATIVE_RAY_BUILDS_NAMED=0`: [`barrier`] alone, as it
/// was.
fn names_builds() -> bool {
    #[cfg(test)]
    if let Some(named) = TEST_NAMED.get() {
        return named;
    }
    super::ab::ab_on!("LEONIDA_NATIVE_RAY_BUILDS_NAMED")
}

#[cfg(test)]
thread_local! {
    /// What the switch says, for this thread.
    pub(super) static TEST_NAMED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// The barriers of this thread's lists, one behind the other, also of those a test does not get to see.
    static TEST_PUT: std::cell::RefCell<Vec<D3D12_GLOBAL_BARRIER>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// For the log: which waits there are.
fn waits_in_words(named: bool) -> &'static str {
    if named {
        "PC renderer: the waits around builds of structures for rays name the builds"
    } else {
        "PC renderer: the waits around builds of structures for rays say \"all\" for what has to wait (LEONIDA_NATIVE_RAY_BUILDS_NAMED=0)"
    }
}

/// Builds and smaller copies of structures, with the programs beside them; and all that comes before or behind such work.
/// (A build writes how large its smaller copy gets, too. The specification has a stage of its own for that, and does not say whether "build" holds it.)
const BUILDING: i32 = D3D12_BARRIER_SYNC_COMPUTE_SHADING.0
    | D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE.0
    | D3D12_BARRIER_SYNC_COPY_RAYTRACING_ACCELERATION_STRUCTURE.0
    | D3D12_BARRIER_SYNC_EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO.0;
const AROUND: i32 = D3D12_BARRIER_SYNC_ALL_SHADING.0
    | D3D12_BARRIER_SYNC_CLEAR_UNORDERED_ACCESS_VIEW.0
    | D3D12_BARRIER_SYNC_COPY.0
    | D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE.0
    | D3D12_BARRIER_SYNC_COPY_RAYTRACING_ACCELERATION_STRUCTURE.0
    | D3D12_BARRIER_SYNC_EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO.0;
/// What builds write: structures, and the memory they work in. And what they read and write.
const BUILT: i32 = D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0 | D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_WRITE.0;
const IN_A_BUILD: i32 = D3D12_BARRIER_ACCESS_SHADER_RESOURCE.0 | D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_READ.0 | BUILT;

const fn wait(sync: [i32; 2], access: [i32; 2]) -> D3D12_GLOBAL_BARRIER {
    D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC(sync[0]),
        SyncAfter: D3D12_BARRIER_SYNC(sync[1]),
        AccessBefore: D3D12_BARRIER_ACCESS(access[0]),
        AccessAfter: D3D12_BARRIER_ACCESS(access[1]),
    }
}

/// The waits that name builds: in front of a batch of builds or smaller copies, between two that share memory or of which the second reads the first, and behind
/// a batch.
///
/// They are the classic renderer's, `RT_BEFORE`, `RT_BETWEEN` and `RT_AFTER` of `crates/leonida-gpu/src/barriers/recorder.rs`, and name the stage that writes sizes.
/// So they name clears of views as well, which this renderer has none of. They stand beside [`barrier`], which says "all" for what has to wait: Microsoft's
/// specification of these barriers says in words that this is all work, but its table of what "all" stands for ("Aggregate Synchronization Scopes") leaves out
/// building structures, copying them and telling their sizes. Which of the two a driver goes by is not known here.
/// One Arc B570 was lost in this renderer with rays on and not in the classic one; that the waits are why is not
/// shown.
pub(super) const BEFORE: D3D12_GLOBAL_BARRIER = wait([AROUND, BUILDING], [BUILT | D3D12_BARRIER_ACCESS_COPY_DEST.0, IN_A_BUILD]);
pub(super) const BETWEEN: D3D12_GLOBAL_BARRIER = wait([BUILDING, BUILDING], [BUILT, IN_A_BUILD]);
pub(super) const AFTER: D3D12_GLOBAL_BARRIER = wait([BUILDING, AROUND], [BUILT, IN_A_BUILD | D3D12_BARRIER_ACCESS_COPY_SOURCE.0 | D3D12_BARRIER_ACCESS_COPY_DEST.0]);

/// What reads and writes structures, and what builds them, waits for what did before.
pub(super) fn barrier(list: &ID3D12GraphicsCommandList7) {
    barrier_with(list, None);
}

/// [`barrier`] where builds stand before or behind it, with the one of the three that names them there.
pub(super) fn barrier_at_builds(list: &ID3D12GraphicsCommandList7, named: D3D12_GLOBAL_BARRIER) {
    barrier_with(list, names_builds().then_some(named));
}

/// [`BEFORE`] alone, for builds that stand behind a wait of the tracker's: in front of a batch, and at the head of a list that goes on with one after a cut. (There
/// it should not be needed: builds of one batch do not wait for each other, and the one in front of them counts for all lists of its call. Nobody knows here what
/// the cards make of that whose batches are cut, and those are the ones all of this is for.)
pub(super) fn before_builds(list: &ID3D12GraphicsCommandList7) {
    if names_builds() {
        put(list, &[BEFORE]);
    }
    the_old_way(list);
}

fn barrier_with(list: &ID3D12GraphicsCommandList7, named: Option<D3D12_GLOBAL_BARRIER>) {
    let structures = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE | D3D12_BARRIER_SYNC_COPY_RAYTRACING_ACCELERATION_STRUCTURE,
        SyncAfter: D3D12_BARRIER_SYNC_ALL,
        AccessBefore: D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_WRITE | D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_READ,
        AccessAfter: D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_WRITE | D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_READ,
    };
    let memory = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_ALL,
        SyncAfter: D3D12_BARRIER_SYNC_ALL,
        AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
        AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
    };
    let all = [memory, structures, named.unwrap_or_default()];
    put(list, &all[..2 + usize::from(named.is_some())]);
    the_old_way(list);
}

/// The wait of [`waits_the_old_way`], where there is one. Behind ours: what was written before them is over by then.
fn the_old_way(list: &ID3D12GraphicsCommandList7) {
    if waits_the_old_way() {
        let written = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
        // SAFETY: a list of the caller's; the barrier is of no resource: of all that was written through views.
        unsafe { list.ResourceBarrier(&[written]) };
    }
}

/// Behind [`barrier`]'s waits and [`before_builds`]'s stands one of the older kind, for all that was written through views: on Intel's cards. An Arc B580 was lost with rays on within
/// seconds at every try, and with this it was not in its two (3 and 10 minutes). What their driver makes of the newer kind is not known here.
/// `LEONIDA_NATIVE_RAY_OLD_WAIT=0`: without it, `=1`: on every card.
fn waits_the_old_way() -> bool {
    static SAID: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    said_or(SAID.get_or_init(|| std::env::var("LEONIDA_NATIVE_RAY_OLD_WAIT").ok()).as_deref(), || super::card::intel().is_some())
}

/// Whether the engine's own structures lie among all others ([`Rays::instead_of_piece`]): `LEONIDA_NATIVE_RAYS_AMONG`, by itself not with Intel's cards.
fn among_all_others() -> bool {
    super::card::untried_on_intels("LEONIDA_NATIVE_RAYS_AMONG", "laying the engine's own ray structures in the gaps between all others")
}

/// `0` and `1` are what somebody wants; anything else, and nothing, leaves it to `by_itself`.
fn said_or(said: Option<&str>, by_itself: impl FnOnce() -> bool) -> bool {
    match said.map(str::trim) {
        Some("0") => false,
        Some("1") => true,
        _ => by_itself(),
    }
}

/// Barriers of no texture and no buffer, in one call.
fn put(list: &ID3D12GraphicsCommandList7, all: &[D3D12_GLOBAL_BARRIER]) {
    #[cfg(test)]
    TEST_PUT.with_borrow_mut(|said| said.extend_from_slice(all));
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_GLOBAL,
        NumBarriers: all.len() as u32,
        Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: all.as_ptr() },
    };
    // SAFETY: a list of the caller's; the barriers live for the call.
    unsafe { list.Barrier(&[group]) };
}

/// The API's description of a build's inputs. (`descriptions` has to live as long as it is used.)
pub(super) fn inputs(kind: u32, flags: u32, count: u32, instances: u64, descriptions: &[D3D12_RAYTRACING_GEOMETRY_DESC]) -> D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
    D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE(kind as i32),
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(flags as i32),
        NumDescs: count,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: if kind == TOP {
            D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: instances }
        } else {
            D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: descriptions.as_ptr() }
        },
    }
}

/// See [`Rays::keeps`]. `faces`: one word of each triangle, and not its corners.
pub(super) fn keeps(faces: bool) -> Program {
    if faces { Program::Faces } else { Program::Positions }
}

/// See [`Rays::bytes_beside`].
pub(super) fn bytes_beside(faces: bool, geometries: u64, triangles: u64) -> u64 {
    if faces { 4 * (geometries + 3) + 4 * triangles } else { 4 * (geometries + 2) + 36 * triangles }
}

/// The programs that run for builds, and what they are given.
/// (The last one, [`Program::Places`], only where the card keeps the list of places.)
pub(super) fn programs(device: &ID3D12Device, card_keeps: bool) -> Result<(ID3D12RootSignature, Vec<ID3D12PipelineState>), String> {
    // SAFETY: plain creations; programs of ours, whose root signature stands in each of them.
    unsafe {
        let signature: ID3D12RootSignature = device.CreateRootSignature(0, CODE[0]).map_err(err("the builds' root signature"))?;
        let make = |code: &[u8]| {
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let made = device.CreateComputePipelineState::<ID3D12PipelineState>(&desc);
            std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
            made.inspect(super::ours::pipeline).map_err(err("a program for builds"))
        };
        let many = CODE.len() - usize::from(!card_keeps);
        Ok((signature.clone(), CODE[..many].iter().map(|code| make(code)).collect::<Result<_, _>>()?))
    }
}

/// How much a structure takes, a build's own notes, and an update's.
fn ask(device: &ID3D12Device5, inputs: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS) -> [u64; 3] {
    answer(device, inputs).map(|n| n.max(1).next_multiple_of(ALIGN))
}

/// What the engine is told of a structure of geometry the card's driver answered so for: all noughts where it gave no size, which is the engine's own word
/// for none. Nobody could say how much a build would write there. (No notes are an answer.) (Origin: NOTICE.md.)
fn of_geometry(answered: [u64; 3]) -> [u64; 3] {
    if answered[0] != 0 {
        return answered.map(|n| n.max(1).next_multiple_of(ALIGN));
    }
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| tracing::warn!("PC renderer: the driver gives a structure for rays no size; such are not built (said once)"));
    [0; 3]
}

/// The driver's own words for [`ask`].
fn answer(device: &ID3D12Device5, inputs: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS) -> [u64; 3] {
    let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    // SAFETY: a description that lives for the call, and our own answer.
    unsafe { device.GetRaytracingAccelerationStructurePrebuildInfo(inputs, &mut info) };
    [info.ResultDataMaxSizeInBytes, info.ScratchDataSizeInBytes, info.UpdateScratchDataSizeInBytes]
}

/// A buffer of the card's own memory that builds work in: programs of ours and the builder read some of it and write some at the same time.
/// (It is made without a state for the whole of it, which would be one or the other.)
pub(super) fn own_buffer(device: &ID3D12Device, bytes: u64) -> Result<ID3D12Resource, String> {
    let _call = super::asked::begins(super::asked::What::Heap, "room for builds", bytes);
    let desc = D3D12_RESOURCE_DESC1 {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let properties = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let device: ID3D12Device10 = device.cast().map_err(err("the device is no ID3D12Device10"))?;
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource3(&properties, D3D12_HEAP_FLAG_NONE, &desc, D3D12_BARRIER_LAYOUT_UNDEFINED, None, None, None, &mut made) }
        .map_err(err("a buffer for builds"))?;
    let made = made.ok_or("no buffer for builds")?;
    #[cfg(test)]
    if let Some(old) = super::views::OLD.get() {
        super::passes::fill(&device, &[&made], old)?;
    }
    super::ours::counted(super::ours::Kind::Rays, &made, bytes);
    // SAFETY: a name for whoever looks at a capture.
    let _ = unsafe { made.SetName(w!("the builds' bench")) };
    Ok(made)
}

impl Rays {
    /// `mapper`: who puts memory behind the structures' addresses. `faces`: one word is kept of a triangle, and not its corners.
    pub(crate) fn new(device: &ID3D12Device, mapper: &Arc<Mapper>, faces: bool) -> Result<Rays, String> {
        let card_keeps = asked(PLACES, false);
        #[cfg(test)]
        let card_keeps = card_keeps || TEST_PLACES.get();
        let mut rays = Rays::on_a_card(device, mapper, super::card::rays_of(device), super::card::radeon(), card_keeps)?;
        rays.faces = faces;
        Ok(rays)
    }

    /// The program that writes down what is kept of a geometry's triangles beside its structure.
    pub(super) fn keeps(&self) -> Program {
        keeps(self.faces)
    }

    /// The bytes of that for so many geometries with so many triangles: what stands in front, and 4 bytes a triangle or 36.
    pub(super) fn bytes_beside(&self, geometries: u64, triangles: u64) -> u64 {
        bytes_beside(self.faces, geometries, triangles)
    }

    /// What is kept beside the structure there, as it lies in the pool.
    #[cfg(test)]
    pub(super) fn kept(&self, gpu: &super::testgpu::Gpu, address: u64) -> Vec<u32> {
        let (place, bytes) = self.taken()[&address.wrapping_sub(self.structures.va)].beside.expect("something is kept");
        gpu.read_buffer(self.pool.resource(), place, bytes).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    }

    /// `tier`: how much of ray tracing the card has. Below 1.1 rays hit nothing, below 1.0 nothing is ever built. `card_keeps`: the list of places ([`Places`]).
    fn on_a_card(device: &ID3D12Device, mapper: &Arc<Mapper>, tier: i32, radeon: Option<Radeon>, card_keeps: bool) -> Result<Rays, String> {
        let builds = tier >= D3D12_RAYTRACING_TIER_1_0.0;
        if builds {
            let older = if waits_the_old_way() { ", and one of the older kind stands behind them (LEONIDA_NATIVE_RAY_OLD_WAIT)" } else { "" };
            tracing::info!("{}{older}", waits_in_words(names_builds()));
        }
        let own: ID3D12Device5 = device.cast().map_err(err("the device's ray tracing"))?;
        let queue = Queue::of_kind(device, D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err("the structures' queue"))?;
        let (signature, programs) = programs(device, builds && card_keeps)?;
        let (structures, numbers) = apart(|| Field::new(device, mapper, SPAN, builds))?;
        let pool = Field::new(device, mapper, POOL, false)?;
        let places = if builds && card_keeps {
            tracing::info!("PC renderer: the card keeps the list of ray structures that are there itself (LEONIDA_NATIVE_RENDER_RAYS_PLACES)");
            let places = own_buffer(device, 4 * u64::from(ENTRIES))?;
            // SAFETY: a plain question.
            let at = unsafe { places.GetGPUVirtualAddress() };
            Places::Card(places, at)
        } else {
            let places = Mapped::new(device, 4 * u64::from(ENTRIES))?;
            // SAFETY: the whole mapping, which is ours.
            unsafe { std::ptr::write_bytes(places.cpu as *mut u8, 0xff, places.bytes as usize) };
            Places::Processor(places)
        };
        let point = Mapped::new(device, size_of_val(&POINT) as u64)?;
        // SAFETY: the whole mapping, which is ours.
        unsafe { std::ptr::copy_nonoverlapping(POINT.as_ptr(), point.cpu as *mut u32, POINT.len()) };
        let left = own_buffer(device, LEFT)?;
        // SAFETY: a name for whoever looks at a capture.
        let _ = unsafe { left.SetName(w!("instances with nothing in them")) };
        // SAFETY: a plain question.
        let left_at = unsafe { left.GetGPUVirtualAddress() };
        let least = if builds { ask(&own, &inputs(BOTTOM, FAST_TRACE, 0, 0, &[]))[0] } else { NOBODY };
        // (Without builds an address with memory behind it, which no program looks at.)
        let ([nothing, nobody], apart_from_all) = if builds { empty(device, &own, &queue, &structures, mapper, (empty_apart(), far::far(radeon)), (&point, &left, places.of_the_card()))? } else { ([structures.va + structures.take(NOBODY)?; 2], None) };
        // (The first of the pool is nobody's and stays noughts: where a program is led there, no triangle is found.)
        pool.take(ALIGN)?;
        Ok(Rays {
            device: own,
            nothing,
            nobody,
            _nothing: apart_from_all,
            left,
            left_at,
            seen: Seen::new(device)?,
            point,
            least,
            on: tier >= D3D12_RAYTRACING_TIER_1_1.0 && super::light::rays(),
            builds,
            not_again: if of_nvidia(device) { ALLOW_COMPACTION } else { 0 },
            whole: AtomicBool::new(keeps_whole(of_nvidia(device), crate::panels::on_wine(), super::stays_on("LEONIDA_NATIVE_RAYS_WHOLE"))),
            radeon,
            waits: AtomicBool::new(asked("LEONIDA_NATIVE_RENDER_RAYS_WAIT", radeon.is_some() || super::card::intels())),
            unnamed: asked("LEONIDA_NATIVE_RENDER_RAYS_UNNAMED", radeon == Some(Radeon::Rdna2)),
            structures,
            _numbers: numbers,
            pool,
            faces: false,
            places,
            taken: Mutex::default(),
            answers: Mutex::default(),
            fading: Mutex::default(),
            dealt: Mutex::default(),
            among: among_all_others(),
            gauge: gauge::is_for(of_nvidia(device), crate::panels::on_wine(), std::env::var("LEONIDA_NATIVE_RAYS_GAUGE").is_ok_and(|v| v.trim() == "1")).then(|| gauge::Gauge::new(device).ok()).flatten(),
            signature,
            programs,
            frame: AtomicU64::new(0),
            old: Mutex::default(),
            lent: Arc::default(),
            drops: Drops::new(super::stays_on("LEONIDA_NATIVE_RAYS_DROP")),
            past: Mutex::default(),
            counts: Counts::default(),
        })
    }

    /// Structures are built.
    pub(super) fn on(&self) -> bool {
        self.on
    }

    /// How many instances stand in lists of them with nothing in them, since the start (as far as the card has told): that name no structure, one that is not
    /// built, one that is not ours; and that lie nowhere. The last is how many it looked up in all.
    pub(super) fn left_out(&self) -> [u32; 5] {
        self.seen.left_out()
    }

    /// Where the program that looks instances up counts them, and the structure it gives those with nothing in them.
    pub(super) fn left_at(&self) -> (u64, u64) {
        (self.left_at, self.nobody)
    }

    /// Has the card tell the processor how many there were ([`Self::left_out`]). (The barriers around it are the caller's.)
    ///
    /// # Safety
    /// `list` is open and may have copies.
    pub(super) unsafe fn tells(&self, list: &ID3D12GraphicsCommandList7) {
        // SAFETY: the caller's; buffers that live as long as the renderer.
        unsafe { list.CopyBufferRegion(&self.seen.buffer, 0, &self.left, 0, LEFT) }
    }

    /// Whether a structure built with the flags `was` may be brought up to date with `now`, by its card. On AMD's a structure of instances is built
    /// anew instead (the update can stop the card for good), and any other whose smaller copy is wanted now and was not then, or the other way
    /// round. (origin: NOTICE.md)
    pub(super) fn may_be_updated(&self, top: bool, was: u32, now: u32) -> bool {
        self.radeon.is_none() || !top && (was ^ now) & ALLOW_COMPACTION == 0
    }

    /// So many builds run beside each other at the most, if there is a limit. RX 6000 cards are lost in long rows of them; there nothing of ours runs
    /// beside them either. (an earlier port's, too.)
    pub(super) fn at_once(&self) -> Option<usize> {
        (self.radeon == Some(Radeon::Rdna2)).then_some(4)
    }

    /// Whether a structure built with `flags` keeps its full size where the engine wants a smaller copy. The engine has that made of what moves, and
    /// brings the copy up to date where it lies. NVIDIA's driver for Linux can lose the card over such updates: a player counted 8 crashes in 8 games,
    /// and none in 5 with whole copies. The size the engine is told and the kind of copy go by this, both. (origin: NOTICE.md)
    pub(super) fn stays_whole(&self, flags: u32) -> bool {
        const BOTH: u32 = ALLOW_UPDATE | ALLOW_COMPACTION;
        flags & BOTH == BOTH && self.whole.load(Relaxed)
    }

    /// The flags a structure built with `flags` is brought up to date with.
    pub(super) fn again(&self, flags: u32) -> u32 {
        flags & !self.not_again | PERFORM_UPDATE
    }

    /// Whether the card keeps the list of places itself ([`Places`]).
    pub(super) fn card_keeps(&self) -> bool {
        matches!(self.places, Places::Card(..))
    }

    /// Has the card write `many` entries of its list of places, which stand at `from`: from here on in the order it runs its lists. (The barriers around it
    /// are the caller's.)
    ///
    /// # Safety
    /// `list` is open and may have dispatches; the words at `from` stay until it has run.
    pub(super) unsafe fn say(&self, list: &ID3D12GraphicsCommandList7, from: u64, many: u32) -> Result<(), String> {
        let Places::Card(_, at) = &self.places else { return Ok(()) };
        // SAFETY: the caller's; a program of ours, whose root signature has these parameters (it uses one of each kind).
        unsafe {
            list.SetComputeRootSignature(&self.signature);
            list.SetPipelineState(self.program(Program::Places));
            starts(list, &[many, ENTRIES], [from; 2], [*at; 3], many.div_ceil(64))
        }
    }

    pub(super) fn program(&self, which: Program) -> &ID3D12PipelineState {
        &self.programs[which as usize]
    }

    fn taken(&self) -> MutexGuard<'_, HashMap<u64, Taken>> {
        self.taken.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn fading(&self) -> MutexGuard<'_, Vec<Fading>> {
        self.fading.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The card's address of the pool, and what programs that look instances up in it want to know of the structures' memory.
    pub(super) fn pool(&self) -> u64 {
        self.pool.va
    }
    pub(super) fn places(&self) -> (u64, [u32; 3]) {
        (self.places.at(), [self.structures.va as u32, (self.structures.va >> 32) as u32, ENTRIES])
    }

    /// The two stretches of addresses, with what each is ([`super::behind`]).
    pub(super) fn stretches(&self) -> [super::behind::Stretch; 2] {
        [(&self.structures, "structures for rays"), (&self.pool, "what is kept beside them")].map(|(field, what)| {
            let all = field.addresses();
            (all.start, all.end - all.start, what)
        })
    }

    /// An address lies in the structures' memory.
    pub(crate) fn holds(&self, at: u64) -> bool {
        at.wrapping_sub(self.structures.va) < SPAN
    }

    // -----------------------------------------------------------------------
    // What the engine asks.
    // -----------------------------------------------------------------------

    /// How big a structure gets.
    pub(super) fn sizes(&self, of: &Inputs, geometries: &[Geometry]) -> [u64; 3] {
        if !self.builds {
            self.counts.asked.fetch_add(1, Relaxed);
            return [NOBODY; 3];
        }
        // (Of instances the driver is told how many there are, and nothing else: its answer is the same each time.)
        let known = (of.kind == TOP && numbers_stay()).then(|| (of.wanted(), of.count));
        let answers = || self.answers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(said) = known.and_then(|known| answers().get(&known).copied()) {
            return said;
        }
        self.counts.asked.fetch_add(1, Relaxed);
        // (The builder looks whether an address is there, not where it is.)
        let there = |address: u64| if address != 0 { ALIGN } else { 0 };
        let all: Vec<_> = geometries.iter().map(|g| g.for_builder([there(g.transform()), if g.counts().0 != 0 { ALIGN } else { 0 }, ALIGN], ALIGN)).collect();
        if of.kind == TOP {
            let said = ask(&self.device, &inputs(TOP, of.wanted(), of.count, ALIGN, &all));
            if let Some(known) = known {
                let mut answers = answers();
                if answers.len() >= ANSWERS {
                    answers.clear();
                }
                answers.insert(known, said);
            }
            said
        } else {
            of_geometry(answer(&self.device, &inputs(of.kind, of.wanted(), all.len() as u32, ALIGN, &all)))
        }
    }

    /// The same for a description of the engine's, which takes that much memory and no more. Where none are built those of geometry take nothing: that is the
    /// engine's own word for none, and it takes no memory and builds nothing then. (Of a geometry that lacks its corners: what it takes with them, or what is
    /// built in its place, whichever is more. The corners may be there the next time.)
    ///
    /// # Safety
    /// It and its geometries are alive for the call.
    pub(crate) unsafe fn sizes_of(&self, description: usize) -> [u64; 3] {
        // SAFETY: the caller's.
        unsafe { self.sizes_for(get(description)) }
    }

    /// # Safety
    /// As [`Self::sizes_of`].
    unsafe fn sizes_for(&self, of: Inputs) -> [u64; 3] {
        // SAFETY: the caller's.
        unsafe {
            if !self.on && of.kind != TOP {
                return [0; 3];
            }
            let mut all = of.geometries();
            let as_said = self.sizes(&of, &all);
            let mut lacks = false;
            for g in &mut all {
                if let Some(none) = g.without_corners() {
                    (*g, lacks) = (none, true);
                }
            }
            if !lacks {
                return as_said;
            }
            let as_built = self.sizes(&of, &all);
            std::array::from_fn(|i| as_said[i].max(as_built[i]))
        }
    }

    /// How much to take where the engine asks for `bytes`, or nothing: with ray tracing off a structure of geometry is as big as none ([`Rays::sizes_of`]).
    ///
    /// Whoever asks for a piece of the engine's stretch goes on without an address then. The heap for everything (`of_heap`) is asked by one function alone,
    /// `+0x56ABF90`, and that one ends the game without one (a breakpoint, 0x80000003 at `+0x56ABFA5`). Its callers are the stretch, structures of instances,
    /// which have a size either way, and the engine's own cubes and quads (`+0x5C0C3B0`), which have none. So those get the least there is. Nothing is built
    /// in it, and it is given back as any other.
    pub(crate) fn room_for(&self, bytes: u64, of_heap: bool) -> Option<u64> {
        match bytes {
            0 if !self.on => of_heap.then_some(self.least),
            _ => Some(bytes),
        }
    }

    /// Memory for a structure: its address.
    pub(crate) fn take(&self, bytes: u64) -> Option<u64> {
        self.take_for(bytes, None)
    }

    /// Memory for the structure of a file, by the engine's description of it.
    ///
    /// # Safety
    /// As [`Self::sizes_of`].
    pub(super) unsafe fn take_of_file(&self, description: usize, file: OfFile) -> Option<u64> {
        // SAFETY: the caller's.
        let (of, bytes) = unsafe { (get::<Inputs>(description), self.sizes_of(description)[0]) };
        let gauged = bytes != 0 && of.flags & ALLOW_UPDATE == 0 && self.gauge.as_ref().is_some_and(|g| g.wants());
        if !gauged {
            return self.take_for(bytes, Some(file));
        }
        // (Nobody promises that one which could be made smaller takes no more to begin with.)
        // SAFETY: as above.
        let room = unsafe { self.sizes_for(Inputs { flags: of.flags | ALLOW_COMPACTION, ..of }) }[0].max(bytes);
        let at = self.take_for(room, Some(file))?;
        if let Some(t) = self.taken().get_mut(&(at - self.structures.va)) {
            t.gauged = bytes;
        }
        Some(at)
    }

    /// The flags the structure of a file is built with at `address`, which the engine wants built with `flags`.
    pub(super) fn flags_of_file(&self, address: u64, flags: u32) -> u32 {
        let gauged = self.taken().get(&address.wrapping_sub(self.structures.va)).is_some_and(|t| t.gauged != 0);
        if gauged { flags | ALLOW_COMPACTION } else { flags }
    }

    /// Where the card's answer goes of how small the one at `address` could be, if it is asked about: once.
    pub(super) fn gauged(&self, address: u64) -> Option<u64> {
        let full = std::mem::take(&mut self.taken().get_mut(&address.wrapping_sub(self.structures.va))?.gauged);
        if full == 0 { None } else { self.gauge.as_ref()?.place(full) }
    }

    /// The same for one of a file's.
    pub(super) fn take_for(&self, bytes: u64, file: Option<OfFile>) -> Option<u64> {
        match self.structures.take(bytes) {
            Ok(at) => {
                self.counts.taken.fetch_add(1, Relaxed);
                self.notes("taken", at, bytes);
                suns().dealt_out(self.structures.va + at, bytes, first_drawn::frames());
                self.taken().insert(at, Taken { len: bytes, file, ..Default::default() });
                Some(self.structures.va + at)
            }
            Err(_) => {
                self.counts.refused.fetch_add(1, Relaxed);
                None
            }
        }
    }

    /// A stretch the engine deals out by itself: memory comes behind the pieces.
    pub(crate) fn take_stretch(&self, bytes: u64) -> Option<u64> {
        let at = self.structures.take_bare(bytes)?;
        self.dealt.lock().unwrap_or_else(|e| e.into_inner()).push((at, bytes));
        Some(self.structures.va + at)
    }

    /// Memory among all other structures in place of a piece of the engine's stretch: its address. While a place loads the engine has some 100 MiB of pieces
    /// there, soon after 20 to 70. Those are left all over the blocks that were full once, each of which keeps its memory, and nobody else may lie between
    /// them. Among all others they fill gaps, and others fill theirs. It is given back as any other, and with the stretch at the latest. The engine's own
    /// books of the stretch say then that all of it is free; how much it plans with is a sum over its structures, not what they say. `None`: the engine is to
    /// deal out a piece as ever. (origin: NOTICE.md)
    pub(crate) fn instead_of_piece(&self, bytes: u64) -> Option<u64> {
        // (The engine has nothing for nothing.)
        if !self.among || bytes == 0 {
            return None;
        }
        let stretch = self.dealt.lock().unwrap_or_else(|e| e.into_inner()).last()?.0;
        let at = self.structures.take(bytes).ok()?;
        self.counts.taken.fetch_add(1, Relaxed);
        self.notes("taken for a piece", at, bytes);
        self.taken().insert(at, Taken { len: bytes, instead: Some(stretch), ..Default::default() });
        Some(self.structures.va + at)
    }

    /// The engine dealt out a piece of its stretch. `false`: there is no memory for it.
    pub(crate) fn piece(&self, address: u64, bytes: u64) -> bool {
        if !self.holds(address) || bytes == 0 {
            return false;
        }
        let at = address - self.structures.va;
        if self.structures.back(at, bytes).is_err() {
            self.counts.refused.fetch_add(1, Relaxed);
            return false;
        }
        self.counts.taken.fetch_add(1, Relaxed);
        self.notes("dealt out", at, bytes);
        suns().dealt_out(address, bytes, first_drawn::frames());
        // (What lay there and began elsewhere is overwritten soon. One that begins at the same place gets a new entry when it is built. Where the card keeps the list the
        // old one is there until this one is built: [`Rays::ends_what_lay_there`].)
        if let Places::Processor(places) = &self.places {
            self.fading().retain(|f| {
                let over = f.at != at && f.at < at + bytes && at < f.at + f.len;
                if over {
                    places.put(entry(f.at), NOWHERE);
                }
                !over
            });
        }
        let before = self.taken().insert(at, Taken { len: bytes, dealt: true, ..Default::default() });
        // (One that began there and that nobody told us the end of.)
        if let Some(t) = before {
            self.leaves(at, &t, self.frame.load(Relaxed));
        }
        true
    }

    /// The engine gives an address back (`why`: for whoever looks at it later). `true`: it was ours to deal out, and nobody else has to hear
    /// of it.
    pub(crate) fn given_back(&self, address: u64, why: &'static str) -> bool {
        if !self.holds(address) {
            return false;
        }
        let at = address - self.structures.va;
        self.notes(why, at, 0);
        let now = self.frame.load(Relaxed);
        // (The first piece of a stretch begins where the stretch does. The engine gives the stretch back when nothing of it is used.)
        let gone = self.taken().remove(&at);
        if let Some(t) = gone {
            self.leaves(at, &t, now);
            return !t.dealt;
        }
        let mut stretches = self.dealt.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = stretches.iter().position(|s| s.0 == at) {
            let (at, bytes) = stretches.swap_remove(i);
            let left: Vec<_> = self.taken().extract_if(|a, t| (at..at + bytes).contains(a) || t.instead == Some(at)).collect();
            left.iter().for_each(|(at, t)| self.leaves(*at, t, now));
            self.structures.leave_bare(at, bytes, now);
            return true;
        }
        // (A piece nobody told us of is the engine's own to give back.)
        !stretches.iter().any(|&(from, bytes)| (from..from + bytes).contains(&at))
    }

    /// Whether the memory an entry of the engine's names is still that of this file's structure.
    pub(super) fn is_of(&self, address: u64, file: OfFile) -> bool {
        self.holds(address) && (!files_own() || self.taken().get(&(address - self.structures.va)).and_then(|t| t.file).is_some_and(|its| its.is(file)))
    }

    /// The structure of a file goes on at another address: that one is the file's from now on.
    pub(super) fn moves(&self, from: u64, to: u64) {
        let [from, to] = [from, to].map(|a| a.wrapping_sub(self.structures.va));
        let mut taken = self.taken();
        if let Some(file) = taken.get(&from).and_then(|t| t.file)
            && let Some(t) = taken.get_mut(&to)
        {
            t.file = Some(file);
        }
    }

    /// The engine is done with the structure of a file. It names an address and no more, also one it had given back before, which is another structure's or
    /// nobody's by now: only what is a file's goes. (What the engine takes for itself it gives back by [`Self::given_back`].) Answers as that does.
    pub(super) fn file_back(&self, address: u64, why: &'static str) -> bool {
        if !files_own() || !self.holds(address) {
            return self.given_back(address, why);
        }
        let at = address - self.structures.va;
        let there = self.taken().get(&at).map(|t| (t.file.is_some(), t.dealt));
        match there {
            Some((true, _)) => self.given_back(address, why),
            Some((false, dealt)) => {
                self.counts.stale.fetch_add(1, Relaxed);
                !dealt
            }
            None => {
                self.counts.stale.fetch_add(1, Relaxed);
                !self.dealt.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(from, bytes)| (from..from + bytes).contains(&at))
            }
        }
    }

    fn notes(&self, what: &'static str, at: u64, number: u64) {
        if super::listing::follows_rays() {
            self.past.lock().unwrap_or_else(|e| e.into_inner()).push((self.frame.load(Relaxed), what, at, number));
        }
    }

    /// What became of each structure, a line each: the frame, what, its address, and a number (bytes, an entry, flags, or another address).
    pub(super) fn past(&self) -> String {
        let all = self.past.lock().unwrap_or_else(|e| e.into_inner());
        let mut text = format!("now {}\n", self.frame.load(Relaxed));
        all.iter().for_each(|(frame, what, at, number)| text.push_str(&format!("{frame} {what} {:#x} {number:#x}\n", self.structures.va + at)));
        text
    }

    fn leaves(&self, at: u64, t: &Taken, now: u64) {
        self.counts.given_back.fetch_add(1, Relaxed);
        suns().given_back(self.structures.va + at, first_drawn::frames());
        // The list of places keeps it: until its memory goes ([`Rays::frame`]), or until a list of ours strikes it out ([`Rays::gone`]), behind all that name it. The
        // engine gives a structure back a frame or two after its last use, and the card may be two frames behind. (Until 12-24 it was struck out at once, and what
        // it belonged to was missing from reflections for a frame.)
        let mut fading = self.fading();
        // (Where the card keeps the list two may have begun at one place: each is known by its word. One that was never built has none, and is kept in mind for who asks
        // what lies at an address.)
        if !self.card_keeps() {
            fading.retain(|f| f.at != at);
        }
        let (built, top) = (t.built.is_some(), t.built.is_some_and(|b| b.top));
        fading.push(Fading { since: now, at, len: t.len, built, top, word: if built { t.word } else { NOWHERE }, gone: None, told: now });
        drop(fading);
        if let Some((place, bytes)) = t.beside {
            self.pool.leave(place, bytes, now);
        }
        if t.dealt {
            self.structures.leave_memory(at, t.len, now);
        } else {
            self.structures.leave(at, t.len, now);
        }
    }

    // -----------------------------------------------------------------------
    // What the recorder does.
    // -----------------------------------------------------------------------

    /// How much memory a structure's address has, and what was built there.
    pub(super) fn at(&self, address: u64) -> Option<(u64, Option<Built>)> {
        if !self.holds(address) {
            return None;
        }
        self.taken().get(&(address - self.structures.va)).map(|t| (t.len, t.built))
    }

    /// Whether no structure of geometry lies there now, nor one that was given back and is still whole. (Asked where every instance is looked at:
    /// [`super::unbuilt`].)
    pub(super) fn is_anothers(&self, address: u64) -> bool {
        let at = address.wrapping_sub(self.structures.va);
        match self.at(address) {
            Some((_, Some(built))) => built.top,
            _ => !self.fading().iter().any(|f| f.built && !f.top && f.at == at),
        }
    }

    /// Whether rays may be traced through what lies there: something was built, and of instances. (An address goes from one structure to the next, and a view
    /// of the first may still name it. What a card does with one of geometry in its place nobody says.)
    pub(super) fn traceable(&self, address: u64) -> bool {
        matches!(self.at(address), Some((_, Some(Built { top: true, .. }))))
    }

    /// Work that traces a structure nobody has built yet is left out until it is there. Else it is given [`Self::nothing`], which rays hit nothing
    /// in: on Radeon cards some of the title's programs never come back from that, and the card is lost. Not where no structures are built at all.
    /// (On AMD's and Intel's cards, as in the classic renderer, unless `LEONIDA_NATIVE_RENDER_RAYS_WAIT` says 1 or 0: an Arc was seen to stop there too as
    /// the world is entered.)
    pub(super) fn waits(&self) -> bool {
        self.waits.load(Relaxed) && self.on()
    }

    /// Whether work whose table names no structure at all waits as well, where work waits, instead of tracing the empty one. (A precaution for cards of
    /// RDNA 2, unless `LEONIDA_NATIVE_RENDER_RAYS_UNNAMED` says 1 or 0.)
    pub(super) fn unnamed(&self) -> bool {
        self.unnamed
    }

    #[cfg(test)]
    pub(super) fn wait(&self, waits: bool) {
        self.waits.store(waits, Relaxed);
    }

    /// For the log: a program traces and its table names no structure, or it has no such table, so it gets the one with nothing in it. That is
    /// what the engine asks for. But Radeon cards stopped on such a one ([`far`]), and else nothing says which program had it. The first few are told of, then ever fewer.
    #[cold]
    pub(super) fn nameless(&self, who: impl FnOnce() -> String) {
        let n = self.counts.nameless.fetch_add(1, Relaxed) + 1;
        if n <= 6 || n.is_power_of_two() {
            tracing::info!("PC renderer: rays with no structure named for them: {} ({n} so far)", who());
        }
    }

    /// For the report on a card that stopped at an address: what lies there, if it is among the structures or what is kept beside them. (Nobody waits for long.)
    pub(super) fn what_is(&self, va: u64) -> Option<String> {
        if let Some((at, memory)) = self.pool.what_is(va) {
            return Some(format!("{at:#x} bytes into what is kept beside the structures for rays, {memory}"));
        }
        let (at, memory) = self.structures.what_is(va)?;
        let inside = |from: u64, len: u64| at.wrapping_sub(from) < len;
        let now = self.frame.load(Relaxed);
        let there = super::stood::soon(&self.taken).map(|all| all.iter().find(|(from, t)| inside(**from, t.len)).map(|(_, t)| (t.len, t.built.is_some())));
        // (Whether nobody could look or nothing was found is not the same.)
        let old = || super::stood::soon(&self.fading).map(|all| all.iter().rev().find(|f| inside(f.at, f.len)).map(|f| (now.saturating_sub(f.since), f.built)));
        const UNSEEN: &str = "whose piece it is in is not known, for another thread has the books";
        let whose = match there {
            None => UNSEEN.to_owned(),
            Some(Some((len, true))) => format!("in a structure of {len} bytes"),
            Some(Some((len, false))) => format!("in a piece of {len} bytes that nothing was built in yet"),
            Some(None) => match old() {
                None => UNSEEN.to_owned(),
                Some(None) => "in nobody's piece".to_owned(),
                Some(Some((ago, true))) => format!("in a structure given back {ago} frames ago"),
                Some(Some((ago, false))) => format!("in a piece given back {ago} frames ago that nothing was ever built in"),
            },
        };
        Some(format!("{at:#x} bytes into the structures for rays, {memory}, {whose}"))
    }

    /// For the report on a lost card: how many structures of instances the engine had built with none in them. (They go to the card as they are. Radeon cards stopped for good walking
    /// one, [`far`]; and the regular line comes too late for a card that goes a second into the world.)
    pub(super) fn with_none(&self) -> String {
        let [none, all] = [&self.counts.of_none, &self.counts.of_instances].map(|n| n.load(Relaxed));
        format!("; of {all} structures of instances {none} were built with none in them")
    }

    /// Where the card has all that, for the report on one that stopped where nobody says at which address.
    pub(super) fn addresses(&self) -> String {
        let [of, beside] = [&self.structures, &self.pool].map(Field::addresses);
        format!("structures for rays at {:#x} to {:#x}, what is kept beside them at {:#x} to {:#x}", of.start, of.end, beside.start, beside.end)
    }

    /// For people: what lies at an address where no structure's memory begins, and since when.
    pub(super) fn whereabouts(&self, address: u64) -> String {
        if !self.holds(address) {
            return format!("{address:#x}, not among the structures");
        }
        let at = address - self.structures.va;
        if let Some((from, len)) = self.taken().iter().map(|(from, t)| (*from, t.len)).find(|&(from, len)| (from..from + len).contains(&at)) {
            return format!("{address:#x}, {} bytes into one of {len}", at - from);
        }
        let now = self.frame.load(Relaxed);
        if let Some(f) = self.fading().iter().rev().find(|f| (f.at..f.at + f.len).contains(&at)) {
            return format!("{address:#x}, given back {} frames ago{}", now.saturating_sub(f.since), if f.at == at { "" } else { ", inside another" });
        }
        let dealt = self.dealt.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(from, len)| (from..from + len).contains(&at));
        format!("{address:#x}, {}", if dealt { "in a stretch of the engine's, dealt out to nobody" } else { "given back long ago or never dealt out" })
    }

    /// A structure is built at an address from here on. `beside`: the bytes that are kept beside it, `varies`: next time it may be some more.
    /// Where they go (the same place as before if it serves), or [`NOWHERE`]. `says`: what the card's list of places has to say once it has built it.
    pub(super) fn built(&self, address: u64, built: Built, beside: u64, varies: bool, says: &mut Vec<Entry>) -> u32 {
        let at = address.wrapping_sub(self.structures.va);
        let now = self.frame.load(Relaxed);
        self.notes("built", at, built.flags.into());
        let mut taken = self.taken();
        let Some(t) = taken.get_mut(&at) else { return NOWHERE };
        let serves = |have: u64| have >= beside && have <= 2 * beside.next_multiple_of(4096);
        if let Some((place, bytes)) = t.beside.filter(|&(_, bytes)| beside == 0 || !serves(bytes)) {
            self.pool.leave(place, bytes, now);
            t.beside = None;
        }
        if t.beside.is_none() && beside != 0 {
            let bytes = if varies { beside + beside / 4 } else { beside };
            t.beside = self.pool.take(bytes).ok().map(|place| (place, bytes));
        }
        let first = t.built.replace(built).is_none();
        t.stands = None;
        let place = t.beside.map(|(place, _)| place as u32);
        // (Built again where it is it keeps its word, as long as what is beside it stays where it is. One of instances has none, whatever was there before.)
        if first || varies || t.word == NOWHERE || t.word & UNKEPT != place.unwrap_or(UNKEPT) {
            t.word = if varies { NOWHERE } else { self.word(at, place) };
        }
        let (word, end) = (t.word, at + t.len);
        if let Places::Processor(places) = &self.places {
            places.put(entry(at), word);
            return place.unwrap_or(NOWHERE);
        }
        // (The list of places says what an instance may name. One of instances is none of that: it may lie where a structure of geometry was that was given
        // back and that some instance still names, and the card's builder must not see it there. Only structures of instances vary.)
        if first {
            self.ends_what_lay_there(at, end, says);
        }
        says.push([entry(at), word, NOWHERE]);
        place.unwrap_or(NOWHERE)
    }

    /// What an update of the structure there takes over.
    pub(super) fn stands(&self, address: u64) -> Option<Stands> {
        self.taken().get(&address.wrapping_sub(self.structures.va))?.stands
    }

    /// The next update of the structure there finds this, until something else is built there. (Said behind [`Self::built`].)
    pub(super) fn leaves_standing(&self, address: u64, stands: Stands) {
        if let Some(t) = self.taken().get_mut(&address.wrapping_sub(self.structures.va)) {
            t.stands = Some(stands);
        }
    }

    /// The word for a structure that is built at `at`, with what is kept beside it at `place`. The pool deals out multiples of 256 bytes, so there is room for a number:
    /// one that no old structure has which began here and is still in mind, so that nobody who takes that one's word away takes this one's. (Two may have the same
    /// piece of the pool one after the other: a smaller copy goes on with that of the first, and can go before it.)
    fn word(&self, at: u64, place: Option<u32>) -> u32 {
        let of = place.unwrap_or(UNKEPT);
        if !self.card_keeps() {
            // (Nobody takes anything away by its word. The number is one the card's own way never gives.)
            return if place.is_some() { of } else { of | NUMBERS };
        }
        let fading = self.fading();
        (u32::from(place.is_none())..NUMBERS).map(|n| of | n).find(|word| fading.iter().all(|f| f.at != at || f.word != *word)).unwrap_or(of | 1)
    }

    /// Whether [`Self::gone`] has anything to say.
    pub(super) fn goes(&self) -> bool {
        let now = self.frame.load(Relaxed);
        self.card_keeps() && self.fading().iter().any(|f| f.goes(now))
    }

    /// Something is built from `at` to `end` for the first time: the words of all old structures under it go. (Also if another list says so already: the card may come to
    /// this one first. One that began at `at` as well loses its word to the new one's.)
    fn ends_what_lay_there(&self, at: u64, end: u64, says: &mut Vec<Entry>) {
        let now = self.frame.load(Relaxed);
        // (But not once its time came so long ago that the card is through with the list that said so. It was recorded at that frame's end, and is waited for at the end
        // of the frame so many later: all through that one it may still wait, and this build run before it on another queue.)
        let there = |f: &Fading| f.gone.is_none_or(|gone| gone + OPEN >= now);
        for f in self.fading().iter_mut().filter(|f| f.at != at && f.at < end && at < f.at + f.len && there(f)) {
            f.told = now;
            says.extend(f.taken_away());
        }
    }

    /// What the list of places has to say no more: structures that were given back [`GOES`] frames ago and more. (If somebody has built there since, the word is that one's, and stays.)
    pub(super) fn gone(&self) -> Vec<Entry> {
        let now = self.frame.load(Relaxed);
        let mut gone = Vec::new();
        for f in self.fading().iter_mut().filter(|f| f.goes(now)) {
            (f.gone, f.told) = (Some(now), now);
            gone.extend(f.taken_away());
        }
        gone
    }

    /// A structure was made smaller: what is kept beside it goes along. (The first one's lists still find it where it was.) `says` as in [`Self::built`].
    pub(super) fn made_small(&self, from: u64, to: u64, says: &mut Vec<Entry>) {
        let [from, to] = [from, to].map(|a| a.wrapping_sub(self.structures.va));
        self.notes("made smaller at", from, self.structures.va + to);
        let mut taken = self.taken();
        let Some((built, beside, file, stands)) = taken.get(&from).map(|t| (t.built, t.beside, t.file, t.stands)) else { return };
        if !taken.contains_key(&to) {
            return;
        }
        if let Some(t) = taken.get_mut(&from) {
            (t.beside, t.stands) = (None, None);
        }
        if let Some(t) = taken.get_mut(&to) {
            if let Some((place, bytes)) = t.beside.take() {
                self.pool.leave(place, bytes, self.frame.load(Relaxed));
            }
            let first = t.built.is_none();
            (t.built, t.beside, t.stands) = (built.map(|b| Built { small: true, ..b }), beside, stands);
            t.file = file.or(t.file);
            t.word = self.word(to, beside.map(|(place, _)| place as u32));
            if let Places::Processor(places) = &self.places {
                places.put(entry(to), t.word);
                return;
            }
            if first {
                self.ends_what_lay_there(to, to + t.len, says);
            }
            says.push([entry(to), t.word, NOWHERE]);
        }
    }

    /// For a structure of instances: where in the pool it is said where each one's triangles are.
    pub(super) fn beside(&self, address: u64) -> Option<u64> {
        self.taken().get(&address.wrapping_sub(self.structures.va))?.beside.map(|(place, _)| place)
    }

    /// A buffer the lists recorded so far still use.
    pub(super) fn no_longer(&self, buffer: ID3D12Resource) {
        self.old.lock().unwrap_or_else(|e| e.into_inner()).push((self.frame.load(Relaxed), buffer));
    }

    /// How full the engine's own lists for rays were in a frame ([`Counts`]). `left_out`: the engine's own count of what found no room, which only grows.
    pub(super) fn full(&self, materials: u64, files: [u64; 2], bytes: [u64; 2], left_out: u64) {
        let c = &self.counts;
        c.materials.fetch_max(materials, Relaxed);
        c.files_new.fetch_max(files[0], Relaxed);
        c.files_full.fetch_add(u64::from(files[0] != 0 && files[0] >= files[1]), Relaxed);
        c.counted.fetch_max(bytes[0], Relaxed);
        c.allowed.store(bytes[1], Relaxed);
        c.bytes_full.fetch_add(u64::from(left_out > c.left_out_bytes.fetch_max(left_out, Relaxed)), Relaxed);
    }

    pub(super) fn frame(&self) {
        let now = self.frame.fetch_add(1, Relaxed) + 1;
        if let Places::Processor(places) = &self.places {
            // (Before the memory is anybody's again. Where something was built since, the entry is that one's.)
            let taken = self.taken();
            self.fading().retain(|f| {
                let stays = f.since + super::field::FRAMES > now;
                if !stays && taken.get(&f.at).is_none_or(|t| t.built.is_none()) {
                    places.put(entry(f.at), NOWHERE);
                }
                stays
            });
        } else {
            // (Until the card is through with every list that takes its word away, the last of them too: nobody gets the same word before that ([`Self::word`]).)
            self.fading().retain(|f| f.gone.is_none() || f.told + super::field::FRAMES > now);
        }
        self.structures.frame(now);
        self.pool.frame(now);
        // (The lock goes at the end of the statement: whoever gives a buffer up while it records does not wait until others are freed.)
        let mut done: Vec<_> = self.old.lock().unwrap_or_else(|e| e.into_inner()).extract_if(.., |(since, _)| *since + super::field::FRAMES <= now).map(|(_, buffer)| buffer).collect();
        done.extend(self.lent.frame());
        if !done.is_empty() {
            self.drops.release(done);
        }
    }

    /// The buffers programs look a hit's triangle up in, for files: what their names end in, and the bytes that are used.
    pub(super) fn all(&self) -> [(&'static str, &ID3D12Resource, u64); 2] {
        [("-corners.bin", self.pool.resource(), self.pool.end()), ("-places.bin", self.places.resource(), 4 * u64::from(ENTRIES))]
    }

    /// Every structure in a line: its address, how much memory it has, what it was built as, and what is kept beside it.
    pub(super) fn text(&self) -> String {
        let mut lines: Vec<(u64, Taken)> = self.taken().iter().map(|(&at, &t)| (at, t)).collect();
        lines.sort_unstable_by_key(|(at, _)| *at);
        let mut text = format!("from {:#x}\n", self.structures.va);
        for (at, t) in lines {
            let built = t.built.map_or("not built".into(), |b| format!("flags {:#x}{}", b.flags, if b.small { " made smaller" } else { "" }));
            let beside = t.beside.map_or("nothing beside".into(), |(place, bytes)| format!("beside {place:#x}+{bytes:#x}"));
            text.push_str(&format!("{:#x} {:#x} {built} {beside}\n", self.structures.va + at, t.len));
        }
        text
    }

    /// The counters in one line.
    pub(crate) fn line(&self) -> String {
        let c = &self.counts;
        let n = |v: &AtomicU64| v.load(Relaxed);
        let (mut alive, mut pieces, mut instead, mut built, mut of_files) = (0u64, 0u64, 0u64, 0u64, 0u64);
        for t in self.taken().values() {
            alive += 1;
            pieces += if t.dealt { t.len } else { 0 };
            instead += if t.instead.is_some() { t.len } else { 0 };
            of_files += if t.file.is_some() { t.len } else { 0 };
            built += u64::from(t.built.is_some());
        }
        let stretch: u64 = self.dealt.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|s| s.1).sum();
        let ((taken, memory), (kept, pool)) = (self.structures.bytes(), self.pool.bytes());
        format!(
            "structures: {} built ({} of the game's files, {} in place of an update), {} brought up to date, {} of instances ({} instances), {} calls for both kinds at once, {} made smaller{}; {} buffers unpacked and {} as they were, \
             {} triangles kept; {alive} there ({built} built), {} MiB in pieces of the engine's {} MiB and {} among all others in place of such, {} MiB in all with {} MiB of memory, the last ends at {} MiB, triangles beside them {} of {} MiB, the last end at {} MiB; \
             {} sizes asked, {} taken, {} given back, {} without memory; geometries with nothing to build: {} by their records, {} for want of corners, beside full ones in {} structures; {} times one was named before it was built, {} times none was named; \
             of files {} given back that were no more, {} named that were another's; \
             {}; at most in a frame since the last line: \
             {} materials (16384 fit), {} new of files; {} frames with as many new ones as may be; {} of the engine's {} MiB counted; {} frames left structures out for want of room there, {} in all; \
             the builds work in {} buffers of {} MiB{}{}{}",
            n(&c.built),
            n(&c.of_files),
            n(&c.anew),
            n(&c.updated),
            n(&c.of_instances),
            n(&c.instances),
            n(&c.both_kinds),
            n(&c.made_small),
            if n(&c.whole) == 0 { String::new() } else { format!(" ({} of them kept their full size)", n(&c.whole)) },
            n(&c.unpacked),
            n(&c.stood),
            n(&c.triangles),
            pieces >> 20,
            stretch >> 20,
            instead >> 20,
            taken >> 20,
            memory >> 20,
            self.structures.end() >> 20,
            kept >> 20,
            pool >> 20,
            self.pool.end() >> 20,
            n(&c.asked),
            n(&c.taken),
            n(&c.given_back),
            n(&c.refused),
            n(&c.empty),
            n(&c.bare),
            n(&c.beside_full),
            n(&c.early),
            n(&c.nameless),
            n(&c.stale),
            n(&c.renewed),
            in_words(self.left_out()) + &self.with_none(),
            c.materials.swap(0, Relaxed),
            c.files_new.swap(0, Relaxed),
            n(&c.files_full),
            c.counted.swap(0, Relaxed) >> 20,
            n(&c.allowed) >> 20,
            n(&c.bytes_full),
            n(&c.left_out_bytes),
            n(&c.benches),
            n(&c.bench_bytes) >> 20,
            self.lent.line(),
            crate::engine::bvh_pool::corners_line(),
            self.gauge.as_ref().map_or_else(String::new, |g| gauge::in_words(g.answered(), of_files)),
        )
    }
}

/// What the variable `name` says, 1 or 0, else `usual`.
fn asked(name: &str, usual: bool) -> bool {
    said(std::env::var(name).ok().as_deref(), usual)
}

fn said(asked: Option<&str>, usual: bool) -> bool {
    match asked.map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => usual,
    }
}

/// The engine's memory never begins at or above this (`system/memory.rs`).
const ENGINES: u64 = 1 << 40;

/// A range of the processor's addresses with nothing behind it, which Windows gives to nobody else.
struct Numbers(usize);

impl Numbers {
    fn keep(at: u64, bytes: u64) -> Option<Numbers> {
        // SAFETY: a reservation at a place of our choice. It fails where anything lies already.
        let got = unsafe { VirtualAlloc(Some(at as *const _), bytes as usize, MEM_RESERVE, PAGE_NOACCESS) } as usize;
        (got != 0).then_some(Numbers(got))
    }
}

impl Drop for Numbers {
    fn drop(&mut self) {
        // SAFETY: our own reservation, with nothing committed in it.
        let _ = unsafe { VirtualFree(self.0 as *mut _, 0, MEM_RELEASE) };
    }
}

/// The structures' memory, at numbers the engine's own memory does not have.
///
/// The engine keeps both kinds of address in the same places: a structure of one of the game's files is named by where the file lies until there
/// is one of ours ([`Rays::holds`] tells them apart). The card counts its addresses by itself, from low numbers on like Windows does, so without
/// this a file can lie at the number of a structure. It then passes for one that is ours, gets no memory, and is never built.
fn apart(mut make: impl FnMut() -> Result<Field, String>) -> Result<(Field, Option<Numbers>), String> {
    // (Those that did not serve stay until there is one that does: the next would be made at the same place.)
    let mut others = Vec::new();
    loop {
        let field = make()?;
        let numbers = if field.va < ENGINES { Numbers::keep(field.va, SPAN) } else { None };
        let (alone, tries) = (numbers.is_some() || field.va >= ENGINES, others.len());
        if alone || tries == 7 {
            tracing::info!("PC renderer: structures for rays lie at {:#x}, {tries} places were taken{}", field.va, if alone { "" } else { ", and so is this one" });
            return Ok((field, numbers));
        }
        others.push(field);
    }
}

/// Whether structures that are brought up to date keep their full size, for a card of `nvidia`'s and a game `on_wine` ([`Rays::stays_whole`]).
fn keeps_whole(nvidia: bool, on_wine: bool, asked: bool) -> bool {
    nvidia && on_wine && asked
}

/// Whether the card is one of NVIDIA's. (Its driver may stop for good where a structure that can be made smaller is brought up to date as one.)
fn of_nvidia(device: &ID3D12Device) -> bool {
    // SAFETY: plain queries.
    unsafe {
        let of = |f: IDXGIFactory4| f.EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid())?.GetDesc1();
        CreateDXGIFactory1().and_then(of).is_ok_and(|d| d.VendorId == 0x10DE)
    }
}

/// What a structure takes on a card that builds none: the engine keeps memory for it, and nobody ever fills or reads it.
const NOBODY: u64 = 1024;

/// `LEONIDA_RT_EMPTY_APART`, the classic renderer's switch: whether the structures with nothing in them have memory of their own, and not a piece of the
/// field's. By itself on Intel's cards: one of the changes behind which an Arc B580 no longer stopped.
fn empty_apart() -> bool {
    static ASKED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    super::card::for_intel(ASKED.get_or_init(|| std::env::var("LEONIDA_RT_EMPTY_APART").ok()).as_deref(), Intel::any)
}

/// A buffer for one structure alone.
fn structure_buffer(device: &ID3D12Device, bytes: u64) -> Result<ID3D12Resource, String> {
    let desc = super::space::buffer_desc(bytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE, None, &mut made) }
        .map_err(err("a buffer for a structure"))?;
    made.inspect(|made| super::ours::counted(super::ours::Kind::Rays, made, bytes)).ok_or_else(|| "no buffer for a structure".to_owned())
}

/// Some words that the card writes and the processor sees: noughts at first. In memory of this process's, where that can be had: it is there when the device is not.
#[derive(Clone)]
struct Seen {
    buffer: ID3D12Resource,
    _heap: Option<ID3D12Heap>,
    words: usize,
}

/// Those of the renderer that was made last, for the report on a lost card.
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
#[cfg(test)]
thread_local! {
    /// The same of a test's own thread: another test makes a renderer meanwhile.
    static SEEN_HERE: std::cell::RefCell<Option<Seen>> = const { std::cell::RefCell::new(None) };
}

impl Seen {
    fn new(device: &ID3D12Device) -> Result<Seen, String> {
        let seen = match super::stood::memory(device, LEFT as usize) {
            Ok((words, heap, buffer)) => Seen { buffer, _heap: Some(heap), words },
            Err(_) => Seen::read_back(device)?,
        };
        #[cfg(test)]
        SEEN_HERE.set(Some(seen.clone()));
        *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(seen.clone());
        Ok(seen)
    }

    fn read_back(device: &ID3D12Device) -> Result<Seen, String> {
        let desc = super::space::buffer_desc(LEFT, D3D12_RESOURCE_FLAG_NONE);
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let (mut made, mut at): (Option<ID3D12Resource>, _) = (None, std::ptr::null_mut());
        // SAFETY: a plain creation; it stays mapped as long as it lives, and nobody else has it yet.
        unsafe {
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut made).map_err(err("the card's counts"))?;
            let buffer = made.ok_or("no room for the card's counts")?;
            super::ours::buffer(D3D12_HEAP_TYPE_READBACK, &buffer, desc.Width);
            buffer.Map(0, None, Some(&mut at)).map_err(err("the card's counts for the processor"))?;
            std::ptr::write_bytes(at.cast::<u8>(), 0, LEFT as usize);
            Ok(Seen { buffer, _heap: None, words: at as usize })
        }
    }

    fn left_out(&self) -> [u32; 5] {
        // SAFETY: so many words that stay as long as we do; the card writes each of them whole.
        std::array::from_fn(|n| unsafe { (self.words as *const u32).add(n).read_volatile() })
    }
}

/// The counts in words.
fn in_words([none, unbuilt, elsewhere, nowhere, all]: [u32; 5]) -> String {
    format!("instances with nothing in them: {none} name no structure, {unbuilt} one that is not built, {elsewhere} one that is not ours, {nowhere} lie nowhere, of {all} looked up")
}

/// For the report on a card that is lost, or that nothing comes back from: how many instances had nothing in them, as far as the card had told. (It tells before
/// it builds anything of them. "Of 0 looked up": it never came to that.)
pub(super) fn told() -> String {
    #[cfg(test)]
    if let Some(seen) = SEEN_HERE.with_borrow(Option::clone) {
        return format!("; {}", in_words(seen.left_out()));
    }
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or_else(String::new, |seen| format!("; {}", in_words(seen.left_out())))
}

/// Builds the two structures with nothing in them, and waits for them: one without instances, or with one no ray reaches (`far`: [`far`]), and one of geometry
/// with a point. Their addresses, and their memory where that is their own (`apart`). `left` is all noughts then.
fn empty(device: &ID3D12Device, own: &ID3D12Device5, queue: &ID3D12CommandQueue, structures: &Field, mapper: &Mapper, (apart, far): (bool, bool), (point, left, places): (&Mapped, &ID3D12Resource, Option<&ID3D12Resource>)) -> Result<([u64; 2], Option<[ID3D12Resource; 2]>), String> {
    let far = if far { Some(Far::new(device, own, structures)?) } else { None };
    let of = far.as_ref().map_or_else(|| inputs(TOP, FAST_TRACE, 0, 0, &[]), Far::top);
    let [bytes, notes, _] = ask(own, &of);
    let none = [Geometry([1 << 32, 0, u64::from(FLOATS_3) << 32, 0, 0, 0, 12]).for_builder([0; 3], point.va)];
    let of_none = inputs(BOTTOM, FAST_TRACE, 1, 0, &none);
    let [its_bytes, its_notes, _] = ask(own, &of_none);
    let memory = if apart { Some([structure_buffer(device, bytes)?, structure_buffer(device, its_bytes)?]) } else { None };
    let [at, nobody] = match &memory {
        // SAFETY: live buffers.
        Some(both) => both.each_ref().map(|b| unsafe { b.GetGPUVirtualAddress() }),
        None => [structures.va + structures.take(bytes)?, structures.va + structures.take(its_bytes)?],
    };
    let scratch = own_buffer(device, notes.max(its_notes))?;
    let ones = places.map(|places| Ok::<_, String>((places, Mapped::new(device, ONES)?))).transpose()?;
    // SAFETY: the whole mapping, which is ours.
    ones.as_ref().inspect(|(_, ones)| unsafe { std::ptr::write_bytes(ones.cpu as *mut u8, 0xff, ONES as usize) });
    // SAFETY: a list of our own with one build into memory of ours, run to its end before anything of it goes.
    unsafe {
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err("an allocator"))?;
        let list: ID3D12GraphicsCommandList7 = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).map_err(err("a list"))?;
        super::ours::recording(&allocator, &list);
        let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
            DestAccelerationStructureData: at,
            Inputs: of,
            SourceAccelerationStructureData: 0,
            ScratchAccelerationStructureData: scratch.GetGPUVirtualAddress(),
        };
        if let Some(far) = &far {
            tracing::info!("PC renderer: rays that have no scene walk one with a single triangle out of their reach (LEONIDA_RT_EMPTY_TOP)");
            far.build(&list);
        }
        list.BuildRaytracingAccelerationStructure(&desc, None);
        barrier_at_builds(&list, BETWEEN);
        list.BuildRaytracingAccelerationStructure(&D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC { DestAccelerationStructureData: nobody, Inputs: of_none, ..desc }, None);
        // (The point is nothing but noughts. Nobody promises what is in new memory.)
        list.CopyBufferRegion(left, 0, &point.resource, 0, LEFT);
        // (Nor is anything a structure before it is built: [`NOWHERE`].)
        if let Some((places, ones)) = &ones {
            (0..4 * u64::from(ENTRIES)).step_by(ONES as usize).for_each(|at| list.CopyBufferRegion(*places, at, &ones.resource, 0, ONES));
        }
        barrier_at_builds(&list, AFTER);
        list.Close().map_err(err("the empty structure's list"))?;
        mapper.before(queue)?;
        queue.ExecuteCommandLists(&[Some(list.cast().map_err(err("a list"))?)]);
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err("a fence"))?;
        queue.Signal(&fence, 1).map_err(err("a signal"))?;
        fence.SetEventOnCompletion(1, Default::default()).map_err(err("a wait"))?;
        device.GetDeviceRemovedReason().map_err(err("the card, after an empty structure"))?;
        super::card::through_with((allocator, list));
    }
    Ok(([at, nobody], memory))
}

#[path = "rays_gauge.rs"]
pub(super) mod gauge;
#[path = "rays_far.rs"]
pub(super) mod far;
use far::Far;

#[cfg(test)]
#[path = "rays_tests.rs"]
pub(super) mod tests;
