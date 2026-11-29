//! The geometry shader that stands in for D3D12 barycentrics on a host
//! without them (`D3D12-BARYCENTRICS-FALLBACK`; Pascal and older). Such a
//! host refuses a pixel shader that reads `SV_Barycentrics` or calls
//! `attributeAtVertex`, so the translator
//! ([`super::set_host_barycentrics`]) has the pixel shader read ordinary
//! inputs instead, and this stage, behind the translated vertex shader,
//! writes them:
//!
//! - [`super::BARY_INPUT`] (three floats, interpolated as the pixel shader
//!   declares): (1, 0, 0), (0, 1, 0) and (0, 0, 1) at vertices 0, 1 and 2,
//!   which interpolate to the weights `SV_Barycentrics` holds.
//! - [`super::VERTEX_INPUT`] (one constant channel each): vertex 1's or
//!   2's value of the vertex shader output in the register and column its
//!   semantic index names ([`super::vertex_source`]). Vertex 0's is the
//!   constant input itself: the triangle goes out in the order it came, so
//!   the first vertex, whose value a constant input takes, is vertex 0.
//!
//! Every other output is the vertex shader's, register for register, except
//! one in a register the stand-ins take (the pixel shader does not read
//! it: its own inputs come first). A pixel shader that declares a
//! primitive id gets the triangle's, which the host leaves to the geometry
//! stage when there is one.

use super::bitcode::{Attr, Cast, Term, V};
use super::container::SigElement;
use super::shader::{Geometry, Shader};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};

/// The scalars a geometry shader may emit per invocation (vertices times
/// output components).
const MAX_SCALARS: u32 = 1024;

fn signature(dxil: &[u8], fourcc: FourCC) -> Result<Vec<SigElement>, ShaderError> {
    let c = Container::parse(dxil)?;
    match c.part(fourcc) {
        Some(part) => super::signature(part.data),
        None => Ok(Vec::new()),
    }
}

fn stand_in(e: &SigElement) -> bool {
    e.name == super::BARY_INPUT || e.name == super::VERTEX_INPUT
}

/// Whether the translated pixel shader `ps` ([`super::HostShader::dxil`])
/// reads inputs that only [`bary_gs`] writes.
pub fn needs_bary_gs(ps: &[u8]) -> bool {
    signature(ps, FourCC::ISG1).is_ok_and(|inputs| inputs.iter().any(stand_in))
}

/// The geometry shader (a DXIL container) for triangles drawn with the
/// translated vertex shader `vs` and pixel shader `ps`.
pub fn bary_gs(vs: &[u8], ps: &[u8]) -> Result<Vec<u8>, ShaderError> {
    build(vertex_outputs(vs)?, &signature(ps, FourCC::ISG1)?, false)
}

/// [`bary_gs`] for triangle lists and strips with adjacency: the stage takes
/// six vertices and draws the triangle at 0, 2 and 4 (the adjacent vertices
/// are only there for a geometry shader to read, and the rasterizer draws
/// the same triangle without one).
pub fn bary_gs_adjacency(vs: &[u8], ps: &[u8]) -> Result<Vec<u8>, ShaderError> {
    build(vertex_outputs(vs)?, &signature(ps, FourCC::ISG1)?, true)
}

/// The vertex shader's outputs with the interpolation it declares: the
/// default by kind and type, then what its PSV0 lists (the translator takes
/// those from the title's, and a float packed beside an integer can be
/// constant there), so the stage's inputs and outputs carry the vertex
/// shader's modes row for row.
pub(super) fn vertex_outputs(vs: &[u8]) -> Result<Vec<SigElement>, ShaderError> {
    let mut outputs = signature(vs, FourCC::OSG1)?;
    for e in &mut outputs {
        e.interp = match (e.kind, e.comp) {
            (3, _) => 4,
            (0 | 6 | 7, 9) => 2,
            (0, _) => 1,
            _ => 0,
        };
    }
    if let Some(psv) = Container::parse(vs)?.part(FourCC::PSV0) {
        super::vertex_output_interpolation(psv.data, &mut outputs)?;
    }
    Ok(outputs)
}

/// What an output of the stage carries.
pub(super) enum Source {
    /// The vertex shader's output `id`, as it is.
    Output(usize),
    /// One of the weights: 1 at vertex `k`'s column, 0 elsewhere.
    Weights,
    /// Vertex `k`'s value of input `id`'s column `col`, or 0 when the vertex
    /// shader writes nothing there.
    Vertex(Option<(usize, u8)>, u32),
    /// The primitive id.
    Primitive,
}

