//! A producer's outputs its pipeline's pixel program does not declare, left out (`super::meshtrim`,
//! `LEONIDA_MESH_TRIM`): console vertex and mesh programs exporting 16-bit pairs (as
//! `super::hpairs_tests` does), 32-bit parameters (one of them two elements in one register) and a
//! clip distance, and pixel programs reading some of them, translated with the switch off and on
//! and with the 16-bit pairs packed or not.
//!
//! The varyings: the position (row 0); `TEXCOORD0` to `TEXCOORD3`, two 16-bit values each, in
//! parameters 0 (rows 1 and 2) and 1 (rows 3 and 4) as the console packs them; `TEXCOORD4`, four
//! floats (row 5, parameter 2); `TEXCOORD5` and `TEXCOORD6`, two floats each in one register
//! (row 6, parameter 3); the producers also write a clip distance (row 7).

use super::container::SigElement;
use super::hpairs::{self, Level as Pairs};
use super::hpairs_tests::{
    PARAM0_DWORD0, PARAM0_DWORD1, PARAM1, S_ENDPGM, exp, halves, names, signature_of, try_lowered, vintrp, vop1, vop2,
    vop3, whole_row,
};
use super::meshtrim::{self, Kept, Level};
use crate::dxbc::FourCC;
use crate::native::{HwStage, MeshIo, NativeProgram, PsInput, StageIo, Usage, VsOutput};

const V: u32 = 256;

/// A 32-bit float element at `row`, columns `col` and on.
fn floats(index: u32, row: u32, col: u8, cols: u8) -> SigElement {
    SigElement {
        name: "TEXCOORD".into(),
        index,
        kind: 0,
        comp: 9,
        interp: 2,
        row: Some(row),
        col,
        cols,
        usage: 0,
        half: false,
    }
}

/// The varyings a pixel program declares (no clip distance).
fn pixel_signature() -> Vec<SigElement> {
    vec![
        whole_row("SV_Position", 3, 9, 4, 0),
        halves(0, 1, 1, 0),
        halves(1, 1, 2, 0),
        halves(2, 2, 3, 0),
        halves(3, 2, 4, 0),
        floats(4, 5, 0, 4),
        floats(5, 6, 0, 2),
        floats(6, 6, 2, 2),
    ]
}

/// The varyings the producers declare: the pixel's, and a clip distance.
fn producer_signature() -> Vec<SigElement> {
    let mut out = pixel_signature();
    out.push(SigElement { name: "SV_ClipDistance".into(), kind: 6, cols: 1, interp: 2, ..floats(0, 7, 0, 1) });
    out
}

/// What the producers write in `TEXCOORD5.x` and `TEXCOORD6` (`TEXCOORD5.y` is the vertex's
/// number, `TEXCOORD4.x` too): 0.5, 9.0, -0.75; and `TEXCOORD4.yzw`: 2.5, -3.0, 7.0.
const ROW6: [u32; 3] = [0x3F00_0000, 0x4110_0000, 0xBF40_0000];
const ROW5: [u32; 3] = [0x4020_0000, 0xC040_0000, 0x40E0_0000];

/// The producers' code once the vertex's number is in `v0`: the corner of a triangle over the
/// whole target, the parameters, the clip distance (1.0). `extra` more parameters (4 on, rows 8
/// on) repeat `TEXCOORD4`.
fn producer_code(words: &mut Vec<u32>, extra: u32) {
    words.extend([
        vop2(0x1B, 1, 0, 0x81), // v_and_b32 v1, 1, v0
        vop2(0x1B, 2, 0, 0x82), // v_and_b32 v2, 2, v0
        vop1(0x06, 1, V + 1),  // v_cvt_f32_u32 v1, v1
        vop1(0x06, 2, V + 2),  // v_cvt_f32_u32 v2, v2
    ]);
    words.extend(vop3(0x14B, 1, V + 1, 246, 243)); // v_fma_f32 v1, v1, 4.0, -1.0
    words.extend(vop3(0x14B, 2, V + 2, 244, 243)); // v_fma_f32 v2, v2, 2.0, -1.0
    words.push(vop1(0x01, 3, 128)); // v_mov_b32 v3, 0
    words.push(vop1(0x01, 4, 242)); // v_mov_b32 v4, 1.0
    words.extend(exp(12, 0xF, false, false, [1, 2, 3, 4])); // exp pos0 v1..v4
    words.push(vop1(0x01, 18, 242)); // v_mov_b32 v18, 1.0
    words.extend(exp(13, 0x1, true, false, [18, 0, 0, 0])); // exp pos1 v18 done (the clip distance)
    words.extend([vop2(0x1D, 5, 0, 0xFF), PARAM0_DWORD0]); // v_xor_b32 v5, lit, v0
    words.extend([vop1(0x01, 6, 0xFF), PARAM0_DWORD1]);
    words.extend([vop1(0x01, 7, 0xFF), PARAM1[0]]);
    words.extend([vop1(0x01, 8, 0xFF), PARAM1[1]]);
    words.push(vop1(0x06, 10, V)); // v_cvt_f32_u32 v10, v0
    words.extend([vop1(0x01, 11, 0xFF), ROW5[0], vop1(0x01, 12, 0xFF), ROW5[1], vop1(0x01, 13, 0xFF), ROW5[2]]);
    words.extend([vop1(0x01, 14, 0xFF), ROW6[0]]);
    words.push(vop1(0x06, 15, V)); // v_cvt_f32_u32 v15, v0
    words.extend([vop1(0x01, 16, 0xFF), ROW6[1], vop1(0x01, 17, 0xFF), ROW6[2]]);
    words.extend(exp(32, 0x3, false, false, [5, 6, 0, 0])); // exp param0 v5, v6
    words.extend(exp(33, 0x3, false, false, [7, 8, 0, 0])); // exp param1 v7, v8
    words.extend(exp(34, 0xF, false, false, [10, 11, 12, 13])); // exp param2 v10..v13
    words.extend(exp(35, 0xF, false, false, [14, 15, 16, 17])); // exp param3 v14..v17
    for k in 0..extra {
        words.extend(exp(36 + k, 0xF, false, false, [10, 11, 12, 13]));
    }
    words.push(S_ENDPGM);
}

