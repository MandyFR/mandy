//! The textures the game draws into and computes, as ordinary textures of the card (`docs/PC_RENDER.md`, "Textures").
//!
//! A texture object of the title that is a target, a depth texture or one shaders write gets a texture of its own here, made from the
//! title's description when something is first done with it: it is bound as a target, copied into, or a barrier of the engine's says that
//! shaders write it next ([`Textures::of`]). The engine makes all it might ever need while it starts, 4 GB at 2560x1440, and works in half of
//! that; until then the views of it show nothing (`views.rs`). Between lists every one of them lies in the layout COMMON: shaders read it and copies take it
//! there without a barrier, on any queue (`barriers.rs` moves it out and home within a list).

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{
    AtomicBool, AtomicU8, AtomicU32, AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed},
};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{HSTRING, Interface};

use super::{again, asked};
use super::decode::{self, Part, family, members, pc_format, typeless};
use super::fast::Map;
use super::resources::{self, What};
use super::{sizes, stale};
use super::space::{Space, Wants};
use crate::d3d::err;

pub(crate) const TARGET: u32 = 1;
pub(crate) const DEPTH: u32 = 2;
pub(crate) const UNORDERED: u32 = 4;
/// `D3D12_RESOURCE_FLAGS` the PC knows of the title's.
const PC_FLAGS: u32 = 0xf;
/// Frames after which no list uses a texture that was let go.
const FRAMES: u64 = 6;
/// Of so many MiB made or given up in one frame the log hears.
const MANY: u64 = 64;
/// Smaller textures are not looked through for noughts ([`Textures::forgotten`]).
const RESTS: u64 = 1 << 20;
/// When so many bytes wait for their frames to pass, they go before the engine makes others ([`Textures::make_room`]).
const WAITING: u64 = 256 << 20;
/// Depth formats and the typeless ones shaders read them through.
const DEPTH_FORMATS: [(u32, u32); 4] = [(20, 19), (40, 39), (45, 44), (55, 53)];
/// Formats shaders cannot write, and the ones they write them through.
const SRGB: [(u32, u32); 3] = [(29, 28), (91, 87), (93, 88)];
/// Formats the title writes as whole numbers and reads as another family (written, read).
const CASTS: [(u32, u32); 1] = [(42, 67)];
/// Formats some cards do not both render to and let shaders write, or a Mac's programs write past (the last two), and what stands in
/// (`formats.rs`, which has the same ones for pipelines).
const STAND_INS: [(u32, u32); 5] = [(86, 28), (115, 28), (67, 10), (57, 42), (62, 42)];
/// `D3D12_TEXTURE_LAYOUT_ROW_MAJOR`, and the console's own word for it: how the title lays out what its processor reads in place.
const PLAIN: [u32; 2] = [1, 0x100];

/// The title's description of a texture, read out of `D3D12_RESOURCE_DESC`'s words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Shape {
    pub(crate) dimension: u32,
    pub(crate) width: u64,
    pub(crate) height: u32,
    /// Slices, or a volume's depth.
    pub(crate) depth: u32,
    pub(crate) mips: u32,
    pub(crate) format: u32,
    pub(crate) samples: u32,
    pub(crate) flags: u32,
}

impl Shape {
    pub(crate) fn of(words: &[u32; 14]) -> Shape {
        Shape {
            dimension: words[0],
            width: u64::from(words[4]) | u64::from(words[5]) << 32,
            height: words[6],
            depth: words[7] & 0xffff,
            mips: words[7] >> 16,
            format: words[8],
            samples: words[9].max(1),
            flags: words[12] & PC_FLAGS,
        }
    }
    pub(crate) fn volume(&self) -> bool {
        self.dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D.0 as u32
    }
    /// Slices a barrier or a view counts (a volume is one).
    pub(crate) fn slices(&self) -> u32 {
        if self.volume() { 1 } else { self.depth.max(1) }
    }
    /// The game draws or computes into it.
    pub(crate) fn drawn(&self) -> bool {
        self.flags & (TARGET | DEPTH | UNORDERED) != 0
    }
}

/// Where the title's processor reads a texture that the card writes: in the title's memory, row by row, as in a buffer of the card's. (On the
/// console it is the texture itself that lies there. What a frame wrote goes there at its end, `Recorder::rows_in_place`: the title looks a frame
/// or more later.)
pub(crate) struct InPlace {
    pub(crate) rows: Rows,
    /// The title's resource object ([`super::rows_asked`]).
    pub(super) object: usize,
    /// [`InPlace::NOT_YET`], [`InPlace::SHOWN`] or [`InPlace::GIVEN_UP`].
    stage: AtomicU8,
    /// Frames' ends at which the card still had memory of its own there.
    waited: AtomicU8,
}

/// Rows of a texture in the title's memory.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rows {
    pub(crate) address: u64,
    pub(crate) bytes: u64,
    pub(crate) footprint: D3D12_SUBRESOURCE_FOOTPRINT,
}

impl InPlace {
    const NOT_YET: u8 = 0;
    const SHOWN: u8 = 1;
    const GIVEN_UP: u8 = 2;
    /// So many frames' ends it waits for memory of the card's to go. (What nobody holds any more goes after six frames, see `space.rs`.)
    const WAITS: u8 = 60;

    /// The card has memory of its own there: whether that may go soon, and the rows are to be brought there at a later frame's end.
    pub(crate) fn waits(&self) -> bool {
        self.waited.fetch_update(AcqRel, Acquire, |n| (n < Self::WAITS).then_some(n + 1)).is_ok()
    }

    /// The title's memory there is shown to the card from now on, for as long as the engine has the texture. `Ok(false)`: not now, because the card
    /// has memory of its own there yet.
    pub(crate) fn show(&self, space: &Space) -> Result<bool, String> {
        if self.stage.load(Acquire) == Self::SHOWN {
            // (The buffer keeps it open. When that goes, lists that write there now are still under way.)
            space.also(self.rows.address, self.rows.bytes);
            return Ok(true);
        }
        let shown = space.show(self.rows.address, self.rows.bytes, Wants::Buffer)?;
        if shown && self.stage.compare_exchange(Self::NOT_YET, Self::SHOWN, AcqRel, Acquire).is_err() {
            // (Another list was first, or it was given up meanwhile.)
            space.no_longer(self.rows.address, self.rows.bytes);
        }
        Ok(shown)
    }

    pub(crate) fn given_up(&self) -> bool {
        self.stage.load(Acquire) == Self::GIVEN_UP
    }

    /// The engine gave the texture up. Whether the memory was shown for it.
    fn give_up(&self) -> bool {
        self.stage.swap(Self::GIVEN_UP, AcqRel) == Self::SHOWN
    }
}

/// A texture of ours.
pub(crate) struct Tex {
    pub(crate) resource: ID3D12Resource,
    /// At home it is in `DIRECT_QUEUE_COMMON`, not in `COMMON`: a target or depth, where nothing runs but on the graphics queue
    /// ([`Textures::on_one_queue`]).
    pub(crate) near: bool,
    /// Told apart for good (an object's address is used again).
    pub(crate) id: u32,
    /// The title's description it was made from.
    pub(crate) title: Shape,
    /// The card's format, and those it may be viewed in besides.
    pub(crate) format: u32,
    pub(crate) casts: Vec<u32>,
    /// Its flags on the card.
    pub(crate) flags: u32,
    pub(crate) planes: u32,
    /// The card has no depth texture that shaders write: this one has [`Twins`] for that, as soon as they are wanted ([`Textures::to_be_written`]).
    pub(crate) twinned: bool,
    twins: Twinned,
    /// Memory of the card behind it, without its twins.
    pub(crate) bytes: u64,
    pub(crate) in_place: Option<InPlace>,
    /// How the title lays it out in its memory (`D3D12_TEXTURE_LAYOUT`, its own numbers and all).
    pub(crate) laid: u32,
    /// Calls up to this one were sent before its memory was there ([`super::fresh`]).
    pub(crate) since: u64,
    pub(super) used: stale::Used,
    /// When it was written last before the card looked through it ([`super::noughts`]), and one more (0: it never was).
    looked: AtomicU32,
    /// More than one object has it, or had ([`Textures::share`]).
    shared: AtomicBool,
    /// It goes, or sleeps, [`FRAMES`] from when this was said ([`Tex::still`]).
    going: AtomicBool,
    /// What a volume was filled with last ([`super::again`]).
    pub(super) again: again::Mark,
}

/// A depth texture of this format has so many planes: its depth, and what stencils are.
fn planes_of(format: u32) -> u32 {
    if matches!(format, 19 | 44) { 2 } else { 1 }
}

/// What shaders write in place of a depth texture: textures of the same texels, one for each plane, which lie at home as well. The copies there and
/// back are made where the engine says who comes next (`layouts.rs`), so nothing is in them but between those two.
pub(crate) struct Twins {
    pub(crate) of: [Option<ID3D12Resource>; 2],
    bytes: u64,
    /// As [`Tex::since`].
    pub(super) since: u64,
}

// SAFETY: D3D12 resources are free-threaded.
unsafe impl Send for Twins {}
// SAFETY: as above.
unsafe impl Sync for Twins {}

/// A texture's twins, while it has some.
#[derive(Default)]
struct Twinned {
    there: RwLock<Option<Arc<Twins>>>,
    /// Held by whoever makes them or lets them go, until every view shows what there is: the frame in which they were wanted last.
    wanted: Mutex<u32>,
    /// What they take, whether they are there or not.
    bytes: u64,
}

// SAFETY: D3D12 resources are free-threaded.
unsafe impl Send for Tex {}
// SAFETY: as above.
unsafe impl Sync for Tex {}

