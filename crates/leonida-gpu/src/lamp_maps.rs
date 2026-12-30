//! The lamps' shadow maps left out (`LEONIDA_LAMP_SHADOW_MAPS=0`): for a player whose card is lost while it draws them,
//! and to tell whether it is lost for them. They are drawn unless it is asked for. (To go once the cause is known.)
//!
//! A lamp whose shadow is a map has one of its own: a square 16-bit depth texture, drawn with no colour target by pixel
//! programs that write the depth themselves: how far from the lamp the surface is, 1 where nothing is in the way. The title
//! keeps what does not move in another such map and copies it into the one it is about to draw, with a compute program
//! ([`COPY`]); the host cannot write a depth texture from a shader, so the layer runs that through a colour twin
//! (`crate::resource::Twin`). No other shadow map is filled that way.
//!
//! Asked for, nothing of the title's is written into such a map:
//! - a draw into one is left out, with any kind of draw call (`crate::draw`), and the view it would have drawn into is
//!   cleared to [`LIT`], once for each time the title sets it;
//! - the copy's dispatch is left out;
//! - the title's barriers around that copy move nothing into the map's twin and nothing back
//!   (`crate::resource::LateTwin::is_kept_lit`): behind it they clear what they name to [`LIT`].
//!
//! So whoever reads one finds nothing in the way: the lamp shines through walls, and no old memory is read. What is still
//! recorded for a map is our clear with two barriers at each use, and once, before a map is known for a lamp's by its
//! first copy, the layer's copy of it into its twin at the barrier ahead.
//!
//! A map is known by what it is ([`Map::of_a_lamp`]) and by what draws into it: geometry whose nearer pixel wins, with a
//! pixel program that writes the depth ([`writes_depth`]). In our book of pipelines that is the lamps' and, by the size of
//! its target alone, the sun's (its maps are four times as high as wide, and far trees are drawn into them too). Three
//! programs draw a rectangle over a 16-bit depth and take every pixel: two masks of materials and a copy of a depth.
//!
//! The log says that it is on, each program that is left out once with its map's size, and how much was left out now and
//! then and in the report of a lost card ([`said`]). A run in which nothing was left out says nothing about the lamps, and
//! the log says that too ([`second`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, TryLockError};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use crate::host::HostList;
use crate::object::This;
use crate::resource::HostTexture;

const SWITCH: &str = "LEONIDA_LAMP_SHADOW_MAPS";

/// The compute program that copies one of these maps into another: 2x2 texels a thread, each slice for itself.
pub(crate) const COPY: &str = "ec982aaadc623a49";

/// What the title's own programs write into a map where nothing is in a lamp's way; its draws keep what is less.
pub(crate) const LIT: f32 = 1.0;

/// The widest map taken for a lamp's. Lamps were seen to be drawn into maps of 256 and 768 (as a Series S); by night, as a
/// Series X, the title has square 16-bit depths of 128 to 2048 with one, three or six slices.
const WIDEST: u64 = 2048;

/// Whether the lamps' shadow maps are left out.
#[inline]
pub(crate) fn left_out() -> bool {
    static OUT: OnceLock<bool> = OnceLock::new();
    *OUT.get_or_init(|| {
        let out = !leonida_core::switch::on_by_default(SWITCH);
        if out {
            tracing::info!(
                "lamps' shadow maps: NOT drawn and not copied ({SWITCH}=0): lamps and headlights shine through walls. For a \
                 test of a card that is lost with them; take it away to have the shadows back"
            );
        }
        out
    })
}

/// A texture as the title describes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Map {
    pub(crate) flat: bool,
    pub(crate) size: [u64; 2],
    pub(crate) format: u32,
    pub(crate) samples: u32,
    pub(crate) flags: u32,
}

impl Map {
    /// Whether it can be a lamp's shadow map: a square 16-bit depth texture of no more than [`WIDEST`].
    pub(crate) fn of_a_lamp(&self) -> bool {
        /// `D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL`.
        const DEPTH: u32 = 2;
        /// R16_TYPELESS and D16_UNORM.
        const BITS_16: [u32; 2] = [53, 55];
        let [width, height] = self.size;
        self.flat
            && self.flags & DEPTH != 0
            && BITS_16.contains(&self.format)
            && self.samples <= 1
            && width == height
            && (1..=WIDEST).contains(&width)
    }
}