/// The producers' stage data: parameters 0 and 1 of 16-bit pairs (rows 1 and 3, each with its
/// partner after it), 2 and 3 of floats (rows 5 and 6), and `extra` more of floats (rows 8 on).
fn producer_outputs(extra: u32) -> Vec<VsOutput> {
    let output = |row, param, fp16| VsOutput { usage: Usage::Generic, row, param, fp16, pack2: fp16 };
    let mut out = vec![output(1, 0, true), output(3, 1, true), output(5, 2, false), output(6, 3, false)];
    out.extend((0..extra).map(|k| output(8 + k as u8, 4 + k as u8, false)));
    out
}

/// The console vertex program: (program, its output signature).
fn console_vs() -> (NativeProgram, Vec<SigElement>) {
    let mut words = Vec::new();
    producer_code(&mut words, 0);
    let native = NativeProgram {
        stage: HwStage::Vs,
        wave64: false,
        vgprs: 20,
        layout: Vec::new(),
        used: Vec::new(),
        io: StageIo::Vs { inputs: Vec::new(), outputs: producer_outputs(0) },
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    (native, producer_signature())
}

/// The console mesh program: one wave of 32 lanes, lane n vertex n of the triangle (indices 1,
/// 2, 0), with `extra` more float parameters declared and written (rows 8 on) and these maxima.
fn console_ms_with(extra: u32, max_vertices: u32, max_primitives: u32) -> (NativeProgram, Vec<SigElement>) {
    // v_mbcnt_lo_u32_b32 v0, -1, 0: the lane's number, its vertex's.
    let mut words = vec![0xD765_0000, 193 | 128 << 9];
    // v_mov_b32 v9, (1, 2, 0); exp prim v9 done
    words.extend([vop1(0x01, 9, 0xFF), 2 << 10 | 1]);
    words.extend(exp(20, 0x1, true, false, [9, 0, 0, 0]));
    producer_code(&mut words, extra);
    let native = NativeProgram {
        stage: HwStage::Ms,
        wave64: false,
        vgprs: 20,
        layout: Vec::new(),
        used: Vec::new(),
        io: StageIo::Ms(MeshIo {
            outputs: producer_outputs(extra),
            clip_cntl: 0,
            threads: 32,
            max_vertices,
            max_primitives,
            topology: 2,
            lds_bytes: 0,
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let mut outputs = producer_signature();
    outputs.extend((0..extra).map(|k| floats(8 + k, 8 + k, 0, 4)));
    (native, outputs)
}

fn console_ms() -> (NativeProgram, Vec<SigElement>) {
    console_ms_with(0, 3, 1)
}

/// The producer, a vertex program or with `mesh` a mesh program: (program, inputs, outputs).
fn producer(mesh: bool) -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    let (native, outputs) = if mesh { console_ms() } else { console_vs() };
    (native, Vec::new(), outputs)
}

/// A console pixel program running `body`, its stage data naming every parameter, its
/// barycentrics the perspective center's (in v0 and v1), its target four u32 at row 0:
/// (program, inputs, outputs).
fn pixel(body: &[u32]) -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    pixel_with(body, 1)
}

/// [`pixel`] with `targets` targets of four u32 (rows 0 and on).
fn pixel_with(body: &[u32], targets: u32) -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    let input = |row, attr, flat, fp16| PsInput {
        usage: Usage::Generic,
        row,
        mask: if fp16 { 3 } else { 0xF },
        attr,
        flat,
        fp16,
        pack2: fp16,
        row2: if fp16 { row + 1 } else { row },
    };
    let native = NativeProgram {
        stage: HwStage::Ps,
        wave64: false,
        vgprs: 12,
        layout: Vec::new(),
        used: Vec::new(),
        io: StageIo::Ps {
            inputs: vec![input(1, 0, true, true), input(3, 1, false, true), input(5, 2, false, false), input(6, 3, false, false)],
            input_addr: 1 << 1,
            db_shader_control: 0,
            cb_shader_mask: (1 << (4 * targets)) - 1,
            patches: Vec::new(),
        },
        code: body.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let targets = (0..targets).map(|n| SigElement { index: n, ..whole_row("SV_Target", 16, 5, 0, n) }).collect();
    (native, pixel_signature(), targets)
}

/// The console's `v_interp_p1ll_f16` / `v_interp_p2_f16` source 0 for attribute `attr`, channel
/// `chan`, the high half with `high`.
const fn half_attr(attr: u32, chan: u32, high: bool) -> u32 {
    attr | chan << 6 | (high as u32) << 8
}

/// `TEXCOORD0` flat (`v_interp_mov_f32` P0 of parameter 0's first dword) into `v2`.
const READ_TEXCOORD0: u32 = vintrp(2, 2, 0, 0, 2);

/// `TEXCOORD5.x` interpolated at the center into `v3` (`v_interp_p1_f32`, `v_interp_p2_f32`).
const READ_TEXCOORD5: [u32; 2] = [vintrp(0, 3, 3, 0, 0), vintrp(1, 3, 3, 0, 1)];

/// The pixel program reading `TEXCOORD0` flat and `TEXCOORD5.x`, and nothing else of the eight
/// elements its signature and stage data declare.
fn ps_some() -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    let mut words = vec![READ_TEXCOORD0];
    words.extend(READ_TEXCOORD5);
    words.extend(exp(0, 0xF, true, true, [2, 3, 2, 3]));
    words.push(S_ENDPGM);
    pixel(&words)
}

/// The pixel program reading every varying it declares: parameter 0's two dwords flat, the low
/// halves of parameter 1's two dwords interpolated, `TEXCOORD4.x`, `TEXCOORD5.x` and
/// `TEXCOORD6.x` interpolated.
fn ps_all() -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    let mut words = vec![READ_TEXCOORD0, vintrp(2, 3, 0, 1, 2), vop1(0x01, 4, 128), vop1(0x01, 5, 128)];
    words.extend(vop3(0x342, 6, half_attr(1, 0, false), V, 0)); // v_interp_p1ll_f16 v6, v0, attr1.x
    words.extend(vop3(0x35A, 4, half_attr(1, 0, false), V + 1, V + 6)); // v_interp_p2_f16 v4, v1, attr1.x, v6
    words.extend(vop3(0x342, 6, half_attr(1, 1, false), V, 0)); // v_interp_p1ll_f16 v6, v0, attr1.y
    words.extend(vop3(0x35A, 5, half_attr(1, 1, false), V + 1, V + 6)); // v_interp_p2_f16 v5, v1, attr1.y, v6
    words.extend([vintrp(0, 7, 2, 0, 0), vintrp(1, 7, 2, 0, 1)]); // TEXCOORD4.x into v7
    words.extend([vintrp(0, 8, 3, 0, 0), vintrp(1, 8, 3, 0, 1)]); // TEXCOORD5.x into v8
    words.extend([vintrp(0, 9, 3, 2, 0), vintrp(1, 9, 3, 2, 1)]); // TEXCOORD6.x into v9
    words.extend(exp(0, 0xF, false, true, [2, 3, 4, 5]));
    words.extend(exp(1, 0xF, true, true, [7, 8, 9, 9]));
    words.push(S_ENDPGM);
    pixel_with(&words, 2)
}

