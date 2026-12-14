//! A vertex or mesh program's outputs its pipeline's pixel program does not declare, left out
//! (`LEONIDA_MESH_TRIM`).
//!
//! A mesh program's output storage on the card is taken per component (as measured on an RTX
//! 5070 Ti), and the translation declared every output the console's signature declares, whether
//! the pixel program of the pipeline reads it or not. With fewer components more mesh groups may
//! run at once: the frame-time gain is what the switch is measured for.
//!
//! `LEONIDA_MESH_TRIM=1`, in two parts, each exact:
//! - A pixel program declares only the input elements a read of its code reaches ([`left_out`]):
//!   every interpolation the console code holds (`v_interp_*`, VINTRP and VOP3 forms: center,
//!   centroid, sample, flat, the vertices' values), mapped to the host's elements as the lowering
//!   maps them (`lower.rs` `interp`: the halves of a 16-bit read through `packed_half`, a packed
//!   parameter of 16-bit pairs as one element, [`super::hpairs`]). A read under a branch counts:
//!   the lowering loads every input in the entry block. An element no read reaches leaves the
//!   signature whole; what stays keeps its row and columns. Decided from the program alone, so
//!   each pixel program is still one translation. A read the decision missed would fail the
//!   translation ("an input the signature lacks"), never read a wrong value. A pixel that reads
//!   every element it declares translates to the same bytes as with the switch off.
//! - A pipeline's vertex or mesh program runs a variant of its translation keeping only the
//!   arbitrary outputs its pixel program's translation declares, by semantic and index
//!   ([`kept_for`], [`super::translate_kept`]); with no pixel stage, none. Made and kept as the
//!   quad mask variant is (`leonida-gpu` `Shader::kept_translated`), one per set kept, so it is
//!   exact for every pairing, seen before or not. A producer that keeps every output runs its
//!   translation. Its stores to the outputs left out are gone (`export` stores nothing to an
//!   element the signature lacks), with what only they used. A mesh program's maxima are decided
//!   from its whole outputs, as without the variant.
//!
//! Never left out: system values (position, clip and cull distances, render-target and viewport
//! index; the pixel's own inputs from the rasterizer) and a mesh program's per-primitive outputs.
//! A pixel program replaced by hand-written code (`leonida-gpu` `shader_replace`) keeps its
//! producer whole, and a replaced producer has no variant: a narrowed pixel then links with a
//! producer declaring more (a subset of its outputs, by whole elements: what D3D12 links, and
//! what the GPU test draws with the debug layer on). Whole elements only: columns inside an
//! element stay as the console declares them.
//!
//! The setting is one of the translator's switches (`crate::SWITCHES`): part of the key of every
//! kept translation, so the two settings never share one; a variant's key takes the set it keeps
//! too. Plan: on by default once a measured gain on two cards shows, then the switch goes.

use std::sync::OnceLock;

use super::container::SigElement;
use super::hpairs::Packed;
use super::lower::Parts;
use crate::dxbc::{Container, FourCC};
use crate::io::Interp;
use crate::native::{HwStage, StageIo};

/// Whether pixel programs leave out the inputs their code never reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Every input the console's signature declares (as before).
    Off,
    /// Only the inputs a read of the code reaches.
    On,
}

/// The level `LEONIDA_MESH_TRIM` asks for.
pub fn level() -> Level {
    static LEVEL: OnceLock<Level> = OnceLock::new();
    *LEVEL.get_or_init(|| parse(std::env::var("LEONIDA_MESH_TRIM").ok().as_deref()))
}

/// `LEONIDA_MESH_TRIM`'s value: `1` on; anything else, unset included, off.
fn parse(value: Option<&str>) -> Level {
    match value.map(str::trim) {
        Some("1") => Level::On,
        _ => Level::Off,
    }
}

/// One line for the log at the start, when the switch is set.
pub fn summary() -> Option<String> {
    summary_of(std::env::var("LEONIDA_MESH_TRIM").ok().as_deref())
}

/// [`summary`] of the switch's value.
fn summary_of(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    Some(match parse(Some(value)) {
        Level::On => "LEONIDA_MESH_TRIM=1: pixel programs declare only the inputs their code reads; vertex and mesh programs keep only the outputs their pipeline's pixel program declares".to_owned(),
        Level::Off if value.is_empty() || value == "0" => "LEONIDA_MESH_TRIM: off".to_owned(),
        Level::Off => format!("LEONIDA_MESH_TRIM={value}: not a setting of this build (1: on); off"),
    })
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: the level, whatever the environment says.
    static TEST: std::cell::Cell<Option<Level>> = const { std::cell::Cell::new(None) };
}

/// The level every translation of this process takes, set by [`translate_with`] (0: none).
static FORCED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// For offline translation only (tests over a book of programs): every translation of this
/// process at `level`, whatever `LEONIDA_MESH_TRIM` says. A run never calls it: its shader cache
/// is keyed by the variable, not by this.
#[doc(hidden)]
pub fn translate_with(level: Level) {
    let forced = match level {
        Level::Off => 1,
        Level::On => 2,
    };
    FORCED.store(forced, std::sync::atomic::Ordering::Relaxed);
}

