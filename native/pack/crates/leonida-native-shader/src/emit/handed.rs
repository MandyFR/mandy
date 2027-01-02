//! Pairs of a mesh and a pixel program that hand on only what is read. A host's mesh program may hand on 32 rows and 32 KB in all; some of
//! the console's hand on more. Behind a mesh program D3D12 finds a pixel program's values by their names, and wants each with as many
//! components as are handed on. So both can be made with what the pixel program reads alone ([`read`], [`with`]): a value nobody reads is
//! left out, any other goes as far as its last component that is read. With nothing read the position alone is handed on, for passes
//! without a pixel program.
//!
//! Metal (a Mac, behind D3DMetal) lays the same values out in more room than D3D12 counts, and how much hangs on their order. There a mesh program
//! that is too much as it stands declares them in the order that takes the least, and where that is not enough without the clip distances that never
//! clip ([`for_metal`]).
use std::cell::RefCell;
use std::collections::HashMap;

use super::container::{MESH_OUTPUT_LIMIT, SigElement, mesh_output_bytes};
use super::signature;
use crate::dxbc::{Container, FourCC};
use crate::native::StageIo;
use crate::ShaderError;

/// The rows a program may hand on.
const ROWS: usize = 32;
/// The most a mesh program may hand on to Metal, in bytes as [`metal_bytes`] counts them.
const METAL_LIMIT: u32 = 32 << 10;
/// Kinds of values (`SigElement::kind`).
const POSITION: u8 = 3;
const CLIP_DISTANCE: u8 = 6;

/// A value between two programs, and how many components it has; or how many are read, counted from the first to the last of those.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Value {
    name: String,
    index: u32,
    cols: u8,
}

thread_local! {
    static READ: RefCell<Option<Vec<Value>>> = const { RefCell::new(None) };
}

/// The values of its own (not the hardware's) that a translated pixel program (its PC container) reads.
pub fn read(code: &[u8]) -> Result<Vec<Value>, ShaderError> {
    use crate::dxbc::u32_at;
    let c = Container::parse(code)?;
    let Some(part) = c.part(FourCC::ISG1) else { return Ok(Vec::new()) };
    let first = u32_at(part.data, 4)? as usize;
    let mut out = Vec::new();
    for (e, i) in signature(part.data)?.into_iter().zip(0..).filter(|(e, _)| e.kind == 0) {
        // (Behind the columns of the row the value has: those of them that are read.)
        let read = part.data.get(first + 32 * i + 25).ok_or(ShaderError::Malformed("truncated"))? >> e.col;
        if read != 0 {
            out.push(Value { name: e.name.to_ascii_lowercase(), index: e.index, cols: 8 - read.leading_zeros() as u8 });
        }
    }
    Ok(out)
}

/// The values of its own the console's program in `container` hands on (`outputs`) or takes, sorted.
pub fn declared(container: &[u8], outputs: bool) -> Result<Vec<Value>, ShaderError> {
    let c = Container::parse(container)?;
    let part = c.part(if outputs { FourCC::OSG1 } else { FourCC::ISG1 });
    let all = part.map_or_else(|| Ok(Vec::new()), |p| signature(p.data))?;
    let mut out: Vec<_> = all.into_iter().filter(|e| e.kind == 0).map(|e| Value { name: e.name.to_ascii_lowercase(), index: e.index, cols: e.cols }).collect();
    out.sort();
    Ok(out)
}

/// Runs `f` with this thread's mesh programs handing on, and its pixel programs taking, only what stands in `read` and what the hardware
/// takes or makes.
pub fn with<T>(read: Vec<Value>, f: impl FnOnce() -> T) -> T {
    // (As [`crate::switched`] has it, for one that is read in its place.)
    struct Before(Option<Vec<Value>>);
    impl Drop for Before {
        fn drop(&mut self) {
            READ.set(self.0.take());
        }
    }
    let _before = Before(READ.replace(Some(read)));
    f()
}