/// `f` with the trim at `trim` and the 16-bit pairs at `pairs` on this thread.
fn at<T>(trim: Level, pairs: Pairs, f: impl FnOnce() -> T) -> T {
    let (t, p) = (meshtrim::set_test(Some(trim)), hpairs::set_test(Some(pairs)));
    let out = f();
    meshtrim::set_test(t);
    hpairs::set_test(p);
    out
}

/// `program` lowered at these levels (and keeping `kept` of its outputs, a producer), or why not.
fn lowered(program: &(NativeProgram, Vec<SigElement>, Vec<SigElement>), trim: Level, pairs: Pairs, kept: Option<&Kept>) -> Result<Vec<u8>, String> {
    at(trim, pairs, || {
        let lower = || try_lowered(&program.0, program.1.clone(), program.2.clone()).map(|l| l.dxil);
        match kept {
            Some(kept) => meshtrim::with_kept(kept, lower),
            None => lower(),
        }
    })
}

/// [`lowered`], which must succeed.
fn dxil(program: &(NativeProgram, Vec<SigElement>, Vec<SigElement>), trim: Level, pairs: Pairs, kept: Option<&Kept>) -> Vec<u8> {
    lowered(program, trim, pairs, kept).unwrap_or_else(|e| panic!("{trim:?}, {pairs:?}: {e}"))
}

/// The non-system elements of a container's signature part: (semantic, index), in order.
fn arbitrary(dxil: &[u8], part: FourCC) -> Vec<(String, u32)> {
    let mut v: Vec<(String, u32)> =
        signature_of(dxil, part).into_iter().filter(|e| e.kind == 0).map(|e| (e.name.to_ascii_uppercase(), e.index)).collect();
    v.sort();
    v
}