/// `LEONIDA_NATIVE_TWINS_WHEN_WRITTEN=0`: a depth texture shaders may write has its [`Twins`] from the beginning, and as long as it is there.
fn twins_when_written() -> bool {
    #[cfg(test)]
    if let Some(on) = tests::WHEN_WRITTEN.get() {
        return on;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_TWINS_WHEN_WRITTEN"))
}

/// How twins get their memory: as it is. Whatever is in one is copied there from the depth texture, or written all over, before anybody reads it
/// (`layouts.rs`), and who records waits while it is made. (Origin: NOTICE.md.) `LEONIDA_NATIVE_TWINS_NOT_ZEROED=0`: with noughts all over, as all others.
fn twins_memory() -> D3D12_HEAP_FLAGS {
    static HOW: OnceLock<D3D12_HEAP_FLAGS> = OnceLock::new();
    *HOW.get_or_init(|| if super::stays_on("LEONIDA_NATIVE_TWINS_NOT_ZEROED") { D3D12_HEAP_FLAG_CREATE_NOT_ZEROED } else { D3D12_HEAP_FLAG_NONE })
}

/// The plain numbers shaders write in place of plane `plane` of a depth texture made in the typeless `format`.
fn twin_format(format: u32, plane: u32) -> u32 {
    match (format, plane) {
        (53, _) => 56,
        (19, 1) => 62,
        _ => 41,
    }
}

impl Tex {
    /// One remembered from a frame before, for a list that is recorded now; `None` if it is gone, or going. One that goes is there for [`FRAMES`] more, for
    /// the lists that have it already: one begun with it now may reach the card after that.
    pub(super) fn still(of: &Weak<Tex>) -> Option<Arc<Tex>> {
        of.upgrade().filter(|t| !t.going.load(Relaxed))
    }

    /// Something is written into it or copied out of it from here on ([`stale`]).
    #[inline]
    pub(super) fn touch(&self) {
        if self.used.again() {
            self.counts_again();
        }
    }

    /// A volume that one of the engine's objects has alone, with one level: whoever fills it fills all of it ([`super::again`]).
    pub(super) fn one_volume(&self) -> bool {
        self.title.volume() && self.title.mips == 1 && !self.shared.load(Relaxed)
    }

    /// It counts as much as it should when the card has not enough for everybody.
    fn counts_again(&self) {
        if stale::goes_last(self.bytes, self.flags) { stale::count_most(&self.memory()) } else { stale::count(&self.memory(), false) }
    }

    /// All that has memory of its own.
    fn memory(&self) -> Vec<ID3D12Resource> {
        let twins = self.twins();
        std::iter::once(&self.resource).chain(twins.iter().flat_map(|t| t.of.iter().flatten())).cloned().collect()
    }

    /// What shaders write in its place, if that is there.
    pub(crate) fn twins(&self) -> Option<Arc<Twins>> {
        if self.twinned { self.twins.there.read().unwrap_or_else(|e| e.into_inner()).clone() } else { None }
    }

    /// Memory of the card behind it and its twins.
    pub(crate) fn all_bytes(&self) -> u64 {
        self.bytes + self.twins().map_or(0, |t| t.bytes)
    }

    pub(crate) fn depth(&self) -> bool {
        self.flags & DEPTH != 0
    }

    /// Shaders may write it.
    pub(crate) fn written(&self) -> bool {
        self.flags & UNORDERED != 0 || self.twinned
    }

    /// The texture a view for shaders is of, whose plane is `plane`. `None`: shaders are to write it, and what they write is not there yet.
    pub(crate) fn viewed(&self, unordered: bool, plane: u32) -> Option<ID3D12Resource> {
        if unordered && self.twinned { self.twins()?.of.get(plane as usize)?.clone() } else { Some(self.resource.clone()) }
    }

    /// [`Self::since`] of what [`Self::viewed`] says: the twins are made later than the texture itself.
    pub(crate) fn since_of(&self, unordered: bool) -> u64 {
        self.twins().filter(|_| unordered && self.twinned).map_or(self.since, |twins| twins.since)
    }

    /// Whether it is what the title's description asks for. (The number of levels may be given as "all".)
    pub(crate) fn fits(&self, shape: &Shape) -> bool {
        Shape { mips: shape.mips, ..self.title } == *shape
    }

    /// The format a view asks for, as the card can show it of this texture; `None`: it cannot.
    pub(super) fn view_format(&self, asked: u32, unordered: bool, plane: u32) -> Option<u32> {
        let mut f = pc_format(asked);
        if self.format == 39 && matches!(pc_format(self.title.format), 53 | 55) {
            f = super::depth16::viewed_as(f);
        }
        if unordered && self.twinned {
            // (Its depth format, or none: the plain numbers. 16-bit depth beside a stencil is 32-bit here, the same number.)
            let plain = twin_format(self.format, plane);
            let own = f == 0 || f == self.format || matches!(f, 20..=22 | 40 | 55) || (self.format, plane, f) == (19, 0, 56);
            let f = if own { plain } else { f };
            return (family(f) == family(plain)).then_some(f);
        }
        if self.depth() {
            // Each plane is read in the one colour format it has.
            return Some(match (self.format, plane) {
                (19, 1) => 22,
                (44, 1) => 47,
                (19, _) if f == 22 => 22,
                (44, _) if f == 47 => 47,
                (19, _) => 21,
                (44, _) => 46,
                (39, _) => 41,
                (53, _) => 56,
                _ => return None,
            });
        }
        if f == 0 {
            f = self.format;
        }
        if unordered && let Some(&(_, plain)) = SRGB.iter().find(|&&(s, _)| s == f) {
            f = plain;
        }
        if f == self.format && !typeless(f) || self.casts.contains(&f) {
            return Some(f);
        }
        // (The title has textures of 32-bit whole numbers of its own, and none of those shows as narrower ones.)
        if STAND_INS.iter().any(|&(of, by)| of == f && by == self.format && (by != 42 || pc_format(self.title.format) == of)) {
            return Some(self.format);
        }
        // A typeless texture shows as any of its family.
        (typeless(self.format) && family(f) == self.format && f != self.format).then_some(f)
    }

    /// Whether a view of this dimension can be of it (`D3D12_SRV_DIMENSION`; those for shaders' writes and for targets have the same numbers). One
    /// that cannot takes the card down.
    fn shows_as(&self, dimension: u32) -> bool {
        let t = &self.title;
        let flat = |samples: bool| t.dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D.0 as u32 && (t.samples > 1) == samples;
        match dimension {
            2 | 3 => t.dimension == D3D12_RESOURCE_DIMENSION_TEXTURE1D.0 as u32,
            4 | 5 => flat(false),
            6 | 7 => flat(true),
            8 => t.volume(),
            9 | 10 => flat(false) && t.depth >= 6 && t.width == u64::from(t.height),
            _ => false,
        }
    }

    /// The whole texture as a shader view's words, for a view with none of its own.
    fn whole(&self, unordered: bool) -> [u32; 10] {
        let array = self.title.slices() > 1;
        let kind = match (self.title.dimension, array, self.title.samples > 1) {
            (2, false, _) => 2,
            (2, true, _) => 3,
            (4, _, _) => 8,
            (_, false, false) => 4,
            (_, true, false) => 5,
            (_, false, true) => 6,
            (_, true, true) => 7,
        };
        let mut w = [0u32; 10];
        w[1] = kind;
        if unordered {
            match kind {
                8 => w[4] = u32::MAX,
                3 | 5 => w[4] = self.title.slices(),
                7 => w[3] = self.title.slices(),
                _ => {}
            }
        } else {
            w[2] = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
            match kind {
                7 => w[5] = self.title.slices(),
                6 => {}
                3 | 5 => (w[5], w[7]) = (u32::MAX, self.title.slices()),
                _ => w[5] = u32::MAX,
            }
        }
        w
    }

    /// A shader (`unordered`: unordered access) view's words as the card takes them, and the part of the texture they name.
    pub(crate) fn view(&self, words: Option<&[u32; 10]>, unordered: bool) -> Option<([u32; 10], Part)> {
        if unordered && !self.written() {
            return None;
        }
        let mut w = words.copied().unwrap_or_else(|| self.whole(unordered));
        if !self.shows_as(w[1]) {
            return None;
        }
        let depth = if self.title.volume() { self.title.depth } else { self.title.slices() };
        let mut part = decode::part(&w, unordered, self.title.mips, depth, self.title.volume())?;
        if part.plane >= self.planes {
            return None;
        }
        // (The plane follows the format: a stencil view that names plane 0 is of plane 1.)
        let bytes = matches!(pc_format(w[0]), 60..=62);
        if self.planes == 2 && bytes {
            part.plane = 1;
        }
        w[0] = self.view_format(w[0], unordered, part.plane)?;
        if !self.depth() {
            return Some((w, part));
        }
        if unordered {
            // (What shaders write has one plane.)
            match w[1] {
                4 => w[3] = 0,
                5 => w[5] = 0,
                _ => {}
            }
        } else if matches!(w[0], 22 | 47) {
            part.plane = 1;
            match w[1] {
                4 => w[6] = 1,
                5 => w[8] = 1,
                _ => {}
            }
            if bytes {
                // The card shows a stencil in green, a view of plain bytes has it in red.
                let of = |n: u32| [1, 4, 4, 5, 4, 5, 6, 7][(w[2] >> (3 * n) & 7) as usize] << (3 * n);
                w[2] = w[2] & !0xfff | of(0) | of(1) | of(2) | of(3);
            }
        }
        Some((w, part))
    }

    /// The words of a target view (`depth`: a depth view) and the part they name.
    pub(crate) fn target_view(&self, words: Option<&[u32; 6]>, depth: bool) -> Option<([u32; 6], Part)> {
        if self.flags & if depth { DEPTH } else { TARGET } == 0 {
            return None;
        }
        let slices = self.title.slices();
        let multi = self.title.samples > 1;
        let mut w = words.copied().unwrap_or_else(|| {
            let mut w = [0u32; 6];
            if depth {
                w[1] = match (slices > 1, multi) {
                    (false, false) => 3,
                    (true, false) => 4,
                    (false, true) => 5,
                    (true, true) => 6,
                };
                match w[1] {
                    4 => w[5] = slices,
                    6 => w[4] = slices,
                    _ => {}
                }
            } else {
                w[1] = match (self.title.volume(), slices > 1, multi) {
                    (true, _, _) => 8,
                    (_, false, false) => 4,
                    (_, true, false) => 5,
                    (_, false, true) => 6,
                    (_, true, true) => 7,
                };
                match w[1] {
                    5 | 8 => w[4] = if w[1] == 8 { u32::MAX } else { slices },
                    7 => w[3] = slices,
                    _ => {}
                }
            }
            w
        });
        // (The dimensions of depth views are one behind.)
        if !self.shows_as(w[1] + u32::from(depth)) {
            return None;
        }
        let part = |mip: u32, first: u32, count: u32| -> Option<Part> {
            let count = if count == u32::MAX { slices.checked_sub(first)? } else { count };
            (mip < self.title.mips.max(1) && count > 0 && first < slices && count <= slices - first)
                .then_some(Part { first_mip: mip, mips: 1, first_slice: first, slices: count, plane: 0 })
        };
        let part = if depth {
            // (Word 2: the flags.)
            match w[1] {
                1 | 3 => part(w[3], 0, 1),
                2 | 4 => part(w[3], w[4], w[5]),
                5 => part(0, 0, 1),
                6 => part(0, w[3], w[4]),
                _ => None,
            }
        } else {
            match w[1] {
                2 | 4 | 8 => part(w[2], 0, 1),
                3 | 5 => part(w[2], w[3], w[4]),
                6 => part(0, 0, 1),
                7 => part(0, w[2], w[3]),
                _ => None,
            }
        }?;
        w[0] = if depth {
            DEPTH_FORMATS.iter().find(|&&(_, typeless)| typeless == self.format).map(|&(typed, _)| typed).unwrap_or(self.format)
        } else {
            self.view_format(w[0], false, 0)?
        };
        Some((w, part))
    }
}

/// What the card says of formats, asked once.
struct Cards {
    /// Of [`STAND_INS`]: whether the other one is needed.
    stand_in: [bool; STAND_INS.len()],
    /// See [`Textures::on_one_queue`].
    one_queue: bool,
    device: ID3D12Device10,
}

/// A texture that was given up: in which frame, and whether it was to go before that has passed, but somebody had it.
struct Gone {
    frame: u64,
    held: bool,
    /// With its twins as it was given up.
    bytes: u64,
    tex: Arc<Tex>,
    /// It was let go because nothing was in it: the object it is still the texture of, and when it was written last.
    empty: Option<(usize, u32)>,
}

impl Gone {
    /// For the crash record: this goes now.
    fn goes(&self) {
        let t = &self.tex.title;
        super::crash::goes(self.bytes, || format!("texture {} of {}x{}x{} f{} flags {}, given up in frame {}", self.tex.id, t.width, t.height, t.depth, t.format, t.flags, self.frame));
    }
}

/// Takes the textures with these numbers out of every view when no list is begun that the card is not through with. An error: it did not come to
/// that, and nothing was done; so many lists were not sent, and so many the card had.
type Room = dyn Fn(&HashSet<u32>) -> Result<(), [usize; 2]> + Send + Sync;

/// A picture whose texels lie beside the card ([`super::asleep`]).
struct Asleep {
    tex: Arc<Tex>,
    /// When it was written last, and in which frame it was let go of.
    last: u32,
    since: u64,
    /// It is off the card.
    out: bool,
}

type StandsIn = dyn Fn(usize, Arc<Tex>) + Send + Sync;

/// See the module.
pub(crate) struct Textures {
    cards: Cards,
    by_object: RwLock<Map<usize, Arc<Tex>>>,
    /// Objects of textures the card writes, by the address of their memory: the last that was made there.
    targets: RwLock<Map<u64, usize>>,
    /// Objects of textures that are only copied into, by the address of their memory or their handle.
    copied: RwLock<Map<u64, usize>>,
    next: AtomicU32,
    /// Those with a place in the title's memory ([`Tex::in_place`]) that the frame's lists wrote so far.
    wrote: Mutex<Vec<Arc<Tex>>>,
    pub(crate) counts: Counts,
    /// The last few creations that failed, for the report.
    failed: Mutex<Vec<String>>,
    /// Released or made anew: lists in flight may still use them. The bytes of those that are not held, and with how many they do not wait for the
    /// frames.
    gone: Mutex<VecDeque<Gone>>,
    /// Those that sleep, by their objects. (Taken before `by_object`.)
    asleep: Mutex<Map<usize, Asleep>>,
    /// Twins that were let go, and in which frame.
    shed: Mutex<VecDeque<(u64, Arc<Twins>)>>,
    pub(super) waiting: AtomicU64,
    pub(super) enough: AtomicU64,
    room: OnceLock<Box<Room>>,
    /// The frame in which it did not come to that. (Held by whoever makes room.)
    in_vain: Mutex<Option<u64>>,
    frame: AtomicU64,
    /// Is told the objects of textures just made.
    born: OnceLock<Box<dyn Fn(usize) + Send + Sync>>,
    /// Is told the objects of depth textures whose twins came or went: every view shaders write one through is to look again.
    twins_changed: OnceLock<Box<dyn Fn(usize) + Send + Sync>>,
    /// Is told the objects of textures whose memory went because nothing was in it, with what stands for them ([`Textures::rests`]).
    resting: OnceLock<Box<StandsIn>>,
    /// Is told the objects that got another's texture ([`Textures::share`]).
    sharing: OnceLock<Box<dyn Fn(usize) + Send + Sync>>,
    /// Is told the bytes of the title's memory that were shown for a texture ([`InPlace::show`]) when it is given up.
    left: OnceLock<Box<dyn Fn(u64, u64) + Send + Sync>>,
    /// Those that were made before anybody wanted them.
    pub(super) ahead: super::targets_ahead::Ahead,
    pub(super) in_play: super::targets_in_play::InPlay,
    /// Small ones of kinds that come again.
    pub(super) spares: super::target_spares::Spares,
}

#[derive(Default)]
pub(crate) struct Counts {
    pub(crate) made: AtomicU64,
    pub(crate) again: AtomicU64,
    pub(crate) failed: AtomicU64,
    pub(crate) released: AtomicU64,
    /// Twins made, and those of them that were let go again ([`Textures::twins_rest`]).
    pub(crate) twins: AtomicU64,
    pub(crate) twins_gone: AtomicU64,
    /// Textures whose memory went because nothing was in it, their bytes, and those of them that were written while they went.
    pub(crate) rests: AtomicU64,
    pub(crate) rest_bytes: AtomicU64,
    pub(crate) woken: AtomicU64,
    /// Pictures that were put to sleep, their bytes, and those of them that woke again.
    pub(crate) sleeps: AtomicU64,
    pub(crate) sleep_bytes: AtomicU64,
    pub(crate) awake: AtomicU64,
    /// Objects that got another's texture, and the bytes of what they had.
    pub(crate) shares: AtomicU64,
    pub(crate) share_bytes: AtomicU64,
    /// Textures of the files' kind the game copied into.
    pub(crate) taken_over: AtomicU64,
    pub(crate) bytes: AtomicU64,
    /// Textures the title's processor reads in place; copies of rows for it, and their bytes.
    pub(crate) in_place: AtomicU64,
    pub(crate) rows: AtomicU64,
    pub(crate) row_bytes: AtomicU64,
    /// Copies put off to the next frame's end, because the card had memory of its own there.
    pub(crate) rows_later: AtomicU64,
    /// Bytes given up so far.
    given_up: AtomicU64,
    /// Bytes made and given up until the frame before.
    before: [AtomicU64; 2],
}

impl Textures {
    pub(crate) fn new(device: &ID3D12Device) -> Result<Textures, String> {
        let stand_in = STAND_INS.map(|(f, _)| super::formats::refused(device, DXGI_FORMAT(f as i32)));
        Ok(Textures {
            cards: Cards { stand_in, one_queue: false, device: device.cast().map_err(err("the device is no ID3D12Device10"))? },
            by_object: RwLock::default(),
            targets: RwLock::default(),
            copied: RwLock::default(),
            next: AtomicU32::new(1),
            wrote: Mutex::default(),
            counts: Counts::default(),
            failed: Mutex::new(Vec::new()),
            gone: Mutex::new(VecDeque::new()),
            asleep: Mutex::default(),
            shed: Mutex::default(),
            waiting: AtomicU64::new(0),
            enough: AtomicU64::new(WAITING),
            room: OnceLock::new(),
            in_vain: Mutex::default(),
            frame: AtomicU64::new(0),
            born: OnceLock::new(),
            twins_changed: OnceLock::new(),
            resting: OnceLock::new(),
            sharing: OnceLock::new(),
            left: OnceLock::new(),
            ahead: Default::default(),
            in_play: Default::default(),
            spares: Default::default(),
        })
    }

    /// `one`: everything that uses these textures runs on the graphics queue. Targets and depth then rest in its own layout ([`Tex::near`]). AMD's cards
    /// keep both packed, and unpack the whole of one on its way to `COMMON`. (origin: NOTICE.md; `barriers_cost.rs` measures it)
    pub(crate) fn on_one_queue(mut self, one: bool) -> Textures {
        self.cards.one_queue = one;
        self
    }

    /// Who is told the object of each texture that is made, on the thread that needed it. (Once.)
    pub(crate) fn on_birth(&self, tell: Box<dyn Fn(usize) + Send + Sync>) {
        let _ = self.born.set(tell);
    }

    /// Who is told the object of a depth texture whose twins came or went, on the thread that saw to it. (Once.)
    pub(crate) fn on_twins(&self, tell: Box<dyn Fn(usize) + Send + Sync>) {
        let _ = self.twins_changed.set(tell);
    }

    /// Who is told of a texture whose memory went because nothing was in it. (Once.)
    pub(crate) fn on_rest(&self, tell: Box<StandsIn>) {
        let _ = self.resting.set(tell);
    }

    /// Who is told the object that got another's texture. (Once.)
    pub(crate) fn on_sharing(&self, tell: Box<dyn Fn(usize) + Send + Sync>) {
        let _ = self.sharing.set(tell);
    }

    /// Who is told of memory that was shown for a texture and needs to be no longer. (Once.)
    pub(crate) fn on_leaving(&self, tell: Box<dyn Fn(u64, u64) + Send + Sync>) {
        let _ = self.left.set(tell);
    }

    /// Who makes room before many are made ([`Self::make_room`]). (Once.)
    pub(crate) fn on_want_of_room(&self, make: Box<Room>) {
        let _ = self.room.set(make);
    }

    /// The card's description of a title texture: format, castable formats, flags. (`rows`: the title's processor reads it in place, texels as they
    /// are; what stands in for narrow ones is wider.)
    fn plan(&self, t: &Shape, rows: bool) -> (u32, Vec<u32>, u32) {
        let mut flags = t.flags;
        let mut format = pc_format(t.format);
        if flags & DEPTH != 0 {
            // A PC depth texture is never written by shaders.
            flags &= !UNORDERED;
            if let Some(&(_, typeless)) = DEPTH_FORMATS.iter().find(|&&(typed, _)| typed == format) {
                format = typeless;
            }
            return (super::depth16::made_in(format), Vec::new(), flags);
        }
        if flags & (TARGET | UNORDERED) != 0
            && let Some(i) = STAND_INS.iter().position(|&(f, _)| f == format)
            && self.cards.stand_in[i]
            && !(rows && STAND_INS[i].1 == 42)
        {
            format = STAND_INS[i].1;
        }
        // (An sRGB texture shaders write is made in its plain twin: the views say which is meant.)
        if flags & UNORDERED != 0 && let Some(&(_, plain)) = SRGB.iter().find(|&&(s, _)| s == format) {
            format = plain;
        }
        let mut casts: Vec<u32> = if typeless(format) { Vec::new() } else { members(format).filter(|&m| m != format).collect() };
        if flags & UNORDERED != 0 {
            casts.extend(CASTS.iter().filter(|c| c.0 == format).map(|c| c.1));
        }
        (format, casts, flags)
    }

    /// The card's own description of a texture of ours.
    fn describe(title: &Shape, format: u32, flags: u32) -> D3D12_RESOURCE_DESC1 {
        D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION(title.dimension as i32),
            Width: title.width,
            Height: title.height,
            DepthOrArraySize: title.depth.max(1) as u16,
            MipLevels: title.mips as u16,
            Format: DXGI_FORMAT(format as i32),
            SampleDesc: DXGI_SAMPLE_DESC { Count: title.samples, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAGS(flags as i32),
            ..Default::default()
        }
    }

    /// Whether a texture of ours made with these flags is one of those. (The twins of depth are not, which are neither.)
    fn near(&self, flags: u32) -> bool {
        self.cards.one_queue && flags & (TARGET | DEPTH) != 0
    }

    /// Memory of the card's for a texture, and the texture in it, at home. `memory`: whether Windows is to write noughts all over it first.
    fn create(&self, title: &Shape, format: u32, flags: u32, casts: &[u32], memory: D3D12_HEAP_FLAGS) -> windows::core::Result<Option<ID3D12Resource>> {
        let list: Vec<DXGI_FORMAT> = casts.iter().map(|&f| DXGI_FORMAT(f as i32)).collect();
        let at_home = if self.near(flags) { D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON } else { D3D12_BARRIER_LAYOUT_COMMON };
        #[cfg(test)]
        tests::MADE_IN.with_borrow_mut(|all| all.push(at_home));
        let mut r: Option<ID3D12Resource> = None;
        let _call = asked::begins(asked::What::Texture, "what the engine draws into", self.takes(title, format, flags));
        // SAFETY: a plain creation; the descriptions and the list live for the call.
        unsafe {
            self.cards.device.CreateCommittedResource3(
                &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                memory,
                &Self::describe(title, format, flags),
                at_home,
                None,
                None,
                if list.is_empty() { None } else { Some(&list) },
                &mut r,
            )?;
        }
        Ok(r.inspect(|made| super::ours::texture(super::ours::Kind::Drawn, made)))
    }

    /// What a texture of this description takes on the card.
    pub(super) fn would_take(&self, shape: &Shape) -> u64 {
        let (format, _, flags) = self.plan(shape, false);
        self.takes(shape, format, flags)
    }

    /// What such a texture takes on the card.
    fn takes(&self, title: &Shape, format: u32, flags: u32) -> u64 {
        // SAFETY: a plain question; the description lives for the call.
        unsafe { self.cards.device.GetResourceAllocationInfo2(0, 1, &Self::describe(title, format, flags), None) }.SizeInBytes
    }

    /// The twins of a depth texture with `title`'s description, made now.
    pub(super) fn twins_ahead(&self, title: &Shape) -> Result<Twins, String> {
        let format = self.plan(title, false).0;
        let mut of = [None, None];
        for (plane, twin) in of.iter_mut().enumerate().take(planes_of(format) as usize) {
            let made = self.create(title, family(twin_format(format, plane as u32)), UNORDERED, &[], twins_memory());
            *twin = Some(made.map_err(|e| format!("{title:?}, the one shaders write: {e}"))?.ok_or("nothing came back")?);
        }
        Ok(Twins { of, bytes: self.twins_would_take(title), since: super::fresh::now() })
    }

    /// What they take on the card.
    pub(super) fn twins_would_take(&self, title: &Shape) -> u64 {
        let format = self.plan(title, false).0;
        (0..planes_of(format)).map(|plane| self.takes(title, family(twin_format(format, plane)), UNORDERED)).sum()
    }

    /// The twins of depth texture `t`: from those there are, else made now.
    fn make_twins(&self, t: &Tex) -> Result<Arc<Twins>, String> {
        let twins = self.in_play.take_twins(self, &t.title, std::time::Instant::now()).map_or_else(|| self.twins_ahead(&t.title), Ok)?;
        if super::crash::watched() {
            let name = HSTRING::from(format!("what shaders write of picture {}, {}x{}x{} format {}", t.id, t.title.width, t.title.height, t.title.depth, t.format));
            for r in twins.of.iter().flatten() {
                // SAFETY: a texture just made; the name is copied.
                let _ = unsafe { r.SetName(&name) };
            }
        }
        self.counts.twins.fetch_add(1, Relaxed);
        self.counts.bytes.fetch_add(t.twins.bytes, Relaxed);
        Ok(Arc::new(twins))
    }

    /// Shaders write the object's texture from here on, as the engine says, or through a view that is just being made. A depth texture has its twins when
    /// this returns, and every view shaders write it through leads there. (Most that shaders may write they never do.)
    pub(crate) fn to_be_written(&self, object: usize, t: &Tex) {
        if !t.twinned {
            return;
        }
        // (Whoever comes while another makes them waits until the views show them, too.)
        let mut wanted = t.twins.wanted.lock().unwrap_or_else(|e| e.into_inner());
        *wanted = stale::now();
        if t.twins().is_some() {
            return;
        }
        match self.make_twins(t) {
            Ok(twins) => {
                *t.twins.there.write().unwrap_or_else(|e| e.into_inner()) = Some(twins);
                if stale::goes_last(t.bytes, t.flags) {
                    stale::count_most(&t.memory());
                }
                if let Some(tell) = self.twins_changed.get() {
                    tell(object);
                }
            }
            Err(why) => self.not_made(why),
        }
    }

    /// Twins no shader wrote for [`stale::OLD_PICTURE`] frames go, on a card with little memory: nothing is in them, and they are made again when they are
    /// wanted.
    fn twins_rest(&self, now: u32) {
        for (object, t) in self.all().iter().filter(|(_, t)| t.twinned) {
            // (Somebody wants them just now.)
            let Ok(wanted) = t.twins.wanted.try_lock() else { continue };
            if now.saturating_sub(*wanted) < stale::OLD_PICTURE {
                continue;
            }
            let Some(twins) = t.twins.there.write().unwrap_or_else(|e| e.into_inner()).take() else { continue };
            if let Some(tell) = self.twins_changed.get() {
                tell(*object);
            }
            self.counts.twins_gone.fetch_add(1, Relaxed);
            self.counts.given_up.fetch_add(twins.bytes, Relaxed);
            self.shed.lock().unwrap_or_else(|e| e.into_inner()).push_back((self.frame.load(Relaxed), twins));
        }
    }

    /// The largest texture nobody wrote for [`stale::OLD_PICTURE`] frames that nobody has looked through since, with its object and when it was written last: while the
    /// world is drawn. Not one the title's processor reads, one that began as a file's, a small one, or depth with a
    /// stencil: of that the card makes no texture without memory.
    pub(super) fn forgotten(&self, now: u32) -> Option<(usize, Arc<Tex>, u32)> {
        let all = self.by_object.read().unwrap_or_else(|e| e.into_inner());
        if !stale::drawing(all.values().map(|t| ([t.title.width, t.title.height.into()], t.used.last())), now) {
            return None;
        }
        let fits = |t: &Tex| {
            let s = &t.title;
            let (flat, last) = (s.dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D.0 as u32 && s.samples == 1, t.used.last());
            t.bytes >= RESTS && !t.shared.load(Relaxed) && flat && t.planes == 1 && s.drawn() && t.in_place.is_none() && now.saturating_sub(last) >= stale::OLD_PICTURE && t.looked.load(Relaxed) != last.wrapping_add(1)
        };
        let (object, t) = all.iter().filter(|(_, t)| fits(t)).max_by_key(|(_, t)| t.bytes)?;
        let last = t.used.last();
        t.looked.store(last.wrapping_add(1), Relaxed);
        Some((*object, t.clone(), last))
    }

    /// A texture that looks like `t` to whoever reads it, and has no memory: the card reads noughts where there is none.
    pub(super) fn stand_in(&self, t: &Tex) -> Result<Tex, String> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION(t.title.dimension as i32),
            Alignment: 0,
            Width: t.title.width,
            Height: t.title.height,
            DepthOrArraySize: t.title.depth.max(1) as u16,
            MipLevels: t.title.mips as u16,
            Format: DXGI_FORMAT(t.format as i32),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE,
            Flags: D3D12_RESOURCE_FLAG_NONE,
        };
        let list: Vec<DXGI_FORMAT> = t.casts.iter().map(|&f| DXGI_FORMAT(f as i32)).collect();
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation; the description and the list live for the call. (None of its tiles leads anywhere, and nobody ever changes that.)
        unsafe {
            let casts = if list.is_empty() { None } else { Some(list.as_slice()) };
            self.cards.device.CreateReservedResource2(&desc, D3D12_BARRIER_LAYOUT_COMMON, None, None, casts, &mut made)
        }
        .map_err(|e| format!("{:?} without memory: {e}", t.title))?;
        Ok(self.stands_for(t, made.ok_or("nothing came back")?))
    }

    /// What is shown in the place of `t`.
    fn stands_for(&self, t: &Tex, resource: ID3D12Resource) -> Tex {
        Tex {
            resource,
            // (Made in `COMMON`, and no target on the card, whatever its flags say here.)
            near: false,
            id: self.next.fetch_add(1, Relaxed),
            title: t.title,
            format: t.format,
            casts: t.casts.clone(),
            // (As a depth texture's are its views, for it is read in the formats of one.)
            flags: t.flags & DEPTH,
            planes: t.planes,
            twinned: false,
            twins: Twinned::default(),
            bytes: 0,
            in_place: None,
            laid: t.laid,
            since: super::fresh::now(),
            used: stale::Used::now(),
            looked: AtomicU32::new(0),
            shared: AtomicBool::new(false),
            going: AtomicBool::new(false),
            again: Default::default(),
        }
    }

    /// The largest picture that is over with ([`stale::over_with`]), with its object and when it was written last, while the world is drawn.
    pub(super) fn over_with(&self, now: u32) -> Option<(usize, Arc<Tex>, u32)> {
        let all = self.all();
        if !stale::drawing(all.iter().map(|(_, t)| ([t.title.width, t.title.height.into()], t.used.last())), now) {
            return None;
        }
        let fits = |t: &Tex| {
            let flat = t.title.dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D.0 as u32 && t.title.samples == 1 && t.twins().is_none();
            flat && t.bytes >= RESTS && t.title.drawn() && t.in_place.is_none() && !t.shared.load(Relaxed)
        };
        let over = stale::over_with(&lies(&all), now);
        all.into_iter().zip(over).filter(|((_, t), over)| *over && fits(t)).map(|((object, t), _)| (object, t)).max_by_key(|(_, t)| t.bytes).map(|(object, t)| {
            let last = t.used.last();
            (object, t, last)
        })
    }

    /// A texture for the texels of `t`, in ordinary memory: whoever reads it finds them there.
    pub(super) fn stand_beside(&self, t: &Tex) -> Result<Tex, String> {
        if !super::limit::ordinary_has_for_asleep(t.bytes) {
            return Err("the PC has no memory to spare".into());
        }
        let list: Vec<DXGI_FORMAT> = t.casts.iter().map(|&f| DXGI_FORMAT(f as i32)).collect();
        let mut made: Option<ID3D12Resource> = None;
        let _call = asked::begins(asked::What::Texture, "an old picture, beside the card", t.bytes);
        // SAFETY: a plain creation; the descriptions and the list live for the call.
        unsafe {
            let casts = if list.is_empty() { None } else { Some(list.as_slice()) };
            let desc = Self::describe(&t.title, t.format, 0);
            self.cards.device.CreateCommittedResource3(&super::limit::ordinary(), D3D12_HEAP_FLAG_NONE, &desc, D3D12_BARRIER_LAYOUT_COMMON, None, None, casts, &mut made)
        }
        .map_err(|e| format!("{:?} beside the card: {e}", t.title))?;
        let made = made.ok_or("nothing came back")?;
        super::ours::counted(super::ours::Kind::Asleep, &made, t.bytes);
        Ok(self.stands_for(t, made))
    }

    /// The texels of the object's picture, which was written in frame `last` for the last time, are in `beside`: whoever reads it reads that from here on, and
    /// the card is rid of it once no list has it any more.
    pub(super) fn sleeps(&self, object: usize, t: &Arc<Tex>, last: u32, beside: Arc<Tex>) {
        {
            let mut asleep = self.asleep.lock().unwrap_or_else(|e| e.into_inner());
            let mut all = self.by_object.write().unwrap_or_else(|e| e.into_inner());
            if t.used.last() != last || t.shared.load(Relaxed) || all.get(&object).is_none_or(|its| its.id != t.id) {
                return;
            }
            all.remove(&object);
            t.going.store(true, Relaxed);
            asleep.insert(object, Asleep { tex: t.clone(), last, since: self.frame.load(Relaxed), out: false });
        }
        self.counts.sleeps.fetch_add(1, Relaxed);
        self.counts.sleep_bytes.fetch_add(t.bytes, Relaxed);
        self.counts.given_up.fetch_add(t.bytes, Relaxed);
        if let Some(tell) = self.resting.get() {
            tell(object, beside);
        }
    }

    /// The object's picture is its own again, on the card and with all that was in it, if one sleeps and `fits`. (Views are told by the caller.)
    fn awake(&self, object: usize, fits: impl Fn(&Tex) -> bool) -> Option<Arc<Tex>> {
        let mut asleep = self.asleep.lock().unwrap_or_else(|e| e.into_inner());
        let Some(its) = asleep.get(&object) else {
            // (Somebody else may have woken it just now.)
            return self.get(object).filter(|t| fits(t));
        };
        let on_card = |t: &Tex| -> windows::core::Result<()> {
            let these = [Some(t.resource.cast::<ID3D12Pageable>()?)];
            let _call = asked::begins(asked::What::Resident, "an old picture", t.bytes);
            // SAFETY: a live texture; it is there when this returns.
            unsafe { self.cards.device.MakeResident(&these) }
        };
        if !fits(&its.tex) || its.out && on_card(&its.tex).inspect_err(|e| self.not_made(format!("an old picture does not come back: {e}"))).is_err() {
            asleep.remove(&object);
            return None;
        }
        if its.out {
            super::ours::texture(super::ours::Kind::Drawn, &its.tex.resource);
        }
        let t = asleep.remove(&object)?.tex;
        t.going.store(false, Relaxed);
        self.by_object.write().unwrap_or_else(|e| e.into_inner()).insert(object, t.clone());
        self.counts.awake.fetch_add(1, Relaxed);
        self.counts.bytes.fetch_add(t.bytes, Relaxed);
        Some(t)
    }

    /// Those no list has any more are taken off the card. Whoever had one in hand as it went may have written it since: then it is the object's again.
    fn off_the_card(&self, now: u64) {
        let mut written = Vec::new();
        let mut these: Vec<Option<ID3D12Pageable>> = Vec::new();
        {
            let mut asleep = self.asleep.lock().unwrap_or_else(|e| e.into_inner());
            let mut bytes = 0;
            for (&object, a) in asleep.iter_mut().filter(|(_, a)| !a.out && a.since + FRAMES <= now) {
                if a.tex.used.last() != a.last {
                    written.push(object);
                } else if let Ok(it) = a.tex.resource.cast() {
                    a.out = true;
                    bytes += a.tex.bytes;
                    these.push(Some(it));
                }
            }
            if !these.is_empty() {
                let call = asked::begins(asked::What::Evicted, "old pictures", bytes);
                // SAFETY: live textures that no list or view has any more; who wants one asks for it first ([`Self::awake`]), behind this lock.
                let gone = unsafe { self.cards.device.Evict(&these) };
                drop(call);
                these.iter().flatten().filter(|_| gone.is_ok()).for_each(super::ours::away);
            }
            super::limit::set_asleep(asleep.values().map(|a| a.tex.bytes).sum());
        }
        for object in written {
            if self.awake(object, |_| true).is_some()
                && let Some(tell) = self.born.get()
            {
                tell(object);
            }
        }
    }

    /// The card found nothing but noughts in the object's texture, which was written in frame `last` for the last time. Its memory goes: whoever reads it reads
    /// noughts from here on, and whoever writes it makes a new one, in which there are noughts too.
    pub(super) fn rests(&self, object: usize, t: &Arc<Tex>, last: u32) {
        let stand_in = match self.stand_in(t) {
            Ok(s) => Arc::new(s),
            Err(why) => return tracing::info!("PC renderer: a texture with nothing in it stays: {why}"),
        };
        {
            let mut all = self.by_object.write().unwrap_or_else(|e| e.into_inner());
            if t.used.last() != last || all.get(&object).is_none_or(|its| its.id != t.id) {
                return;
            }
            all.remove(&object);
        }
        self.counts.rests.fetch_add(1, Relaxed);
        self.counts.rest_bytes.fetch_add(t.all_bytes(), Relaxed);
        self.retire_as(t.clone(), Some((object, last)));
        if let Some(tell) = self.resting.get() {
            tell(object, stand_in);
        }
    }

    /// Of textures that went because nothing was in them: whoever had one in hand at that moment may have written it since. Then it is the object's again.
    fn wake(&self, done: &[Gone]) {
        for g in done {
            let Some((object, _)) = g.empty.filter(|&(_, last)| g.tex.used.last() != last) else { continue };
            // (The engine may have given the object up since.)
            if !matches!(resources::what(object), Some(What::Texture { desc, .. }) if g.tex.fits(&Shape::of(&desc))) {
                continue;
            }
            {
                let mut all = self.by_object.write().unwrap_or_else(|e| e.into_inner());
                if all.contains_key(&object) {
                    continue;
                }
                g.tex.going.store(false, Relaxed);
                all.insert(object, g.tex.clone());
            }
            self.counts.woken.fetch_add(1, Relaxed);
            self.counts.bytes.fetch_add(g.bytes, Relaxed);
            if let Some(tell) = self.born.get() {
                tell(object);
            }
        }
    }

    /// Makes a texture for a description.
    pub(crate) fn make(&self, title: Shape, rows: bool) -> Result<Tex, String> {
        let (format, mut casts, flags) = self.plan(&title, rows);
        let mut used = format;
        let mut made = self.create(&title, format, flags, &casts, D3D12_HEAP_FLAG_NONE);
        if !matches!(made, Ok(Some(_))) && !casts.is_empty() {
            // Typeless shows as all of its family; only what other families read is lost.
            casts.clear();
            used = family(format);
            made = self.create(&title, used, flags, &[], D3D12_HEAP_FLAG_NONE);
        }
        let resource = match made {
            Ok(Some(r)) => r,
            Ok(None) => return Err(format!("{title:?}: nothing came back")),
            Err(e) => return Err(format!("{title:?} as format {used}: {e}")),
        };
        let bytes = self.takes(&title, used, flags);
        let planes = planes_of(used);
        // (24-bit depth is copied to and from nothing else; the console has none.)
        let twinned = title.flags & (DEPTH | UNORDERED) == DEPTH | UNORDERED && matches!(used, 19 | 39 | 53) && title.samples == 1;
        let of_twins = if twinned { (0..planes).map(|plane| self.takes(&title, family(twin_format(used, plane)), UNORDERED)).sum() } else { 0 };
        // (All levels: the title may leave their number to the API.)
        // SAFETY: a plain query of a live texture's description.
        let mips = unsafe { resource.GetDesc() }.MipLevels.into();
        self.counts.bytes.fetch_add(bytes, Relaxed);
        let id = self.next.fetch_add(1, Relaxed);
        super::listing::made(id, title.width, title.height, format);
        if super::crash::watched() {
            let name = HSTRING::from(format!("picture {id}, {}x{}x{} format {format}", title.width, title.height, title.depth));
            // SAFETY: a texture just made; the name is copied.
            let _ = unsafe { resource.SetName(&name) };
        }
        let twins = Twinned { bytes: of_twins, ..Default::default() };
        let tex =
            Tex { resource, near: self.near(flags), id, title: Shape { mips, ..title }, format: used, casts, flags, planes, twinned, twins, bytes, in_place: None, laid: 0, since: super::fresh::now(), used: stale::Used::now(), looked: AtomicU32::new(0), shared: AtomicBool::new(false), going: AtomicBool::new(false), again: Default::default() };
        if twinned && !twins_when_written() {
            let twins = self.make_twins(&tex)?;
            *tex.twins.there.write().unwrap_or_else(|e| e.into_inner()) = Some(twins);
        }
        // (Before anything is in it; as Windows ranks it by itself otherwise.)
        if stale::goes_last(tex.bytes, tex.flags) {
            stale::count_most(&tex.memory());
        }
        Ok(tex)
    }

    /// Whether the title's processor reads the texture in place, and where: the title lays those out in plain rows (which begin on 256 bytes, as a
    /// copy's into a buffer do), and nothing else that the card writes.
    fn in_place(&self, t: &Tex, object: usize, words: &[u32; 14]) -> Option<InPlace> {
        let simple = t.title.mips == 1 && t.title.depth <= 1 && t.title.samples == 1 && !t.depth() && family(t.format) == family(pc_format(t.title.format));
        if !PLAIN.contains(&words[11]) || !simple {
            return None;
        }
        let Some(What::Texture { address, .. }) = resources::what(object) else { return None };
        if address == 0 || super::files::is_handle(address) || super::files::word(address).is_none() {
            return None;
        }
        let (mut at, mut rows) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0);
        // SAFETY: plain questions about a live texture.
        unsafe { self.cards.device.GetCopyableFootprints(&t.resource.GetDesc(), 0, 1, 0, Some(&mut at), Some(&mut rows), None, None) };
        let bytes = u64::from(at.Footprint.RowPitch) * u64::from(rows);
        let rows = Rows { address, bytes, footprint: at.Footprint };
        Some(InPlace { rows, object, stage: AtomicU8::new(InPlace::NOT_YET), waited: AtomicU8::new(0) })
    }

    /// The texture of the title's object at `object`, if something was done with it already. (One of another object that had the address
    /// before goes.)
    pub(crate) fn fitting(&self, object: usize, words: &[u32; 14]) -> Option<Arc<Tex>> {
        let t = self.get(object)?;
        if t.fits(&Shape::of(words)) {
            return Some(t);
        }
        self.counts.again.fetch_add(1, Relaxed);
        self.released(object, t.id);
        None
    }

    /// The same for whoever draws, computes or copies into it: made now if it is not there.
    ///
    /// It is made outside the lock: that takes 0.05 to 0.5 ms, and every draw of every other list looks textures up meanwhile. When two lists want
    /// the same one at the same time, the one that is there first stays.
    pub(crate) fn of(&self, object: usize, words: &[u32; 14]) -> Option<Arc<Tex>> {
        let shape = Shape::of(words);
        let there = |all: &Map<usize, Arc<Tex>>| all.get(&object).filter(|t| t.fits(&shape)).cloned();
        let known = there(&self.by_object.read().unwrap_or_else(|e| e.into_inner()));
        if known.is_some() {
            return known;
        }
        if let Some(t) = self.awake(object, |t| t.fits(&shape)) {
            if let Some(tell) = self.born.get() {
                tell(object);
            }
            return Some(t);
        }
        let rows = PLAIN.contains(&words[11]);
        let now = std::time::Instant::now();
        let ahead = if rows { None } else { self.ahead.take(&shape).or_else(|| self.spares.take(&shape)).or_else(|| self.in_play.take(self, &shape, now)) };
        match ahead.map_or_else(|| self.make(shape, rows), Ok) {
            Ok(mut t) => {
                if !rows {
                    self.spares.ask(&shape, t.bytes);
                }
                (t.laid, t.in_place) = (words[11], self.in_place(&t, object, words));
                let t = Arc::new(t);
                #[cfg(test)]
                tests::MEANWHILE.take().into_iter().for_each(|f| f());
                let before = {
                    let mut all = self.by_object.write().unwrap_or_else(|e| e.into_inner());
                    if let Some(first) = there(&all) {
                        // (Nobody has seen this one.)
                        self.counts.given_up.fetch_add(t.all_bytes(), Relaxed);
                        return Some(first);
                    }
                    // (What another object still has does not go.)
                    all.insert(object, t.clone()).filter(|t| !Self::is_anothers(&all, t))
                };
                self.counts.made.fetch_add(1, Relaxed);
                self.counts.in_place.fetch_add(t.in_place.is_some().into(), Relaxed);
                if let Some(before) = before {
                    self.counts.again.fetch_add(1, Relaxed);
                    self.retire(before);
                }
                if let Some(tell) = self.born.get() {
                    tell(object);
                }
                Some(t)
            }
            Err(why) => {
                self.not_made(why);
                None
            }
        }
    }

    fn not_made(&self, why: String) {
        self.counts.failed.fetch_add(1, Relaxed);
        let mut f = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        if f.len() < 16 && !f.contains(&why) {
            tracing::warn!(why, "PC renderer: a texture could not be made");
            f.push(why);
        }
    }

    /// The engine made an object for a texture the card writes, whose memory begins at `address`.
    pub(crate) fn made_at(&self, address: u64, object: usize) {
        if address != 0 {
            self.targets.write().unwrap_or_else(|e| e.into_inner()).insert(address, object);
        }
    }
    /// The last one it made there, for a view that names it by the address.
    pub(crate) fn target_at(&self, address: u64) -> Option<usize> {
        self.targets.read().unwrap_or_else(|e| e.into_inner()).get(&address).copied()
    }

    /// The engine gave up an object, whose memory is at `address`: its texture goes when the last list and view that hold it are done, and no view
    /// finds it by the address.
    pub(crate) fn let_go(&self, object: usize, address: u64) {
        for book in [&self.targets, &self.copied] {
            // (Most stand in neither.)
            let its = |all: &Map<u64, usize>| all.get(&address) == Some(&object);
            if its(&book.read().unwrap_or_else(|e| e.into_inner())) {
                let mut all = book.write().unwrap_or_else(|e| e.into_inner());
                if its(&all) {
                    all.remove(&address);
                }
            }
        }
        if let Some(id) = self.get(object).map(|t| t.id) {
            self.released(object, id);
        }
        // (One that sleeps goes at once if the card is rid of it, and as others do if not.)
        let slept = self.asleep.lock().unwrap_or_else(|e| e.into_inner()).remove(&object);
        if let Some(a) = slept.filter(|a| !a.out) {
            self.counts.bytes.fetch_add(a.tex.bytes, Relaxed);
            self.retire(a.tex);
        }
    }

    /// Texture `id` is an object's no longer: it goes as said above. (The object may have another by now.)
    fn released(&self, object: usize, id: u32) {
        let mut all = self.by_object.write().unwrap_or_else(|e| e.into_inner());
        if all.get(&object).is_some_and(|t| t.id == id)
            && let Some(t) = all.remove(&object)
        {
            let another = Self::is_anothers(&all, &t);
            drop(all);
            self.counts.released.fetch_add(1, Relaxed);
            if !another {
                self.retire(t);
            }
        }
    }

    /// Whether an object among these has this texture.
    fn is_anothers(all: &Map<usize, Arc<Tex>>, t: &Arc<Tex>) -> bool {
        t.shared.load(Relaxed) && all.values().any(|o| Arc::ptr_eq(o, t))
    }

    /// The window shows `now`, and showed `before` the frame before. The engine draws into two in turn, for the console's display reads one while the next frame is
    /// drawn into the other. Here nobody reads either after its present: the card has copied it, or drawn it into the window's buffer, before it comes to what the
    /// next frame draws. So one texture is both objects', where they are alike, and the other's memory goes. `false`: they are not, or it is so already.
    pub(crate) fn share(&self, before: usize, now: usize) -> bool {
        let plain = |t: &Tex| !t.twinned && !t.depth() && t.in_place.is_none();
        let alike = |a: &Tex, b: &Tex| (a.title, a.format, a.flags, a.laid) == (b.title, b.format, b.flags, b.laid) && a.casts == b.casts;
        let [had, has] = [before, now].map(|o| self.get(o));
        let (Some(had), Some(has)) = (had, has) else { return false };
        if had.id == has.id || !plain(&had) || !plain(&has) || !alike(&had, &has) {
            return false;
        }
        let goes = {
            let mut all = self.by_object.write().unwrap_or_else(|e| e.into_inner());
            if [(before, &had), (now, &has)].iter().any(|(o, t)| all.get(o).is_none_or(|its| its.id != t.id)) {
                return false;
            }
            has.shared.store(true, Relaxed);
            all.insert(before, has);
            !Self::is_anothers(&all, &had)
        };
        self.counts.shares.fetch_add(1, Relaxed);
        if goes {
            self.counts.share_bytes.fetch_add(had.all_bytes(), Relaxed);
            self.retire(had);
        }
        if let Some(tell) = self.sharing.get() {
            tell(before);
        }
        true
    }

    /// Each texture there is, once.
    fn each(&self) -> Vec<Arc<Tex>> {
        let mut seen = HashSet::new();
        self.by_object.read().unwrap_or_else(|e| e.into_inner()).values().filter(|t| !t.shared.load(Relaxed) || seen.insert(t.id)).cloned().collect()
    }

    /// A list wrote these, which the title's processor reads in place.
    pub(crate) fn wrote(&self, these: Vec<Arc<Tex>>) {
        if !these.is_empty() {
            let mut all = self.wrote.lock().unwrap_or_else(|e| e.into_inner());
            for t in these {
                // (The last that was written goes last: two may lie in the same memory.)
                all.retain(|o| o.id != t.id);
                all.push(t);
            }
        }
    }

    /// One written in a frame before is to be read after all: before the others, which were written since.
    pub(super) fn wrote_before(&self, t: Arc<Tex>) {
        let mut all = self.wrote.lock().unwrap_or_else(|e| e.into_inner());
        if all.iter().all(|o| o.id != t.id) {
            all.insert(0, t);
        }
    }

    /// All of those since the last time it was asked.
    pub(crate) fn written(&self) -> Vec<Arc<Tex>> {
        std::mem::take(&mut *self.wrote.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn retire(&self, t: Arc<Tex>) {
        self.retire_as(t, None);
    }

    fn retire_as(&self, t: Arc<Tex>, empty: Option<(usize, u32)>) {
        t.going.store(true, Relaxed);
        if let Some(p) = &t.in_place {
            // (Nobody reads it there any more, and by the frame's end the memory may be somebody else's.)
            self.wrote.lock().unwrap_or_else(|e| e.into_inner()).retain(|o| o.id != t.id);
            if p.give_up()
                && let Some(tell) = self.left.get()
            {
                tell(p.rows.address, p.rows.bytes);
            }
        }
        let bytes = t.all_bytes();
        self.counts.given_up.fetch_add(bytes, Relaxed);
        self.waiting.fetch_add(bytes, Relaxed);
        let mut gone = self.gone.lock().unwrap_or_else(|e| e.into_inner());
        gone.push_back(Gone { frame: self.frame.load(Relaxed), held: false, bytes, tex: t, empty });
    }

    /// These were made ahead, and nobody has seen them: they go.
    pub(super) fn unwanted(&self, these: &[Tex]) {
        self.counts.given_up.fetch_add(these.iter().map(|t| t.bytes).sum(), Relaxed);
    }

    /// How many bytes were given up and are not gone yet.
    pub(crate) fn given_up(&self) -> u64 {
        self.gone.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|g| g.bytes).sum()
    }

    /// The engine is about to make a texture the card writes. If much was given up and waits for its frames to pass, that goes first: when a setting
    /// wants other pictures it gives up 2 GB and makes as much in one frame, more than a card has beside the rest; and whoever goes through such a
    /// setting's values in a menu would have one set more with each of them, until there is no memory at all.
    ///
    /// The engine puts the new ones into the memory of the old, so at this moment nobody uses them any more, neither the card nor who records for it.
    /// (Later, when lists are begun again, there is no such moment: they may look at places that still show an old one.)
    pub(crate) fn make_room(&self) {
        let much = || self.waiting.load(Relaxed) >= self.enough.load(Relaxed);
        if !much() {
            return;
        }
        let Some(room) = self.room.get() else { return };
        let mut in_vain = self.in_vain.lock().unwrap_or_else(|e| e.into_inner());
        let frame = Some(self.frame.load(Relaxed));
        // (Another thread may have made room meanwhile, or waited in vain.)
        if !much() || *in_vain == frame {
            return;
        }
        let these: HashSet<u32> = self.gone.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|g| g.tex.id).collect();
        let began = Instant::now();
        let still = room(&these);
        let after = began.elapsed().as_secs_f32() * 1e3;
        if let Err([unsent, sent]) = still {
            *in_vain = frame;
            tracing::warn!(
                "PC renderer: pictures anew: {} given up wait for their frames: {unsent} lists were not sent, the card had {sent}, after {after:.1} ms",
                these.len()
            );
            return;
        }
        let (mut went, mut held) = (Vec::new(), 0);
        {
            let mut gone = self.gone.lock().unwrap_or_else(|e| e.into_inner());
            for mut g in std::mem::take(&mut *gone) {
                // Who still has one may begin a list with it: that waits as before. (Nobody comes to have one any more.)
                if these.contains(&g.tex.id) && !g.held {
                    self.waiting.fetch_sub(g.bytes, Relaxed);
                    g.held = Arc::strong_count(&g.tex) > 1;
                    held += if g.held { g.bytes } else { 0 };
                }
                if these.contains(&g.tex.id) && Arc::strong_count(&g.tex) == 1 { went.push(g) } else { gone.push_back(g) }
            }
        }
        let (count, bytes) = (went.len(), went.iter().map(|g| g.bytes).sum::<u64>());
        went.iter().for_each(Gone::goes);
        // (Released outside the lock.)
        drop(went);
        tracing::info!(
            "PC renderer: pictures anew: {count} given up went before others are made, {} MiB (and {} are held), after {after:.1} + {:.1} ms",
            bytes >> 20,
            held >> 20,
            began.elapsed().as_secs_f32() * 1e3 - after
        );
    }

    /// The texture of an object, if it has one.
    #[inline]
    pub(crate) fn get(&self, object: usize) -> Option<Arc<Tex>> {
        self.by_object.read().unwrap_or_else(|e| e.into_inner()).get(&object).cloned()
    }

    /// A texture in memory at `address` is ours because something is copied into it.
    pub(crate) fn copied(&self, address: u64, object: usize) {
        if address != 0 {
            self.copied.write().unwrap_or_else(|e| e.into_inner()).insert(address, object);
        }
    }
    /// Its object, for a view that names it by the address.
    pub(crate) fn copied_at(&self, address: u64) -> Option<usize> {
        let object = *self.copied.read().unwrap_or_else(|e| e.into_inner()).get(&address)?;
        self.get(object).map(|_| object)
    }

    /// A frame ended: what was released [`FRAMES`] ago is used by no list.
    pub(crate) fn frame(&self) {
        let now = self.frame.fetch_add(1, Relaxed) + 1;
        let mut done = Vec::new();
        {
            let mut gone = self.gone.lock().unwrap_or_else(|e| e.into_inner());
            while gone.front().is_some_and(|g| g.frame + FRAMES <= now) {
                done.extend(gone.pop_front());
            }
        }
        self.wake(&done);
        self.off_the_card(now);
        self.waiting.fetch_sub(done.iter().filter(|g| !g.held).map(|g| g.bytes).sum(), Relaxed);
        let shed: Vec<_> = {
            let mut shed = self.shed.lock().unwrap_or_else(|e| e.into_inner());
            let over = shed.iter().take_while(|(frame, _)| frame + FRAMES <= now).count();
            shed.drain(..over).collect()
        };
        self.tell_of_many(done.iter().map(|g| g.bytes).chain(shed.iter().map(|(_, t)| t.bytes)).sum());
        done.iter().for_each(Gone::goes);
        shed.iter().for_each(|(frame, t)| super::crash::goes(t.bytes, || format!("a depth texture's twins, let go in frame {frame}")));
        // (Freed outside the locks.)
        if !done.is_empty() || !shed.is_empty() {
            super::slow::freed((done, shed));
        }
        if let Some(now) = stale::frame() {
            self.put_behind(now);
            if twins_when_written() && super::card::small() {
                self.twins_rest(now);
            }
        }
    }

    /// What is no part of the picture any more counts least when the card is full ([`stale`]).
    fn put_behind(&self, now: u32) {
        static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ASKED.get_or_init(|| std::env::var("LEONIDA_NATIVE_OVER_GOES_FIRST").map_or(true, |v| v.trim() != "0")) {
            return;
        }
        let all = self.all();
        let over = stale::over_with(&lies(&all), now);
        let these: Vec<&Arc<Tex>> = all.iter().zip(&over).filter(|((_, t), over)| **over && t.used.goes_first()).map(|((_, t), _)| t).collect();
        stale::count(&these.iter().flat_map(|t| t.memory()).collect::<Vec<_>>(), true);
        // (Something may have been done with one just now, before it counted least.)
        these.iter().filter(|t| now.saturating_sub(t.used.last()) < stale::OLD_PICTURE).for_each(|t| t.touch());
    }

    /// Those nobody wrote for long, for the log: which sizes have most of it, and how much is surely no part of the picture any more ([`stale`]).
    fn old_ones(&self) -> String {
        let all = self.all();
        let now = all.iter().map(|(_, t)| t.used.last()).max().unwrap_or(0);
        let over_with = stale::over_with(&lies(&all), now);
        let mut kinds: Vec<([u64; 4], u64, u64)> = Vec::new();
        let (mut old, mut over, mut least) = ([0; 2], [0; 2], 0);
        for ((_, t), over_with) in all.iter().zip(over_with) {
            if over_with {
                over = [over[0] + 1, over[1] + t.all_bytes()];
            }
            if t.used.is_least() {
                least += t.all_bytes();
            }
            if !stale::is_old(t.used.last(), now) {
                continue;
            }
            old = [old[0] + 1, old[1] + t.all_bytes()];
            let kind = [t.title.width, t.title.height.into(), t.title.depth.into(), t.title.format.into()];
            match kinds.iter_mut().find(|(k, ..)| *k == kind) {
                Some((_, n, bytes)) => (*n, *bytes) = (*n + 1, *bytes + t.all_bytes()),
                None => kinds.push((kind, 1, t.all_bytes())),
            }
        }
        // (Of those a frame of now may be made of: what is old is counted above.)
        let young: Vec<(Vec<u32>, u64)> = lies(&all).iter().zip(&all).filter(|(l, _)| !stale::is_old(l.last, now)).filter_map(|(l, (_, t))| Some((crate::system::memory::pool_pages(l.at, l.bytes)?, t.all_bytes()))).collect();
        let pool = young.iter().map(|(_, bytes)| bytes).sum::<u64>();
        let (together, twice) = stale::would_share(&young);
        kinds.sort_by_key(|&(_, _, bytes)| std::cmp::Reverse(bytes));
        let most: Vec<String> = kinds.iter().take(8).map(|([w, h, d, f], n, bytes)| format!("{n}x {w}x{h}x{d} f{f} {}", bytes >> 20)).collect();
        format!("; {} with {} MiB nobody wrote for {} frames ({}); {} with {} MiB are surely over with, {} MiB go first when the card is full; of the others {} with {} MiB are of the engine's pool of targets, {together} of them over pages of another's: one memory for those would be {} MiB less", old[0], old[1] >> 20, stale::OLD, most.join(", "), over[0], over[1] >> 20, least >> 20, young.len(), pool >> 20, twice >> 20)
    }

    /// The log hears of a frame in which the game made its pictures anew (after some of its settings changed): both the old and the new ones take
    /// memory of the card for a while.
    fn tell_of_many(&self, freed: u64) {
        let c = &self.counts;
        let [made, given_up] = [&c.bytes, &c.given_up].map(|n| n.load(Relaxed));
        let [made, given_up] = [made - c.before[0].swap(made, Relaxed), given_up - c.before[1].swap(given_up, Relaxed)].map(|n| n >> 20);
        let freed = freed >> 20;
        if made.max(given_up).max(freed) >= MANY {
            let memory = super::card::memory().map(super::card::memory_line).unwrap_or_default();
            tracing::info!("PC renderer: pictures anew in frame {}: {made} MiB made, {given_up} given up, {freed} freed; {memory}", self.frame.load(Relaxed));
        }
    }

    /// Every texture there is, for the debug view.
    pub(crate) fn all(&self) -> Vec<(usize, Arc<Tex>)> {
        self.by_object.read().unwrap_or_else(|e| e.into_inner()).iter().map(|(&o, t)| (o, t.clone())).collect()
    }

    /// The bytes of those that are there.
    pub(super) fn bytes_there(&self) -> u64 {
        self.each().iter().map(|t| t.all_bytes()).sum()
    }

    /// Of the depth textures shaders may write: how many have what they write, and what that takes; the same of those that do without so far.
    fn twins_line(&self) -> String {
        let [mut with, mut without] = [[0u64; 2]; 2];
        for t in self.by_object.read().unwrap_or_else(|e| e.into_inner()).values().filter(|t| t.twinned) {
            let of = if t.twins().is_some() { &mut with } else { &mut without };
            *of = [of[0] + 1, of[1] + t.twins.bytes];
        }
        format!(
            "{} depth ones have another for shaders to write with {} MiB, {} do without as none did, which saves {} MiB ({} made, {} gone again)",
            with[0],
            with[1] >> 20,
            without[0],
            without[1] >> 20,
            self.counts.twins.load(Relaxed),
            self.counts.twins_gone.load(Relaxed)
        )
    }

    pub(crate) fn line(&self) -> String {
        let c = &self.counts;
        let (there, bytes) = self.each().iter().fold((0, 0), |(n, all), t| (n + 1, all + t.all_bytes()));
        let twins = self.twins_line();
        let [rests, rest_bytes, woken] = [&c.rests, &c.rest_bytes, &c.woken].map(|n| n.load(Relaxed));
        let [sleeps, sleep_bytes, awake] = [&c.sleeps, &c.sleep_bytes, &c.awake].map(|n| n.load(Relaxed));
        let [shares, share_bytes] = [&c.shares, &c.share_bytes].map(|n| n.load(Relaxed));
        let twins = format!(
            "{twins}; {rests} with nothing in them gave {} MiB back ({woken} were written just then); {sleeps} old pictures with {} MiB left a full card, {awake} came back; {shares} the window shows in turn are another's, which gave {} MiB back",
            rest_bytes >> 20,
            sleep_bytes >> 20,
            share_bytes >> 20
        );
        format!(
            "textures: {there} there with {} MiB; {} made ({} at a used address, {} released, {} failed, {} in place of a file's), {} MiB asked for in all; {twins}; {} the title's processor \
             reads, for which {} copies carried {} MiB ({} put off by a frame); {}{}{}",
            bytes >> 20,
            c.made.load(Relaxed),
            c.again.load(Relaxed),
            c.released.load(Relaxed),
            c.failed.load(Relaxed),
            c.taken_over.load(Relaxed),
            c.bytes.load(Relaxed) >> 20,
            c.in_place.load(Relaxed),
            c.rows.load(Relaxed),
            c.row_bytes.load(Relaxed) >> 20,
            c.rows_later.load(Relaxed),
            self.in_play.line(),
            self.old_ones(),
            self.spares.line()
        )
    }
}