/// Whether the mesh program of `container` hands on more than a host's may, however few vertices and primitives it is given.
pub fn too_much(container: &[u8]) -> Result<bool, ShaderError> {
    let c = Container::parse(container)?;
    let native = super::translated_program(&c)?;
    let StageIo::Ms(ms) = &native.io else { return Ok(false) };
    let of = |part| c.part(part).map_or_else(|| Ok(Vec::new()), |p| signature(p.data));
    let (mut outputs, mut prims) = (of(FourCC::OSG1)?, of(FourCC::PSG1)?);
    if let Some((packed, _)) = super::packed::signature(&native.io, &outputs) {
        outputs = packed;
    }
    prims.retain(|e| !matches!(e.kind, 10 | 30));
    let rows = outputs.iter().filter_map(|e| e.row).max().map_or(0, |r| r as usize + 1);
    let bytes = mesh_output_bytes(&outputs, &prims, ms.max_vertices.min(ms.threads), ms.max_primitives.min(ms.threads));
    Ok(rows > ROWS || bytes > MESH_OUTPUT_LIMIT)
}

/// What the mesh program of `container` hands on for a pixel program that reads `read`: the place of each value in its signature, and how many
/// components. Pixel programs for which it is the same can share a form.
pub fn columns(container: &[u8], read: &[Value]) -> Result<Vec<(u32, u8)>, ShaderError> {
    let c = Container::parse(container)?;
    let outputs = c.part(FourCC::OSG1).map_or_else(|| Ok(Vec::new()), |p| signature(p.data))?;
    Ok(outputs.iter().zip(0..).filter_map(|(e, i)| find(e, read).map(|r| (i, r.cols))).collect())
}

fn find<'r>(e: &SigElement, read: &'r [Value]) -> Option<&'r Value> {
    read.iter().find(|r| e.kind == 0 && r.index == e.index && r.name.eq_ignore_ascii_case(&e.name))
}

/// `elements` with only what is read of them, and where each went.
fn cut(elements: &[SigElement], read: &[Value]) -> (Vec<SigElement>, Places) {
    let (mut out, mut places) = (Vec::new(), Vec::new());
    for e in elements {
        let mut kept = e.clone();
        if e.kind == 0 {
            // (A value of which more is read than there is stays as it is: the renderer then says that the two do not fit.)
            let Some(r) = find(e, read) else {
                places.push(None);
                continue;
            };
            kept.cols = r.cols.min(e.cols);
        }
        places.push(Some(out.len()));
        out.push(kept);
    }
    (out, places)
}

/// Where the value at each place of the full signature goes; none for one that is left out.
pub(super) type Places = Vec<Option<usize>>;

/// `outputs` as this thread's mesh programs hand them on, with their places. None where nothing is to be left out.
pub(super) fn kept(outputs: &[SigElement]) -> Option<(Vec<SigElement>, Places)> {
    READ.with_borrow(|read| {
        let (mut out, places) = cut(outputs, read.as_ref()?);
        closed_up(&mut out);
        Some((out, places))
    })
}

/// `inputs` as this thread's pixel programs take them, still in their rows, by which the code finds them. None where nothing is to be left out.
pub(super) fn read_alone(inputs: &[SigElement]) -> Option<Vec<SigElement>> {
    READ.with_borrow(|read| Some(cut(inputs, read.as_ref()?).0))
}

/// Gives the rows in use the numbers from nought on, so that none is past what a host's program may have.
pub(super) fn closed_up(elements: &mut [SigElement]) {
    let mut rows: Vec<u32> = elements.iter().filter_map(|e| e.row).collect();
    rows.sort_unstable();
    rows.dedup();
    for e in elements {
        e.row = e.row.map(|r| rows.partition_point(|&x| x < r) as u32);
    }
}