fn texcoords(indices: &[u32]) -> Vec<(String, u32)> {
    indices.iter().map(|&i| ("TEXCOORD".to_owned(), i)).collect()
}

/// The instructions of a translation's function (as `hpairs_tests` counts them).
fn instructions(dxil: &[u8]) -> usize {
    let mut n = 0;
    super::lower::int_image_load_tests::dxil_records(dxil, |block, code, _| n += usize::from(block == Some(12) && code != 1));
    n
}

const BOTH: [Pairs; 2] = [Pairs::Off, Pairs::On];

/// With the switch on a pixel program declares only the inputs a read of its code reaches:
/// `TEXCOORD0` (flat, parameter 0's first dword) and `TEXCOORD5`. Unpacked, the second dword's
/// `TEXCOORD1`, parameter 1's, `TEXCOORD4` and `TEXCOORD6` (beside `TEXCOORD5` in its register)
/// go; packed, parameter 0 is one element named `TEXCOORD0` and stays whole. Off, every one stays.
#[test]
fn a_pixel_declares_only_the_inputs_its_code_reads() {
    for (pairs, want) in [(Pairs::Off, vec![0, 5]), (Pairs::On, vec![0, 5])] {
        let off = dxil(&ps_some(), Level::Off, pairs, None);
        let on = dxil(&ps_some(), Level::On, pairs, None);
        let every = if pairs == Pairs::On { vec![0, 2, 4, 5, 6] } else { vec![0, 1, 2, 3, 4, 5, 6] };
        assert_eq!(arbitrary(&off, FourCC::ISG1), texcoords(&every), "{pairs:?} off");
        assert_eq!(arbitrary(&on, FourCC::ISG1), texcoords(&want), "{pairs:?} on");
        // The rows and columns of what stays are as off.
        let kept = |d: &[u8]| -> Vec<SigElement> { signature_of(d, FourCC::ISG1).into_iter().filter(|e| e.kind == 0 && want.contains(&e.index)).collect() };
        let place = |v: Vec<SigElement>| v.into_iter().map(|e| (e.index, e.comp, e.row, e.col, e.cols)).collect::<Vec<_>>();
        assert_eq!(place(kept(&on)), place(kept(&off)), "{pairs:?}");
        // The system values stay.
        assert!(signature_of(&on, FourCC::ISG1).iter().any(|e| e.kind == 3), "{pairs:?}");
    }
}

/// A pixel program reading every input it declares translates with the switch on to the same
/// bytes as off: only programs that read less change.
#[test]
fn a_pixel_reading_every_input_translates_as_off() {
    for pairs in BOTH {
        assert_eq!(dxil(&ps_all(), Level::On, pairs, None), dxil(&ps_all(), Level::Off, pairs, None), "{pairs:?}");
    }
}

/// The rows the lowering gives inputs the console's signature leaves without one (the front face)
/// and inputs it adds (the quad mask variant's position) stay after the console signature's rows
/// when a pixel leaves inputs out, where they are with the switch off: here row 7, where a pixel
/// that keeps only `TEXCOORD0` (row 1) would otherwise have them at row 2.
#[test]
fn rows_the_lowering_gives_inputs_stay_after_the_consoles() {
    // The front face (SPI_PS_INPUT_ADDR bit 12, in v2 after the center's i and j), with no row.
    let mut words = vec![vintrp(2, 3, 0, 0, 2)]; // v_interp_mov_f32 v3, p0, attr0.x
    words.extend(exp(0, 0xF, true, true, [3, 2, 3, 2]));
    words.push(S_ENDPGM);
    let (mut native, mut inputs, targets) = pixel(&words);
    if let StageIo::Ps { input_addr, .. } = &mut native.io {
        *input_addr |= 1 << 12;
    }
    inputs.push(SigElement { name: "SV_IsFrontFace".into(), index: 0, kind: 13, comp: 5, interp: 1, row: None, col: 0, cols: 1, usage: 0, half: false });
    let face = |trim| {
        let d = dxil(&(native.clone(), inputs.clone(), targets.clone()), trim, Pairs::Off, None);
        let s = signature_of(&d, FourCC::ISG1);
        (arbitrary(&d, FourCC::ISG1).len(), s.iter().find(|e| e.kind == 13).and_then(|e| e.row))
    };
    assert_eq!(face(Level::Off), (7, Some(7)));
    assert_eq!(face(Level::On), (1, Some(7)));
    // The quad mask variant of a pixel declaring no position: one after the console's rows.
    let (native, mut inputs, targets) = pixel(&[vintrp(2, 2, 0, 0, 2), exp(0, 0xF, true, true, [2, 2, 2, 2])[0], exp(0, 0xF, true, true, [2, 2, 2, 2])[1], S_ENDPGM]);
    inputs.retain(|e| e.kind != 3);
    let position = |trim| {
        let d = super::lower::with_quad_mask(|| dxil(&(native.clone(), inputs.clone(), targets.clone()), trim, Pairs::Off, None));
        let s = signature_of(&d, FourCC::ISG1);
        (arbitrary(&d, FourCC::ISG1).len(), s.iter().find(|e| e.kind == 3).and_then(|e| e.row))
    };
    assert_eq!(position(Level::Off), (7, Some(7)));
    assert_eq!(position(Level::On), (1, Some(7)));
}