/// A barycentrics stage's outputs and what each carries, for the vertex
/// shader outputs `vs_outputs` (its inputs) and the pixel shader inputs
/// `ps_inputs`, emitting `vertices` vertices: [`bary_gs`] (one triangle)
/// and [`super::rect::rect_bary_gs`] (a rectangle's two).
pub(super) struct Layout {
    pub(super) inputs: Vec<SigElement>,
    pub(super) outputs: Vec<SigElement>,
    pub(super) sources: Vec<Source>,
}

pub(super) fn layout(
    mut vs_outputs: Vec<SigElement>,
    ps_inputs: &[SigElement],
    vertices: u32,
) -> Result<Layout, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    if vs_outputs.iter().any(|e| e.row.is_none()) {
        return Err(unsupported("a barycentrics stage behind an output without a register"));
    }
    // (The modes are the vertex shader's: `vertex_outputs`.)
    for e in &mut vs_outputs {
        e.usage = (1 << e.cols) - 1;
    }
    let ours: Vec<&SigElement> = ps_inputs.iter().filter(|e| stand_in(e)).collect();
    if ours.iter().any(|e| e.row.is_none()) {
        return Err(unsupported("a barycentrics stand-in without a register"));
    }
    let taken = |row: Option<u32>| ours.iter().any(|e| e.row == row);

    // The pixel shader placed its stand-ins after its own inputs, not
    // knowing the vertex shader's registers: an output there the pixel
    // shader does not read. A system value (the position, clip distances)
    // moves to a free register past them, where the pixel shader does not
    // look for it; anything else is left out.
    let mut outputs = Vec::new();
    let mut sources = Vec::new();
    let mut moved = Vec::new();
    for (id, e) in vs_outputs.iter().enumerate() {
        if taken(e.row) {
            if e.kind != 0 {
                moved.push(id);
            }
            continue;
        }
        outputs.push(e.clone());
        sources.push(Source::Output(id));
    }
    let mut busy: Vec<u32> = outputs.iter().chain(ours.iter().copied()).filter_map(|e| e.row).collect();
    // (elements that shared a row stay together: old row, new row)
    let mut rows: Vec<(Option<u32>, u32)> = Vec::new();
    for id in moved {
        let mut e = vs_outputs[id].clone();
        let row = match rows.iter().find(|(old, _)| *old == e.row) {
            Some(&(_, new)) => new,
            None => {
                let new = super::lowest_free_row(&mut busy)
                    .ok_or(unsupported("a barycentrics stage with more than 32 output registers"))?;
                rows.push((e.row, new));
                new
            }
        };
        e.row = Some(row);
        outputs.push(e);
        sources.push(Source::Output(id));
    }
    for e in &ours {
        let source = if e.name == super::BARY_INPUT {
            Source::Weights
        } else {
            let (k, row, col) = super::vertex_source(e.index);
            if !(1..=2).contains(&k) {
                return Err(unsupported("a vertex stand-in of a vertex other than 1 or 2"));
            }
            let input = vs_outputs.iter().enumerate().find_map(|(id, o)| {
                (o.row == Some(row) && col >= o.col && col < o.col + o.cols).then(|| (id, col - o.col))
            });
            Source::Vertex(input, u32::from(k))
        };
        // (a signature has no interpolation mode: as `emit_program`
        // declares the vertex shader's float and integer outputs)
        let interp = if e.name == super::VERTEX_INPUT { 1 } else { 2 };
        outputs.push(SigElement {
            usage: (1 << e.cols) - 1,
            interp,
            ..(*e).clone()
        });
        sources.push(source);
    }
    // The primitive id the pixel shader declares, as one more output.
    let wanted = ps_inputs
        .iter()
        .find(|e| e.kind == 10 && e.row.is_some())
        .filter(|_| !vs_outputs.iter().any(|o| o.kind == 10));
    if let Some(e) = wanted {
        // Alone in its columns, and in a row of constant elements.
        let clash = outputs.iter().any(|o| {
            let overlap = o.col < e.col + e.cols && e.col < o.col + o.cols;
            o.row == e.row && (o.interp != 1 || overlap)
        });
        if clash {
            return Err(unsupported(
                "a barycentrics stage whose primitive id shares a register with another output",
            ));
        }
        outputs.push(SigElement {
            interp: 1,
            usage: (1 << e.cols) - 1,
            ..e.clone()
        });
        sources.push(Source::Primitive);
    }
    let scalars: u32 = outputs.iter().map(|e| u32::from(e.cols)).sum();
    if scalars * vertices > MAX_SCALARS {
        return Err(unsupported(
            "a barycentrics stage with more output components than a geometry shader emits",
        ));
    }
    Ok(Layout {
        inputs: vs_outputs,
        outputs,
        sources,
    })
}