/// The level for the program being translated.
pub(super) fn current() -> Level {
    #[cfg(test)]
    if let Some(level) = TEST.get() {
        return level;
    }
    match FORCED.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Level::Off,
        2 => Level::On,
        _ => level(),
    }
}

/// For tests: the level on this thread (`None`: as the environment says); the old one.
#[cfg(test)]
pub(super) fn set_test(level: Option<Level>) -> Option<Level> {
    TEST.replace(level)
}

/// The arbitrary (no system value) outputs a vertex or mesh program keeps for a pipeline: each
/// one's semantic, in capitals, and index, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Kept(Vec<(String, u32)>);

impl Kept {
    /// The set of these (semantic, index) pairs.
    pub fn of(elements: impl IntoIterator<Item = (String, u32)>) -> Kept {
        let mut v: Vec<(String, u32)> = elements.into_iter().map(|(n, i)| (n.to_ascii_uppercase(), i)).collect();
        v.sort();
        v.dedup();
        Kept(v)
    }

    /// Its (semantic, index) pairs, in order.
    pub fn elements(&self) -> &[(String, u32)] {
        &self.0
    }

    /// Whether it holds the element of semantic `name` (in any case) and `index`.
    fn keeps(&self, name: &str, index: u32) -> bool {
        self.0.binary_search(&(name.to_ascii_uppercase(), index)).is_ok()
    }

    /// Bytes that tell one set from another (a translation's cache key takes them): the count,
    /// then each pair's semantic's length, its bytes and the index, little-endian.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = (self.0.len() as u32).to_le_bytes().to_vec();
        for (name, index) in &self.0 {
            out.extend((name.len() as u32).to_le_bytes());
            out.extend(name.as_bytes());
            out.extend(index.to_le_bytes());
        }
        out
    }
}