/// `outputs`, a corner's values, in the order that takes Metal (a Mac) the least room, each in a row of its own, with their places: for a mesh
/// program of these many corners and triangles (`prims`: a triangle's values) that Metal takes in that order and not as it stands. Where the order
/// is not enough, with as many components of each as there is a use for (`reach`: [`super::clip::reach`]). None for any other. A pixel program behind
/// a mesh program finds its values by their names, and need not name the distances it is clipped by, so it stays as it is.
pub(super) fn for_metal(
    outputs: &[SigElement],
    prims: &[SigElement],
    corners: u32,
    triangles: u32,
    reach: impl FnOnce() -> Vec<u8>,
) -> Option<(Vec<SigElement>, Places)> {
    let takes = |elements: &[SigElement]| metal_bytes(elements) * corners.next_multiple_of(4) + metal_bytes(prims) * triangles <= METAL_LIMIT;
    if takes(outputs) {
        return None;
    }
    let whole = in_order(outputs, &outputs.iter().map(|e| e.cols).collect::<Vec<_>>());
    if takes(&whole.0) {
        return Some(whole);
    }
    let reached = in_order(outputs, &reach());
    takes(&reached.0).then_some(reached)
}

/// `outputs` with the first `cols` components of each (one with none is left out), in the order that takes Metal the least room, with their places.
fn in_order(outputs: &[SigElement], cols: &[u8]) -> (Vec<SigElement>, Places) {
    let kept: Vec<(usize, SigElement)> =
        outputs.iter().zip(cols).enumerate().filter(|(_, (_, cols))| **cols > 0).map(|(i, (e, &cols))| (i, SigElement { cols, ..e.clone() })).collect();
    // By their components, those of the program's own that have a row; the last of a list goes first.
    let mut left: [Vec<&(usize, SigElement)>; 4] = Default::default();
    let moved = |e: &SigElement| e.row.is_some() && e.kind != POSITION;
    kept.iter().rev().filter(|k| moved(&k.1)).for_each(|k| left[usize::from(k.1.cols) - 1].push(k));
    let mut order: Vec<_> = kept.iter().filter(|k| k.1.row.is_some() && !moved(&k.1)).collect();
    let (mut at, mut known) = (metal_first(kept.iter().map(|k| &k.1)), HashMap::new());
    while let Some(next) = least(at, left.each_ref().map(|l| l.len() as u8), &mut known).1 {
        order.extend(left[next].pop());
        at = metal_after(at, next as u8 + 1);
    }
    order.extend(kept.iter().filter(|k| k.1.row.is_none()));
    let mut places = vec![None; outputs.len()];
    let mut out = Vec::new();
    for ((i, e), row) in order.into_iter().zip(0..) {
        places[*i] = Some(out.len());
        out.push(SigElement { row: e.row.map(|_| row), col: 0, ..e.clone() });
    }
    (out, places)
}

/// Where a corner ends that is laid out up to `at` and has these many values of one, two, three and four components left, in the order that ends
/// first; and of how many components (less one) the next is in it.
fn least(at: u32, left: [u8; 4], known: &mut HashMap<(u32, [u8; 4]), (u32, Option<usize>)>) -> (u32, Option<usize>) {
    if let Some(&found) = known.get(&(at, left)) {
        return found;
    }
    let mut found = (at, None);
    for next in (0..4).rev().filter(|&n| left[n] > 0) {
        let mut rest = left;
        rest[next] -= 1;
        let (end, _) = least(metal_after(at, next as u8 + 1), rest, known);
        if found.1.is_none() || end < found.0 {
            found = (end, Some(next));
        }
    }
    known.insert((at, left), found);
    found
}

/// The bytes of one corner, or triangle, with these values as Metal lays them out: its place first, wherever it stands, 16 more where there are clip
/// distances, then each of the others in the order they are declared in. (WinMac's rule, which measured it: docs/macos.md.)
fn metal_bytes(elements: &[SigElement]) -> u32 {
    elements.iter().filter(|e| e.row.is_some() && e.kind != POSITION).fold(metal_first(elements.iter()), |at, e| metal_after(at, e.cols))
}