fn build(
    vs_outputs: Vec<SigElement>,
    ps_inputs: &[SigElement],
    adjacency: bool,
) -> Result<Vec<u8>, ShaderError> {
    let Layout { inputs, outputs, sources } = layout(vs_outputs, ps_inputs, 3)?;
    let mut s = Shader::new(false);
    let (input, step) = if adjacency {
        (Geometry::TRIANGLES_ADJACENCY, 2)
    } else {
        (Geometry::TRIANGLES, 1)
    };
    s.geometry = Some(Geometry { input, max_vertices: 3 });
    s.inputs = inputs;
    s.outputs = outputs;
    let b = s.entry;
    let primitive = sources
        .iter()
        .any(|x| matches!(x, Source::Primitive))
        .then(|| s.op(b, "primitiveID.i32", Attr::ReadNone, s.t.i32, 108, &[]));
    let stream = s.m.i8(0);
    for vertex in 0..3u32 {
        for (out, source) in sources.iter().enumerate() {
            let at = |s: &mut Shader, id: usize, col: u8, k: u32| load(s, id, col, k * step);
            let values = values(&mut s, out, source, vertex, primitive, at);
            store(&mut s, out, values);
        }
        s.op(b, "emitStream", Attr::NoUnwind, s.t.void, 97, &[stream]);
    }
    s.op(b, "cutStream", Attr::NoUnwind, s.t.void, 98, &[stream]);
    s.m.terminate(b, Term::Ret);
    Ok(s.finish())
}

/// What output `out` carries at the emitted vertex that is vertex `local`
/// of its triangle: `at(s, id, col, k)` is input `id`'s column `col` at
/// vertex `k` of that triangle, and `primitive` the primitive id (when a
/// source asks for it).
pub(super) fn values(
    s: &mut Shader,
    out: usize,
    source: &Source,
    local: u32,
    primitive: Option<V>,
    mut at: impl FnMut(&mut Shader, usize, u8, u32) -> V,
) -> Vec<V> {
    let b = s.entry;
    let float = s.outputs[out].comp == 9;
    let cols = s.outputs[out].cols;
    match *source {
        Source::Output(id) => (0..cols).map(|col| at(s, id, col, local)).collect(),
        Source::Weights => (0..u32::from(cols))
            .map(|col| s.m.f32((if col == local { 1f32 } else { 0f32 }).to_bits()))
            .collect(),
        Source::Vertex(input, k) => {
            let v = match input {
                Some((id, col)) => {
                    let v = at(s, id, col, k);
                    let from_float = s.inputs[id].comp == 9;
                    match (from_float, float) {
                        (true, false) => s.m.cast(b, Cast::Bitcast, v, s.t.i32),
                        (false, true) => s.m.cast(b, Cast::Bitcast, v, s.t.f32),
                        _ => v,
                    }
                }
                None if float => s.m.f32(0),
                None => s.m.i32(0),
            };
            vec![v]
        }
        Source::Primitive => vec![primitive.expect("the primitive id is read")],
    }
}

/// Stores `values` (one a column) to output `out` of the vertex being
/// emitted.
pub(super) fn store(s: &mut Shader, out: usize, values: Vec<V>) {
    let b = s.entry;
    let name = if s.outputs[out].comp == 9 { "storeOutput.f32" } else { "storeOutput.i32" };
    for (col, value) in values.into_iter().enumerate() {
        let args = [s.m.i32(out as u32), s.m.i32(0), s.m.i8(col as u8), value];
        s.op(b, name, Attr::NoUnwind, s.t.void, 5, &args);
    }
}

/// Column `col` of input `id` at vertex `vertex` of the triangle.
fn load(s: &mut Shader, id: usize, col: u8, vertex: u32) -> V {
    let (name, ty) = if s.inputs[id].comp == 9 {
        ("loadInput.f32", s.t.f32)
    } else {
        ("loadInput.i32", s.t.i32)
    };
    let args = [
        s.m.i32(id as u32),
        s.m.i32(0),
        s.m.i8(col),
        s.m.i32(vertex),
    ];
    let entry = s.entry;
    s.op(entry, name, Attr::ReadNone, ty, 4, &args)
}