/// A read only on a path some lanes take (behind `s_cbranch_execz`) keeps its input: the
/// lowering loads every input in the entry block, whichever block reads it.
#[test]
fn a_read_under_a_branch_keeps_its_input() {
    const VCC_LO: u32 = 106;
    const EXEC_LO: u32 = 126;
    let mut words = vec![
        vop1(0x01, 4, 128),                         // v_mov_b32 v4, 0
        0x7C00_0000 | 0xC2 << 17 | 128,             // v_cmp_eq_u32 vcc_lo, 0, v0
        0xBE80_0000 | 20 << 16 | 0x3C << 8 | VCC_LO, // s_and_saveexec_b32 s20, vcc_lo
        0xBF80_0000 | 8 << 16 | 1,                  // s_cbranch_execz 1
        vintrp(2, 4, 2, 0, 2),                      // v_interp_mov_f32 v4, p0, attr2.x (TEXCOORD4)
        0x8000_0000 | 0x10 << 23 | EXEC_LO << 16 | 20 << 8 | EXEC_LO, // s_or_b32 exec_lo, exec_lo, s20
        READ_TEXCOORD0,
    ];
    words.extend(exp(0, 0xF, true, true, [2, 4, 2, 4]));
    words.push(S_ENDPGM);
    let ps = pixel(&words);
    for pairs in BOTH {
        let on = arbitrary(&dxil(&ps, Level::On, pairs, None), FourCC::ISG1);
        assert_eq!(on, texcoords(&[0, 4]), "{pairs:?}");
    }
}

/// A read with computed barycentrics (`v_interp_p1_f32` / `v_interp_p2_f32` with i and j the code
/// makes: the vertices' values, `attributeAtVertex`) keeps its input, here `TEXCOORD4`.
#[test]
fn a_read_of_the_vertices_values_keeps_its_input() {
    let mut words = vec![READ_TEXCOORD0, vop1(0x01, 8, 240)]; // v_mov_b32 v8, 0.5
    words.extend([vintrp(0, 9, 2, 1, 8), vintrp(1, 9, 2, 1, 8)]); // TEXCOORD4.y, i = j = 0.5
    words.extend(exp(0, 0xF, true, true, [2, 9, 2, 9]));
    words.push(S_ENDPGM);
    let ps = pixel(&words);
    for pairs in BOTH {
        let on = dxil(&ps, Level::On, pairs, None);
        assert!(names(&on).iter().any(|n| n.starts_with("dx.op.attributeAtVertex")), "{pairs:?}: {:?}", names(&on));
        assert_eq!(arbitrary(&on, FourCC::ISG1), texcoords(&[0, 4]), "{pairs:?}");
    }
}

/// The high half of parameter 1's second dword alone (`TEXCOORD3.y`): unpacked it keeps the
/// element that half comes from (`TEXCOORD3`, row 4, through `packed_half`) and not the other one
/// of the parameter; packed, the parameter is one element (named `TEXCOORD2`) and stays.
#[test]
fn a_half_keeps_the_element_it_comes_from() {
    let mut words = vec![READ_TEXCOORD0, vop1(0x01, 4, 128)];
    words.extend(vop3(0x342, 6, half_attr(1, 1, true), V, 0)); // v_interp_p1ll_f16 v6, v0, attr1.y.h
    words.extend(vop3(0x35A, 4, half_attr(1, 1, true), V + 1, V + 6)); // v_interp_p2_f16 v4, v1, attr1.y.h, v6
    words.extend(exp(0, 0xF, true, true, [2, 4, 2, 4]));
    words.push(S_ENDPGM);
    let ps = pixel(&words);
    assert_eq!(arbitrary(&dxil(&ps, Level::On, Pairs::Off, None), FourCC::ISG1), texcoords(&[0, 3]));
    assert_eq!(arbitrary(&dxil(&ps, Level::On, Pairs::On, None), FourCC::ISG1), texcoords(&[0, 2]));
}

/// A packed parameter the stage data names but no read reaches (parameter 1 here) leaves the
/// pixel's signature with the switch on; the 16-bit pairs' own rule (`hpairs::unread`) keeps it,
/// as its stage data names it.
#[test]
fn a_packed_parameter_nothing_reads_leaves() {
    let off = arbitrary(&dxil(&ps_some(), Level::Off, Pairs::On, None), FourCC::ISG1);
    let on = arbitrary(&dxil(&ps_some(), Level::On, Pairs::On, None), FourCC::ISG1);
    assert!(off.contains(&("TEXCOORD".to_owned(), 2)), "{off:?}");
    assert!(!on.contains(&("TEXCOORD".to_owned(), 2)), "{on:?}");
}

