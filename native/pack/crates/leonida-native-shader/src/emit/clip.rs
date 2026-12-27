//! Clip distances that never clip. The clipper takes away what is under nought, so a distance that every corner is given as a constant of nought or
//! more takes nothing away, and a mesh program need not hand it on. The console's do: many write four distances of which one counts. Metal lays
//! out sixteen bytes more of a corner that has distances, and four for each, which is what some programs are too much for it by
//! ([`super::handed::for_metal`]).
//!
//! That a mesh program hands on constants there, and that it fits without them, was found by WinMac (docs/credits.md). The proof here goes by the lane
//! conditions structurisation finds ([`Structured::guards`]).
use std::collections::HashMap;

use super::container::SigElement;
use crate::gfx10::{Fields, Operand};
use crate::io::{Interp, Io, Target};
use crate::ir::{Inst, Program, Reg, Value};
use crate::native::Usage;
use crate::structure::{Bool, Structured};

/// Kinds of values (`SigElement::kind`).
const CLIP_DISTANCE: u8 = 6;
const CULL_DISTANCE: u8 = 7;
/// Values looked at for one distance before the answer is "it can clip".
const STEPS: usize = 256;

/// How many components of each of `outputs` there is a use for: of clip distances those up to the last that can clip, of any other value all.
pub(super) fn reach(p: &Program, st: &Structured, io: &Io, outputs: &[SigElement]) -> Vec<u8> {
    let mut reach: Vec<u8> = outputs.iter().map(|e| e.cols).collect();
    // (Behind a branch a stripped form left out, more than its guard may hold a lane off a write: `Lower::guard`.)
    if !crate::ir::left(p).is_empty() {
        return reach;
    }
    let made = Made::of(p, st, io);
    // The distances' channels in the order the exports of positions 1 and 2 carry them (`Lower::export`).
    let mut distances: Vec<usize> = (0..outputs.len()).filter(|&i| matches!(outputs[i].kind, CLIP_DISTANCE | CULL_DISTANCE)).collect();
    distances.sort_by_key(|&i| (outputs[i].kind, outputs[i].index));
    let carried: Vec<(usize, u8)> = distances.iter().flat_map(|&i| (0..outputs[i].cols).map(move |col| (i, col))).collect();
    for &i in distances.iter().filter(|&&i| outputs[i].kind == CLIP_DISTANCE) {
        let e = &outputs[i];
        let can_clip = |&col: &u8| {
            let at = carried.iter().position(|&c| c == (i, col)).expect("a channel of the list");
            let mut given = io.exports.iter().filter_map(|x| {
                let channel = match x.target {
                    Target::Position(n @ 1..=2) if usize::from(n) == 1 + at / 4 => at % 4,
                    // (one of usage 0 is of a row of the program's own: `Lower::unnamed_row`)
                    Target::Param { usage, row } if usage != Usage::Other(0) && e.row == Some(row.into()) => usize::from(e.col + col),
                    _ => return None,
                };
                Some((x.site, x.values[channel]?))
            });
            // (One that is never given may be anything.)
            let Some(first) = given.next() else { return true };
            !std::iter::once(first).chain(given).all(|(site, v)| made.nought_or_more(v, site))
        };
        reach[i] = (0..e.cols).rev().find(can_clip).map_or(0, |col| col + 1);
    }
    reach
}

/// Takes the clip and cull distances that the pixel program of `io` does not read out of `inputs`: it is clipped by them all the same.
pub(super) fn leave_unread(io: &Io, inputs: &mut Vec<SigElement>) {
    let read = |row: u32| {
        io.interps.iter().any(|(_, interp)| {
            let (Interp::Interpolated { attribute, .. } | Interp::Vertex { attribute, .. } | Interp::Weighted { attribute }) = interp;
            u32::from(attribute.row) == row
        })
    };
    inputs.retain(|e| !matches!(e.kind, CLIP_DISTANCE | CULL_DISTANCE) || e.row.is_some_and(read));
}

/// What the values of a program's VGPRs were made by.
struct Made<'a> {
    p: &'a Program,
    st: &'a Structured,
    io: &'a Io,
    /// The block and instruction that writes each value, and the block and phi that joins it.
    writes: HashMap<Value, (usize, usize)>,
    joins: HashMap<Value, (usize, usize)>,
    /// Some block is run more than once.
    loops: bool,
}