#[cfg(test)]
mod tests {
    use super::super::container::{Psv, SigElement, psv, signature};
    use crate::dxbc::FourCC;

    fn el(name: &str, kind: u8, comp: u8, row: u32, col: u8, cols: u8, interp: u8) -> SigElement {
        SigElement {
            name: name.into(),
            index: 0,
            kind,
            comp,
            interp,
            row: Some(row),
            col,
            cols,
            usage: (1 << cols) - 1,
            half: false,
        }
    }

    /// The stage takes the vertex shader's interpolation from its PSV0: a
    /// float the vertex shader declares constant (beside an integer in its
    /// row) stays constant, where the default by type would make it linear
    /// and the row would mix two modes.
    #[test]
    fn the_vertex_shaders_interpolation_comes_from_its_psv0() {
        let outputs = [
            el("SV_Position", 3, 9, 0, 0, 4, 4),
            el("TEXCOORD", 0, 9, 1, 0, 1, 1),
            el("TEXCOORD", 0, 5, 1, 1, 1, 1),
            el("COLOR", 0, 9, 2, 0, 4, 2),
        ];
        let psv0 = psv(&Psv {
            stage: 1,
            flag: true,
            inputs: &[],
            outputs: &outputs,
            prims: &[],
            mesh: None,
            geometry: None,
            bindings: &[],
            threads: [0; 3],
            wave_size: None,
        });
        let osg1 = signature(&outputs, false);
        let vs = crate::dxbc::build(&[(FourCC::OSG1, &osg1), (FourCC::PSV0, &psv0)]);
        let modes: Vec<(String, u8, u8)> =
            super::vertex_outputs(&vs).unwrap().into_iter().map(|e| (e.name, e.comp, e.interp)).collect();
        let want = [("SV_Position", 9, 4), ("TEXCOORD", 9, 1), ("TEXCOORD", 5, 1), ("COLOR", 9, 2)];
        assert_eq!(modes, want.map(|(n, c, i)| (n.to_owned(), c, i)));
    }

    /// The adjacency stage declares triangles with adjacency (7) where the
    /// plain one declares triangles (3), in its PSV0 and its program, and
    /// otherwise writes the same outputs: what the pixel shader reads.
    #[test]
    fn the_adjacency_stage_takes_triangles_with_adjacency() {
        use crate::dxbc::Container;
        let outputs = [el("SV_Position", 3, 9, 0, 0, 4, 4), el("TEXCOORD", 0, 9, 1, 0, 1, 2)];
        let osg1 = signature(&outputs, false);
        let vs = crate::dxbc::build(&[(FourCC::OSG1, &osg1)]);
        let vertex = super::super::vertex_index(1, 1, 0);
        let mut v1 = el(super::super::VERTEX_INPUT, 0, 9, 3, 0, 1, 1);
        v1.index = vertex;
        let inputs = [
            el("TEXCOORD", 0, 9, 1, 0, 1, 2),
            el(super::super::BARY_INPUT, 0, 9, 2, 0, 3, 2),
            v1,
        ];
        let isg1 = signature(&inputs, true);
        let ps = crate::dxbc::build(&[(FourCC::ISG1, &isg1)]);
        let plain = super::bary_gs(&vs, &ps).unwrap();
        let adjacency = super::bary_gs_adjacency(&vs, &ps).unwrap();
        let part = |gs: &[u8], cc| Container::parse(gs).unwrap().part(cc).unwrap().data.to_vec();
        // PSV0 runtime info starts at byte 4; its first word is the input primitive.
        assert_eq!(part(&plain, FourCC::PSV0)[4..8], 3u32.to_le_bytes());
        assert_eq!(part(&adjacency, FourCC::PSV0)[4..8], 7u32.to_le_bytes());
        assert_eq!(part(&plain, FourCC::OSG1), part(&adjacency, FourCC::OSG1));
        assert_eq!(part(&plain, FourCC::ISG1), part(&adjacency, FourCC::ISG1));
        assert_ne!(part(&plain, FourCC::DXIL), part(&adjacency, FourCC::DXIL));
        #[cfg(windows)]
        if let Ok(mut v) = super::super::validator::Validator::load(
            super::super::validator::Validator::default_path().as_deref(),
        ) {
            v.validate(&mut adjacency.clone()).unwrap();
        }
    }
}