/// A pixel read of an input its signature lacks fails the translation ("an input the signature
/// lacks"): a read the narrowing missed would be loud, never a wrong value.
#[test]
fn a_read_of_an_input_left_out_fails_the_translation() {
    let (native, mut inputs, targets) = ps_some();
    inputs.retain(|e| !(e.kind == 0 && e.index == 5));
    for trim in [Level::Off, Level::On] {
        let e = lowered(&(native.clone(), inputs.clone(), targets.clone()), trim, Pairs::Off, None).expect_err("translated");
        assert!(e.contains("an input the signature lacks"), "{trim:?}: {e}");
    }
}

/// A producer translated keeping `TEXCOORD0` and `TEXCOORD5` declares those outputs only, and
/// the position and the clip distance as before; its stores to the others are gone (at least one
/// instruction a component: unpacked, 12 components). Packed, `TEXCOORD0` is parameter 0.
#[test]
fn a_kept_producer_declares_only_the_kept_outputs() {
    let kept = Kept::of(texcoords(&[0, 5]));
    for mesh in [false, true] {
        for pairs in BOTH {
            let base = dxil(&producer(mesh), Level::On, pairs, None);
            let trimmed = dxil(&producer(mesh), Level::On, pairs, Some(&kept));
            assert_eq!(arbitrary(&trimmed, FourCC::OSG1), texcoords(&[0, 5]), "mesh {mesh}, {pairs:?}");
            let system = |d: &[u8]| signature_of(d, FourCC::OSG1).into_iter().filter(|e| e.kind != 0).collect::<Vec<_>>();
            assert_eq!(system(&trimmed), system(&base), "mesh {mesh}, {pairs:?}");
            let (b, t) = (instructions(&base), instructions(&trimmed));
            let gone = if pairs == Pairs::Off { 12 } else { 8 };
            assert!(b >= t + gone, "mesh {mesh}, {pairs:?}: {b} instructions, {t} kept");
        }
    }
}

/// System values are never left out: a producer keeping no arbitrary output still declares its
/// position and clip distance.
#[test]
fn system_values_are_never_left_out() {
    for mesh in [false, true] {
        let trimmed = dxil(&producer(mesh), Level::On, Pairs::Off, Some(&Kept::default()));
        let kinds: Vec<u8> = signature_of(&trimmed, FourCC::OSG1).iter().map(|e| e.kind).collect();
        assert_eq!(kinds, vec![3, 6], "mesh {mesh}");
    }
}

/// A mesh program's maxima come down to its lanes when its outputs do not fit D3D12's 32 KiB at
/// the declared maxima; a variant keeping fewer outputs keeps the maxima its whole outputs give
/// (here 32 vertices and primitives where 256 are declared), not those that would fit now.
#[test]
fn a_kept_mesh_program_keeps_the_maxima_of_its_whole_outputs() {
    let (native, outputs) = console_ms_with(9, 256, 256);
    let ms = (native, Vec::new(), outputs);
    let maxima = |d: &[u8]| {
        let c = crate::dxbc::Container::parse(d).expect("a container");
        let p = c.part(FourCC::PSV0).expect("PSV0").data;
        (u16::from_le_bytes([p[16], p[17]]), u16::from_le_bytes([p[18], p[19]]))
    };
    let base = dxil(&ms, Level::On, Pairs::Off, None);
    let trimmed = dxil(&ms, Level::On, Pairs::Off, Some(&Kept::of(texcoords(&[0]))));
    assert_eq!(maxima(&base), (32, 32));
    assert_eq!(maxima(&trimmed), maxima(&base));
}

/// What a producer keeps for a pipeline, from the two translations' signatures: the arbitrary
/// outputs the pixel declares (packed or not); nothing with no pixel stage; every output (`None`)
/// when the pixel declares them all.
#[test]
fn kept_comes_from_the_pixels_declared_inputs() {
    for mesh in [false, true] {
        for pairs in BOTH {
            let base = dxil(&producer(mesh), Level::On, pairs, None);
            let some = dxil(&ps_some(), Level::On, pairs, None);
            let all = dxil(&ps_all(), Level::On, pairs, None);
            let kept = meshtrim::kept_for(&base, Some(&some)).expect("kept");
            assert_eq!(kept, Some(Kept::of(texcoords(&[0, 5]))), "mesh {mesh}, {pairs:?}");
            assert_eq!(meshtrim::kept_for(&base, Some(&all)).expect("kept"), None, "mesh {mesh}, {pairs:?}");
            assert_eq!(meshtrim::kept_for(&base, None).expect("kept"), Some(Kept::default()), "mesh {mesh}, {pairs:?}");
        }
    }
}

/// (semantic, index, component type, row, column, columns) of the non-system elements, in order.
fn linkage(dxil: &[u8], part: FourCC) -> Vec<(String, u32, u8, Option<u32>, u8, u8)> {
    let mut v: Vec<_> = signature_of(dxil, part)
        .into_iter()
        .filter(|e| e.kind == 0)
        .map(|e| (e.name.to_ascii_uppercase(), e.index, e.comp, e.row, e.col, e.cols))
        .collect();
    v.sort();
    v
}