/// A view description from its words.
pub(crate) fn as_desc<T, const N: usize>(words: &[u32; N]) -> T {
    assert!(size_of::<T>() <= size_of::<[u32; N]>());
    // SAFETY: the D3D12 view descriptions are plain words in this order (`decode`'s test holds the layout to it).
    unsafe { words.as_ptr().cast::<T>().read_unaligned() }
}

/// Where that is in the engine's memory; 0: nowhere, for a texture of the game's files has the loader's handle in place of an address. (Their numbers follow
/// one another: taken for addresses, they would all lie in one place.)
fn place(address: u64) -> u64 {
    if super::files::is_handle(address) { 0 } else { address }
}

/// Where these lie in the engine's memory, how large they are, and when each was last written.
fn lies(all: &[(usize, Arc<Tex>)]) -> Vec<stale::Lies> {
    all.iter()
        .map(|(object, t)| {
            // (No memory lies this low: a test's texture, which stands for no object.)
            let (at, bytes) = match (*object >= 0x1_0000).then(|| resources::what(*object)).flatten() {
                Some(What::Texture { desc, address }) => (place(address), sizes::of(&desc).map_or(0, |s| s.bytes)),
                _ => (0, 0),
            };
            stale::Lies { at, bytes, size: [t.title.width, t.title.height.into()], last: t.used.last() }
        })
        .collect()
}

