//! The console's 16-bit attribute pairs kept packed between stages (`LEONIDA_HALF_PAIRS`).
//!
//! The console exports a vertex or mesh program's 16-bit attributes two per dword of a parameter
//! (`VsOutput::pack2`, laid out as `lower.rs` `packed_layout` says), and its pixel programs read
//! them so. The host signature otherwise declares every 16-bit value a 32-bit component of its own:
//! the export splits each dword and widens each half, the pixel narrows it back. A mesh program's
//! output storage on the card is taken per component (as measured on an RTX 5070 Ti), so its 16-bit
//! outputs take twice the room they would packed; that fewer components let more mesh groups run at
//! once and gain frame time is the hypothesis this switch is measured for.
//!
//! `LEONIDA_HALF_PAIRS=1`: such a parameter travels as it is: one u32 component per console dword,
//! in one element named after the element at the parameter's first dword, at the parameter's first
//! row, declared constant (nointerpolation); the other rows of the parameter are left out of the
//! signature. The export stores the dword's bits. The pixel reads a whole dword flat
//! (`v_interp_mov_f32` P0) as it is, bit-exact, from the provoking vertex as before; it
//! interpolates a half from the three vertices' dwords (`attributeAtVertex`), each half widened as
//! the console widens it, weighed by the barycentrics of the console's own read (`SV_Barycentrics`
//! of its mode: perspective or not, center, centroid or sample), and rounds the sum to 16 bits as
//! before. DXIL takes one barycentrics element of each kind, so a second mode of the same kind
//! reads the first one's element: the same on a target of one sample a pixel, not under MSAA (where
//! a sample read folded into a center element no longer makes the program run per sample). This
//! holds for every barycentrics read, with the switch off too (`lower.rs` `barycentric`): off, such
//! a program had two elements of one kind before, which DXIL refuses. Its values then depend on the
//! driver's barycentrics and per-vertex reads: on an RTX 3090 they are the host's own interpolation
//! to the bit; WARP's barycentrics are wrong at a slant. On a line the third barycentric is 0 and
//! the DXC docs do not say what `attributeAtVertex(2)` gives there (on a point, vertices 1 and 2):
//! a pair interpolated on a line or a point is not covered. A read of a packed dword the pixel path
//! does not take (a vertex difference, `v_interp_p1ll_f16` P10/P20, or a flat read of a high half)
//! fails the program's translation; the book has none. Off by default.
//!
//! Both sides decide from their own console signature and stage data, the same way ([`packed`]): a
//! parameter packs when it holds whole rows of 16-bit values and nothing else (each of its rows is
//! wholly in it, so the rows it leaves out are empty). Not from the interpolation modes, which each
//! program's PSV0 declares for itself and D3D12 does not require to match: the pixel weighs each
//! read as that read asks. The two sides agree when both declare the same elements in the
//! parameter's rows and nothing from another row goes into it. A producer declaring an element
//! there that its pixel does not (legal on the console, which reads the dwords alike) packs nothing
//! where the pixel packs, and their pipeline does not link with the switch on: on a book of the
//! title's pipelines none does, every one links packed as it does unpacked
//! (`tests/half_pairs_book.rs`, the guard). A pixel program replaced by hand-written code
//! (`leonida-gpu` `shader_replace`) declares the unpacked layout: a producer that packs a parameter
//! it declares does not link with it either (in the book, no producer of a replaced pixel packs).
//! The pixel also leaves out the 16-bit inputs its signature declares but no read of its stage data
//! reaches ([`unread`]), which a producer may have packed into another element.
//!
//! The setting is one of the translator's switches (`crate::SWITCHES`): part of the key of every
//! kept translation, so the two settings never share one. Plan: on by default once a measured gain
//! on two cards shows, then the switch goes.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::container::SigElement;
use crate::native::StageIo;

/// Which 16-bit pairs travel packed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// None: every 16-bit value a 32-bit component of its own (as before).
    Off,
    /// Every parameter of whole 16-bit rows.
    On,
}

/// The level `LEONIDA_HALF_PAIRS` asks for.
pub fn level() -> Level {
    static LEVEL: OnceLock<Level> = OnceLock::new();
    *LEVEL.get_or_init(|| parse(std::env::var("LEONIDA_HALF_PAIRS").ok().as_deref()))
}

/// `LEONIDA_HALF_PAIRS`'s value: `1` packs the pairs; anything else, unset included, none.
fn parse(value: Option<&str>) -> Level {
    match value.map(str::trim) {
        Some("1") => Level::On,
        _ => Level::Off,
    }
}

/// One line for the log at the start, when the switch is set.
pub fn summary() -> Option<String> {
    summary_of(std::env::var("LEONIDA_HALF_PAIRS").ok().as_deref())
}