/// The producer translated keeping what [`meshtrim::kept_for`] gives for the narrowed pixel
/// declares exactly the pixel's inputs: the same semantics, indices, types, rows and columns.
/// The base producer declares more (the subset a narrowed pixel links with when its producer has
/// no variant).
#[test]
fn a_kept_producer_and_its_pixel_link_exactly() {
    for mesh in [false, true] {
        for pairs in BOTH {
            let base = dxil(&producer(mesh), Level::On, pairs, None);
            let ps = dxil(&ps_some(), Level::On, pairs, None);
            let kept = meshtrim::kept_for(&base, Some(&ps)).expect("kept").expect("a variant");
            let trimmed = dxil(&producer(mesh), Level::On, pairs, Some(&kept));
            let inputs = linkage(&ps, FourCC::ISG1);
            assert_eq!(linkage(&trimmed, FourCC::OSG1), inputs, "mesh {mesh}, {pairs:?}");
            let outputs = linkage(&base, FourCC::OSG1);
            assert!(inputs.iter().all(|i| outputs.contains(i)), "mesh {mesh}, {pairs:?}");
        }
    }
}

/// The pixel program the GPU test draws with: `TEXCOORD0` flat (parameter 0's first dword),
/// `TEXCOORD5.y` (the vertex's number) and `TEXCOORD6.x` (9.0) interpolated, and the low half of
/// parameter 1's first dword (`TEXCOORD2.x`) interpolated, as the target's four u32. It reads
/// nothing of `TEXCOORD1`, `TEXCOORD3` and `TEXCOORD4`.
fn ps_drawn() -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    let mut words = vec![READ_TEXCOORD0, vintrp(0, 3, 3, 1, 0), vintrp(1, 3, 3, 1, 1)];
    words.extend([vintrp(0, 4, 3, 2, 0), vintrp(1, 4, 3, 2, 1), vop1(0x01, 5, 128)]);
    words.extend(vop3(0x342, 6, half_attr(1, 0, false), V, 0)); // v_interp_p1ll_f16 v6, v0, attr1.x
    words.extend(vop3(0x35A, 5, half_attr(1, 0, false), V + 1, V + 6)); // v_interp_p2_f16 v5, v1, attr1.x, v6
    words.extend(exp(0, 0xF, true, true, [2, 3, 4, 5]));
    words.push(S_ENDPGM);
    pixel(&words)
}

/// Draws with the translations on the hardware adapter and WARP, with the D3D12 debug layer.
#[cfg(windows)]
mod gpu {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::core::Interface;

    use super::super::HostShader;
    use super::super::host::Host;
    use super::super::hpairs_tests::gpu::{device, draw};
    use super::*;

    /// Set in the process this test starts again: the debug layer is on there.
    const CHILD: &str = "LEONIDA_TEST_MESH_TRIM_DEVICE_CHILD";

    /// `program` translated at these levels (keeping `kept`, a producer), as a host shader.
    fn translated(program: &(NativeProgram, Vec<SigElement>, Vec<SigElement>), trim: Level, pairs: Pairs, kept: Option<&Kept>) -> HostShader {
        at(trim, pairs, || {
            let make = || super::super::hpairs_tests::shader(&program.0, program.1.clone(), program.2.clone());
            match kept {
                Some(kept) => meshtrim::with_kept(kept, make),
                None => make(),
            }
        })
    }

    /// What the debug layer stored since the last call (severity, id, text), then cleared; none
    /// without the layer.
    fn said(host: &Host) -> Vec<(i32, i32, String)> {
        let Ok(queue) = host.device.cast::<ID3D12InfoQueue>() else {
            return Vec::new();
        };
        // SAFETY: each message is read into a buffer of the size the queue asks for, aligned for
        // the message header.
        unsafe {
            let out = (0..queue.GetNumStoredMessages())
                .map(|i| {
                    let mut len = 0;
                    let _ = queue.GetMessage(i, None, &mut len);
                    let mut bytes = vec![0u64; len.div_ceil(8)];
                    let message = bytes.as_mut_ptr().cast::<D3D12_MESSAGE>();
                    match queue.GetMessage(i, Some(message), &mut len) {
                        Ok(()) => (
                            (*message).Severity.0,
                            (*message).ID.0,
                            std::ffi::CStr::from_ptr((*message).pDescription.cast()).to_string_lossy().into_owned(),
                        ),
                        Err(e) => (0, 0, format!("unreadable message: {e}")),
                    }
                })
                .collect();
            queue.ClearStoredMessages();
            out
        }
    }