/// Whether a draw is one of a lamp's shadow map: into such a texture (`map`), with no colour target (`colours`), as
/// geometry (`nearer_wins`) whose pixel program writes the depth.
fn draws_a_lamps(map: Map, colours: usize, nearer_wins: impl FnOnce() -> bool, writes_depth: impl FnOnce() -> bool) -> bool {
    colours == 0 && map.of_a_lamp() && nearer_wins() && writes_depth()
}

/// Whether the console container `code` is of a pixel program that writes the depth: its output signature says so.
fn writes_depth(code: &[u8]) -> bool {
    use leonida_shader::{Container, FourCC};
    const ELEMENT: usize = 32;
    let Ok(code) = Container::parse(code) else { return false };
    let Some(part) = code.part(FourCC::OSG1) else { return false };
    let word = |at: usize| Some(u32::from_le_bytes(part.data.get(at..at + 4)?.try_into().ok()?) as usize);
    let (Some(count), Some(first)) = (word(0), word(4)) else { return false };
    (0..count.min(part.data.len() / ELEMENT)).any(|i| {
        let name = word(first + ELEMENT * i + 4).and_then(|at| part.data.get(at..at + 8));
        name.is_some_and(|name| name.eq_ignore_ascii_case(b"SV_Depth"))
    })
}

/// What was left out in this run.
static DRAWS: AtomicU64 = AtomicU64::new(0);
static COPIES: AtomicU64 = AtomicU64::new(0);
/// The pixel programs seen with a lamp's map for their target: whether each writes the depth, and so was left out.
static PROGRAMS: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());

/// Whether a draw into depth texture `depth`, beside `colours` colour targets, with the pixel program `pixel` (its hash
/// and its container) is one of a lamp's map; `nearer_wins`: `crate::pipeline::nearer_wins` of its pipeline. It is counted
/// then, and nothing goes through the map's twin from here on.
#[cold]
pub(crate) fn takes_draw(depth: This, colours: usize, nearer_wins: impl FnOnce() -> bool, pixel: Option<(&str, &[u8])>) -> bool {
    let (Some(map), Some((hash, code))) = (crate::resource::map_of(depth), pixel) else { return false };
    let mut new = false;
    let known = || {
        let mut programs = PROGRAMS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&writes) = programs.get(hash) {
            return writes;
        }
        new = true;
        *programs.entry(hash.to_owned()).or_insert(writes_depth(code))
    };
    if !draws_a_lamps(map, colours, nearer_wins, known) {
        return false;
    }
    if new {
        let [width, height] = map.size;
        tracing::info!("lamps' shadow maps: left out from here on: pixel program {hash}, into a map of {width}x{height}");
    }
    crate::resource::keep_lit(depth);
    DRAWS.fetch_add(1, Relaxed);
    say();
    true
}

/// Whether a dispatch of [`COPY`] that writes `into` fills a lamp's map; counted, and noted, as a draw is.
#[cold]
pub(crate) fn takes_copy(into: This) -> bool {
    if !crate::resource::map_of(into).is_some_and(|map| map.of_a_lamp()) {
        return false;
    }
    crate::resource::keep_lit(into);
    COPIES.fetch_add(1, Relaxed);
    say();
    true
}

/// Clears the mips and slices `sub` (a barrier's range) of a lamp's map to [`LIT`], ahead of a barrier of the title's
/// that takes them out of unordered access: they are in the common layout, and stay in it.
pub(crate) fn light(list: &HostList, this: This, map: &Arc<HostTexture>, sub: [u32; 6]) {
    const DEPTH_WRITE: u32 = 0x10;
    let Some([mip, mips, slice, slices, ..]) = crate::barriers::twins::plane_range(sub, map.shape()) else { return };
    let [mut write, mut back] = crate::barriers::depth_written(map);
    if sub != crate::barriers::WHOLE {
        let range = [mip, mips, slice, slices, 0, 1];
        (write.sub, back.sub) = (range, range);
    }
    crate::list::uses(list, this, DEPTH_WRITE);
    list.list.textures(&[write]);
    for mip in mip..mip + mips {
        let view = D3D12_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT(crate::depth16::depth(55) as i32),
            ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2DARRAY,
            Anonymous: D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2DArray: D3D12_TEX2D_ARRAY_DSV { MipSlice: mip, FirstArraySlice: slice, ArraySize: slices },
            },
            ..Default::default()
        };
        clear(list, &map.texture, Some(view));
    }
    list.list.textures(&[back]);
}