/// [`summary`] of the switch's value.
fn summary_of(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    Some(match parse(Some(value)) {
        Level::On => "LEONIDA_HALF_PAIRS=1: the 16-bit attribute pairs travel packed, one u32 per console dword; the pixel interpolates them from their vertices".to_owned(),
        Level::Off if value.is_empty() || value == "0" => "LEONIDA_HALF_PAIRS: off".to_owned(),
        Level::Off => format!("LEONIDA_HALF_PAIRS={value}: not a setting of this build (1: on); off"),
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
/// process at `level`, whatever `LEONIDA_HALF_PAIRS` says. A run never calls it: its shader cache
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

/// A console parameter of 16-bit pairs that travels packed: one u32 element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Packed {
    /// Its first row (its stage-data entry's): the host element's row.
    pub row: u8,
    /// The console dwords it uses: the host element's columns, from column 0.
    pub dwords: u8,
    /// The console signature's elements it holds (indices), the one at dword 0 first: it names
    /// the host element.
    pub elements: Vec<usize>,
}

/// The parameters of `console` (a stage's console signature: a producer's outputs, a pixel's
/// inputs) that travel packed at `level`.
pub(super) fn packed(io: &StageIo, console: &[SigElement], level: Level) -> Vec<Packed> {
    if level == Level::Off {
        return Vec::new();
    }
    let packs: Vec<(u8, Option<u8>)> = match io {
        StageIo::Vs { .. } | StageIo::Ms(_) => super::lower::half_outputs(io, console)
            .into_iter()
            .filter(|(_, h)| h.0)
            .map(|(r, h)| (r, h.1))
            .collect(),
        StageIo::Ps { .. } => super::lower::input_packs(io, console),
        _ => return Vec::new(),
    };
    // One partner per first row, as `packed_layout` takes it.
    let mut packs = packs;
    packs.sort_unstable();
    packs.dedup_by_key(|p| p.0);
    let at = |r: u8, col: u8| console.iter().position(|e| e.row == Some(u32::from(r)) && e.col == col);
    let mut out = Vec::new();
    for (a, mut of) in super::lower::packed_layout(console, &packs) {
        // Its rows: the first and the partner the metadata pairs with it.
        let b = packs.iter().find(|p| p.0 == a).and_then(|p| p.1);
        let own = |r: Option<u32>| r.is_some_and(|r| r == u32::from(a) || b.is_some_and(|b| r == u32::from(b)));
        of.sort_by_key(|p| p.0);
        let Some(elements) = of.iter().map(|&(_, r, col, _)| at(r, col)).collect::<Option<Vec<usize>>>() else {
            continue;
        };
        // Whole rows of 16-bit values and nothing else: each element a 16-bit value of one of
        // its rows, and every element of those rows in it.
        let whole = !elements.is_empty()
            && elements.iter().all(|&i| console[i].half && console[i].kind == 0 && own(console[i].row))
            && (0..console.len()).all(|i| !own(console[i].row) || elements.contains(&i));
        // Not the interpolation modes: each program's PSV0 declares its own, and D3D12 does not
        // require them to match (the pixel weighs each read as that read asks).
        if whole {
            let dwords = of.iter().map(|&(d, _, _, cols)| d + cols.div_ceil(2)).max().unwrap_or(0);
            out.push(Packed { row: a, dwords, elements });
        }
    }
    out
}

/// A pixel program's 16-bit inputs that no read of its stage data reaches (`console`, its
/// console signature: rows no entry names, elements no parameter's layout places), indices. With
/// the pairs packed they are left out of its signature: the producer may pack them into an
/// element named after another, and a pixel input no producer output gives does not link.
pub(super) fn unread(io: &StageIo, console: &[SigElement]) -> Vec<usize> {
    let StageIo::Ps { inputs, .. } = io else {
        return Vec::new();
    };
    let layout = super::lower::packed_layout(console, &super::lower::input_packs(io, console));
    let at = |e: &SigElement, r: u8| e.row == Some(u32::from(r));
    let read = |e: &SigElement| {
        inputs.iter().any(|i| at(e, i.row)) || layout.iter().flat_map(|p| &p.1).any(|&(_, r, col, _)| at(e, r) && e.col == col)
    };
    (0..console.len())
        .filter(|&i| console[i].half && console[i].kind == 0 && console[i].row.is_some() && !read(&console[i]))
        .collect()
}

/// The host signature of `console` with each of `packed` one u32 element (its rows' elements
/// left out) and the elements `unread` left out, and where each packed one is: by first row,
/// (element index, dwords).
pub(super) fn host_signature(console: &[SigElement], packed: &[Packed], unread: &[usize]) -> (Vec<SigElement>, HashMap<u8, (usize, u8)>) {
    let gone: Vec<usize> = packed.iter().flat_map(|p| p.elements.iter().copied()).chain(unread.iter().copied()).collect();
    let mut out: Vec<SigElement> = (0..console.len())
        .filter(|i| !gone.contains(i))
        .map(|i| console[i].clone())
        .collect();
    let mut at = HashMap::new();
    for p in packed {
        let lead = &console[p.elements[0]];
        at.insert(p.row, (out.len(), p.dwords));
        out.push(SigElement {
            name: lead.name.clone(),
            index: lead.index,
            kind: 0,
            comp: 5,
            interp: 1,
            row: Some(u32::from(p.row)),
            col: 0,
            cols: p.dwords,
            usage: 0,
            half: false,
        });
    }
    (out, at)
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
        assert!(summary_of(Some("1")).is_some_and(|s| s.contains("travel packed")));
        // `0` (and empty) is the plain way to say off.
        for off in ["0", "", " 0 "] {
            assert_eq!(summary_of(Some(off)).as_deref(), Some("LEONIDA_HALF_PAIRS: off"), "{off:?}");
        }
        assert!(summary_of(Some("2")).is_some_and(|s| s.contains("not a setting")));
    }
}