thread_local! {
    /// The outputs the vertex or mesh program being translated keeps ([`with_kept`]).
    static KEPT: std::cell::RefCell<Option<Kept>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` with vertex and mesh programs translated keeping only `kept` of their arbitrary
/// outputs ([`super::translate_kept`]).
pub(super) fn with_kept<R>(kept: &Kept, f: impl FnOnce() -> R) -> R {
    let was = KEPT.replace(Some(kept.clone()));
    let r = f();
    KEPT.set(was);
    r
}

/// The elements of a container's signature part (none without the part).
fn signature_of(dxil: &[u8], fourcc: FourCC) -> Result<Vec<SigElement>, crate::ShaderError> {
    let c = Container::parse(dxil)?;
    match c.part(fourcc) {
        Some(part) => super::signature(part.data),
        None => Ok(Vec::new()),
    }
}

/// What a vertex or mesh program translated as `producer` (its host container) keeps for a
/// pipeline whose pixel program's host container is `pixel` (none: a pipeline without one): of
/// its arbitrary outputs, those the pixel declares an input of the same semantic and index for.
/// `None` when that is every one of them (the producer runs its translation).
pub fn kept_for(producer: &[u8], pixel: Option<&[u8]>) -> Result<Option<Kept>, crate::ShaderError> {
    let named = |e: &SigElement| (e.name.to_ascii_uppercase(), e.index);
    let declared: Vec<(String, u32)> = match pixel {
        Some(ps) => signature_of(ps, FourCC::ISG1)?.iter().filter(|e| e.kind == 0).map(named).collect(),
        None => Vec::new(),
    };
    let outputs: Vec<(String, u32)> =
        signature_of(producer, FourCC::OSG1)?.iter().filter(|e| e.kind == 0 && e.row.is_some()).map(named).collect();
    let kept: Vec<(String, u32)> = outputs.iter().filter(|o| declared.contains(o)).cloned().collect();
    Ok((kept.len() < outputs.len()).then(|| Kept::of(kept)))
}

/// The elements of `side` (the program's console signature on the side the trim applies to: a
/// pixel's inputs, a producer's outputs) the translation leaves out, by index; a packed parameter
/// of 16-bit pairs (`packed`) whole or not at all. A pixel's with the switch on: the arbitrary
/// elements no read reaches ([`read_elements`]). A vertex or mesh program's translated keeping
/// some outputs ([`with_kept`]): the arbitrary ones not kept, a packed parameter by the element
/// it is named after. None otherwise.
pub(super) fn left_out(x: &Parts, side: &[SigElement], packed: &[Packed]) -> Vec<usize> {
    let arbitrary = |i: usize| side[i].kind == 0 && side[i].row.is_some();
    match x.native.stage {
        HwStage::Ps if current() == Level::On => {
            let read = read_elements(x, side, packed);
            (0..side.len()).filter(|&i| arbitrary(i) && !read[i]).collect()
        }
        HwStage::Vs | HwStage::Ms => {
            let Some(kept) = KEPT.with_borrow(Clone::clone) else {
                return Vec::new();
            };
            (0..side.len())
                .filter(|&i| {
                    let named = packed.iter().find(|p| p.elements.contains(&i)).map_or(i, |p| p.elements[0]);
                    arbitrary(i) && !kept.keeps(&side[named].name, side[named].index)
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Whether a read of the pixel program's code reaches each element of `console` (its console
/// input signature), as the lowering reads it (`lower.rs` `interp`): a parameter of 16-bit pairs
/// that travels packed (`packed`) is one element (all of its elements, when a read reaches one);
/// a 16-bit read the elements of its dword's halves, through `packed_half` where the stage data
/// packs two rows per dword (both halves: one element holds a dword's two halves, `packed_layout`,
/// so a read of one half reaches no other element); a 32-bit read its row and channel. Every
/// interpolation of the code counts, wherever it is.
fn read_elements(x: &Parts, console: &[SigElement], packed: &[Packed]) -> Vec<bool> {
    let mut read = vec![false; console.len()];
    let StageIo::Ps { inputs: entries, .. } = &x.native.io else {
        return vec![true; console.len()];
    };
    let at = |row: u8, col: u8| {
        console.iter().position(|e| e.row == Some(u32::from(row)) && col >= e.col && col < e.col + e.cols)
    };
    let packs = super::lower::input_packs(&x.native.io, console);
    for (_, interp) in &x.io.interps {
        let (Interp::Interpolated { attribute, .. } | Interp::Vertex { attribute, .. } | Interp::Weighted { attribute }) = *interp;
        if let Some(p) = packed.iter().find(|p| p.row == attribute.row) {
            for &i in &p.elements {
                read[i] = true;
            }
            continue;
        }
        let reached: Vec<(u8, u8)> = match entries.iter().find(|i| i.row == attribute.row && i.fp16) {
            Some(entry) => {
                let dword = 2 * attribute.channel;
                [dword, dword + 1]
                    .into_iter()
                    .filter_map(|h| {
                        if entry.pack2 {
                            super::lower::packed_half(console, &packs, attribute.row, h)
                        } else {
                            h.is_multiple_of(2).then_some((attribute.row, h / 2))
                        }
                    })
                    .collect()
            }
            None => vec![(attribute.row, attribute.channel)],
        };
        for (row, col) in reached {
            if let Some(i) = at(row, col) {
                read[i] = true;
            }
        }
    }
    for p in packed {
        if p.elements.iter().any(|&i| read[i]) {
            for &i in &p.elements {
                read[i] = true;
            }
        }
    }
    read
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_as_documented() {
        assert_eq!(parse(None), Level::Off);
        assert_eq!(parse(Some("")), Level::Off);
        assert_eq!(parse(Some("0")), Level::Off);
        assert_eq!(parse(Some("1")), Level::On);
        assert_eq!(parse(Some(" 1 ")), Level::On);
        assert_eq!(parse(Some("2")), Level::Off);
        assert_eq!(parse(Some("on")), Level::Off);
    }

    #[test]
    fn summaries_read_as_documented() {
        assert_eq!(summary_of(None), None);
        assert!(summary_of(Some("1")).is_some_and(|s| s.contains("LEONIDA_MESH_TRIM=1")));
        for off in ["0", "", " 0 "] {
            assert_eq!(summary_of(Some(off)).as_deref(), Some("LEONIDA_MESH_TRIM: off"), "{off:?}");
        }
        assert!(summary_of(Some("2")).is_some_and(|s| s.contains("not a setting")));
    }

    /// The key bytes tell every set apart, the empty one included, and do not depend on the order
    /// or the case the pairs were given in.
    #[test]
    fn kept_bytes_tell_the_sets_apart() {
        let of = |v: &[(&str, u32)]| Kept::of(v.iter().map(|&(n, i)| (n.to_owned(), i)));
        let sets = [
            of(&[]),
            of(&[("TEXCOORD", 0)]),
            of(&[("TEXCOORD", 1)]),
            of(&[("TEXCOORD", 0), ("TEXCOORD", 1)]),
            of(&[("TEXCOORD0", 1)]),
            of(&[("COLOR", 0)]),
        ];
        let bytes: Vec<Vec<u8>> = sets.iter().map(Kept::bytes).collect();
        for (a, x) in bytes.iter().enumerate() {
            for (b, y) in bytes.iter().enumerate() {
                assert_eq!(a == b || sets[a] == sets[b], x == y, "{:?} {:?}", sets[a], sets[b]);
            }
        }
        assert_eq!(of(&[("texcoord", 1), ("COLOR", 0)]).bytes(), of(&[("COLOR", 0), ("TEXCOORD", 1)]).bytes());
        assert!(!of(&[]).bytes().is_empty());
    }
}