/// Clears `view` of a lamp's map, in the depth-write layout, to [`LIT`].
pub(crate) fn clear(list: &HostList, map: &ID3D12Resource, view: Option<D3D12_DEPTH_STENCIL_VIEW_DESC>) {
    crate::list::clear_depth(list, map, view, D3D12_CLEAR_FLAG_DEPTH, LIT, 0, None);
}

/// The frames between two lines of the log.
const LINE_FRAMES: u64 = 1800;

/// How much was left out, now and then: programs by the hundred would say that more than the lamps' go.
fn say() {
    static SAID_AT: AtomicU64 = AtomicU64::new(0);
    let (now, next) = (crate::queue::presented(), SAID_AT.load(Relaxed));
    if now >= next && SAID_AT.compare_exchange(next, now + LINE_FRAMES, Relaxed, Relaxed).is_ok() {
        tracing::info!("{}", said().unwrap_or_default());
    }
}

/// Seconds with the world before the player after which a run that left nothing out says so.
const LONG_ENOUGH: u32 = 180;

/// Once a second: with the maps left out, a run that has been in the world for a while and has met no lamp's map says
/// that it proves nothing.
pub(crate) fn second() {
    static IN_THE_WORLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if !left_out() || !crate::rt_notice::in_the_world() {
        return;
    }
    let seconds = IN_THE_WORLD.fetch_add(1, Relaxed) + 1;
    if tells_of_none(seconds, DRAWS.load(Relaxed) + COPIES.load(Relaxed)) {
        tracing::warn!(
            "lamps' shadow maps ({SWITCH}=0): no such map was met in {} minutes in the world. As long as that is so, this run \
             says nothing about them, whether the card is lost or not",
            LONG_ENOUGH / 60
        );
    }
}

fn tells_of_none(seconds: u32, left_out: u64) -> bool {
    seconds == LONG_ENOUGH && left_out == 0
}

/// For the report of a lost card, and now and then in the log: how much of the lamps' maps was left out. None with
/// them drawn.
pub(crate) fn said() -> Option<String> {
    // Not waited for: a lost card is told of by a thread that must not stand.
    let programs = match PROGRAMS.try_lock() {
        Ok(programs) => Some(programs.values().filter(|&&left| left).count()),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner().values().filter(|&&left| left).count()),
        Err(TryLockError::WouldBlock) => None,
    };
    told(left_out(), DRAWS.load(Relaxed), COPIES.load(Relaxed), programs)
}

/// [`said`] of these counts, with the switch as `out` says.
fn told(out: bool, draws: u64, copies: u64, programs: Option<usize>) -> Option<String> {
    let programs = programs.map_or("some".to_owned(), |n| n.to_string());
    if out && draws + copies == 0 {
        return Some(format!("lamps' shadow maps ({SWITCH}=0): none was met in this run, so it says nothing about them"));
    }
    out.then(|| {
        format!(
            "lamps' shadow maps left out ({SWITCH}=0): {draws} draws of {programs} different pixel programs and {copies} \
             copies in this run"
        )
    })
}