impl<'a> Made<'a> {
    fn of(p: &'a Program, st: &'a Structured, io: &'a Io) -> Self {
        let (mut writes, mut joins) = (HashMap::new(), HashMap::new());
        for (b, block) in p.blocks.iter().enumerate() {
            joins.extend(block.phis.iter().enumerate().map(|(i, phi)| (phi.value, (b, i))));
            for (i, inst) in block.insts.iter().enumerate() {
                writes.extend(inst.writes.iter().map(|w| (w.1, (b, i))));
            }
        }
        let order = crate::ir::reverse_postorder(&p.blocks);
        let place: HashMap<usize, usize> = order.iter().enumerate().map(|(n, &b)| (b, n)).collect();
        let loops = order.iter().any(|b| p.blocks[*b].exit.successors().iter().any(|s| place[s] <= place[b]));
        Made { p, st, io, writes, joins, loops }
    }

    /// Whether `v`, a VGPR's value read by the instruction `site`, is a constant of nought or more in every lane that runs that.
    fn nought_or_more(&self, v: Value, site: (usize, usize)) -> bool {
        let mut lanes: Vec<(Bool, bool)> = self.st.guards[site.0][site.1].map(|g| (g, true)).into_iter().collect();
        self.in_lanes(v, &mut lanes, &mut { STEPS })
    }

    /// Whether `v` is that in every lane of which `lanes` holds (each condition as it says: true or not).
    fn in_lanes(&self, v: Value, lanes: &mut Vec<(Bool, bool)>, steps: &mut usize) -> bool {
        if !self.st.bools.meet(lanes) {
            return true;
        }
        let Some(left) = steps.checked_sub(1) else { return false };
        *steps = left;
        if let Some(&(b, i)) = self.joins.get(&v) {
            return self.p.blocks[b].phis[i].args.iter().all(|&arg| self.in_lanes(arg, lanes, steps));
        }
        let Some(&(b, i)) = self.writes.get(&v) else {
            // A VGPR nobody set reads as nought (`Lower::inputs`).
            return self.p.inputs.iter().any(|x| x.1 == v && matches!(x.0, Reg::V(_))) && !self.io.inputs.iter().any(|x| x.0 == v);
        };
        let inst = &self.p.blocks[b].insts[i];
        let fine = constant(inst).is_some_and(|bits| bits <= f32::INFINITY.to_bits());
        // Lanes outside the write's EXEC keep what the register had.
        let Some(guard) = self.st.guards[b][i] else { return fine };
        // (Round a loop a condition holds of other lanes each time.)
        if self.loops {
            return false;
        }
        let mut among = |holds, asked: &mut dyn FnMut(&mut Vec<(Bool, bool)>) -> bool| {
            lanes.push((guard, holds));
            let answer = asked(lanes);
            lanes.pop();
            answer
        };
        if !fine && among(true, &mut |lanes| self.st.bools.meet(lanes)) {
            return false;
        }
        let old = inst.writes.iter().find(|w| w.1 == v).and_then(|w| inst.read(w.0));
        old.is_some_and(|old| among(false, &mut |lanes| self.in_lanes(old, lanes, steps)))
    }
}