/// The bytes before the first value but the place.
fn metal_first<'e>(elements: impl Iterator<Item = &'e SigElement> + Clone) -> u32 {
    16 * [POSITION, CLIP_DISTANCE].into_iter().filter(|&kind| elements.clone().any(|e| e.row.is_some() && e.kind == kind)).count() as u32
}

/// The end of a value of `cols` components behind `at`: it stands at a multiple of its own size.
fn metal_after(at: u32, cols: u8) -> u32 {
    let size = 4 * u32::from(cols);
    at.next_multiple_of(size) + size
}

#[cfg(test)]
mod tests {
    use super::*;

    /// P: the place, C: clip distances, a number: a value of so many components; each in the row of its number, a plus sign puts it in the row of
    /// the one before it, a minus sign in none.
    fn values(what: &str) -> Vec<SigElement> {
        let mut out: Vec<SigElement> = Vec::new();
        for (word, index) in what.split_whitespace().zip(0..) {
            let (kind, cols) = match word.trim_start_matches(['+', '-']).split_at(1) {
                ("P", _) => (3, 4),
                ("C", n) => (6, n.parse().unwrap()),
                (n, _) => (0, n.parse().unwrap()),
            };
            let (row, col) = match (word.as_bytes()[0], out.last()) {
                (b'-', _) => (None, 0),
                (b'+', Some(e)) => (e.row, e.col + e.cols),
                _ => (Some(index), 0),
            };
            out.push(SigElement { name: "V".into(), index, kind, comp: 9, interp: 2, row, col, cols, usage: 0, half: false });
        }
        out
    }

    /// Each value with all its components.
    fn whole(values: &[SigElement]) -> Vec<u8> {
        values.iter().map(|e| e.cols).collect()
    }

    /// The sizes Metal says itself, by WinMac's measurements (`mesh_size.rs`: docs/macos.md).
    #[test]
    fn a_corners_values_are_counted_as_metal_lays_them_out() {
        for (what, bytes) in [
            ("", 0), ("P", 16), ("P 1", 20), ("P 3", 36), ("P 3 4", 64), ("P 4 3", 48), ("P 1 4 1 4", 80), ("4 P 3", 48), ("P 2 1", 28), ("P 1 2", 32),
            ("P 3 +1", 40), ("P C1", 36), ("P C4 4", 64), ("P 4 4 4 4 C4", 112), ("3 4", 32), ("P -4", 16),
        ] {
            assert_eq!(metal_bytes(&values(what)), bytes, "{what}");
        }
    }

    /// Of all orders the one found takes the least, by trying them all.
    #[test]
    fn metals_order_wastes_the_least_there_is_to_waste() {
        fn least(done: &mut Vec<SigElement>, left: &[SigElement]) -> u32 {
            if left.is_empty() {
                return metal_bytes(done);
            }
            let mut all = u32::MAX;
            for i in 0..left.len() {
                let mut rest = left.to_vec();
                done.push(rest.remove(i));
                all = all.min(least(done, &rest));
                done.pop();
            }
            all
        }
        for what in ["P 3 4 3 1 2", "P 1 2 3 4 1", "P C2 3 1 4 3", "P C1 4 3 1 2", "3 P 1 4 2 2", "P 3 +1 4 2 +2", "P 1 4 1 4 3 1", "P C4 1 3 3 4 2"] {
            let before = values(what);
            // (So many corners that they do not fit as they stand, and do in the best order.)
            let (now, want) = (metal_bytes(&before), least(&mut Vec::new(), &before));
            assert!(want < now, "{what}");
            let corners = METAL_LIMIT / want / 4 * 4;
            let (after, places) = for_metal(&before, &[], corners, 0, || whole(&before)).unwrap_or_else(|| panic!("{what}: {corners} corners of {now} or {want} bytes"));
            assert_eq!(metal_bytes(&after), want, "{what}");
            // The same values, each found by its place, in rows of their own that go up with the order: the container has them sorted by row.
            assert_eq!((after.len(), places.len()), (before.len(), before.len()), "{what}");
            for (e, at) in before.iter().zip(&places) {
                let found = &after[at.unwrap()];
                assert_eq!(*found, SigElement { row: found.row, col: 0, ..e.clone() }, "{what}");
            }
            assert!(after.iter().map(|e| e.row).eq((0..before.len() as u32).map(Some)), "{what}");
        }
    }