#[cfg(test)]
mod device_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const R16_TYPELESS: u32 = 53;
    const D16: u32 = 55;

    fn depth(width: u64, height: u64, format: u32) -> Map {
        Map { flat: true, size: [width, height], format, samples: 1, flags: 6 }
    }

    #[test]
    fn a_lamps_map_is_a_small_square_of_16_bit_depth() {
        for size in [128, 256, 512, 768, 1024, 1536, 2048] {
            assert!(depth(size, size, R16_TYPELESS).of_a_lamp() && depth(size, size, D16).of_a_lamp(), "{size}");
        }
        for (what, other) in [
            ("the sun's", depth(2048, 8192, R16_TYPELESS)),
            ("the sun's, on a Series S", depth(1280, 5120, R16_TYPELESS)),
            ("a larger square", depth(4096, 4096, D16)),
            ("not square", depth(768, 384, D16)),
            ("the scene's", depth(2560, 1440, 19)),
            ("a small square of the scene's kind", depth(256, 256, 19)),
            ("16 bits with a stencil", depth(512, 512, 118)),
            ("32 bits", depth(768, 768, 39)),
            ("nothing", depth(0, 0, D16)),
            ("a colour texture", Map { flags: 5, ..depth(768, 768, R16_TYPELESS) }),
            ("several samples", Map { samples: 4, ..depth(768, 768, D16) }),
            ("a volume or a buffer", Map { flat: false, ..depth(768, 768, D16) }),
        ] {
            assert!(!other.of_a_lamp(), "{what}");
        }
    }

    #[test]
    fn only_a_draw_that_writes_the_depth_of_such_a_map_and_no_colour_is_a_lamps() {
        let lamps = depth(768, 768, R16_TYPELESS);
        assert!(draws_a_lamps(lamps, 0, || true, || true));
        assert!(!draws_a_lamps(lamps, 0, || true, || false), "a square map drawn by plain depth, of whatever it is");
        let asked = || panic!("asked for only where what is asked before it fits");
        assert!(!draws_a_lamps(depth(2048, 2048, D16), 0, || false, asked), "a rectangle over all of it: a mask, a copy");
        assert!(!draws_a_lamps(depth(1024, 1024, D16), 1, asked, asked), "a square of 1,024 with a colour target");
        assert!(!draws_a_lamps(depth(2048, 8192, R16_TYPELESS), 0, asked, asked), "the sun's, and far trees in it");
        assert!(!draws_a_lamps(depth(2560, 1440, 19), 3, asked, asked), "far trees in the scene");
    }

    /// A container with an output signature of these names, as the console's compiler writes it.
    pub(super) fn container(outputs: &[&str]) -> Vec<u8> {
        let mut part = Vec::new();
        let mut names = Vec::new();
        let words = |v: &mut Vec<u8>, w: &[u32]| w.iter().for_each(|w| v.extend(w.to_le_bytes()));
        words(&mut part, &[outputs.len() as u32, 8]);
        for (i, name) in outputs.iter().enumerate() {
            let at = 8 + 32 * outputs.len() + names.len();
            words(&mut part, &[0, at as u32, 0, 64, 3, i as u32, 15, 0]);
            names.extend(name.bytes().chain([0]));
        }
        part.extend(&names);
        part.resize(part.len().next_multiple_of(4), 0);
        let mut code = b"DXBC".to_vec();
        code.extend([0; 16]);
        words(&mut code, &[1, 36 + 8 + part.len() as u32, 1, 36]);
        code.extend(b"OSG1");
        words(&mut code, &[part.len() as u32]);
        code.extend(&part);
        code
    }

    #[test]
    fn a_program_says_in_its_outputs_that_it_writes_the_depth() {
        assert!(writes_depth(&container(&["SV_Depth"])));
        assert!(writes_depth(&container(&["SV_Target", "SV_DepthLessEqual"])));
        assert!(writes_depth(&container(&["sv_depth"])), "names are compared without their case");
        assert!(!writes_depth(&container(&["SV_Target"])));
        assert!(!writes_depth(&container(&["SV_Target", "SV_Coverage"])));
        assert!(!writes_depth(&container(&[])));
        assert!(!writes_depth(b"no container"));
        let cut = container(&["SV_Depth"]);
        assert!(!writes_depth(&cut[..cut.len() - 12]), "a signature cut short");
    }

    /// (No test sets the switch but those in a process of their own.)
    #[test]
    fn the_lamps_maps_are_drawn_unless_it_is_asked_for() {
        assert!(!left_out());
        assert_eq!(said(), None);
    }

    #[test]
    fn a_run_that_met_no_lamp_says_so_once() {
        assert!(tells_of_none(LONG_ENOUGH, 0));
        assert!(!tells_of_none(LONG_ENOUGH, 1) && !tells_of_none(LONG_ENOUGH - 1, 0) && !tells_of_none(LONG_ENOUGH + 1, 0));
        let text = told(true, 0, 0, Some(0)).expect("said");
        assert!(text.contains("none was met") && text.contains("says nothing"), "{text}");
    }

    #[test]
    fn a_lost_card_is_told_how_much_was_left_out() {
        assert_eq!(told(false, 0, 0, Some(0)), None, "nothing to say with the maps drawn");
        let text = told(true, 1200, 7, Some(31)).expect("said");
        for part in ["LEONIDA_LAMP_SHADOW_MAPS=0", "1200 draws", "31 different pixel programs", "7 copies"] {
            assert!(text.contains(part), "{part:?} in {text}");
        }
        assert!(told(true, 1, 0, None).expect("said").contains("some different"), "the list of programs is held elsewhere");
    }
}