#[cfg(test)]
pub(in crate::render) mod tests {
    use super::*;
    use crate::render::pipelines::tests::compiled;
    use crate::render::testgpu::Gpu;

    thread_local! {
        /// What another thread does while a texture is made and not known yet ([`Textures::of`]).
        pub(super) static MEANWHILE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
        /// The layouts textures were made in on this thread, one after the other ([`Textures::create`]).
        pub(in crate::render) static MADE_IN: std::cell::RefCell<Vec<D3D12_BARRIER_LAYOUT>> = const { std::cell::RefCell::new(Vec::new()) };
        /// In place of the switch ([`super::twins_when_written`]).
        pub(super) static WHEN_WRITTEN: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    fn words(dimension: u32, width: u32, height: u32, depth: u32, mips: u32, format: u32, samples: u32, flags: u32) -> [u32; 14] {
        [dimension, 0, 0, 0, width, 0, height, depth | mips << 16, format, samples, 0, 0, flags, 0]
    }

    #[test]
    fn a_description_reads_as_the_api_lays_it_out() {
        let d = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D,
            Alignment: 65536,
            Width: 64,
            Height: 32,
            DepthOrArraySize: 16,
            MipLevels: 3,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        };
        // SAFETY: 56 bytes of plain data.
        let w: [u32; 14] = unsafe { std::mem::transmute(d) };
        let s = Shape::of(&w);
        assert_eq!((s.dimension, s.width, s.height, s.depth, s.mips, s.format, s.samples, s.flags), (4, 64, 32, 16, 3, 10, 1, 4));
        assert!(s.volume() && s.slices() == 1 && s.drawn());
    }