/// The bits a plain `v_mov_b32` of a constant writes.
fn constant(inst: &Inst) -> Option<u32> {
    let Fields::Valu(v) = &inst.fields else { return None };
    let plain = v.neg | v.abs | v.omod == 0 && !v.clamp && v.sdwa.is_none() && v.dpp.is_none();
    if inst.name() != "v_mov_b32" || !plain {
        return None;
    }
    match *v.src.first()? {
        Operand::Const(code) => crate::resource::inline(code),
        Operand::Literal(bits) => Some(bits),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{HwStage, MeshIo, NativeProgram, StageIo};

    const CVT_V6: u32 = 0x7E0C_0D01; // v_cvt_f32_u32 v6, v1
    const ZERO_V6: u32 = 0x7E0C_0280; // v_mov_b32 v6, 0
    const ONE_LANE: u32 = 0xBEFE_0381; // s_mov_b32 exec_lo, 1
    const ALL_LANES: u32 = 0xBEFE_03C1; // s_mov_b32 exec_lo, -1
    const SAVE: u32 = 0xBE82_037E; // s_mov_b32 s2, exec_lo
    const NARROW: u32 = 0x7C22_0880; // v_cmpx_lt_f32 0, v4
    const RESTORE: u32 = 0xBEFE_0302; // s_mov_b32 exec_lo, s2

    /// The distances handed on, of four, by a mesh program that makes v4 (each lane's own number) and v7 (1.0) in every lane, goes on with `body`,
    /// and then gives v4, v6, v7 and v7 as the distances.
    fn handed_on(body: &[u32]) -> u8 {
        // v_mbcnt_lo_u32_b32 v1, -1, 0; v_cvt_f32_u32 v4, v1; v_mov_b32 v7, 1.0
        let mut words = vec![0xD765_0001, 0x0001_00C1, 0x7E08_0D01, 0x7E0E_02F2];
        words.extend(body);
        // exp pos1 v4, v6, v7, v7; exp pos0 v4, v4, v7, v7 done; s_endpgm
        words.extend([0xF800_00DF, 0x0707_0604, 0xF800_08CF, 0x0707_0404, 0xBF81_0000]);
        let native = NativeProgram {
            stage: HwStage::Ms,
            wave64: false,
            vgprs: 8,
            layout: vec![],
            used: vec![],
            io: StageIo::Ms(MeshIo {
                outputs: vec![],
                clip_cntl: 0x0040_000F,
                threads: 32,
                max_vertices: 128,
                max_primitives: 128,
                topology: 2,
                lds_bytes: 0,
            }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let element = |name: &str, kind, row| SigElement {
            name: name.into(),
            index: 0,
            kind,
            comp: 9,
            interp: 2,
            row: Some(row),
            col: 0,
            cols: 4,
            usage: 0,
            half: false,
        };
        let p = crate::ir::build(&native.code, false, native.vgprs).expect("ir::build");
        let st = crate::structure::structure(&p).expect("structure");
        let io = crate::io::raise(&p, &native).expect("io::raise");
        let of = reach(&p, &st, &io, &[element("SV_Position", 3, 0), element("SV_ClipDistance", 6, 1)]);
        assert_eq!((of.len(), of[0]), (2, 4), "the place is handed on whole");
        of[1]
    }

    /// (The programs of WinMac's test of the same, and two more: docs/credits.md.)
    #[test]
    fn distances_that_are_constants_of_nought_or_more_are_not_handed_on() {
        for (what, body, distances) in [
            ("made in every lane", vec![CVT_V6], 2),
            ("nought in every lane", vec![CVT_V6, ZERO_V6], 1),
            ("under nought in every lane: v_mov_b32 v6, -1.0", vec![0x7E0C_02F3], 2),
            ("no number in every lane: v_mov_b32 v6, 0x7FC00000", vec![0x7E0C_02FF, 0x7FC0_0000], 2),
            // A lane that is off keeps what the register had.
            ("nought in one lane, handed on by all", vec![CVT_V6, ONE_LANE, ZERO_V6, ALL_LANES], 2),
            ("nought in some lanes, handed on by all", vec![CVT_V6, SAVE, NARROW, ZERO_V6, RESTORE], 2),
            ("nought in the lane that hands on", vec![CVT_V6, ONE_LANE, ZERO_V6], 1),
            ("nought in more lanes than hand on", vec![CVT_V6, ONE_LANE, ZERO_V6, NARROW], 1),
            // (A register nobody set reads as nought: `Lower::inputs`.)
            ("made and nought in the same lanes, unset in the others", vec![SAVE, NARROW, CVT_V6, ZERO_V6, RESTORE], 1),
        ] {
            assert_eq!(handed_on(&body), distances, "{what}");
        }
    }

    /// Behind a mesh program D3D12 wants a value that a pixel program names with as many components as are handed on. The console's programs name the
    /// distances they are clipped by without reading them. So that fewer can be handed on ([`reach`]), a Mac's do not name those.
    #[test]
    fn a_macs_pixel_program_names_the_distances_it_reads_alone() {
        use super::super::lower::{Parts, TEST_HOST_MAC, lower};
        // (TEXCOORD0 in row 0, four distances in row 1; `read` is the attribute whose x it interpolates and gives as its colour)
        let named = |mac: bool, read: u32| {
            // v_interp_p1_f32 v2, v0, attr.x; v_interp_p2_f32 v2, v1, attr.x; exp mrt0 v2, v2, v2, v2 done vm; s_endpgm
            let words = [0xC808_0000 | read << 10, 0xC809_0001 | read << 10, 0xF800_180F, 0x0202_0202, 0xBF81_0000];
            let input = |usage, row, mask| crate::native::PsInput { usage, row, mask, attr: row, flat: false, fp16: false, pack2: false, row2: 0 };
            let native = NativeProgram {
                stage: HwStage::Ps,
                wave64: false,
                vgprs: 4,
                layout: vec![],
                used: vec![],
                io: StageIo::Ps {
                    inputs: vec![input(Usage::Generic, 0, 1), input(Usage::ClipDistance, 1, 0xF)],
                    // PERSP_CENTER_ENA: i and j in v0 and v1.
                    input_addr: 1 << 1,
                    db_shader_control: 0,
                    cb_shader_mask: 0,
                    patches: vec![],
                },
                code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            };
            let element = |name: &str, kind, interp, row| SigElement {
                name: name.into(),
                index: 0,
                kind,
                comp: 9,
                interp,
                row: Some(row),
                col: 0,
                cols: 4,
                usage: 0,
                half: false,
            };
            let p = crate::ir::build(&native.code, false, native.vgprs).expect("ir::build");
            let st = crate::structure::structure(&p).expect("structure");
            let res = crate::resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
            let io = crate::io::raise(&p, &native).expect("io::raise");
            let parts = Parts {
                native: &native,
                p: &p,
                st: &st,
                io: &io,
                res: &res,
                inputs: vec![element("TEXCOORD", 0, 2, 0), element("SV_ClipDistance", 6, 2, 1)],
                outputs: vec![element("SV_Target", 16, 0, 0)],
                prims: vec![],
                mesh_stride: 0,
            };
            let was = TEST_HOST_MAC.replace(Some(mac));
            let lowered = lower(&parts);
            TEST_HOST_MAC.set(was);
            let dxil = lowered.expect("lower").dxil;
            let c = crate::dxbc::Container::parse(&dxil).unwrap();
            let named = super::super::signature(c.part(crate::dxbc::FourCC::ISG1).unwrap().data).unwrap();
            named.into_iter().map(|e| (e.name, e.row, e.cols)).collect::<Vec<_>>()
        };
        let (value, distances) = (("TEXCOORD".to_owned(), Some(0), 4), ("SV_ClipDistance".to_owned(), Some(1), 4));
        assert_eq!(named(false, 0), [value.clone(), distances.clone()], "another host's");
        assert_eq!(named(true, 0), [value.clone()], "a Mac's");
        assert_eq!(named(true, 1), [value, distances], "a Mac's that reads one");
    }

    /// Round a loop the same compare is another each time: what was nought in the lanes it held of last time is not in those it holds of now.
    #[test]
    fn a_loops_conditions_are_not_taken_for_each_others() {
        let body = [
            SAVE,
            ZERO_V6,
            0xBE84_0380, // s_mov_b32 s4, 0
            // The top: EXEC (and s6) are the lanes with v4 over nought. The second time round it goes on to hand on, in those.
            RESTORE,
            NARROW,
            0xBE86_037E, // s_mov_b32 s6, exec_lo
            0xBF06_8104, // s_cmp_eq_u32 s4, 1
            0xBF85_0007, // s_cbranch_scc1 past the loop
            // The first time v6 is made in every lane, then nought in those; and v4 changes its sign.
            RESTORE,
            CVT_V6,
            0xBEFE_0306, // s_mov_b32 exec_lo, s6
            ZERO_V6,
            0x0808_0880, // v_sub_f32 v4, 0, v4
            0x8004_8104, // s_add_u32 s4, s4, 1
            0xBF82_FFF4, // s_branch to the top
        ];
        assert_eq!(handed_on(&body), 2);
    }
}