    /// Nothing changes for a program Metal takes as it stands, nor for one it takes in no order.
    #[test]
    fn a_program_is_put_in_order_for_metal_only_where_that_helps() {
        // 64 bytes a corner as they stand, 48 at best.
        let v = values("P 3 4");
        assert!(for_metal(&v, &[], 512, 0, || whole(&v)).is_none(), "32 KB may be used");
        assert!(for_metal(&v, &[], 513, 0, || whole(&v)).is_some(), "corners are counted by fours");
        assert!(for_metal(&v, &values("1"), 512, 1, || whole(&v)).is_some(), "with the triangles' values");
        assert!(for_metal(&v, &[], 1024, 0, || whole(&v)).is_none(), "too much in any order");
        // One without a row is none, and stays behind the others.
        let v = values("P 3 -4 4");
        let (after, places) = for_metal(&v, &[], 513, 0, || whole(&v)).unwrap();
        assert_eq!(after.iter().map(|e| (e.cols, e.row)).collect::<Vec<_>>(), [(4, Some(0)), (4, Some(1)), (3, Some(2)), (4, None)]);
        assert_eq!(places, [Some(0), Some(2), Some(3), Some(1)]);
    }

    /// Distances that never clip are left out for a program that is too much in every order with them, and for no other.
    #[test]
    fn distances_that_never_clip_are_handed_on_where_there_is_room() {
        let v = values("P C4 1 4");
        let made = |corners, distances| {
            for_metal(&v, &[], corners, 0, || vec![4, distances, 1, 4])
                .map(|(after, places)| (after.iter().map(|e| (e.kind, e.cols, e.row)).collect::<Vec<_>>(), places))
        };
        let (place, distances, single, four) = ((3, 4, Some(0)), |cols, row| (6, cols, Some(row)), |row| (0, 1, Some(row)), |row| (0, 4, Some(row)));
        // 80 bytes a corner as they stand, 68 in the best order, 56 with one distance and 36 with none.
        assert_eq!(made(408, 1), None, "it fits as it stands");
        let ordered = (vec![place, distances(4, 1), four(2), single(3)], vec![Some(0), Some(1), Some(3), Some(2)]);
        assert_eq!(made(480, 1), Some(ordered.clone()), "the order is enough");
        assert_eq!(made(480, 0), Some(ordered));
        let one = (vec![place, four(1), distances(1, 2), single(3)], vec![Some(0), Some(2), Some(3), Some(1)]);
        assert_eq!(made(584, 1), Some(one));
        let none = (vec![place, four(1), single(2)], vec![Some(0), None, Some(2), Some(1)]);
        assert_eq!(made(584, 0), Some(none));
        assert_eq!(made(584, 4), None, "all of them clip");
        assert_eq!(made(912, 0), None, "too much without them");
    }

    #[test]
    fn what_is_read_is_as_before_behind_a_panic() {
        let inside = std::cell::Cell::new(false);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            super::with(Vec::new(), || {
                inside.set(super::READ.with_borrow(Option::is_some));
                panic!("on purpose")
            })
        }));
        assert!(caught.is_err() && inside.get() && super::READ.with_borrow(Option::is_none));
    }
}