    /// A vertex program and a mesh program, the 16-bit pairs packed or not: the producer kept for
    /// the narrowed pixel (`meshtrim::kept_for`) with that pixel, and the whole producer with the
    /// narrowed pixel (a pixel declaring a subset of the producer's outputs, as with a producer
    /// that gets no variant), each make a pipeline and draw the pixels the whole producer and the
    /// whole pixel (the switch off) draw, bit for bit, on the hardware adapter and on WARP. Where
    /// Windows has the debug layer (Graphics Tools) the test turns it on, in a process of its own
    /// (it applies to every device made after it), and the layer says nothing of the pipelines or
    /// the draws, at any severity. A producer keeping none of the pixel's inputs (control) makes
    /// no pipeline with it, and the layer, where it runs, calls that an error.
    #[test]
    fn kept_producers_link_and_draw_as_the_whole_ones() {
        if std::env::var_os(CHILD).is_none() {
            let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let out = std::process::Command::new(std::env::current_exe().expect("this test binary"))
                .args([
                    "--exact",
                    "emit::meshtrim_tests::gpu::kept_producers_link_and_draw_as_the_whole_ones",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .expect("the test binary started again");
            let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            eprintln!("{said}");
            // One test run: a name that matches none passes with 0.
            assert!(out.status.success() && said.contains("1 passed;"), "{said}");
            return;
        }
        // SAFETY: a plain D3D12 call with a valid out pointer, before any device is made here.
        let (layer, why) = unsafe {
            let mut debug: Option<ID3D12Debug> = None;
            let got = D3D12GetDebugInterface(&mut debug);
            if let Some(debug) = &debug {
                debug.EnableDebugLayer();
            }
            (debug.is_some(), got.err().map(|e| e.message().to_string()))
        };
        eprintln!(
            "debug layer: {}",
            if layer { "on".to_owned() } else { format!("not available ({}): the runtime's own checks only", why.unwrap_or_default()) }
        );
        let mut ran = 0;
        for mesh in [false, true] {
            for pairs in BOTH {
                let whole_ps = translated(&ps_drawn(), Level::Off, pairs, None);
                let narrow_ps = translated(&ps_drawn(), Level::On, pairs, None);
                let whole = translated(&producer(mesh), Level::On, pairs, None);
                let kept = meshtrim::kept_for(&whole.dxil, Some(&narrow_ps.dxil)).expect("kept").expect("a variant");
                let trimmed = translated(&producer(mesh), Level::On, pairs, Some(&kept));
                let bare = translated(&producer(mesh), Level::On, pairs, Some(&Kept::default()));
                eprintln!(
                    "mesh {mesh}, {pairs:?}: kept {:?}; producer outputs {:?} -> {:?}; pixel inputs {:?} -> {:?}",
                    kept.elements(),
                    arbitrary(&whole.dxil, FourCC::OSG1),
                    arbitrary(&trimmed.dxil, FourCC::OSG1),
                    arbitrary(&whole_ps.dxil, FourCC::ISG1),
                    arbitrary(&narrow_ps.dxil, FourCC::ISG1)
                );
                for (label, warp) in [("hardware", false), ("warp", true)] {
                    let host = match device(warp, mesh) {
                        Ok(host) => host,
                        Err(e) => {
                            eprintln!("{label}: no device ({e}); skipped");
                            continue;
                        }
                    };
                    let before = said(&host);
                    let reference = draw(&host, &whole, &whole_ps, mesh, 8).unwrap_or_else(|e| panic!("{label}, mesh {mesh}, {pairs:?}, whole: {e}"));
                    let kept_pair = draw(&host, &trimmed, &narrow_ps, mesh, 8).unwrap_or_else(|e| panic!("{label}, mesh {mesh}, {pairs:?}, kept: {e}"));
                    let subset = draw(&host, &whole, &narrow_ps, mesh, 8).unwrap_or_else(|e| panic!("{label}, mesh {mesh}, {pairs:?}, subset: {e}"));
                    let messages = said(&host);
                    eprintln!(
                        "{label}, mesh {mesh}, {pairs:?}: middle pixel {:08x?}; the layer said {before:?} at the device, {messages:?} at the pipelines and draws",
                        reference[36]
                    );
                    assert!(messages.is_empty(), "{label}, mesh {mesh}, {pairs:?}: {messages:?}");
                    assert!(reference.iter().all(|p| p[2] == ROW6[1]), "{label}, mesh {mesh}, {pairs:?}: {:08x?}", reference[36]);
                    assert!(kept_pair == reference, "{label}, mesh {mesh}, {pairs:?}: kept {:08x?}, whole {:08x?}", kept_pair[36], reference[36]);
                    assert!(subset == reference, "{label}, mesh {mesh}, {pairs:?}: subset {:08x?}, whole {:08x?}", subset[36], reference[36]);
                    let refused = if mesh { host.mesh_pipeline(&bare, &narrow_ps) } else { host.pipeline(&bare, &narrow_ps) };
                    let messages = said(&host);
                    eprintln!("{label}, mesh {mesh}, {pairs:?}: a producer keeping none (control): {:?}; the layer said {messages:?}", refused.as_ref().err());
                    assert!(refused.is_err(), "{label}, mesh {mesh}, {pairs:?}: a pipeline whose producer lacks the pixel's inputs was made");
                    // (Severity 0, 1: corruption, error.)
                    assert!(!layer || messages.iter().any(|m| m.0 <= 1), "{label}, mesh {mesh}, {pairs:?}: the layer let it pass: {messages:?}");
                    ran += 1;
                }
            }
        }
        assert!(ran > 0, "no device");
    }
}
