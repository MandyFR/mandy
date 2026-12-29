//! 16-bit values that a mesh program hands on as the console packs them, two to a dword.
//!
//! The console's mesh and pixel programs pass such values two to a dword of a parameter ([`super::lower::packed_layout`]). In a program's usual
//! form each is a 32-bit component of its own: the mesh program widens it, the pixel program narrows it again. NVIDIA's cards keep room for
//! every component a mesh program declares, so its 16-bit values take twice the room they need. In the packed form ([`with`]) a parameter that
//! holds whole rows of 16-bit values and nothing else is one element of whole numbers, one component a dword, constant over the triangle: the
//! mesh program hands the dwords on as they are, and the pixel program weighs the halves of the three corners itself, by the barycentrics of
//! the console's own read. (The classic renderer's `emit/hpairs.rs` does the same; `docs/design.md` has what was measured there.)
//!
//! **The two halves of a pair cannot disagree.** Each side goes by its own console signature and stage data alone. The element's name is a
//! digest of what is in it and where ([`name`]): the name, number, place and width of every value. D3D12 joins a mesh and a pixel program by the
//! names of their values, so two forms that lay a parameter out differently, or a packed form and a usual one, make no pipeline at all. The
//! renderer looks at the same names before it takes such a pair (`render/pack.rs`, `render/pipelines.rs`).
//!
//! Only for triangles, and for targets of one sample a pixel: DXIL has one barycentric element for each kind of interpolation, so where a program
//! reads two places within a pixel, the second goes by the first one's element, which with several samples would be another place.
use std::cell::Cell;
use std::collections::HashMap;

use super::container::SigElement;
use super::lower::{half_outputs, input_packs, packed_layout};
use super::{signature as elements_of, translated_program};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};
use crate::native::StageIo;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` with this thread's mesh and pixel programs in the packed form.
pub fn with<T>(f: impl FnOnce() -> T) -> T {
    let before = ON.replace(true);
    let out = f();
    ON.set(before);
    out
}

/// By the first row of a packed parameter: its element's place in the signature, and its dwords.
pub(super) type Places = HashMap<u8, (usize, u8)>;

/// A parameter that travels packed.
#[derive(Debug, PartialEq, Eq)]
struct Packed {
    row: u8,
    dwords: u8,
    /// Its values: the dword each begins at, and its place in the console's signature.
    values: Vec<(u8, usize)>,
}

/// The parameters of `console` (what a program hands on, or takes) that can travel packed.
fn packed(io: &StageIo, console: &[SigElement]) -> Vec<Packed> {
    let mut packs: Vec<(u8, Option<u8>)> = match io {
        StageIo::Vs { .. } | StageIo::Ms(_) => half_outputs(io, console).into_iter().filter(|(_, h)| h.0).map(|(r, h)| (r, h.1)).collect(),
        StageIo::Ps { .. } => input_packs(io, console),
        _ => return Vec::new(),
    };
    // (One partner for each first row, as `packed_layout` takes it.)
    packs.sort_unstable();
    packs.dedup_by_key(|p| p.0);
    let mut out = Vec::new();
    for (row, mut of) in packed_layout(console, &packs) {
        let partner = packs.iter().find(|p| p.0 == row).and_then(|p| p.1);
        let own = |e: &SigElement| e.row.is_some_and(|r| r == u32::from(row) || partner.is_some_and(|b| r == u32::from(b)));
        of.sort_unstable();
        let at = |r: u8, col: u8| console.iter().position(|e| e.row == Some(u32::from(r)) && e.col == col);
        let Some(values) = of.iter().map(|&(dword, r, col, _)| Some((dword, at(r, col)?))).collect::<Option<Vec<_>>>() else { continue };
        // Whole rows of 16-bit values, and nothing from another row.
        let whole = !values.is_empty()
            && values.iter().all(|&(_, i)| console[i].half && console[i].kind == 0 && own(&console[i]))
            && (0..console.len()).all(|i| !own(&console[i]) || values.iter().any(|v| v.1 == i));
        if whole {
            let dwords = of.iter().map(|&(dword, .., cols)| dword + cols.div_ceil(2)).max().unwrap_or(0);
            out.push(Packed { row, dwords, values });
        }
    }
    out
}

/// The 16-bit values a pixel program declares and never reads (their places). The packed form leaves them out: the mesh program may have them inside
/// an element of another name.
fn unread(io: &StageIo, console: &[SigElement]) -> Vec<usize> {
    let StageIo::Ps { inputs, .. } = io else { return Vec::new() };
    let layout = packed_layout(console, &input_packs(io, console));
    let at = |e: &SigElement, r: u8| e.row == Some(u32::from(r));
    let read = |e: &SigElement| inputs.iter().any(|i| at(e, i.row)) || layout.iter().flat_map(|p| &p.1).any(|&(_, r, col, _)| at(e, r) && e.col == col);
    (0..console.len()).filter(|&i| console[i].half && console[i].kind == 0 && console[i].row.is_some() && !read(&console[i])).collect()
}

/// What the element of `p` is called: a digest of its values, each with its place and width, in letters (a number at the end of a name is another
/// thing to D3D12).
fn name(p: &Packed, console: &[SigElement]) -> String {
    let mut digest = blake3::Hasher::new();
    for &(dword, i) in &p.values {
        let e = &console[i];
        digest.update(e.name.to_ascii_uppercase().as_bytes()).update(&[0, dword, e.cols]).update(&e.index.to_le_bytes());
    }
    let digest = digest.finalize();
    let letters = digest.as_bytes()[..8].iter().flat_map(|b| [b >> 4, b & 15]).map(|n| char::from(b'A' + n));
    format!("HALVES_{}", letters.collect::<String>())
}

/// `console` as a program of this thread declares it, with the places of the packed parameters; none where that is as it stands.
pub(super) fn signature(io: &StageIo, console: &[SigElement]) -> Option<(Vec<SigElement>, Places)> {
    if ON.get() { form(io, console) } else { None }
}

fn form(io: &StageIo, console: &[SigElement]) -> Option<(Vec<SigElement>, Places)> {
    let (all, unread) = (packed(io, console), unread(io, console));
    if all.is_empty() && unread.is_empty() {
        return None;
    }
    let gone = |i: usize| unread.contains(&i) || all.iter().any(|p| p.values.iter().any(|v| v.1 == i));
    let mut out: Vec<SigElement> = (0..console.len()).filter(|&i| !gone(i)).map(|i| console[i].clone()).collect();
    let mut places = Places::new();
    for p in &all {
        places.insert(p.row, (out.len(), p.dwords));
        out.push(SigElement { name: name(p, console), index: 0, kind: 0, comp: 5, interp: 1, row: Some(u32::from(p.row)), col: 0, cols: p.dwords, usage: 0, half: false });
    }
    Some((out, places))
}

/// Whether the mesh or pixel program of `container` has a packed form that is not its usual one.
pub fn has(container: &[u8]) -> Result<bool, ShaderError> {
    let c = Container::parse(container)?;
    let native = translated_program(&c)?;
    let part = match native.io {
        StageIo::Ms(_) => FourCC::OSG1,
        StageIo::Ps { .. } => FourCC::ISG1,
        _ => return Ok(false),
    };
    let console = c.part(part).map_or_else(|| Ok(Vec::new()), |p| elements_of(p.data))?;
    Ok(form(&native.io, &console).is_some())
}

#[cfg(test)]
#[path = "packed_tests.rs"]
mod tests;