    /// While one thread makes a texture others find theirs, and the same one if they want it: the first in stays.
    #[test]
    fn nobody_waits_while_a_texture_is_made() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let born = Arc::new(Mutex::new(Vec::new()));
        let told = born.clone();
        all.on_birth(Box::new(move |object| told.lock().unwrap().push(object)));
        let shape = words(3, 64, 64, 1, 1, 10, 1, TARGET);
        let books = crate::render::ours::tests::own_books();
        let other = all.of(0x1000, &shape).unwrap();
        assert_eq!(books.of(crate::render::ours::Kind::Drawn)[..2], [1, other.all_bytes()], "it is in the log's line of what is on the card");
        // (A lock held here would stop this thread for good.)
        let (find, seen) = (all.clone(), Arc::new(Mutex::new(None)));
        let first = seen.clone();
        MEANWHILE.set(Some(Box::new(move || {
            assert_eq!(find.get(0x1000).map(|t| t.id), Some(other.id));
            assert!(find.get(0x2000).is_none());
            *first.lock().unwrap() = find.of(0x2000, &shape);
        })));
        let mine = all.of(0x2000, &shape).unwrap();
        let first = seen.lock().unwrap().take().expect("made meanwhile");
        assert!(Arc::ptr_eq(&mine, &first) && Arc::ptr_eq(&mine, &all.get(0x2000).unwrap()));
        assert_eq!(*born.lock().unwrap(), [0x1000, 0x2000]);
        let c = &all.counts;
        assert_eq!([&c.made, &c.again, &c.released].map(|n| n.load(Relaxed)), [2, 0, 0]);
        // One of another shape is put in its place, and the one before goes with the frames.
        let next = all.of(0x2000, &words(3, 128, 64, 1, 1, 10, 1, TARGET)).unwrap();
        assert!(next.id != first.id && all.given_up() == first.bytes);
        assert_eq!([&c.made, &c.again].map(|n| n.load(Relaxed)), [3, 1]);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    /// Programs of the title's mark tiles of a picture of bytes (which have hair in them) by atomics, and those are of 32 bits. D3DMetal has them go to
    /// four bytes for each texel, however few it has: over whatever lies behind the picture. (On a PC no such atomic is defined, and none is tried.)
    #[test]
    fn atomics_into_narrow_texels_stay_in_their_texture() {
        const SIZE: [u32; 2] = [320, 180];
        const MARKS: &str = "RWTexture2D<uint> t : register(u0);
            [numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) { uint was; if (p.y < 180) InterlockedOr(t[p], p.x & 1 ? 2 : 1, was); }";
        const COUNTS: &str = "Texture2D<uint> t : register(t0); RWByteAddressBuffer o : register(u1);
            [numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) { uint was; if (p.y < 180) o.InterlockedAdd(t[p] == (p.x & 1 ? 2 : 1) ? 0 : 4, 1, was); }";
        let Some(gpu) = Gpu::get().filter(|_| crate::panels::on_mac()) else { return };
        let (Some(marks), Some(counts)) = (compiled("cs_6_0", MARKS), compiled("cs_6_0", COUNTS)) else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        // SAFETY: objects of our own, which live until the lists have run; views inside their heap; the witnesses are read where they are mapped.
        unsafe {
            let ranges = [(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 0), (D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1)].map(|(kind, at)| D3D12_DESCRIPTOR_RANGE {
                RangeType: kind,
                NumDescriptors: 1,
                OffsetInDescriptorsFromTableStart: at,
                ..Default::default()
            });
            let table = D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 2, pDescriptorRanges: ranges.as_ptr() };
            let parameters = [
                D3D12_ROOT_PARAMETER {
                    ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                    Anonymous: D3D12_ROOT_PARAMETER_0 { DescriptorTable: table },
                    ..Default::default()
                },
                D3D12_ROOT_PARAMETER {
                    ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                    Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 1, RegisterSpace: 0 } },
                    ..Default::default()
                },
            ];
            let desc = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 2, pParameters: parameters.as_ptr(), ..Default::default() };
            let mut blob = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None).unwrap();
            let blob = blob.unwrap();
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let signature: ID3D12RootSignature = gpu.device.CreateRootSignature(0, bytes).unwrap();
            let [marks, counts] = [&marks, &counts].map(|code| {
                let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&signature),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                };
                gpu.device.CreateComputePipelineState::<ID3D12PipelineState>(&desc).expect("a program")
            });
            let heap: ID3D12DescriptorHeap = gpu
                .device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 2,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    ..Default::default()
                })
                .unwrap();
            let (first, step) =
                (heap.GetCPUDescriptorHandleForHeapStart(), gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV));
            let second = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: first.ptr + step as usize };
            for (n, format) in [62, 57].into_iter().enumerate() {
                let (mut witnesses, mut textures, mut said) = (Vec::new(), Vec::new(), Vec::new());
                for i in 0..5 {
                    for _ in 0..8 {
                        let b = crate::render::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_UPLOAD, 65536, D3D12_RESOURCE_FLAG_NONE);
                        let mut p = std::ptr::null_mut();
                        b.Map(0, None, Some(&mut p)).unwrap();
                        std::ptr::write_bytes(p.cast::<u8>(), 0, 65536);
                        witnesses.push((b, p.cast::<u32>()));
                    }
                    if i < 4 {
                        textures.push(all.of(0x1000 * (n + 1) + i, &words(3, SIZE[0], SIZE[1], 1, 1, format, 1, TARGET | UNORDERED)).expect("made"));
                    }
                }
                for t in &textures {
                    let asked = [format, 4, 0, 0, 0, 0, 0, 0, 0, 0];
                    let (d, _) = t.view(Some(&asked), true).expect("a view to write");
                    gpu.device.CreateUnorderedAccessView(t.viewed(true, 0).as_ref(), None, Some(&as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&d)), first);
                    let asked = [format, 4, D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, 0, 0, u32::MAX, 0, 0, 0, 0];
                    let (d, _) = t.view(Some(&asked), false).expect("a view to read");
                    gpu.device.CreateShaderResourceView(&t.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&d)), second);
                    let o = crate::render::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
                    gpu.write_buffer(&o, 0, &[0; 256]);
                    for program in [&marks, &counts] {
                        gpu.run(|l| {
                            l.SetDescriptorHeaps(&[Some(heap.clone())]);
                            l.SetComputeRootSignature(&signature);
                            l.SetPipelineState(program);
                            l.SetComputeRootDescriptorTable(0, heap.GetGPUDescriptorHandleForHeapStart());
                            l.SetComputeRootUnorderedAccessView(1, o.GetGPUVirtualAddress());
                            l.Dispatch(SIZE[0].div_ceil(8), SIZE[1].div_ceil(8), 1);
                        });
                    }
                    said.extend(gpu.read_buffer(&o, 0, 8).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())));
                }
                let over: usize = witnesses.iter().map(|(_, p)| std::slice::from_raw_parts(*p, 65536 / 4).iter().filter(|&&w| w != 0).count()).sum();
                let right = [SIZE[0] * SIZE[1], 0].repeat(textures.len());
                assert_eq!((said, over), (right, 0), "format {format}: texels with their mark and without of each, and words of others' memory");
            }
        }
    }

    /// A texture that the title's processor reads in place, row by row, has the texels it knows, on a Mac too: another format would leave it nothing to
    /// read ([`Textures::in_place`]). None of those is changed by atomics.
    #[test]
    fn what_the_titles_processor_reads_keeps_its_texels() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        let wide = |format| if crate::panels::on_mac() { 42 } else { format };
        for format in [57, 62] {
            for (laid, is) in [(0, wide(format)), (0x102, wide(format)), (1, format), (0x100, format)] {
                let mut w = words(3, 256, 64, 1, 1, format, 1, TARGET | UNORDERED);
                w[11] = laid;
                let t = all.of(resources::tests::plain(w, 0), &w).expect("made");
                assert_eq!((t.format, t.view(None, true).map(|(d, _)| d[0])), (is, Some(is)), "format {format} laid {laid:#x}");
            }
        }
    }

    /// A depth texture shaders may write has a second one for that only when they do, and on a small card only as long as they go on.
    #[test]
    fn what_shaders_write_of_a_depth_texture_is_there_when_they_do() {
        let Some(gpu) = Gpu::get() else { return };
        let (object, shape) = (0x3000, words(3, 512, 512, 3, 1, 53, 1, DEPTH | UNORDERED));
        for when_written in [true, false] {
            WHEN_WRITTEN.set(Some(when_written));
            let all = Textures::new(&gpu.device).expect("textures");
            let told = Arc::new(Mutex::new(Vec::new()));
            let to = told.clone();
            all.on_twins(Box::new(move |object| to.lock().unwrap().push(object)));
            let told = || std::mem::take(&mut *told.lock().unwrap());
            let t = all.of(object, &shape).expect("a texture");
            assert!(t.twinned && t.written() && t.viewed(false, 0).is_some());
            let (own, both) = (t.bytes, t.bytes + t.twins.bytes);
            assert!(t.twins.bytes >= 3 << 19);
            if !when_written {
                assert_eq!((all.bytes_there(), t.viewed(true, 0).is_some()), (both, true));
                all.to_be_written(object, &t);
                assert_eq!((told(), all.counts.twins.load(Relaxed)), (vec![], 1));
                continue;
            }
            assert_eq!((all.bytes_there(), t.viewed(true, 0).is_some()), (own, false));
            assert!(all.line().contains("0 depth ones have another for shaders to write with 0 MiB, 1 do without as none did, which saves 1 MiB"), "{}", all.line());
            all.to_be_written(object, &t);
            all.to_be_written(object, &t);
            assert_eq!((told(), all.bytes_there(), all.counts.twins.load(Relaxed)), (vec![object], both, 1));
            let first = t.viewed(true, 0).expect("it is there");
            // Wanted lately, or just now by somebody: it stays. Then it goes, when no list has it any more.
            *t.twins.wanted.lock().unwrap() = 100;
            all.twins_rest(100 + stale::OLD_PICTURE - 1);
            {
                let _wanted = t.twins.wanted.lock().unwrap();
                all.twins_rest(100 + stale::OLD_PICTURE);
            }
            assert_eq!((told(), t.viewed(true, 0).as_ref()), (vec![], Some(&first)));
            let had = Arc::downgrade(&t.twins().expect("they are there"));
            all.twins_rest(100 + stale::OLD_PICTURE);
            assert_eq!((told(), all.bytes_there(), all.counts.twins_gone.load(Relaxed)), (vec![object], own, 1));
            (1..FRAMES).for_each(|_| all.frame());
            assert!(had.upgrade().is_some(), "lists in flight may write it");
            all.frame();
            assert!(had.upgrade().is_none());
            // Others are made when they are wanted again, and count with what is given up.
            all.to_be_written(object, &t);
            assert_eq!((told(), all.bytes_there()), (vec![object], both));
            all.released(object, t.id);
            assert_eq!((all.given_up(), all.waiting.load(Relaxed)), (both, both));
            drop(t);
            (0..=FRAMES).for_each(|_| all.frame());
            assert_eq!((all.given_up(), all.waiting.load(Relaxed)), (0, 0));
        }
        WHEN_WRITTEN.set(None);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    /// A handle is no address: of two that follow one another neither was written over by the other.
    #[test]
    fn textures_of_the_files_lie_nowhere() {
        let now = 5 * stale::OLD;
        let of = |address: u64, last: u32| stale::Lies { at: place(address), bytes: 1 << 20, size: [1024, 256], last };
        let [first, next] = [7, 8].map(|n| super::super::handles::handle_of(n, 1));
        assert_eq!(stale::over_with(&[of(first, 1), of(next, now)], now), [false, false]);
        // (Addresses do lie in one place.)
        assert_eq!(stale::over_with(&[of(0x1000_0000, 1), of(0x1000_0000, now)], now), [true, false]);
    }

    /// The log says how many textures nobody wrote for long, and how much of that is old pictures of the frame's size.
    #[test]
    fn the_log_says_what_nobody_writes_any_more() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        let frame = |object: usize, format, flags| all.of(object, &words(3, 1280, 720, 1, 1, format, 1, flags)).expect("a texture");
        let now = 5 * stale::OLD;
        let (old, depth) = (frame(0x100, 28, TARGET), frame(0x200, 39, DEPTH | UNORDERED));
        let map = all.of(0x300, &words(3, 1024, 1024, 1, 1, 28, 1, TARGET)).expect("a texture");
        [&old, &depth, &map].iter().for_each(|t| t.used.was(1));
        (0..8).for_each(|n| frame(0x400 + n, 28, TARGET).used.was(now));
        let line = all.line();
        assert!(line.contains("; 3 with ") && line.contains("1x 1280x720x1 f28 ") && line.contains("; 2 with ") && line.contains(", 0 MiB go first"), "{line}");
        all.put_behind(now);
        assert_eq!([&old, &depth, &map].map(|t| t.used.is_least()), [true, true, false]);
        assert!(!all.line().contains(", 0 MiB go first"));
        old.touch();
        old.used.was(now);
        all.put_behind(now + 1);
        assert_eq!([&old, &depth].map(|t| t.used.is_least()), [false, true]);
        assert!(all.line().contains("; 1 with "));
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    /// The same with 16-bit depth in 32 bits, as on an Arc of the B series: the depth the title names in 16 bits is that of 32 for every view.
    #[test]
    fn depth_of_16_bits_is_32_on_the_b_series() {
        super::super::card::TEST_INTEL.set(Some(super::super::card::Intel::Second));
        textures_and_their_views_are_what_the_card_takes();
        if let Some(gpu) = Gpu::get() {
            let all = Textures::new(&gpu.device).expect("textures");
            let t = all.of(0x9000, &words(3, 128, 128, 6, 1, 53, 1, DEPTH | UNORDERED)).expect("made");
            assert_eq!((t.format, t.planes, t.twinned), (39, 1, true));
            let seen = |asked: u32, unordered| t.view_format(asked, unordered, 0);
            assert_eq!([54, 56, 0].map(|f| seen(f, false)), [Some(41); 3]);
            assert_eq!(([55, 56, 57, 0].map(|f| seen(f, true)), seen(28, true)), ([Some(41), Some(41), Some(42), Some(41)], None));
            assert_eq!(t.target_view(None, true).map(|(w, _)| w[0]), Some(40));
        }
        super::super::card::TEST_INTEL.set(None);
    }

    /// Every kind of texture the game draws into, made on the card, with views of every kind made of it: the debug layer has no word
    /// against any (`LEONIDA_NATIVE_D3D_DEBUG=1`), and formats turn out as the views need them.
    #[test]
    fn textures_and_their_views_are_what_the_card_takes() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        // SAFETY: heaps of our own; views of live textures.
        unsafe {
            let heap = |ty| -> D3D12_CPU_DESCRIPTOR_HANDLE {
                let h: ID3D12DescriptorHeap =
                    gpu.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: ty, NumDescriptors: 1, ..Default::default() }).expect("heap");
                let at = h.GetCPUDescriptorHandleForHeapStart();
                std::mem::forget(h);
                at
            };
            let (views, targets, depths) = (heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV), heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV), heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV));
            let cases = [
                (words(3, 256, 256, 1, 1, 10, 1, TARGET | UNORDERED), "a half-float target shaders write"),
                (words(3, 256, 256, 1, 9, 29, 1, TARGET | UNORDERED), "an sRGB target shaders write"),
                (words(3, 256, 256, 1, 1, 91, 1, TARGET), "a BGRA sRGB target"),
                (words(3, 256, 256, 4, 1, 40, 1, DEPTH), "a depth array"),
                (words(3, 256, 256, 1, 1, 20, 1, DEPTH | UNORDERED), "depth with a stencil plane the title says shaders write"),
                (words(3, 256, 256, 1, 1, 55, 1, DEPTH), "16-bit depth"),
                (words(3, 128, 128, 6, 1, 53, 1, DEPTH | UNORDERED), "16-bit depth shaders write"),
                (words(3, 128, 128, 1, 1, 40, 1, DEPTH | UNORDERED), "32-bit depth shaders write"),
                (words(3, 256, 128, 1, 1, 118, 1, DEPTH | UNORDERED), "16-bit depth with stencil shaders write"),
                (words(3, 256, 256, 1, 1, 42, 1, UNORDERED), "whole numbers read as shared exponents"),
                (words(3, 256, 256, 1, 1, 67, 1, TARGET), "shared exponents rendered to"),
                (words(4, 64, 64, 64, 4, 10, 1, UNORDERED), "a volume"),
                (words(3, 256, 256, 6, 3, 26, 1, TARGET | UNORDERED), "a cube"),
                (words(3, 256, 256, 1, 1, 27, 1, TARGET | UNORDERED), "a typeless one"),
                (words(2, 256, 1, 1, 1, 41, 1, UNORDERED), "one dimension"),
                (words(3, 256, 256, 1, 1, 61, 1, TARGET | UNORDERED), "one channel of eight bits"),
                (words(3, 256, 256, 1, 1, 24, 1, TARGET | UNORDERED), "ten bits a channel"),
                (words(3, 256, 256, 1, 1, 10, 4, TARGET), "four samples"),
            ];
            for (n, (w, name)) in cases.iter().enumerate() {
                let t = all.of(0x1000 + n, w).unwrap_or_else(|| panic!("{name}: not made: {:?} {:?}", all.failed.lock().unwrap(), gpu.complaints()));
                assert!(Arc::ptr_eq(&t, &all.of(0x1000 + n, w).unwrap()), "{name}: made twice");
                // A view of everything needs a format where the texture has none itself.
                let typed = |w: &mut Option<[u32; 10]>, unordered: bool| {
                    if typeless(t.format) && !t.depth() {
                        let mut all = t.whole(unordered);
                        all[0] = 28;
                        *w = Some(all);
                    }
                };
                let mut asked = None;
                typed(&mut asked, false);
                let (d, _) = t.view(asked.as_ref(), false).unwrap_or_else(|| panic!("{name}: no shader view"));
                gpu.device.CreateShaderResourceView(&t.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&d)), views);
                for cast in t.casts.iter().copied() {
                    let mut asked = t.whole(false);
                    asked[0] = cast;
                    let (d, _) = t.view(Some(&asked), false).unwrap_or_else(|| panic!("{name}: no view as {cast}"));
                    gpu.device.CreateShaderResourceView(&t.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&d)), views);
                }
                if t.written() {
                    let mut asked = None;
                    typed(&mut asked, true);
                    let (d, _) = t.view(asked.as_ref(), true).unwrap_or_else(|| panic!("{name}: no unordered view"));
                    all.to_be_written(0x1000 + n, &t);
                    gpu.device.CreateUnorderedAccessView(&t.viewed(true, 0).expect("something to write"), None, Some(&as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&d)), views);
                } else {
                    assert!(t.view(None, true).is_none(), "{name}");
                }
                if t.flags & TARGET != 0 {
                    let mut asked = None;
                    if t.format == 27 {
                        asked = Some([28, 4, 0, 0, 0, 0]);
                    }
                    let (d, _) = t.target_view(asked.as_ref(), false).unwrap_or_else(|| panic!("{name}: no target view"));
                    gpu.device.CreateRenderTargetView(&t.resource, Some(&as_desc::<D3D12_RENDER_TARGET_VIEW_DESC, 6>(&d)), targets);
                }
                if t.flags & DEPTH != 0 {
                    let (d, _) = t.target_view(None, true).unwrap_or_else(|| panic!("{name}: no depth view"));
                    gpu.device.CreateDepthStencilView(&t.resource, Some(&as_desc::<D3D12_DEPTH_STENCIL_VIEW_DESC, 6>(&d)), depths);
                }
                let said = gpu.complaints();
                assert!(said.is_empty(), "{name}: {:?} casts {:?}: {}", t.format, t.casts, said.join(" | "));
            }
            // The stencil plane, named by its format alone.
            let t = all.of(0x1004, &cases[4].0).unwrap();
            let mut stencil = t.whole(false);
            stencil[0] = 22;
            let (d, part) = t.view(Some(&stencil), false).expect("the stencil plane");
            assert_eq!((d[0], d[6], part.plane, t.planes), (22, 1, 1, 2));
            gpu.device.CreateShaderResourceView(&t.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&d)), views);
            // The engine's 16-bit depth with stencil: compute programs write its halves as 16-bit numbers and as bytes, others read the
            // stencil as bytes, in red.
            let (n, _) = cases.iter().enumerate().find(|(_, c)| c.0[8] == 118).expect("a case");
            let t = all.of(0x1000 + n, &cases[n].0).unwrap();
            all.to_be_written(0x1000 + n, &t);
            for (asked, plane, is, dimension) in [(56, 0, 41, 4), (62, 1, 62, 4), (62, 0, 62, 4), (62, 1, 62, 5)] {
                let asked = if dimension == 4 { [asked, 4, 0, plane, 0, 0, 0, 0, 0, 0] } else { [asked, 5, 0, 0, 1, plane, 0, 0, 0, 0] };
                let (d, part) = t.view(Some(&asked), true).expect("a half shaders write");
                assert_eq!((d[0], part.plane, d[if dimension == 4 { 3 } else { 5 }]), (is, u32::from(is == 62), 0));
                let of = t.viewed(true, part.plane).expect("a plane shaders write");
                gpu.device.CreateUnorderedAccessView(&of, None, Some(&as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&d)), views);
            }
            let mut asked = t.whole(false);
            (asked[0], asked[6]) = (62, 1);
            let (d, part) = t.view(Some(&asked), false).expect("the stencil as bytes");
            assert_eq!((d[0], d[2] & 0xfff, d[6], part.plane), (22, 0o5441, 1, 1));
            gpu.device.CreateShaderResourceView(&t.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&d)), views);
            let said = gpu.complaints();
            assert!(said.is_empty(), "{}", said.join(" | "));
            gpu.device.GetDeviceRemovedReason().expect("every view was one the card takes");
        }
        // An address used again with another shape is another texture; a released one goes.
        let first = all.of(0x1000, &cases_first()).unwrap();
        let other = all.of(0x1000, &words(3, 128, 128, 1, 1, 10, 1, TARGET)).unwrap();
        assert_ne!(first.id, other.id);
        // (Word of the first one that comes late does not take the second away.)
        all.released(0x1000, first.id);
        assert_eq!(all.get(0x1000).map(|t| t.id), Some(other.id));
        all.released(0x1000, other.id);
        assert!(all.get(0x1000).is_none());
        assert_eq!((all.counts.again.load(Relaxed), all.counts.released.load(Relaxed), all.counts.failed.load(Relaxed)), (1, 1, 0));
        println!("{}", all.line());
    }

    /// Two objects the window shows in turn have one texture; it goes when neither object is there, and what is not alike stays apart.
    #[test]
    fn what_the_window_shows_in_turn_is_one_texture() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        let told = Arc::new(Mutex::new(Vec::new()));
        let hears = told.clone();
        all.on_sharing(Box::new(move |object| hears.lock().unwrap().push(object)));
        let shown = words(3, 512, 512, 1, 1, 28, 1, TARGET | UNORDERED);
        let ids = || [1usize, 2, 3].map(|o| all.get(o).map_or(0, |t| t.id));
        assert!(!all.share(1, 2), "neither is there");
        let [first, second] = [1, 2].map(|o| all.of(o, &shown).unwrap());
        let one = first.all_bytes();
        assert_eq!(all.bytes_there(), 2 * one);
        assert!(all.share(1, 2) && !all.share(1, 2) && !all.share(2, 1));
        assert_eq!((ids(), all.bytes_there(), all.given_up(), told.lock().unwrap().clone()), ([second.id, second.id, 0], one, one, vec![1]));
        // Whoever draws into either draws into that one, and neither is looked through for noughts any more.
        assert!([1, 2].iter().all(|&o| all.of(o, &shown).is_some_and(|t| t.id == second.id)));
        // A third joins them.
        all.of(3, &shown).unwrap();
        assert!(all.share(2, 3));
        let third = ids()[2];
        assert_eq!((ids(), all.bytes_there(), all.given_up()), ([second.id, third, third], 2 * one, one), "the first still has its own");
        assert!(all.share(1, 3));
        assert_eq!((ids(), all.bytes_there(), all.given_up()), ([third; 3], one, 2 * one));
        // One object goes, or becomes something else: the texture stays for the others, and goes with the last.
        all.let_go(1, 0);
        assert_eq!((ids(), all.given_up()), ([0, third, third], 2 * one));
        let other = all.of(2, &words(3, 256, 256, 1, 1, 28, 1, TARGET | UNORDERED)).unwrap();
        assert_eq!((ids(), all.given_up()), ([0, other.id, third], 2 * one));
        // (Another size, and depth.)
        assert!(!all.share(2, 3));
        let depths = [4, 5].map(|o| all.of(o, &words(3, 512, 512, 1, 1, 20, 1, DEPTH)).unwrap().id);
        assert!(!all.share(4, 5) && depths[0] != depths[1]);
        all.let_go(3, 0);
        assert_eq!((ids(), all.given_up()), ([0, other.id, 0], 3 * one));
        assert!(all.line().contains("3 the window shows in turn are another's"), "{}", all.line());
    }

    fn cases_first() -> [u32; 14] {
        words(3, 256, 256, 1, 1, 10, 1, TARGET | UNORDERED)
    }
}
