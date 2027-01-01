//! The console's 16-bit attribute pairs kept packed (`super::hpairs`, `LEONIDA_HALF_PAIRS`): a
//! console vertex program and a mesh program exporting two parameters of 16-bit pairs, and the
//! pixel program reading them, translated with the switch off and on.
//!
//! The producers: rows 1 and 2 (`TEXCOORD0`, `TEXCOORD1`, two 16-bit values each, declared
//! constant) in parameter 0, rows 3 and 4 (`TEXCOORD2`, `TEXCOORD3`, linear) in parameter 1, as the
//! console packs them (two per dword); the position of a triangle over the whole target from the
//! vertex's number. The pixel program: parameter 0 flat (`v_interp_mov_f32` P0 of each dword), the
//! low half of parameter 1's first dword interpolated (`v_interp_p1ll_f16`, `v_interp_p2_f16`).
//! The GPU tests add producers whose parameter 1 varies by vertex over a triangle seen at a slant
//! (each vertex its own w), read interpolated in several modes, and the quad differences of such a
//! read (what a sample's level of detail comes from), and over a rectangle list, a line list and a
//! point list.

use super::container::SigElement;
use super::hpairs::{self, Level};
use super::lower;
use crate::dxbc::FourCC;
use crate::native::{HwStage, NativeProgram, PsInput, StageIo, Usage, VsOutput};
use crate::{io, ir, resource, structure};

pub(super) const S_ENDPGM: u32 = 0xBF81_0000;

/// What the producers export in parameter 0, dword 0 (the first vertex's: they XOR it with the
/// vertex's number): an f16 signalling NaN low, a negative denormal high.
pub(super) const PARAM0_DWORD0: u32 = 0x8001_7C01;
/// Parameter 0, dword 1: -0 low, the largest f16 high.
pub(super) const PARAM0_DWORD1: u32 = 0x7BFF_8000;
/// Parameter 1, dwords 0 and 1: 1.0 and 2.0, 0.5 and -1.0.
pub(super) const PARAM1: [u32; 2] = [0x4000_3C00, 0xBC00_3800];

pub(super) const fn vop1(op: u32, vdst: u32, src0: u32) -> u32 {
    0x7E00_0000 | vdst << 17 | op << 9 | (src0 & 0x1FF)
}

pub(super) const fn vop2(op: u32, vdst: u32, vsrc1: u32, src0: u32) -> u32 {
    op << 25 | vdst << 17 | vsrc1 << 9 | (src0 & 0x1FF)
}

const fn vop3(op: u32, vdst: u32, src0: u32, src1: u32, src2: u32) -> [u32; 2] {
    [
        0x35 << 26 | (op & 0x3FF) << 16 | vdst,
        (src2 & 0x1FF) << 18 | (src1 & 0x1FF) << 9 | (src0 & 0x1FF),
    ]
}

/// VINTRP `op vdst, vsrc, attr<attr>.<chan>` (op 2: `v_interp_mov_f32`, vsrc 2: P0).
const fn vintrp(op: u32, vdst: u32, attr: u32, chan: u32, vsrc: u32) -> u32 {
    0xC800_0000 | vdst << 18 | op << 16 | attr << 10 | chan << 8 | vsrc
}

/// `exp <target> v[srcs]` with the channels `en` enables.
pub(super) const fn exp(target: u32, en: u32, done: bool, vm: bool, srcs: [u32; 4]) -> [u32; 2] {
    [
        0xF800_0000 | (vm as u32) << 12 | (done as u32) << 11 | target << 4 | en,
        srcs[3] << 24 | srcs[2] << 16 | srcs[1] << 8 | srcs[0],
    ]
}

/// A 32-bit element of four columns at `row` (`kind`: 3 position, 16 target; `comp` its type).
fn whole_row(name: &str, kind: u8, comp: u8, interp: u8, row: u32) -> SigElement {
    SigElement {
        name: name.into(),
        index: 0,
        kind,
        comp,
        interp,
        row: Some(row),
        col: 0,
        cols: 4,
        usage: 0,
        half: false,
    }
}

/// `TEXCOORD<index>`: two 16-bit floats at `row` (columns `col` and the next).
fn halves(index: u32, interp: u8, row: u32, col: u8) -> SigElement {
    SigElement {
        name: "TEXCOORD".into(),
        index,
        kind: 0,
        comp: 9,
        interp,
        row: Some(row),
        col,
        cols: 2,
        usage: 0,
        half: true,
    }
}

/// The console signature between the producers and the pixel program: the position, then the
/// 16-bit rows (the first two constant, as the producers' PSV0 says, the last two linear).
pub(super) fn varyings() -> Vec<SigElement> {
    vec![
        whole_row("SV_Position", 3, 9, 4, 0),
        halves(0, 1, 1, 0),
        halves(1, 1, 2, 0),
        halves(2, 2, 3, 0),
        halves(3, 2, 4, 0),
    ]
}

/// The code both producers run once the vertex's number is in `v0`: the triangle's corner of
/// that number, (-1, -1), (3, -1) or (-1, 3), then parameters 0 and 1.
fn producer_code(words: &mut Vec<u32>) {
    position_code(words);
    parameter_code(words);
}

/// Parameters 0 and 1, and the program's end.
fn parameter_code(words: &mut Vec<u32>) {
    words.extend([vop2(0x1D, 5, 0, 0xFF), PARAM0_DWORD0]); // v_xor_b32 v5, lit, v0
    words.extend([vop1(0x01, 6, 0xFF), PARAM0_DWORD1]);
    words.extend([vop1(0x01, 7, 0xFF), PARAM1[0]]);
    words.extend([vop1(0x01, 8, 0xFF), PARAM1[1]]);
    words.extend(exp(32, 0x3, false, false, [5, 6, 0, 0])); // exp param0 v5, v6
    words.extend(exp(33, 0x3, false, false, [7, 8, 0, 0])); // exp param1 v7, v8
    words.push(S_ENDPGM);
}

/// The corner of the triangle over the whole target of the vertex's number (in `v0`), (-1, -1),
/// (3, -1) or (-1, 3), exported as the position (`v1` to `v4`).
fn position_code(words: &mut Vec<u32>) {
    const V: u32 = 256;
    words.extend([
        vop2(0x1B, 1, 0, 0x81), // v_and_b32 v1, 1, v0
        vop2(0x1B, 2, 0, 0x82), // v_and_b32 v2, 2, v0
        vop1(0x06, 1, V + 1),   // v_cvt_f32_u32 v1, v1
        vop1(0x06, 2, V + 2),   // v_cvt_f32_u32 v2, v2
    ]);
    words.extend(vop3(0x14B, 1, V + 1, 246, 243)); // v_fma_f32 v1, v1, 4.0, -1.0
    words.extend(vop3(0x14B, 2, V + 2, 244, 243)); // v_fma_f32 v2, v2, 2.0, -1.0
    words.push(vop1(0x01, 3, 128)); // v_mov_b32 v3, 0
    words.push(vop1(0x01, 4, 242)); // v_mov_b32 v4, 1.0
    words.extend(exp(12, 0xF, true, false, [1, 2, 3, 4])); // exp pos0 v1, v2, v3, v4 done
}

/// The stage data of the producers' parameters: rows 1 and 3, each with its partner after it.
fn producer_outputs() -> Vec<VsOutput> {
    let output = |row, param| VsOutput {
        usage: Usage::Generic,
        row,
        param,
        fp16: true,
        pack2: true,
    };
    vec![output(1, 0), output(3, 1)]
}

/// The console vertex program (the vertex's number in `v0`): (program, its output signature).
pub(super) fn console_vs() -> (NativeProgram, Vec<SigElement>) {
    let mut words = Vec::new();
    producer_code(&mut words);
    let native = NativeProgram {
        stage: HwStage::Vs,
        wave64: false,
        vgprs: 9,
        layout: Vec::new(),
        used: Vec::new(),
        io: StageIo::Vs {
            inputs: Vec::new(),
            outputs: producer_outputs(),
        },
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    (native, varyings())
}

/// The console pixel program: (program, its input signature, its output signature). It writes
/// parameter 0's two dwords (flat) to the target's x and y, and the interpolated low half of
/// parameter 1's first dword to the low half of z and w.
pub(super) fn console_ps() -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    const V: u32 = 256;
    let mut words = vec![
        vintrp(2, 2, 0, 0, 2), // v_interp_mov_f32 v2, p0, attr0.x
        vintrp(2, 3, 0, 1, 2), // v_interp_mov_f32 v3, p0, attr0.y
        vop1(0x01, 4, 128),    // v_mov_b32 v4, 0
    ];
    words.extend(vop3(0x342, 5, 1, V, 0)); // v_interp_p1ll_f16 v5, v0, attr1.x
    words.extend(vop3(0x35A, 4, 1, V + 1, V + 5)); // v_interp_p2_f16 v4, v1, attr1.x, v5
    words.extend(exp(0, 0xF, true, true, [2, 3, 4, 4])); // exp mrt0 v2, v3, v4, v4 done vm
    words.push(S_ENDPGM);
    let input = |row, attr, flat| PsInput {
        usage: Usage::Generic,
        row,
        mask: 3,
        attr,
        flat,
        fp16: true,
        pack2: true,
        row2: row + 1,
    };
    let native = NativeProgram {
        stage: HwStage::Ps,
        wave64: false,
        vgprs: 8,
        layout: Vec::new(),
        used: Vec::new(),
        io: StageIo::Ps {
            inputs: vec![input(1, 0, true), input(3, 1, false)],
            // PERSP_CENTER_ENA: i and j in v0 and v1.
            input_addr: 1 << 1,
            db_shader_control: 0,
            cb_shader_mask: 0xF,
            patches: Vec::new(),
        },
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let target = whole_row("SV_Target", 16, 5, 0, 0);
    (native, varyings(), vec![target])
}

/// `native` lowered with these console signatures, or why it was not; validated where `dxil.dll`
/// is.
fn try_lowered(
    native: &NativeProgram,
    inputs: Vec<SigElement>,
    outputs: Vec<SigElement>,
) -> Result<lower::Lowered, String> {
    let lowered = lowered_as_is(native, inputs, outputs)?;
    if let Ok(mut v) =
        super::validator::Validator::load(super::validator::Validator::default_path().as_deref())
    {
        v.validate(&mut lowered.dxil.clone())
            .map_err(|e| format!("DXIL validation failed: {e}"))?;
    }
    Ok(lowered)
}

/// `native` lowered with these console signatures, or why it was not, not validated.
pub(super) fn lowered_as_is(
    native: &NativeProgram,
    inputs: Vec<SigElement>,
    outputs: Vec<SigElement>,
) -> Result<lower::Lowered, String> {
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
    let st = structure::structure(&p).expect("structure");
    let res =
        resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
    let stage_io = io::raise(&p, native).expect("io::raise");
    lower::lower(&lower::Parts {
        native,
        p: &p,
        st: &st,
        io: &stage_io,
        res: &res,
        inputs,
        outputs,
        prims: Vec::new(),
        mesh_stride: 0,
    })
    .map_err(|e| e.to_string())
}

/// `native` translated as a host shader, validated where `dxil.dll` is.
pub(super) fn shader(
    native: &NativeProgram,
    inputs: Vec<SigElement>,
    outputs: Vec<SigElement>,
) -> super::HostShader {
    let l = try_lowered(native, inputs, outputs).expect("lower");
    assert!(l.samplers.is_empty());
    if let Ok(mut v) =
        super::validator::Validator::load(super::validator::Validator::default_path().as_deref())
    {
        let mut copy = l.dxil.clone();
        v.validate(&mut copy).expect("DXIL validation failed");
    }
    super::HostShader {
        stage: native.stage,
        dxil: l.dxil,
        user_data: l.user_data,
        static_samplers: Vec::new(),
        samplers: l.samplers,
        root_cbvs: l.root_cbvs,
        table_lists: l.table_lists,
        root_constants: l.root_constants,
        root_srvs: l.root_srvs,
        root_uavs: l.root_uavs,
        root_indexed_views: Vec::new(),
        half_views: l.half_views,
        half_accesses: l.half_accesses,
        lds_meetings: l.lds_meetings,
        constant_reads: l.constant_reads,
        slot_views: l.slot_views,
        packed_outputs: l.packed_outputs,
    }
}

/// The console mesh program: one wave of 32 lanes; lane n is vertex n (n < 3) of the vertex
/// program's triangle, with its parameters, and lane 0's primitive is that triangle from vertex 1
/// (indices 1, 2, 0): its flat values are vertex 1's. (program, its vertex output signature).
pub(super) fn console_ms() -> (NativeProgram, Vec<SigElement>) {
    // v_mbcnt_lo_u32_b32 v0, -1, 0: the lane's number, its vertex's.
    let mut words = vec![0xD765_0000, 193 | 128 << 9];
    // v_mov_b32 v9, (1, 2, 0); exp prim v9 done
    words.extend([vop1(0x01, 9, 0xFF), 2 << 10 | 1]);
    words.extend(exp(20, 0x1, true, false, [9, 0, 0, 0]));
    producer_code(&mut words);
    let native = NativeProgram {
        stage: HwStage::Ms,
        wave64: false,
        vgprs: 10,
        layout: Vec::new(),
        used: Vec::new(),
        io: StageIo::Ms(crate::native::MeshIo {
            outputs: producer_outputs(),
            clip_cntl: 0,
            threads: 32,
            max_vertices: 3,
            max_primitives: 1,
            topology: 2,
            lds_bytes: 0,
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    (native, varyings())
}

/// [`console_ms`] with the bits of its three corners' x, y, z and w from `corners`.
pub(super) fn console_ms_at(corners: [[u32; 4]; 3]) -> (NativeProgram, Vec<SigElement>) {
    const V: u32 = 256;
    let (mut native, outputs) = console_ms();
    // v_mbcnt_lo_u32_b32 v0, -1, 0; v_mov_b32 v9, (1, 2, 0); exp prim v9 done
    let mut words = vec![0xD765_0000, 193 | 128 << 9, vop1(0x01, 9, 0xFF), 2 << 10 | 1];
    words.extend(exp(20, 0x1, true, false, [9, 0, 0, 0]));
    for (corner, n) in corners.iter().zip(0..) {
        if n > 0 {
            words.push(0x7C00_0000 | 0xC2 << 17 | (128 + n)); // v_cmp_eq_u32 vcc, n, v0
        }
        for (&bits, at) in corner.iter().zip(1..) {
            words.extend([vop1(0x01, if n > 0 { 5 } else { at }, 0xFF), bits]); // v_mov_b32 v5 (or its place), lit
            if n > 0 {
                words.push(vop2(0x01, at, 5, V + at)); // v_cndmask_b32 v<at>, v<at>, v5, vcc
            }
        }
    }
    words.extend(exp(12, 0xF, true, false, [1, 2, 3, 4])); // exp pos0 v1, v2, v3, v4 done
    parameter_code(&mut words);
    native.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    (native, outputs)
}

/// `f` with the level `level` on this thread.
fn at<T>(level: Level, f: impl FnOnce() -> T) -> T {
    hpairs::with_level(level, f)
}

/// The elements of an emitted container's signature part.
fn signature_of(dxil: &[u8], fourcc: FourCC) -> Vec<SigElement> {
    let c = crate::dxbc::Container::parse(dxil).expect("a container");
    super::signature(c.part(fourcc).expect("the signature part").data).expect("a signature")
}

/// The components of the elements that carry values between the stages (no system value: the
/// pixel's barycentrics come from the rasterizer).
fn components(elements: &[SigElement]) -> u32 {
    elements
        .iter()
        .filter(|e| e.kind == 0)
        .map(|e| u32::from(e.cols))
        .sum()
}

/// (name, index, component type, row, column, columns) of the non-system elements, sorted.
fn varyings_of(elements: &[SigElement]) -> Vec<(String, u32, u8, Option<u32>, u8, u8)> {
    let mut v: Vec<_> = elements
        .iter()
        .filter(|e| e.kind == 0)
        .map(|e| (e.name.clone(), e.index, e.comp, e.row, e.col, e.cols))
        .collect();
    v.sort();
    v
}

fn names(dxil: &[u8]) -> Vec<String> {
    super::lower::int_image_load_tests::dxil_names(dxil)
}

/// The vertex, pixel and mesh programs translated at `level`.
fn translated(level: Level) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    at(level, || {
        let (vs, outputs) = console_vs();
        let (ps, inputs, targets) = console_ps();
        let (ms, mesh_outputs) = console_ms();
        (
            shader(&vs, Vec::new(), outputs).dxil,
            shader(&ps, inputs, targets).dxil,
            shader(&ms, Vec::new(), mesh_outputs).dxil,
        )
    })
}

/// With the switch off the vertex, mesh and pixel programs declare their 16-bit values as before
/// it: each element of the console's signature an element of its own, at its row and columns,
/// none of them a u32 element. (That their bytes are the translator's before the switch was
/// checked against the translator without the switch: for these programs once, at an earlier
/// parent commit, and for every program of a title's book (`tests/half_pairs_book.rs`); bytes are
/// not pinned here, so that an unrelated change of the translator does not move this test.)
#[test]
fn off_the_translations_are_as_before() {
    let (vs, ps, ms) = translated(Level::Off);
    let console = varyings_of(&varyings());
    for (stage, dxil, part) in [
        ("vertex", &vs, FourCC::OSG1),
        ("pixel", &ps, FourCC::ISG1),
        ("mesh", &ms, FourCC::OSG1),
    ] {
        assert_eq!(varyings_of(&signature_of(dxil, part)), console, "{stage}");
    }
}

/// Both parameters (two dwords of 16-bit pairs each, one read flat, one interpolated) are one u32
/// element of two components at their first row, named after their first element, in the vertex
/// and mesh programs' outputs and in the pixel program's inputs alike.
#[test]
fn pairs_take_one_component_per_console_dword_on_both_sides() {
    let (vs0, ps0, ms0) = translated(Level::Off);
    let (vs, ps, ms) = translated(Level::On);
    let packed = |index, row| ("TEXCOORD".to_owned(), index, 5, Some(row), 0, 2);
    for (stage, on, off, part) in [
        ("vertex", &vs, &vs0, FourCC::OSG1),
        ("mesh", &ms, &ms0, FourCC::OSG1),
        ("pixel", &ps, &ps0, FourCC::ISG1),
    ] {
        let (now, before) = (signature_of(on, part), signature_of(off, part));
        // Four 16-bit pairs, four components fewer.
        assert_eq!(
            components(&now) + 4,
            components(&before),
            "{stage}: {now:?}"
        );
        assert_eq!(
            varyings_of(&now),
            vec![packed(0, 1), packed(2, 3)],
            "{stage}"
        );
    }
    // What the pixel program reads, each producer writes, at the same rows and columns.
    let pixel = varyings_of(&signature_of(&ps, FourCC::ISG1));
    assert_eq!(varyings_of(&signature_of(&vs, FourCC::OSG1)), pixel);
    assert_eq!(varyings_of(&signature_of(&ms, FourCC::OSG1)), pixel);
}

/// With the switch on, a producer translated with the pairs unpacked whatever the switch says
/// (`hpairs::with_level`, as `emit::translate_unpacked` asks for it: the producer of a pixel
/// program replaced by hand-written code, which declares the pairs unpacked) is its translation
/// with the switch off, bit for bit, and says it packs no output; its translation on says it does.
/// A pixel program's translation says it packs no output whatever it reads.
#[test]
fn a_producer_translated_unpacked_is_its_translation_off() {
    let (vs_off, ps_off, ms_off) = translated(Level::Off);
    let (vs, outputs) = console_vs();
    let (ms, mesh_outputs) = console_ms();
    let (ps, inputs, targets) = console_ps();
    at(Level::On, || {
        for (stage, native, outputs, off) in [
            ("vertex", &vs, &outputs, &vs_off),
            ("mesh", &ms, &mesh_outputs, &ms_off),
        ] {
            let packed = shader(native, Vec::new(), outputs.clone());
            assert!(packed.packed_outputs, "{stage}: on, its outputs are packed");
            let unpacked =
                hpairs::with_level(Level::Off, || shader(native, Vec::new(), outputs.clone()));
            assert!(!unpacked.packed_outputs, "{stage}: unpacked");
            assert!(
                unpacked.dxil == *off,
                "{stage}: unpacked is not the translation off"
            );
            // And the level of the thread is the switch's again after it.
            assert!(
                shader(native, Vec::new(), outputs.clone()).dxil == packed.dxil,
                "{stage}"
            );
        }
        assert!(
            !shader(&ps, inputs.clone(), targets.clone()).packed_outputs,
            "pixel, on"
        );
    });
    let ps_off_shader = at(Level::Off, || shader(&ps, inputs, targets));
    assert!(
        ps_off_shader.dxil == ps_off && !ps_off_shader.packed_outputs,
        "pixel, off"
    );
    let (vs_shader, ms_shader) = at(Level::Off, || {
        (
            shader(&vs, Vec::new(), outputs),
            shader(&ms, Vec::new(), mesh_outputs),
        )
    });
    assert!(
        !vs_shader.packed_outputs && !ms_shader.packed_outputs,
        "off, no output is packed"
    );
}

/// The producers store each dword as it is (u32), with no 16-bit value widened.
#[test]
fn an_exported_pair_stores_the_console_dword() {
    let ((vs0, _, ms0), (vs, _, ms)) = (translated(Level::Off), translated(Level::On));
    let has = |d: &[u8], name: &str| names(d).iter().any(|n| n == name);
    assert!(has(&vs0, "dx.op.legacyF16ToF32") && has(&ms0, "dx.op.legacyF16ToF32"));
    assert!(!has(&vs, "dx.op.legacyF16ToF32"), "{:?}", names(&vs));
    assert!(!has(&ms, "dx.op.legacyF16ToF32"), "{:?}", names(&ms));
    assert!(has(&vs, "dx.op.storeOutput.i32") && !has(&vs0, "dx.op.storeOutput.i32"));
    assert!(has(&ms, "dx.op.storeVertexOutput.i32") && !has(&ms0, "dx.op.storeVertexOutput.i32"));
}

/// The pixel evaluates an interpolated half from the three vertices' dwords (the half widened as
/// the console widens it) and the barycentrics of its mode, where it loaded a 32-bit float the
/// host interpolated.
#[test]
fn an_interpolated_pair_is_interpolated_from_its_vertices() {
    let ((_, ps0, _), (_, ps, _)) = (translated(Level::Off), translated(Level::On));
    let has = |d: &[u8], name: &str| names(d).iter().any(|n| n == name);
    assert!(
        has(&ps, "dx.op.attributeAtVertex.i32") && has(&ps, "dx.op.legacyF16ToF32"),
        "{:?}",
        names(&ps)
    );
    assert!(
        !has(&ps0, "dx.op.attributeAtVertex.i32"),
        "{:?}",
        names(&ps0)
    );
    let barycentrics = |d: &[u8]| signature_of(d, FourCC::ISG1).iter().any(|e| e.kind == 28);
    assert!(barycentrics(&ps) && !barycentrics(&ps0));
}

/// The pixel program loads parameter 0's dwords as they are (u32) where it read 32-bit floats.
#[test]
fn a_flat_pair_loads_the_console_dword() {
    let ((_, ps0, _), (_, ps, _)) = (translated(Level::Off), translated(Level::On));
    let has = |d: &[u8], name: &str| names(d).iter().any(|n| n == name);
    assert!(has(&ps, "dx.op.loadInput.i32"), "{:?}", names(&ps));
    assert!(!has(&ps0, "dx.op.loadInput.i32"), "{:?}", names(&ps0));
}

/// A pixel program that interpolates a parameter its producer declares constant: packed, it is
/// interpolated from its vertices as the others (off, the host interpolates the 32-bit floats).
#[test]
fn a_constant_parameter_the_pixel_interpolates_is_interpolated_from_its_vertices() {
    let (mut ps, inputs, targets) = console_ps();
    // Parameter 0's first dword interpolated: v_interp_p1ll_f16 v5, v0, attr0.x;
    // v_interp_p2_f16 v4, v1, attr0.x, v5; exp mrt0 v4, v4, v4, v4 done vm.
    let mut words = vec![vop1(0x01, 4, 128)];
    words.extend(vop3(0x342, 5, 0, 256, 0));
    words.extend(vop3(0x35A, 4, 0, 257, 261));
    words.extend(exp(0, 0xF, true, true, [4, 4, 4, 4]));
    words.push(S_ENDPGM);
    ps.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let off = at(Level::Off, || {
        try_lowered(&ps, inputs.clone(), targets.clone())
    })
    .expect("off");
    let on = at(Level::On, || try_lowered(&ps, inputs, targets)).expect("on");
    assert!(
        names(&on.dxil)
            .iter()
            .any(|n| n == "dx.op.attributeAtVertex.i32")
    );
    assert!(
        !names(&off.dxil)
            .iter()
            .any(|n| n == "dx.op.attributeAtVertex.i32")
    );
}

/// Which parameters pack: whole rows of 16-bit values and nothing else, as the producer and the
/// pixel each find them from their own signature and stage data. Not the interpolation modes their
/// PSV0s declare, which D3D12 does not require to match between the two programs: a producer
/// declaring every 16-bit output linear and a pixel declaring some of them constant pack alike.
#[test]
fn only_whole_parameters_pack() {
    let (vs, outputs) = console_vs();
    let (ps, inputs, _) = console_ps();
    let param = |row: u8, elements: Vec<usize>| hpairs::Packed {
        row,
        dwords: 2,
        elements,
    };
    let both = vec![param(1, vec![1, 2]), param(3, vec![3, 4])];
    assert_eq!(hpairs::packed(&vs.io, &outputs, Level::On), both);
    assert_eq!(hpairs::packed(&ps.io, &inputs, Level::On), both);
    assert_eq!(hpairs::packed(&vs.io, &outputs, Level::Off), vec![]);
    assert_eq!(hpairs::packed(&ps.io, &inputs, Level::Off), vec![]);
    // Modes of every mix, on either side: the same parameters pack.
    for modes in [[2, 2, 2, 2], [1, 2, 2, 1], [2, 1, 4, 3]] {
        for (io, signature) in [(&vs.io, &outputs), (&ps.io, &inputs)] {
            let mut mixed = signature.clone();
            for (e, m) in mixed[1..].iter_mut().zip(modes) {
                e.interp = m;
            }
            assert_eq!(
                hpairs::packed(io, &mixed, Level::On),
                both,
                "modes {modes:?}"
            );
        }
    }
    // An element of row 3 behind TEXCOORD2 (columns 2-3) goes into parameter 0's free dword
    // (`packed_layout`): neither parameter holds whole rows of its own, neither packs, on either side.
    for (io, signature) in [(&vs.io, &outputs), (&ps.io, &inputs)] {
        let mut behind = signature.clone();
        behind.push(halves(5, 2, 3, 2));
        assert_eq!(hpairs::packed(io, &behind, Level::On), vec![]);
    }
}

/// Each side sees only its own signature: a producer declaring an element its pixel does not (a
/// 16-bit one placed into a parameter, or a 32-bit one in a parameter's row) packs nothing there,
/// while the pixel, whose rows are whole without it, packs. Their pipeline does not link with the
/// switch on (it does off): the book test is the guard (`tests/half_pairs_book.rs`).
#[test]
fn a_producer_element_the_pixel_does_not_declare_leaves_the_sides_apart() {
    let (vs, outputs) = console_vs();
    let (ps, inputs, _) = console_ps();
    let both = hpairs::packed(&ps.io, &inputs, Level::On);
    assert_eq!(both.len(), 2);
    let mut behind = outputs.clone();
    behind.push(halves(5, 2, 3, 2));
    assert_eq!(hpairs::packed(&vs.io, &behind, Level::On), vec![]);
    // A 32-bit element in row 4 (columns 2-3): `packed_layout` places it into parameter 0's free
    // dword, so neither parameter is whole on the producer's side.
    let mut wide = outputs.clone();
    wide.push(SigElement {
        half: false,
        ..halves(6, 2, 4, 2)
    });
    assert_eq!(hpairs::packed(&vs.io, &wide, Level::On), vec![]);
}

/// The pixel program that reads parameter 0 flat and nothing else: its stage data names only
/// parameter 0, though its signature declares every row.
fn ps_of_parameter_0() -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    let (mut ps, inputs, targets) = console_ps();
    // v_interp_mov_f32 v2, p0, attr0.x; v_interp_mov_f32 v3, p0, attr0.y; exp mrt0 v2, v3, v2, v3
    let mut words = vec![vintrp(2, 2, 0, 0, 2), vintrp(2, 3, 0, 1, 2)];
    words.extend(exp(0, 0xF, true, true, [2, 3, 2, 3]));
    words.push(S_ENDPGM);
    ps.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    if let StageIo::Ps {
        inputs: entries, ..
    } = &mut ps.io
    {
        entries.truncate(1);
    }
    (ps, inputs, targets)
}

/// The pixel's 16-bit elements its stage data never reads (here parameter 1's, which it neither
/// names nor pairs) are left out of its signature with the switch on: their producer may pack
/// them into an element named after another, and a pixel input that no producer output gives
/// does not link.
#[test]
fn unread_pairs_are_left_out_of_the_pixel_signature() {
    let (ps, inputs, targets) = ps_of_parameter_0();
    let indices = |level| -> Vec<u32> {
        let dxil = at(level, || try_lowered(&ps, inputs.clone(), targets.clone()))
            .expect("lower")
            .dxil;
        varyings_of(&signature_of(&dxil, FourCC::ISG1))
            .iter()
            .map(|e| e.1)
            .collect()
    };
    assert_eq!(indices(Level::Off), vec![0, 1, 2, 3]);
    assert_eq!(indices(Level::On), vec![0]);
}

/// The DXIL validator (`dxil.dll`, `LEONIDA_DXIL` or the newest Windows SDK's): these tests need
/// it, and fail when it cannot be loaded rather than pass unchecked.
fn validated(dxil: &[u8]) {
    let mut v =
        super::validator::Validator::load(super::validator::Validator::default_path().as_deref())
            .unwrap_or_else(|e| panic!("no DXIL validator (set LEONIDA_DXIL): {e}"));
    let mut copy = dxil.to_vec();
    v.validate(&mut copy)
        .unwrap_or_else(|e| panic!("DXIL validation failed: {e}"));
}

/// A pixel program reading both halves of parameter 1's first dword, the low half at the pixel's
/// center and then the high one in the mode of SPI_PS_INPUT_ADDR bit `other`: 0 the sample or 2
/// the centroid (two perspective modes), 1 the center again (one), 5 the noperspective center (one
/// of each kind). (program, inputs, outputs)
fn two_modes_ps(other: u32) -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    const V: u32 = 256;
    // The enabled pairs in bit order: the center's i and j in v0, v1 or in v2, v3.
    let (center, second) = match other {
        0 => (V + 2, V),
        1 => (V, V),
        _ => (V, V + 2),
    };
    let mut words = vec![vop1(0x01, 6, 128), vop1(0x01, 8, 128)];
    words.extend(vop3(0x342, 7, 1, center, 0)); // v_interp_p1ll_f16 v7, center i, attr1.x
    words.extend(vop3(0x35A, 6, 1, center + 1, V + 7)); // v_interp_p2_f16 v6, center j, attr1.x, v7
    words.extend(vop3(0x342, 9, 0x101, second, 0)); // v_interp_p1ll_f16 v9, other i, attr1.x.h
    words.extend(vop3(0x35A, 8, 0x101, second + 1, V + 9)); // v_interp_p2_f16 v8, other j, attr1.x.h, v9
    words.push(vop1(0x0B, 6, V + 6)); // v_cvt_f32_f16 v6, v6
    words.push(vop1(0x0B, 8, V + 8)); // v_cvt_f32_f16 v8, v8
    words.extend(exp(0, 0xF, true, true, [6, 8, 6, 8]));
    words.push(S_ENDPGM);
    let mode = match other {
        0 => 6,
        1 => 2,
        2 => 3,
        5 => 4,
        _ => unreachable!("bit {other}"),
    };
    float_ps(mode, 1 << 1 | 1 << other, &words)
}

/// [`two_modes_ps`] at the center and the centroid.
fn center_and_centroid_ps() -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    two_modes_ps(2)
}

/// The interpolation modes the `PSV0` of `dxil` declares for its barycentrics inputs, in order.
fn barycentrics_modes(dxil: &[u8]) -> Vec<u8> {
    let c = crate::dxbc::Container::parse(dxil).expect("a container");
    let d = c.part(FourCC::PSV0).expect("PSV0").data;
    let u = |at: usize| u32::from_le_bytes(d[at..at + 4].try_into().unwrap()) as usize;
    let inputs = usize::from(d[4 + 28]);
    let mut at = 4 + u(0);
    let resources = u(at);
    at += 4;
    if resources > 0 {
        at += 4 + resources * u(at);
    }
    at += 4 + u(at); // the strings
    at += 4 + 4 * u(at); // the semantic indices
    let size = u(at);
    at += 4;
    (0..inputs)
        .map(|k| &d[at + k * size..at + (k + 1) * size])
        .filter(|e| e[11] == 28)
        .map(|e| e[13])
        .collect()
}

/// A barycentrics element as a console pixel program's signature declares it, in `mode`, unread.
fn console_barycentrics(index: u32, mode: u8) -> SigElement {
    SigElement {
        name: "SV_Barycentrics".into(),
        index,
        kind: 28,
        comp: 9,
        interp: mode,
        row: None,
        col: 0,
        cols: 3,
        usage: 0,
        half: false,
    }
}

/// DXIL takes at most two barycentrics elements, one perspective and one noperspective
/// (META.BARYCENTRICSTWOPERSPECTIVES). A pixel reading packed halves in two perspective modes
/// (the center, then the centroid or the sample) reads both through the first read's element and
/// validates. (Evaluating that element at the other mode's location, `evalCentroid` or
/// `evalSampleIndex`, validates too, but an RTX 3090 reads 0 through it and WARP stops on it.)
///
/// The element keeps the first read's mode (here the center's, 2); a read of each kind (the center
/// and the noperspective center) takes one element of each, modes 2 and 4.
#[test]
fn two_perspective_modes_share_one_barycentrics_element() {
    for (other, want) in [(2, vec![2]), (0, vec![2]), (5, vec![2, 4])] {
        let (ps, inputs, targets) = two_modes_ps(other);
        let dxil = at(Level::On, || try_lowered(&ps, inputs, targets))
            .expect("lower")
            .dxil;
        assert_eq!(barycentrics_modes(&dxil), want, "bit {other}");
        assert!(
            !names(&dxil).iter().any(|n| n.starts_with("dx.op.eval")),
            "{other}: {:?}",
            names(&dxil)
        );
        validated(&dxil);
    }
}

/// Barycentrics elements the console's signature declares (one perspective, one noperspective,
/// in either order) are taken by kind: reads at the center and then the centroid take the
/// perspective one, and the noperspective one keeps its mode (two perspective elements would not
/// validate).
#[test]
fn declared_barycentrics_elements_are_taken_by_kind() {
    for declared in [[2, 4], [4, 2]] {
        let (ps, mut inputs, targets) = center_and_centroid_ps();
        inputs.extend([
            console_barycentrics(0, declared[0]),
            console_barycentrics(1, declared[1]),
        ]);
        let dxil = at(Level::On, || try_lowered(&ps, inputs, targets))
            .expect("lower")
            .dxil;
        assert_eq!(barycentrics_modes(&dxil), declared, "declared {declared:?}");
        validated(&dxil);
    }
}

/// The barycentrics element a packed half is weighed with takes the mode of the console's own read:
/// perspective or noperspective, at the center, the centroid or the sample.
#[test]
fn the_barycentrics_element_takes_the_mode_of_the_consoles_read() {
    const V: u32 = 256;
    // (SPI_PS_INPUT_ADDR bit of the read's barycentrics, the DXIL mode)
    for (bit, mode) in [(0u32, 6u8), (1, 2), (2, 3), (4, 7), (5, 4), (6, 5)] {
        let mut words = vec![vop1(0x01, 4, 128)];
        words.extend(vop3(0x342, 5, 1, V, 0)); // v_interp_p1ll_f16 v5, v0, attr1.x
        words.extend(vop3(0x35A, 4, 1, V + 1, V + 5)); // v_interp_p2_f16 v4, v1, attr1.x, v5
        words.push(vop1(0x0B, 4, V + 4)); // v_cvt_f32_f16 v4, v4
        words.extend(exp(0, 0xF, true, true, [4, 4, 4, 4]));
        words.push(S_ENDPGM);
        let (ps, inputs, targets) = float_ps(mode, 1 << bit, &words);
        let dxil = at(Level::On, || try_lowered(&ps, inputs, targets))
            .expect("lower")
            .dxil;
        assert_eq!(barycentrics_modes(&dxil), vec![mode], "bit {bit}");
        validated(&dxil);
    }
}

/// A pixel program over a 32-bit float parameter (`TEXCOORD0`, row 1, attribute 0) that reads its
/// first channel interpolated with the barycentrics of each SPI_PS_INPUT_ADDR bit of `bits` in
/// turn (1 the center, 2 the centroid, 5 the noperspective center; `v_interp_p1_f32`,
/// `v_interp_p2_f32`), then vertex 1's value less vertex 0's (`v_interp_mov_f32` P10, which makes
/// every read of the parameter weigh its vertices with `SV_Barycentrics`: `Lower::per_vertex`),
/// and writes them to the target; its console signature declares a barycentrics element, unread,
/// in each mode of `declared`. (program, inputs, outputs)
fn barycentrics_ps(
    bits: &[u32],
    declared: &[u8],
) -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    // The enabled barycentrics in bit order, i and j each: the pair of bit b after those below it.
    let pair = |b: u32| 2 * bits.iter().filter(|&&o| o < b).count() as u32;
    let first = 2 * bits.len() as u32;
    let mut words = Vec::new();
    for (k, &b) in bits.iter().enumerate() {
        let d = first + k as u32;
        words.push(vintrp(0, d, 0, 0, pair(b))); // v_interp_p1_f32 vd, i, attr0.x
        words.push(vintrp(1, d, 0, 0, pair(b) + 1)); // v_interp_p2_f32 vd, j, attr0.x
    }
    let p10 = first + bits.len() as u32;
    words.push(vintrp(2, p10, 0, 0, 0)); // v_interp_mov_f32 v, p10, attr0.x
    let out: Vec<u32> = (0..4)
        .map(|c| first + (c as u32).min(bits.len() as u32))
        .collect();
    words.extend(exp(0, 0xF, true, true, [out[0], out[1], out[2], out[3]]));
    words.push(S_ENDPGM);
    let native = NativeProgram {
        stage: HwStage::Ps,
        wave64: false,
        vgprs: 16,
        layout: Vec::new(),
        used: Vec::new(),
        io: StageIo::Ps {
            inputs: vec![PsInput {
                usage: Usage::Generic,
                row: 1,
                mask: 0xF,
                attr: 0,
                flat: false,
                fp16: false,
                pack2: false,
                row2: 1,
            }],
            input_addr: bits.iter().fold(0, |a, &b| a | 1 << b),
            db_shader_control: 0,
            cb_shader_mask: 0xF,
            patches: Vec::new(),
        },
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let mut inputs = vec![
        whole_row("SV_Position", 3, 9, 4, 0),
        whole_row("TEXCOORD", 0, 9, 2, 1),
    ];
    inputs.extend(
        declared
            .iter()
            .enumerate()
            .map(|(k, &mode)| console_barycentrics(k as u32, mode)),
    );
    (native, inputs, vec![whole_row("SV_Target", 16, 9, 0, 0)])
}

/// The programs of the barycentrics tests: (what, SPI_PS_INPUT_ADDR bits read, modes declared).
const BARYCENTRICS_PROGRAMS: [(&str, &[u32], &[u8]); 4] = [
    ("center, centroid", &[1, 2], &[]),
    ("center, noperspective", &[1, 5], &[]),
    ("center, centroid, noperspective", &[1, 2, 5], &[]),
    (
        "declared noperspective, perspective; center, noperspective",
        &[1, 5],
        &[4, 2],
    ),
];

/// With the switch off the barycentrics are chosen as before it, outside the book too: a pixel
/// program reading one parameter in two perspective modes (the center and the centroid) takes an
/// element of each mode (which DXIL refuses, as before), in a perspective and a noperspective one
/// one of each, in three modes is refused (a third element), and one whose console signature
/// declares its two barycentrics elements noperspective first takes them in the order of its reads
/// (the first read, perspective, the first element). Not validated (the first does not validate,
/// off as before). (These programs' bytes off were checked once against the translator's at an
/// earlier parent commit, made by a copy of [`barycentrics_ps`] there; they are not pinned here,
/// so that an unrelated change of the translator does not move this test.)
#[test]
fn off_the_barycentrics_are_chosen_as_before() {
    let want: [Result<&[u8], &str>; 4] = [
        Ok(&[2, 3]),
        Ok(&[2, 4]),
        Err("barycentrics of a third interpolation mode"),
        Ok(&[2, 4]),
    ];
    for ((what, bits, declared), want) in BARYCENTRICS_PROGRAMS.into_iter().zip(want) {
        let (ps, inputs, targets) = barycentrics_ps(bits, declared);
        match (at(Level::Off, || lowered_as_is(&ps, inputs, targets)), want) {
            (Ok(l), Ok(modes)) => assert_eq!(barycentrics_modes(&l.dxil), modes, "{what}"),
            (Err(e), Err(why)) => assert!(e.contains(why), "{what}: {e}"),
            (got, want) => panic!("{what}: {:?}, want {want:?}", got.map(|_| "lowered")),
        }
    }
}

/// With the switch on the same programs take their barycentrics by kind (a read of a mode whose
/// kind already has an element takes that element), and validate: one perspective element for the
/// center and the centroid, one of each kind for three modes, the declared elements each read in
/// its own kind.
#[test]
fn on_every_barycentrics_read_is_taken_by_kind() {
    let want: [&[u8]; 4] = [&[2], &[2, 4], &[2, 4], &[4, 2]];
    for ((what, bits, declared), want) in BARYCENTRICS_PROGRAMS.into_iter().zip(want) {
        let (ps, inputs, targets) = barycentrics_ps(bits, declared);
        let dxil = at(Level::On, || lowered_as_is(&ps, inputs, targets))
            .unwrap_or_else(|e| panic!("{what}: {e}"))
            .dxil;
        assert_eq!(barycentrics_modes(&dxil), want, "{what}");
        validated(&dxil);
    }
}

/// A pixel program whose console signature puts a barycentrics element at the start of a 16-bit
/// row (row 1, columns 0-2; malformed: the validator wants barycentrics unpacked), the row's
/// 16-bit element (`TEXCOORD0`, column 3, two per dword) behind it; the program reads its
/// barycentrics i as a value first (which takes that element, now unpacked: `barycentric_of`),
/// then the 16-bit value interpolated. (program, inputs, outputs)
fn half_behind_barycentrics_ps() -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    const V: u32 = 256;
    let mut words = vec![vop1(0x01, 4, V), vop1(0x01, 5, 128)]; // v_mov_b32 v4, v0 (i); v5 = 0
    words.extend(vop3(0x342, 6, 0, V, 0)); // v_interp_p1ll_f16 v6, v0, attr0.x
    words.extend(vop3(0x35A, 5, 0, V + 1, V + 6)); // v_interp_p2_f16 v5, v1, attr0.x, v6
    words.push(vop1(0x0B, 5, V + 5)); // v_cvt_f32_f16 v5, v5
    words.extend(exp(0, 0xF, true, true, [4, 5, 4, 5]));
    words.push(S_ENDPGM);
    let native = NativeProgram {
        stage: HwStage::Ps,
        wave64: false,
        vgprs: 8,
        layout: Vec::new(),
        used: Vec::new(),
        io: StageIo::Ps {
            inputs: vec![PsInput {
                usage: Usage::Generic,
                row: 1,
                mask: 1,
                attr: 0,
                flat: false,
                fp16: true,
                pack2: true,
                row2: 1,
            }],
            // PERSP_CENTER_ENA: i and j in v0 and v1.
            input_addr: 1 << 1,
            db_shader_control: 0,
            cb_shader_mask: 0xF,
            patches: Vec::new(),
        },
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let inputs = vec![
        whole_row("SV_Position", 3, 9, 4, 0),
        SigElement {
            row: Some(1),
            ..console_barycentrics(0, 2)
        },
        SigElement {
            cols: 1,
            ..halves(0, 2, 1, 3)
        },
    ];
    (native, inputs, vec![whole_row("SV_Target", 16, 9, 0, 0)])
}

/// With the switch off a pixel program lays its 16-bit inputs out from its signature as lowered
/// so far, as before the switch: here, once the barycentrics element at the start of the row has
/// been read (and so taken out of the row), the 16-bit value is that row's first element and is
/// read from its own column. (Laid out from the console's signature, where the barycentrics
/// element still leads the row, the value would map to the barycentrics' column, which no input
/// holds then, and the program would not translate.) "As before" by the parent commit's code: both
/// reads of the layout (`input_packs`, `packed_half`) take the signature as lowered so far there;
/// this program was not translated at the parent.
#[test]
fn off_a_half_behind_a_console_barycentrics_element_reads_as_before() {
    let (ps, inputs, targets) = half_behind_barycentrics_ps();
    let dxil = at(Level::Off, || lowered_as_is(&ps, inputs, targets))
        .unwrap_or_else(|e| panic!("off: {e}"))
        .dxil;
    assert!(
        columns_of(&dxil, FourCC::ISG1).contains(&(0, 1)),
        "TEXCOORD0 read: {:?}",
        columns_of(&dxil, FourCC::ISG1)
    );
}

/// With the switch on, a pixel program that packs nothing keeps the input signature off gives it,
/// so it lays its 16-bit inputs out from that signature as lowered so far, as off: the program
/// above (its 16-bit row holds a barycentrics element, so it does not pack) translates on, and as
/// it does off (it reads one barycentrics mode, so taking them by kind changes nothing).
/// The pixel alone: a producer declaring only the 16-bit value in that row would pack it, and the
/// two would not link on (`docs/design.md`, Limits).
#[test]
fn on_a_pixel_that_packs_nothing_lays_its_16_bit_inputs_out_as_off() {
    let (ps, inputs, targets) = half_behind_barycentrics_ps();
    let lowered = |level| {
        at(level, || {
            lowered_as_is(&ps, inputs.clone(), targets.clone())
        })
        .unwrap_or_else(|e| panic!("{level:?}: {e}"))
        .dxil
    };
    assert!(
        lowered(Level::On) == lowered(Level::Off),
        "on and off differ"
    );
}

/// A mesh program whose first entry the 2020 compiler zeroed (its row the one no other entry
/// names, `Lower::unnamed_row`) finds that row as it does with the switch off: from the console's
/// signature, where the packed parameter's second row still counts.
#[test]
fn the_unnamed_mesh_row_is_found_as_off() {
    let (mut ms, _) = console_ms();
    let mut words = vec![0xD765_0000, 193 | 128 << 9]; // v_mbcnt_lo_u32_b32 v0, -1, 0
    words.extend([vop1(0x01, 9, 0xFF), 2 << 20 | 1 << 10]);
    words.extend(exp(20, 0x1, true, false, [9, 0, 0, 0])); // exp prim v9 done
    position_code(&mut words);
    words.extend([vop1(0x01, 5, 0xFF), PARAM0_DWORD1]);
    words.extend(exp(32, 0xF, false, false, [1, 2, 3, 4])); // exp param0 (the zeroed entry)
    words.extend(exp(33, 0x1, false, false, [5, 0, 0, 0])); // exp param1 v5
    words.push(S_ENDPGM);
    ms.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    if let StageIo::Ms(io) = &mut ms.io {
        io.outputs = vec![
            VsOutput {
                usage: Usage::Other(0),
                row: 0,
                param: 0,
                fp16: false,
                pack2: false,
            },
            VsOutput {
                usage: Usage::Generic,
                row: 2,
                param: 1,
                fp16: true,
                pack2: true,
            },
        ];
    }
    let outputs = vec![
        whole_row("SV_Position", 3, 9, 4, 0),
        SigElement {
            name: "TEXCOORD".into(),
            index: 9,
            ..whole_row("TEXCOORD", 0, 9, 2, 1)
        },
        halves(0, 2, 2, 0),
        halves(1, 2, 3, 0),
    ];
    let written = |level| {
        let dxil = at(level, || try_lowered(&ms, Vec::new(), outputs.clone()))
            .expect("lower")
            .dxil;
        columns_of(&dxil, FourCC::OSG1)
            .into_iter()
            .find(|c| c.0 == 9)
    };
    assert_eq!(written(Level::On), written(Level::Off));
}

/// What an interpolated half costs the pixel program: its translation's instructions with the
/// switch on less those off, for a pixel program that reads one interpolated half and nothing
/// else (the instructions of the function, as `dxil_records` reads them: calls, casts, arithmetic).
#[test]
fn the_pixel_cost_of_an_interpolated_half() {
    let (mut ps, inputs, targets) = console_ps();
    let mut words = vec![vop1(0x01, 4, 128)];
    words.extend(vop3(0x342, 5, 1, 256, 0)); // v_interp_p1ll_f16 v5, v0, attr1.x
    words.extend(vop3(0x35A, 4, 1, 257, 261)); // v_interp_p2_f16 v4, v1, attr1.x, v5
    words.extend(exp(0, 0xF, true, true, [4, 4, 4, 4]));
    words.push(S_ENDPGM);
    ps.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let count = |level| {
        let dxil = at(level, || try_lowered(&ps, inputs.clone(), targets.clone()))
            .expect("lower")
            .dxil;
        let mut n = 0;
        super::lower::int_image_load_tests::dxil_records(&dxil, |block, code, _| {
            n += usize::from(block == Some(12) && code != 1)
        });
        n
    };
    let (off, on) = (count(Level::Off), count(Level::On));
    eprintln!("pixel instructions for one interpolated half: off {off}, on {on}");
    // Three vertex loads, three widenings, the two barycentrics, two differences and two
    // multiply-adds, less the interpolated load, and the casts between them.
    assert!(on > off && on - off <= 16, "off {off}, on {on}");
}

/// The never-written (outputs) or read (inputs) columns of each `TEXCOORD<n>` of an emitted
/// container's signature part, shifted down to the element's first column, by n.
fn columns_of(dxil: &[u8], fourcc: FourCC) -> Vec<(u32, u8)> {
    let c = crate::dxbc::Container::parse(dxil).expect("a container");
    let d = c.part(fourcc).expect("the signature part").data;
    let word = |at: usize| u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
    let mut out: Vec<(u32, u8)> = (0..word(0) as usize)
        .map(|i| word(4) as usize + 32 * i)
        .filter(|&at| d[word(at + 4) as usize..].starts_with(b"TEXCOORD\0"))
        .map(|at| (word(at + 8), d[at + 25] >> d[at + 24].trailing_zeros()))
        .collect();
    out.sort_unstable();
    out
}

/// Beside a packed parameter of four dwords, a parameter left unpacked (a 32-bit element in one of
/// its rows) keeps the console's layout: its element behind another one in its row (`TEXCOORD5`,
/// row 3, columns 2-3) is in its third dword (`packed_layout`: the first parameter has no dword
/// left on the console), so the producer writes it there and the pixel reads it there. Laid out
/// from the host signature, where the packed parameter takes two rows' place in one, it would move
/// to the packed parameter.
#[test]
fn a_parameter_left_unpacked_keeps_the_console_layout_beside_a_packed_one() {
    const V: u32 = 256;
    let four = |index, row| SigElement {
        cols: 4,
        ..halves(index, 1, row, 0)
    };
    let signature = vec![
        whole_row("SV_Position", 3, 9, 4, 0),
        four(0, 1),
        four(1, 2),
        halves(2, 2, 3, 0),
        halves(5, 2, 3, 2),
        halves(3, 2, 4, 0),
        SigElement {
            half: false,
            ..halves(6, 2, 4, 2)
        },
    ];
    let mut words = Vec::new();
    position_code(&mut words);
    for v in 5..=11 {
        words.extend([vop1(0x01, v, 0xFF), 0x3C00_3C00 + v]);
    }
    words.extend(exp(32, 0xF, false, false, [5, 6, 7, 8])); // exp param0 v5..v8
    words.extend(exp(33, 0x7, false, false, [9, 10, 11, 0])); // exp param1 v9, v10, v11
    words.push(S_ENDPGM);
    let (mut vs, _) = console_vs();
    vs.vgprs = 12;
    vs.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    // The pixel: parameter 0's first dword flat, the low half of parameter 1's third dword
    // (`TEXCOORD5.x`) interpolated: v_interp_p1ll_f16 v5, v0, attr1.z; v_interp_p2_f16 v4, v1,
    // attr1.z, v5.
    let (mut ps, _, targets) = console_ps();
    let mut words = vec![vintrp(2, 2, 0, 0, 2), vop1(0x01, 4, 128)];
    words.extend(vop3(0x342, 5, 1 | 2 << 6, V, 0));
    words.extend(vop3(0x35A, 4, 1 | 2 << 6, V + 1, V + 5));
    words.extend(exp(0, 0xF, true, true, [2, 4, 4, 4]));
    words.push(S_ENDPGM);
    ps.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    for level in [Level::Off, Level::On] {
        let (vs, ps) = at(level, || {
            (
                try_lowered(&vs, Vec::new(), signature.clone()).map(|l| l.dxil),
                try_lowered(&ps, signature.clone(), targets.clone()).map(|l| l.dxil),
            )
        });
        let (vs, ps) = (
            vs.expect("the vertex program"),
            ps.unwrap_or_else(|e| panic!("{level:?}: the pixel program: {e}")),
        );
        // `TEXCOORD5`: both columns written, its first one read.
        assert!(
            columns_of(&vs, FourCC::OSG1).contains(&(5, 0)),
            "{level:?}: {:?}",
            columns_of(&vs, FourCC::OSG1)
        );
        assert!(
            columns_of(&ps, FourCC::ISG1).contains(&(5, 1)),
            "{level:?}: {:?}",
            columns_of(&ps, FourCC::ISG1)
        );
    }
    // Parameter 0 is packed at the flat level, in four components.
    let packed = hpairs::packed(&vs.io, &signature, Level::On);
    assert_eq!(
        packed.iter().map(|p| (p.row, p.dwords)).collect::<Vec<_>>(),
        vec![(1, 4)]
    );
}

/// The steep producers' parameter 1, first dword, at vertex k: `PARAM1_STEEP + k * PARAM1_STEP`
/// (low half 0.0, 2^-7, 2.0; high half 1.0, 8.0, 64.0).
pub(super) const PARAM1_STEEP: u32 = 0x3C00_0000;
pub(super) const PARAM1_STEP: u32 = 0x0C00_2000;

/// [`producer_code`] with parameter 1's first dword varying by vertex ([`PARAM1_STEEP`]), for a
/// triangle seen at a slant with `slant` (vertex k has w = 4k + 1: the same corners on the
/// screen), else face on (w = 1).
fn steep_producer_code(words: &mut Vec<u32>, slant: bool) {
    const V: u32 = 256;
    words.extend([
        vop2(0x1B, 1, 0, 0x81), // v_and_b32 v1, 1, v0
        vop2(0x1B, 2, 0, 0x82), // v_and_b32 v2, 2, v0
        vop1(0x06, 1, V + 1),   // v_cvt_f32_u32 v1, v1
        vop1(0x06, 2, V + 2),   // v_cvt_f32_u32 v2, v2
        vop1(0x06, 4, V),       // v_cvt_f32_u32 v4, v0
    ]);
    words.extend(vop3(0x14B, 1, V + 1, 246, 243)); // v_fma_f32 v1, v1, 4.0, -1.0
    words.extend(vop3(0x14B, 2, V + 2, 244, 243)); // v_fma_f32 v2, v2, 2.0, -1.0
    if slant {
        words.extend(vop3(0x14B, 4, V + 4, 246, 242)); // v_fma_f32 v4, v4, 4.0, 1.0
    } else {
        words.push(vop1(0x01, 4, 242)); // v_mov_b32 v4, 1.0
    }
    words.push(vop2(0x08, 1, 4, V + 1)); // v_mul_f32 v1, v1, v4
    words.push(vop2(0x08, 2, 4, V + 2)); // v_mul_f32 v2, v2, v4
    words.push(vop1(0x01, 3, 128)); // v_mov_b32 v3, 0
    words.extend(exp(12, 0xF, true, false, [1, 2, 3, 4])); // exp pos0 v1, v2, v3, v4 done
    steep_params_code(words);
}

/// The steep producers' parameters once the vertex's number is in `v0`: parameter 0 as
/// [`producer_code`] exports it, parameter 1's first dword varying by vertex ([`PARAM1_STEEP`]).
fn steep_params_code(words: &mut Vec<u32>) {
    const V: u32 = 256;
    words.extend([vop2(0x1D, 5, 0, 0xFF), PARAM0_DWORD0]); // v_xor_b32 v5, lit, v0
    words.extend([vop1(0x01, 6, 0xFF), PARAM0_DWORD1]);
    // v7 = PARAM1_STEEP + (k << 13) + (k << 26) + (k << 27)
    words.extend([
        vop2(0x1A, 7, 0, 128 + 13), // v_lshlrev_b32 v7, 13, v0
        vop2(0x1A, 9, 0, 128 + 26), // v_lshlrev_b32 v9, 26, v0
        vop2(0x25, 7, 9, V + 7),    // v_add_nc_u32 v7, v7, v9
        vop2(0x1A, 9, 0, 128 + 27), // v_lshlrev_b32 v9, 27, v0
        vop2(0x25, 7, 9, V + 7),    // v_add_nc_u32 v7, v7, v9
    ]);
    words.extend([vop2(0x25, 7, 7, 0xFF), PARAM1_STEEP]); // v_add_nc_u32 v7, lit, v7
    words.extend([vop1(0x01, 8, 0xFF), PARAM1[1]]);
    words.extend(exp(32, 0x3, false, false, [5, 6, 0, 0])); // exp param0 v5, v6
    words.extend(exp(33, 0x3, false, false, [7, 8, 0, 0])); // exp param1 v7, v8
    words.push(S_ENDPGM);
}

/// The three corners of a rectangle over the whole target as the title's full-screen rectangles
/// come (top left, bottom left, bottom right: the second is the corner between the others) from
/// the vertex's number in `v0`, then the steep producers' parameters ([`steep_params_code`]).
fn rect_producer_code(words: &mut Vec<u32>) {
    const V: u32 = 256;
    words.extend([
        vop2(0x1B, 1, 0, 0x81),  // v_and_b32 v1, 1, v0
        vop2(0x16, 2, 0, 0x81),  // v_lshrrev_b32 v2, 1, v0: 0, 0, 1
        vop2(0x1C, 3, 1, V + 2), // v_or_b32 v3, v2, v1: 0, 1, 1
        vop1(0x06, 2, V + 2),    // v_cvt_f32_u32 v2, v2
        vop1(0x06, 3, V + 3),    // v_cvt_f32_u32 v3, v3
    ]);
    words.extend(vop3(0x14B, 1, V + 2, 244, 243)); // v_fma_f32 v1, v2, 2.0, -1.0: x -1, -1, 1
    words.extend(vop3(0x14B, 2, V + 3, 245, 242)); // v_fma_f32 v2, v3, -2.0, 1.0: y 1, -1, -1
    words.push(vop1(0x01, 3, 128)); // v_mov_b32 v3, 0
    words.push(vop1(0x01, 4, 242)); // v_mov_b32 v4, 1.0
    words.extend(exp(12, 0xF, true, false, [1, 2, 3, 4])); // exp pos0 v1, v2, v3, v4 done
    steep_params_code(words);
}

/// The vertex program of [`rect_producer_code`] (a rectangle list's three corners).
pub(super) fn rect_vs() -> (NativeProgram, Vec<SigElement>) {
    let (mut native, outputs) = console_vs();
    let mut words = Vec::new();
    rect_producer_code(&mut words);
    native.vgprs = 10;
    native.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    (native, outputs)
}

/// The vertex program of a line or point list: vertex k at (k / 2 - 1 / 2, k / 4 - 1 / 4), inside
/// the target (a line from vertex 0 to 1, or three points), then the steep producers' parameters
/// ([`steep_params_code`]).
pub(super) fn line_vs() -> (NativeProgram, Vec<SigElement>) {
    const V: u32 = 256;
    let mut words = vec![vop1(0x06, 1, V)]; // v_cvt_f32_u32 v1, v0
    words.extend(vop3(0x14B, 1, V + 1, 240, 241)); // v_fma_f32 v1, v1, 0.5, -0.5
    words.push(vop2(0x08, 2, 1, 240)); // v_mul_f32 v2, 0.5, v1
    words.push(vop1(0x01, 3, 128)); // v_mov_b32 v3, 0
    words.push(vop1(0x01, 4, 242)); // v_mov_b32 v4, 1.0
    words.extend(exp(12, 0xF, true, false, [1, 2, 3, 4])); // exp pos0 v1, v2, v3, v4 done
    steep_params_code(&mut words);
    let (mut native, outputs) = console_vs();
    native.vgprs = 10;
    native.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    (native, outputs)
}

/// The vertex program of [`steep_producer_code`], with parameter 1's rows declared in mode `mode`.
pub(super) fn steep_vs(mode: u8, slant: bool) -> (NativeProgram, Vec<SigElement>) {
    let (mut native, mut outputs) = console_vs();
    let mut words = Vec::new();
    steep_producer_code(&mut words, slant);
    native.vgprs = 10;
    native.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    outputs[3].interp = mode;
    outputs[4].interp = mode;
    (native, outputs)
}

/// A pixel program over the varyings with parameter 1's rows in mode `mode`, its barycentrics
/// those of `input_addr` (one enabled pair, in v0 and v1), its target four floats, running `body`.
pub(super) fn float_ps(
    mode: u8,
    input_addr: u32,
    body: &[u32],
) -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    let (mut native, mut inputs, _) = console_ps();
    if let StageIo::Ps {
        input_addr: addr, ..
    } = &mut native.io
    {
        *addr = input_addr;
    }
    native.vgprs = 12;
    native.code = body.iter().flat_map(|w| w.to_le_bytes()).collect();
    inputs[3].interp = mode;
    inputs[4].interp = mode;
    (native, inputs, vec![whole_row("SV_Target", 16, 9, 0, 0)])
}

/// Both halves of parameter 1's first dword interpolated, as 32-bit floats in the target's x and y
/// (and again in z and w).
fn interpolating_ps(
    mode: u8,
    input_addr: u32,
) -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    const V: u32 = 256;
    let mut words = vec![vop1(0x01, 4, 128), vop1(0x01, 6, 128)];
    words.extend(vop3(0x342, 5, 1, V, 0)); // v_interp_p1ll_f16 v5, v0, attr1.x
    words.extend(vop3(0x35A, 4, 1, V + 1, V + 5)); // v_interp_p2_f16 v4, v1, attr1.x, v5
    words.extend(vop3(0x342, 7, 0x101, V, 0)); // v_interp_p1ll_f16 v7, v0, attr1.x.h
    words.extend(vop3(0x35A, 6, 0x101, V + 1, V + 7)); // v_interp_p2_f16 v6, v1, attr1.x.h, v7
    words.push(vop1(0x0B, 4, V + 4)); // v_cvt_f32_f16 v4, v4
    words.push(vop1(0x0B, 6, V + 6)); // v_cvt_f32_f16 v6, v6
    words.extend(exp(0, 0xF, true, true, [4, 6, 4, 6]));
    words.push(S_ENDPGM);
    float_ps(mode, input_addr, &words)
}

/// The low half of parameter 1's first dword interpolated (perspective, center) as a 32-bit
/// float `u`, and its quad differences: the target holds u, the quad's u of its second pixel less
/// that of its first (along x), of its third less its first (along y), and u.
fn differencing_ps() -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    const V: u32 = 256;
    /// `v_mov_b32_dpp vdst, vsrc quad_perm:[q, q, q, q]`.
    fn quad(vdst: u32, vsrc: u32, q: u32) -> [u32; 2] {
        [
            vop1(0x01, vdst, 0xFA),
            vsrc | (q * 0x55) << 8 | 0xF << 24 | 0xF << 28,
        ]
    }
    let mut words = vec![vop1(0x01, 4, 128)];
    words.extend(vop3(0x342, 5, 1, V, 0)); // v_interp_p1ll_f16 v5, v0, attr1.x
    words.extend(vop3(0x35A, 4, 1, V + 1, V + 5)); // v_interp_p2_f16 v4, v1, attr1.x, v5
    words.push(vop1(0x0B, 6, V + 4)); // v_cvt_f32_f16 v6, v4
    words.extend(quad(8, 6, 0));
    words.extend(quad(9, 6, 1));
    words.extend(quad(10, 6, 2));
    words.push(vop2(0x04, 7, 8, V + 9)); // v_sub_f32 v7, v9, v8
    words.push(vop2(0x04, 11, 8, V + 10)); // v_sub_f32 v11, v10, v8
    words.extend(exp(0, 0xF, true, true, [6, 7, 11, 6]));
    words.push(S_ENDPGM);
    float_ps(2, 1 << 1, &words)
}

/// The f16 nearest `x` (ties to even), as bits.
fn f16_bits(x: f64) -> u16 {
    let sign = if x.is_sign_negative() { 0x8000 } else { 0 };
    let a = x.abs();
    if a >= 65520.0 {
        return sign | 0x7C00;
    }
    if a < 2f64.powi(-14) {
        return sign | (a * 2f64.powi(24)).round_ties_even() as u16;
    }
    let mut e = a.log2().floor() as i32;
    while a / 2f64.powi(e) >= 2.0 {
        e += 1;
    }
    while a / 2f64.powi(e) < 1.0 {
        e -= 1;
    }
    let mut q = ((a / 2f64.powi(e) - 1.0) * 1024.0).round_ties_even() as u16;
    if q == 1024 {
        q = 0;
        e += 1;
    }
    sign | ((e + 15) as u16) << 10 | q
}

/// An f16's place among the f16 values in order (adjacent values one apart, ±0 both 0).
fn f16_place(bits: u16) -> i32 {
    let magnitude = i32::from(bits & 0x7FFF);
    if bits & 0x8000 != 0 {
        -magnitude
    } else {
        magnitude
    }
}

/// The f16 value of `bits`.
fn f16_value(bits: u16) -> f64 {
    let (e, m) = (i32::from(bits >> 10 & 0x1F), f64::from(bits & 0x3FF));
    let v = if e == 0 {
        m * 2f64.powi(-24)
    } else {
        (1.0 + m / 1024.0) * 2f64.powi(e - 15)
    };
    if bits & 0x8000 != 0 { -v } else { v }
}

/// Draws with the translations on the hardware adapter and WARP: the pixel reads what the
/// producer exported.
#[cfg(windows)]
pub(super) mod gpu {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Direct3D::*;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::core::Interface;

    use super::super::HostShader;
    use super::super::host::Host;
    use super::*;

    fn err(e: windows::core::Error) -> String {
        e.message().to_string()
    }

    /// The default adapter (not the software one), or WARP: SM 6.6, and with `mesh` mesh shaders.
    pub(in super::super) fn device(warp: bool, mesh: bool) -> Result<Host, String> {
        // SAFETY: plain D3D12/DXGI calls with valid out pointers.
        unsafe {
            let factory: IDXGIFactory4 =
                CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(err)?;
            let mut device: Option<ID3D12Device> = None;
            if warp {
                let adapter: IDXGIAdapter = factory.EnumWarpAdapter().map_err(err)?;
                D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).map_err(err)?;
            } else {
                D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).map_err(err)?;
                if let Some(made) = &device
                    && let Ok(adapter) =
                        factory.EnumAdapterByLuid::<IDXGIAdapter1>(made.GetAdapterLuid())
                    && let Ok(desc) = adapter.GetDesc1()
                    && (desc.Flags & 2 != 0 || (desc.VendorId == 0x1414 && desc.DeviceId == 0x8c))
                {
                    return Err("the default device is the software adapter".to_owned());
                }
            }
            let device = device.ok_or("no device")?;
            // Which adapter answered (AGENTS.md): its vendor and device ids and name.
            let named = factory
                .EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid())
                .and_then(|a| a.GetDesc1());
            match named {
                Ok(d) => eprintln!(
                    "{} adapter: {:04x}:{:04x} {}",
                    if warp { "warp" } else { "hardware" },
                    d.VendorId,
                    d.DeviceId,
                    String::from_utf16_lossy(&d.Description).trim_end_matches('\0')
                ),
                Err(e) => eprintln!("adapter: not named ({e})"),
            }
            let mut sm = D3D12_FEATURE_DATA_SHADER_MODEL {
                HighestShaderModel: D3D_SHADER_MODEL_6_6,
            };
            device
                .CheckFeatureSupport(
                    D3D12_FEATURE_SHADER_MODEL,
                    (&raw mut sm).cast(),
                    size_of_val(&sm) as u32,
                )
                .map_err(err)?;
            if sm.HighestShaderModel.0 < D3D_SHADER_MODEL_6_6.0 {
                return Err(format!("SM {:#x} only", sm.HighestShaderModel.0));
            }
            if mesh {
                let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
                device
                    .CheckFeatureSupport(
                        D3D12_FEATURE_D3D12_OPTIONS7,
                        (&raw mut options).cast(),
                        size_of_val(&options) as u32,
                    )
                    .map_err(err)?;
                if options.MeshShaderTier == D3D12_MESH_SHADER_TIER_NOT_SUPPORTED {
                    return Err("no mesh shaders".to_owned());
                }
            }
            Ok(Host { device })
        }
    }

    fn resource(
        device: &ID3D12Device,
        desc: &D3D12_RESOURCE_DESC,
        heap: D3D12_HEAP_TYPE,
        state: D3D12_RESOURCE_STATES,
    ) -> Result<ID3D12Resource, String> {
        let props = D3D12_HEAP_PROPERTIES {
            Type: heap,
            ..Default::default()
        };
        let mut r: Option<ID3D12Resource> = None;
        // SAFETY: valid descriptions and out pointer.
        unsafe {
            device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut r)
        }
        .map_err(err)?;
        r.ok_or_else(|| "no resource".to_owned())
    }

    /// What a vertex program's draw draws: the pipeline's topology type, the list's topology and
    /// its vertices.
    #[derive(Clone, Copy)]
    struct Drawn(D3D12_PRIMITIVE_TOPOLOGY_TYPE, D3D_PRIMITIVE_TOPOLOGY, u32);

    /// One triangle.
    const TRIANGLE: Drawn = Drawn(
        D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        3,
    );

    /// Draws one triangle over a `side` by `side` target of 4 channels (u32 or float, as `ps`
    /// writes) with `first` (a vertex program, or a mesh program with `mesh`) and `ps`; the
    /// target's pixels, row by row.
    pub(in super::super) fn draw(
        host: &Host,
        first: &HostShader,
        ps: &HostShader,
        mesh: bool,
        side: u32,
    ) -> Result<Vec<[u32; 4]>, String> {
        draw_with(host, first, None, ps, mesh, side, TRIANGLE)
    }

    /// [`draw`], with the geometry stage `gs` behind a vertex program if given, a vertex
    /// program's draw drawing `drawn`.
    fn draw_with(
        host: &Host,
        first: &HostShader,
        gs: Option<&[u8]>,
        ps: &HostShader,
        mesh: bool,
        side: u32,
        drawn: Drawn,
    ) -> Result<Vec<[u32; 4]>, String> {
        let (root, pso) = if mesh {
            host.mesh_pipeline(first, ps)?
        } else {
            let root = host.root_signature(first, ps)?;
            let pso = host.pipeline_drawing(&root, &first.dxil, gs, &ps.dxil, drawn.0)?;
            (root, pso)
        };
        let float = signature_of(&ps.dxil, FourCC::OSG1)
            .iter()
            .any(|e| e.kind == 16 && e.comp == 9);
        let format = if float {
            DXGI_FORMAT_R32G32B32A32_FLOAT
        } else {
            DXGI_FORMAT_R32G32B32A32_UINT
        };
        let pitch = (16 * side).next_multiple_of(256);
        let device = &host.device;
        // SAFETY: D3D12 calls on live objects with valid descriptions; every resource the list
        // uses outlives its execution (waited for below).
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .map_err(err)?;
            let alloc: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .map_err(err)?;
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .map_err(err)?;
            let target = resource(
                device,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: u64::from(side),
                    Height: side,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: format,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                    ..Default::default()
                },
                D3D12_HEAP_TYPE_DEFAULT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )?;
            let back = resource(
                device,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: u64::from(pitch * side),
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                },
                D3D12_HEAP_TYPE_READBACK,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            let rtvs: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: 1,
                    ..Default::default()
                })
                .map_err(err)?;
            let rtv = rtvs.GetCPUDescriptorHandleForHeapStart();
            device.CreateRenderTargetView(&target, None, rtv);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            let size = side as f32;
            list.RSSetViewports(&[D3D12_VIEWPORT {
                Width: size,
                Height: size,
                MaxDepth: 1.0,
                ..Default::default()
            }]);
            list.RSSetScissorRects(&[RECT {
                left: 0,
                top: 0,
                right: side as i32,
                bottom: side as i32,
            }]);
            list.SetGraphicsRootSignature(&root);
            list.SetPipelineState(&pso);
            // User data (zeros) of each stage; no root views (the programs read no memory).
            if [first, ps].iter().any(|s| {
                !(s.root_cbvs.is_empty() && s.root_srvs.is_empty() && s.root_uavs.is_empty())
            }) {
                return Err("a root view the draw does not bind".to_owned());
            }
            for (param, s) in [first, ps].into_iter().enumerate() {
                let zeros = vec![0u32; s.user_data_dwords().max(1) as usize];
                list.SetGraphicsRoot32BitConstants(
                    param as u32,
                    zeros.len() as u32,
                    zeros.as_ptr().cast(),
                    0,
                );
            }
            if mesh {
                let list6: ID3D12GraphicsCommandList6 = list.cast().map_err(err)?;
                list6.DispatchMesh(1, 1, 1);
            } else {
                list.IASetPrimitiveTopology(drawn.1);
                list.DrawInstanced(drawn.2, 1, 0, 0);
            }
            list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                        pResource: std::mem::transmute_copy(&target),
                        Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                        StateBefore: D3D12_RESOURCE_STATE_RENDER_TARGET,
                        StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                    }),
                },
            }]);
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&target),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&back),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: format,
                            Width: side,
                            Height: side,
                            Depth: 1,
                            RowPitch: pitch,
                        },
                    },
                },
            };
            list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            list.Close().map_err(err)?;
            queue.ExecuteCommandLists(&[Some(list.cast().map_err(err)?)]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err)?;
            queue.Signal(&fence, 1).map_err(err)?;
            let start = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                if let Err(e) = device.GetDeviceRemovedReason() {
                    return Err(format!("device removed: {e}"));
                }
                if start.elapsed().as_secs() > 60 {
                    return Err("the draw did not complete".to_owned());
                }
                std::thread::yield_now();
            }
            let mut p = std::ptr::null_mut();
            back.Map(0, None, Some(&mut p)).map_err(err)?;
            let mut out = Vec::with_capacity((side * side) as usize);
            for y in 0..side {
                for x in 0..side {
                    let at = (y * pitch + 16 * x) as usize;
                    let px = std::slice::from_raw_parts(p.cast::<u8>().add(at).cast::<u32>(), 4);
                    out.push([px[0], px[1], px[2], px[3]]);
                }
            }
            back.Unmap(0, None);
            Ok(out)
        }
    }

    /// A console program with its input and output signatures.
    type Program = (NativeProgram, Vec<SigElement>, Vec<SigElement>);

    /// The vertices' w ([`steep_producer_code`]).
    fn w_of(slant: bool) -> [f64; 3] {
        if slant { [1.0, 5.0, 9.0] } else { [1.0; 3] }
    }

    /// The pixels drawn by `first` (a vertex program, or a mesh program with `mesh`) and `ps`,
    /// each translated at `level`, per adapter that runs them ("hardware", "warp"). With `mesh`,
    /// none where no adapter has mesh shaders (WARP may not, as on a CI runner): the case is
    /// skipped, with a line ([`no_mesh_adapter`]).
    fn drawn(
        level: Level,
        first: &Program,
        ps: &Program,
        mesh: bool,
        side: u32,
    ) -> Vec<(&'static str, Vec<[u32; 4]>)> {
        let (first, ps) = at(level, || {
            (
                shader(&first.0, first.1.clone(), first.2.clone()),
                shader(&ps.0, ps.1.clone(), ps.2.clone()),
            )
        });
        let _one = super::super::host::GPU_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for (label, warp) in [("hardware", false), ("warp", true)] {
            let host = match device(warp, mesh) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("{label}: no device ({e}); skipped");
                    continue;
                }
            };
            out.push((
                label,
                draw(&host, &first, &ps, mesh, side).unwrap_or_else(|e| panic!("{label}: {e}")),
            ));
        }
        assert!(!out.is_empty() || no_mesh_adapter(mesh), "no device");
        out
    }

    /// Whether a case that ran on no adapter is to be skipped: a mesh case (an adapter without
    /// mesh shaders said so above), said with a line; a case of a vertex program fails.
    fn no_mesh_adapter(mesh: bool) -> bool {
        if mesh {
            eprintln!("no adapter with mesh shaders: the mesh case skipped");
        }
        mesh
    }

    /// The vertex program and the pixel program at both levels, adapter by adapter: (adapter,
    /// pixels off, pixels on).
    fn off_and_on(
        first: &Program,
        ps: &Program,
        mesh: bool,
        side: u32,
    ) -> Vec<(&'static str, Vec<[u32; 4]>, Vec<[u32; 4]>)> {
        let off = drawn(Level::Off, first, ps, mesh, side);
        let on = drawn(Level::On, first, ps, mesh, side);
        off.into_iter()
            .zip(on)
            .map(|((label, off), (other, on))| {
                assert_eq!(label, other);
                (label, off, on)
            })
            .collect()
    }

    fn producer(mesh: bool) -> Program {
        let (native, outputs) = if mesh { console_ms() } else { console_vs() };
        (native, Vec::new(), outputs)
    }

    /// Packed, the pixel reads the dwords the producer exported, bit for bit (a signalling NaN,
    /// a negative denormal, -0 and the largest f16 among them), from the primitive's first vertex
    /// (the provoking one, as on the console: vertex 0 of the vertex program's triangle, vertex 1
    /// of the mesh program's); the interpolated half beside them (the same at every vertex) is as
    /// it is off.
    #[test]
    fn flat_pairs_reach_the_pixel_bit_for_bit() {
        for mesh in [false, true] {
            let first = if mesh { 1 } else { 0 };
            let want = [
                PARAM0_DWORD0 ^ first,
                PARAM0_DWORD1,
                PARAM1[0] & 0xFFFF,
                PARAM1[0] & 0xFFFF,
            ];
            for (label, off, on) in off_and_on(&producer(mesh), &console_ps(), mesh, 8) {
                let middle = 4 * 8 + 4;
                eprintln!(
                    "{label}, mesh {mesh}: off {:08x?}, on {:08x?}",
                    off[middle], on[middle]
                );
                assert!(
                    on.iter().all(|&p| p == want),
                    "{label}, mesh {mesh}: {:08x?}",
                    on[middle]
                );
                assert!(
                    off.iter().all(|p| p[2..] == want[2..]),
                    "{label} off, mesh {mesh}: {:08x?}",
                    off[middle]
                );
            }
        }
    }

    /// A producer and a pixel whose PSV0s declare other modes for the same 16-bit outputs (the
    /// producer: parameter 0 constant, parameter 1 linear; the pixel: each parameter one of each)
    /// link, and the pixel reads what it reads off.
    #[test]
    fn a_producer_and_a_pixel_of_other_modes_link_and_read_as_off() {
        for mesh in [false, true] {
            let (ps, mut inputs, targets) = console_ps();
            inputs[2].interp = 2;
            inputs[4].interp = 1;
            let first = if mesh { 1 } else { 0 };
            let want = [
                PARAM0_DWORD0 ^ first,
                PARAM0_DWORD1,
                PARAM1[0] & 0xFFFF,
                PARAM1[0] & 0xFFFF,
            ];
            for (label, off, on) in off_and_on(&producer(mesh), &(ps, inputs, targets), mesh, 8) {
                assert!(
                    on.iter().all(|&p| p == want),
                    "{label}, mesh {mesh}: {:08x?}",
                    on[36]
                );
                assert!(
                    off.iter().zip(&on).all(|(o, p)| o[2..] == p[2..]),
                    "{label}, mesh {mesh}: {:08x?}",
                    off[36]
                );
            }
        }
    }

    /// A pixel reading packed halves in two perspective modes (center and centroid, both through
    /// one barycentrics element) reads what a pixel reading both at the center reads off (1 sample
    /// a pixel: the centroid of a covered pixel is its center), over the triangle at a slant and
    /// face on. Off cannot take the two modes themselves: both halves are one host element there
    /// ("one input interpolated two ways").
    #[test]
    fn two_perspective_modes_read_as_one_mode_off() {
        for slant in [true, false] {
            let vs = steep_vs(3, slant);
            let first = (vs.0, Vec::new(), vs.1);
            let one = drawn(Level::Off, &first, &two_modes_ps(1), false, 32);
            let two = drawn(Level::On, &first, &center_and_centroid_ps(), false, 32);
            for ((label, one), (other, two)) in one.into_iter().zip(two) {
                assert_eq!(label, other);
                if label == "warp" && slant {
                    eprintln!("warp, at a slant: skipped");
                    continue;
                }
                let same = one.iter().zip(&two).filter(|(o, p)| o == p).count();
                eprintln!(
                    "{label}, slant {slant}: {same} of {} pixels the same",
                    two.len()
                );
                assert_eq!(same, two.len(), "{label}, slant {slant}");
            }
        }
    }

    /// A pixel program that reads parameter 0 alone (its signature declares parameter 1 too)
    /// links with producers that pack both, and reads parameter 0's dwords as they are.
    #[test]
    fn a_pixel_reading_fewer_parameters_links_with_producers_packing_more() {
        for mesh in [false, true] {
            let first = if mesh { 1 } else { 0 };
            let want = [
                PARAM0_DWORD0 ^ first,
                PARAM0_DWORD1,
                PARAM0_DWORD0 ^ first,
                PARAM0_DWORD1,
            ];
            for (label, pixels) in drawn(Level::On, &producer(mesh), &ps_of_parameter_0(), mesh, 8)
            {
                assert!(
                    pixels.iter().all(|&p| p == want),
                    "{label}, mesh {mesh}: {:08x?}",
                    pixels[36]
                );
            }
        }
    }

    /// A pixel program replaced by hand-written code (`leonida-gpu` `shader_replace`) declares the
    /// 16-bit pairs unpacked, as its translation with the switch off does (here that translation
    /// stands for it). With the switch on, its producer's translation (packed) does not link with
    /// it; the producer translated unpacked (`hpairs::with_level`, as `emit::translate_unpacked`
    /// asks for it, which the runtime does for such a pipeline) links and draws the picture drawn
    /// with the switch off, pixel for pixel, through a vertex and a mesh program, on the hardware
    /// adapter and WARP.
    #[test]
    fn a_replaced_pixel_links_with_its_producer_unpacked_and_draws_as_off() {
        for mesh in [false, true] {
            let (first, ps) = (producer(mesh), console_ps());
            let (first_off, replacement) = at(Level::Off, || {
                (
                    shader(&first.0, first.1.clone(), first.2.clone()),
                    shader(&ps.0, ps.1.clone(), ps.2.clone()),
                )
            });
            let (packed, unpacked) = at(Level::On, || {
                let packed = shader(&first.0, first.1.clone(), first.2.clone());
                let unpacked = hpairs::with_level(Level::Off, || {
                    shader(&first.0, first.1.clone(), first.2.clone())
                });
                (packed, unpacked)
            });
            assert!(
                packed.packed_outputs && !unpacked.packed_outputs,
                "mesh {mesh}"
            );
            let _one = super::super::host::GPU_TEST_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut adapters = 0;
            for (label, warp) in [("hardware", false), ("warp", true)] {
                let host = match device(warp, mesh) {
                    Ok(host) => host,
                    Err(e) => {
                        eprintln!("{label}: no device ({e}); skipped");
                        continue;
                    }
                };
                adapters += 1;
                let off = draw(&host, &first_off, &replacement, mesh, 8)
                    .unwrap_or_else(|e| panic!("{label}, mesh {mesh}, off: {e}"));
                let on = draw(&host, &unpacked, &replacement, mesh, 8)
                    .unwrap_or_else(|e| panic!("{label}, mesh {mesh}, unpacked: {e}"));
                let same = off.iter().zip(&on).filter(|(o, p)| o == p).count();
                eprintln!(
                    "{label}, mesh {mesh}: {same} of {} pixels as off ({:08x?})",
                    on.len(),
                    on[36]
                );
                assert_eq!(same, off.len(), "{label}, mesh {mesh}");
                let refused = draw(&host, &packed, &replacement, mesh, 8);
                eprintln!(
                    "{label}, mesh {mesh}: the producer packed with it: {:?}",
                    refused.as_ref().map(|_| "linked")
                );
                assert!(
                    refused.is_err(),
                    "{label}, mesh {mesh}: a packed producer linked with the unpacked pixel"
                );
            }
            assert!(adapters > 0 || no_mesh_adapter(mesh), "no device");
        }
    }

    /// A vertex or mesh program replaced by hand-written code (`leonida-gpu` `shader_replace`)
    /// declares the 16-bit pairs unpacked, as its translation with the switch off does (here that
    /// translation stands for it). With the switch on, the pixel's translation (packed) does not
    /// link with it; the pixel as `hpairs::unpacked_stages` picks it beside a replaced first stage
    /// (the runtime's rule, `leonida-gpu` `stage_forms`: translated unpacked, as
    /// `emit::translate_unpacked` asks for it) links and draws the picture drawn with the switch
    /// off, pixel for pixel, through a vertex and a mesh program, on the hardware adapter and WARP.
    #[test]
    fn a_replaced_producer_links_with_its_pixel_unpacked_and_draws_as_off() {
        for mesh in [false, true] {
            let (first, ps) = (producer(mesh), console_ps());
            let translate = |p: &Program| shader(&p.0, p.1.clone(), p.2.clone());
            let (replacement, ps_off) = at(Level::Off, || (translate(&first), translate(&ps)));
            let (first_on, packed, unpacked) = at(Level::On, || {
                (
                    translate(&first),
                    translate(&ps),
                    hpairs::with_level(Level::Off, || translate(&ps)),
                )
            });
            assert!(
                first_on.packed_outputs,
                "mesh {mesh}: the producer packs on"
            );
            assert_eq!(
                unpacked.dxil, ps_off.dxil,
                "mesh {mesh}: the pixel unpacked is the pixel translated off"
            );
            let (_, pixel) = hpairs::unpacked_stages(
                first_on.packed_outputs,
                true,
                Some(false),
                hpairs::Primitive::Triangles,
            );
            let ps_run = if pixel { &unpacked } else { &packed };
            let _one = super::super::host::GPU_TEST_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut adapters = 0;
            for (label, warp) in [("hardware", false), ("warp", true)] {
                let host = match device(warp, mesh) {
                    Ok(host) => host,
                    Err(e) => {
                        eprintln!("{label}: no device ({e}); skipped");
                        continue;
                    }
                };
                adapters += 1;
                let off = draw(&host, &replacement, &ps_off, mesh, 8)
                    .unwrap_or_else(|e| panic!("{label}, mesh {mesh}, off: {e}"));
                let run = draw(&host, &replacement, ps_run, mesh, 8).unwrap_or_else(|e| {
                    panic!("{label}, mesh {mesh}, the pixel as the rule picks it: {e}")
                });
                let same = off.iter().zip(&run).filter(|(o, p)| o == p).count();
                eprintln!(
                    "{label}, mesh {mesh}: {same} of {} pixels as off ({:08x?})",
                    run.len(),
                    run[36]
                );
                assert_eq!(same, off.len(), "{label}, mesh {mesh}");
                let refused = draw(&host, &replacement, &packed, mesh, 8);
                eprintln!(
                    "{label}, mesh {mesh}: the pixel packed with it: {:?}",
                    refused.as_ref().map(|_| "linked")
                );
                assert!(
                    refused.is_err(),
                    "{label}, mesh {mesh}: a packed pixel linked with the unpacked producer"
                );
            }
            assert!(adapters > 0 || no_mesh_adapter(mesh), "no device");
        }
    }

    /// A rectangle list (three corners a rectangle; the rectangle geometry stage,
    /// `rect_list_gs`, makes the fourth from the vertex program's outputs) whose vertex program
    /// packs a parameter that the pixel interpolates, the fourth corner's values unlike the first
    /// vertex's: drawn with each stage's translation as `hpairs::unpacked_stages` picks them for
    /// such a pipeline (the runtime's rule, `leonida-gpu` `stage_forms`), it is the picture drawn
    /// with the switch off, pixel for pixel, on the hardware adapter and WARP. (With both stages
    /// packed the fourth corner's dword is the first vertex's, so the triangle past the diagonal
    /// reads other values: counted.)
    #[test]
    fn a_rectangle_list_with_a_packed_parameter_draws_as_off() {
        const SIDE: u32 = 16;
        let vs = rect_vs();
        let vs = (vs.0, Vec::new(), vs.1);
        let ps = interpolating_ps(2, 1 << 1);
        let translate = |p: &Program| shader(&p.0, p.1.clone(), p.2.clone());
        let (vs_off, ps_off) = at(Level::Off, || (translate(&vs), translate(&ps)));
        let (vs_on, ps_on) = at(Level::On, || (translate(&vs), translate(&ps)));
        let (vs_unpacked, ps_unpacked) = at(Level::On, || {
            hpairs::with_level(Level::Off, || (translate(&vs), translate(&ps)))
        });
        assert!(vs_on.packed_outputs, "the vertex program packs");
        let (first, pixel) = hpairs::unpacked_stages(
            vs_on.packed_outputs,
            false,
            Some(false),
            hpairs::Primitive::Rectangles,
        );
        let (vs_run, ps_run) = (
            if first { &vs_unpacked } else { &vs_on },
            if pixel { &ps_unpacked } else { &ps_on },
        );
        let gs = |vs: &HostShader, ps: &HostShader| {
            super::super::rect_list_gs(&vs.dxil, Some(&ps.dxil))
                .expect("the rectangle geometry stage")
        };
        let (gs_off, gs_run, gs_packed) =
            (gs(&vs_off, &ps_off), gs(vs_run, ps_run), gs(&vs_on, &ps_on));
        let _one = super::super::host::GPU_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut adapters = 0;
        for (label, warp) in [("hardware", false), ("warp", true)] {
            let host = match device(warp, false) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("{label}: no device ({e}); skipped");
                    continue;
                }
            };
            adapters += 1;
            let off = draw_with(
                &host,
                &vs_off,
                Some(&gs_off),
                &ps_off,
                false,
                SIDE,
                TRIANGLE,
            )
            .unwrap_or_else(|e| panic!("{label}, off: {e}"));
            let run = draw_with(&host, vs_run, Some(&gs_run), ps_run, false, SIDE, TRIANGLE)
                .unwrap_or_else(|e| panic!("{label}, as picked: {e}"));
            let packed = draw_with(
                &host,
                &vs_on,
                Some(&gs_packed),
                &ps_on,
                false,
                SIDE,
                TRIANGLE,
            );
            let same =
                |a: &[[u32; 4]], b: &[[u32; 4]]| a.iter().zip(b).filter(|(x, y)| x == y).count();
            eprintln!(
                "{label}: as picked (first unpacked {first}, pixel unpacked {pixel}) {} of {} pixels as off; both packed {}",
                same(&run, &off),
                off.len(),
                packed.as_ref().map_or_else(
                    |e| format!("not drawn ({e})"),
                    |p| format!("{} as off", same(p, &off))
                )
            );
            assert_eq!(same(&run, &off), off.len(), "{label}");
        }
        assert!(adapters > 0, "no device");
    }

    /// A line list and a point list whose vertex program packs a parameter that the pixel
    /// interpolates, its values unlike from vertex to vertex: drawn with each stage's translation
    /// as `hpairs::unpacked_stages` picks them for such a pipeline (both unpacked: a line's third
    /// vertex, a point's second and third, which `attributeAtVertex` would read, are not defined;
    /// the runtime's rule, `leonida-gpu` `stage_forms`, from the pipeline's topology type), each is
    /// the picture drawn with the switch off, pixel for pixel, on the hardware adapter and WARP.
    /// (With both stages packed the values rest on what the driver gives for the missing
    /// vertices: counted, not checked.)
    #[test]
    fn a_line_and_a_point_list_with_a_packed_parameter_draw_as_off() {
        use hpairs::Primitive::{Lines, Points};
        const SIDE: u32 = 16;
        let vs = line_vs();
        let vs = (vs.0, Vec::new(), vs.1);
        let ps = interpolating_ps(2, 1 << 1);
        let translate = |p: &Program| shader(&p.0, p.1.clone(), p.2.clone());
        let (vs_off, ps_off) = at(Level::Off, || (translate(&vs), translate(&ps)));
        let (vs_on, ps_on) = at(Level::On, || (translate(&vs), translate(&ps)));
        let (vs_unpacked, ps_unpacked) = at(Level::On, || {
            hpairs::with_level(Level::Off, || (translate(&vs), translate(&ps)))
        });
        assert!(vs_on.packed_outputs, "the vertex program packs");
        let _one = super::super::host::GPU_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut adapters = 0;
        for (label, warp) in [("hardware", false), ("warp", true)] {
            let host = match device(warp, false) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("{label}: no device ({e}); skipped");
                    continue;
                }
            };
            adapters += 1;
            for (primitive, drawn) in [
                (
                    Lines,
                    Drawn(
                        D3D12_PRIMITIVE_TOPOLOGY_TYPE_LINE,
                        D3D_PRIMITIVE_TOPOLOGY_LINELIST,
                        2,
                    ),
                ),
                (
                    Points,
                    Drawn(
                        D3D12_PRIMITIVE_TOPOLOGY_TYPE_POINT,
                        D3D_PRIMITIVE_TOPOLOGY_POINTLIST,
                        3,
                    ),
                ),
            ] {
                let (first, pixel) =
                    hpairs::unpacked_stages(vs_on.packed_outputs, false, Some(false), primitive);
                let (vs_run, ps_run) = (
                    if first { &vs_unpacked } else { &vs_on },
                    if pixel { &ps_unpacked } else { &ps_on },
                );
                let what = format!("{label}, {primitive:?}");
                let off = draw_with(&host, &vs_off, None, &ps_off, false, SIDE, drawn)
                    .unwrap_or_else(|e| panic!("{what}, off: {e}"));
                let run = draw_with(&host, vs_run, None, ps_run, false, SIDE, drawn)
                    .unwrap_or_else(|e| panic!("{what}, as picked: {e}"));
                let packed = draw_with(&host, &vs_on, None, &ps_on, false, SIDE, drawn);
                let same = |a: &[[u32; 4]], b: &[[u32; 4]]| {
                    a.iter().zip(b).filter(|(x, y)| x == y).count()
                };
                let drawn_pixels = off.iter().filter(|p| **p != [0; 4]).count();
                eprintln!(
                    "{what}: {drawn_pixels} pixels drawn; as picked (first unpacked {first}, pixel unpacked {pixel}) {} of {} pixels as off; both packed {}",
                    same(&run, &off),
                    off.len(),
                    packed.as_ref().map_or_else(
                        |e| format!("not drawn ({e})"),
                        |p| format!("{} as off", same(p, &off))
                    )
                );
                assert!(drawn_pixels > 0, "{what}: nothing drawn");
                assert_eq!(same(&run, &off), off.len(), "{what}");
            }
        }
        assert!(adapters > 0, "no device");
    }

    /// A pixel program's code that writes its barycentrics i and j, then the low half of parameter
    /// 1's first dword at vertex 1 and at vertex 2 as reads with computed barycentrics take them
    /// (`v_interp_p1ll_f16` with i = 1, j = 0, then i = 0, j = 1), as f32.
    fn vertex_values_ps_code() -> Vec<u32> {
        const V: u32 = 256;
        // v6 = P0 + 1.0 (P1 - P0); v7 = P0 + 0 (P1 - P0) + 1.0 (P2 - P0), as f32.
        let mut words = vec![
            vop1(0x01, 2, 242),
            vop1(0x01, 3, 128),
            vop1(0x01, 6, 128),
            vop1(0x01, 7, 128),
        ];
        words.extend(vop3(0x342, 4, 1, V + 2, 0)); // v_interp_p1ll_f16 v4, v2 (1.0), attr1.x
        words.extend(vop3(0x35A, 6, 1, V + 3, V + 4)); // v_interp_p2_f16 v6, v3 (0), attr1.x, v4
        words.extend(vop3(0x342, 5, 1, V + 3, 0)); // v_interp_p1ll_f16 v5, v3 (0), attr1.x
        words.extend(vop3(0x35A, 7, 1, V + 2, V + 5)); // v_interp_p2_f16 v7, v2 (1.0), attr1.x, v5
        words.push(vop1(0x0B, 6, V + 6)); // v_cvt_f32_f16 v6, v6
        words.push(vop1(0x0B, 7, V + 7)); // v_cvt_f32_f16 v7, v7
        words.extend(exp(0, 0xF, true, true, [0, 1, 6, 7]));
        words.push(S_ENDPGM);
        words
    }

    /// Per-vertex dwords whose bits as f32 are a signalling NaN (vertex 1, 0x7F800001) and a
    /// denormal (vertex 2, 0x00010002) reach the pixel's vertex reads with their low halves, the
    /// f16 denormals 2^-24 and 2^-23, exact: a driver that moved them through a float and flushed
    /// the denormal or made the NaN 0x7FC00000 fails it (one that only quieted the NaN, bit 22, in
    /// the high half, does not).
    #[test]
    fn per_vertex_dwords_reach_the_pixel_bit_for_bit() {
        const V: u32 = 256;
        let (mut vs, outputs) = console_vs();
        let mut words = Vec::new();
        position_code(&mut words);
        words.extend([vop1(0x01, 7, 0xFF), 0x3C00_3C00]); // vertex 0: 1.0, 1.0
        words.extend([vop1(0x01, 9, 0xFF), 0x7F80_0001]);
        words.push(0x7C00_0000 | 0xC2 << 17 | 0x81); // v_cmp_eq_u32 vcc, 1, v0
        words.push(vop2(0x01, 7, 9, V + 7)); // v_cndmask_b32 v7, v7, v9
        words.extend([vop1(0x01, 9, 0xFF), 0x0001_0002]);
        words.push(0x7C00_0000 | 0xC2 << 17 | 0x82); // v_cmp_eq_u32 vcc, 2, v0
        words.push(vop2(0x01, 7, 9, V + 7)); // v_cndmask_b32 v7, v7, v9
        words.extend([
            vop1(0x01, 5, 0xFF),
            PARAM0_DWORD0,
            vop1(0x01, 6, 0xFF),
            PARAM0_DWORD1,
        ]);
        words.extend([vop1(0x01, 8, 0xFF), PARAM1[1]]);
        words.extend(exp(32, 0x3, false, false, [5, 6, 0, 0]));
        words.extend(exp(33, 0x3, false, false, [7, 8, 0, 0]));
        words.push(S_ENDPGM);
        vs.vgprs = 10;
        vs.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let ps = float_ps(2, 1 << 1, &vertex_values_ps_code());
        let want = [2f32.powi(-24).to_bits(), 2f32.powi(-23).to_bits()];
        for (label, off, on) in off_and_on(&(vs, Vec::new(), outputs), &ps, false, 8) {
            assert!(
                on.iter().all(|p| p[2..] == want),
                "{label}: on {:08x?}",
                on[36]
            );
            assert!(
                off.iter().all(|p| p[2..] == want),
                "{label}: off {:08x?}",
                off[36]
            );
        }
    }

    /// The barycentrics the pixel gets (the console's i and j, `SV_Barycentrics`, perspective and
    /// noperspective), and parameter 1's first dword's low half at vertices 1 and 2 as a read with
    /// computed barycentrics takes it (`v_interp_p1ll_f16` with i = 1, j = 0, then i = 0, j = 1:
    /// the host's vertex values, `attributeAtVertex`), over the triangle at a slant and face on,
    /// against what the vertices and the mode weigh, off and on.
    #[test]
    fn the_pixel_gets_the_consoles_barycentrics_and_vertex_values() {
        const SIDE: u32 = 32;
        let words = vertex_values_ps_code();
        // (mode, SPI_PS_INPUT_ADDR bit of its barycentrics, perspective)
        for (mode, bit, perspective) in [(2u8, 1u32, true), (4, 5, false)] {
            for slant in [true, false] {
                let ps = float_ps(mode, 1 << bit, &words);
                let vs = steep_vs(mode, slant);
                let vs = (vs.0, Vec::new(), vs.1);
                for (label, off, on) in off_and_on(&vs, &ps, false, SIDE) {
                    let (mut worst, mut vertices_off, mut vertices_on) = (0f64, 0, 0);
                    for (n, (o, p)) in off.iter().zip(&on).enumerate() {
                        let (px, py) = ((n as u32 % SIDE) as f64, (n as u32 / SIDE) as f64);
                        let (x, y) = (
                            (px + 0.5) / f64::from(SIDE) * 2.0 - 1.0,
                            1.0 - (py + 0.5) / f64::from(SIDE) * 2.0,
                        );
                        let b = [
                            1.0 - (x + 1.0) / 4.0 - (y + 1.0) / 4.0,
                            (x + 1.0) / 4.0,
                            (y + 1.0) / 4.0,
                        ];
                        let w = if perspective { w_of(slant) } else { [1.0; 3] };
                        let s: f64 = (0..3).map(|k| b[k] / w[k]).sum();
                        let (i, j) = (b[1] / w[1] / s, b[2] / w[2] / s);
                        for v in [o, p] {
                            worst = worst
                                .max((f64::from(f32::from_bits(v[0])) - i).abs())
                                .max((f64::from(f32::from_bits(v[1])) - j).abs());
                        }
                        let vertex =
                            |k: u32| f16_value(PARAM1_STEEP.wrapping_add(k * PARAM1_STEP) as u16);
                        let right = |v: &[u32; 4]| {
                            f64::from(f32::from_bits(v[2])) == vertex(1)
                                && f64::from(f32::from_bits(v[3])) == vertex(2)
                        };
                        vertices_off += usize::from(right(o));
                        vertices_on += usize::from(right(p));
                    }
                    eprintln!(
                        "{label}, mode {mode}, slant {slant}: barycentrics within {worst} of the mode's weights; vertex values right off {vertices_off}, on {vertices_on} of {}",
                        SIDE * SIDE
                    );
                    assert!(
                        vertices_off == vertices_on && vertices_on == (SIDE * SIDE) as usize,
                        "{label}"
                    );
                    // WARP's barycentrics (10.0.26300) are not the mode's weights when the vertices'
                    // w differ (perspective: i a third, j a fifth of them here; noperspective too),
                    // off as on, while its own interpolation of 32-bit values is right. Reported, not
                    // held against it; face on they are right.
                    assert!(
                        worst < 1e-5 || (label == "warp" && slant),
                        "{label}, mode {mode}, slant {slant}: barycentrics {worst} from the weights"
                    );
                }
            }
        }
    }

    /// Both halves of a dword that varies by vertex, interpolated over a triangle seen at a slant
    /// and face on, in perspective (center and centroid) and noperspective: on, each pixel is
    /// within an f16 ulp of the value off and of the exact interpolation rounded to f16.
    #[test]
    fn interpolated_pairs_stay_within_an_ulp_of_the_hosts_interpolation() {
        const SIDE: u32 = 32;
        // (mode, SPI_PS_INPUT_ADDR bit of its barycentrics, perspective)
        for ((mode, bit, perspective), slant) in [(2u8, 1u32, true), (3, 2, true), (4, 5, false)]
            .into_iter()
            .flat_map(|m| [(m, true), (m, false)])
        {
            let vs = steep_vs(mode, slant);
            let vs = (vs.0, Vec::new(), vs.1);
            let ps = interpolating_ps(mode, 1 << bit);
            for (label, off, on) in off_and_on(&vs, &ps, false, SIDE) {
                if label == "warp" && slant {
                    // Its barycentrics are wrong at a slant
                    // (`the_pixel_gets_the_consoles_barycentrics_and_vertex_values`).
                    eprintln!("warp, mode {mode}, at a slant: skipped");
                    continue;
                }
                let (mut worst_off, mut worst_on, mut apart, mut exact) = (0, 0, 0, 0);
                // For a failure: how many values on match each other order of the vertices, with
                // the perspective weights or the screen's.
                const ORDERS: [[usize; 3]; 6] = [
                    [0, 1, 2],
                    [0, 2, 1],
                    [1, 0, 2],
                    [1, 2, 0],
                    [2, 0, 1],
                    [2, 1, 0],
                ];
                let mut orders = [[0usize; 6]; 2];
                for (n, (o, p)) in off.iter().zip(&on).enumerate() {
                    let (px, py) = ((n as u32 % SIDE) as f64, (n as u32 / SIDE) as f64);
                    // Screen barycentrics of vertices 1 and 2 at the pixel's center, then as the
                    // mode weighs them (w = 1, 5, 9).
                    let (x, y) = (
                        (px + 0.5) / f64::from(SIDE) * 2.0 - 1.0,
                        1.0 - (py + 0.5) / f64::from(SIDE) * 2.0,
                    );
                    let mut b = [
                        1.0 - (x + 1.0) / 4.0 - (y + 1.0) / 4.0,
                        (x + 1.0) / 4.0,
                        (y + 1.0) / 4.0,
                    ];
                    let screen = b;
                    if perspective {
                        let w = w_of(slant);
                        let s: f64 = (0..3).map(|k| b[k] / w[k]).sum();
                        b = std::array::from_fn(|k| b[k] / w[k] / s);
                    }
                    for (c, high) in [(0, false), (1, true)] {
                        let vertex = |k: u32| {
                            let dword = PARAM1_STEEP.wrapping_add(k.wrapping_mul(PARAM1_STEP));
                            f16_value(if high {
                                (dword >> 16) as u16
                            } else {
                                dword as u16
                            })
                        };
                        let exact_value: f64 = (0..3).map(|k| b[k as usize] * vertex(k)).sum();
                        let want = f16_place(f16_bits(exact_value));
                        let got = |v: u32| f16_place(f16_bits(f64::from(f32::from_bits(v))));
                        let (o, p) = (got(o[c]), got(p[c]));
                        worst_off = worst_off.max((o - want).abs());
                        worst_on = worst_on.max((p - want).abs());
                        apart = apart.max((p - o).abs());
                        exact += usize::from(p == o);
                        for (s, weights) in [b, screen].iter().enumerate() {
                            for (n, order) in ORDERS.iter().enumerate() {
                                let v: f64 =
                                    (0..3).map(|k| weights[k] * vertex(order[k] as u32)).sum();
                                orders[s][n] +=
                                    usize::from((f16_place(f16_bits(v)) - p).abs() <= 1);
                            }
                        }
                    }
                }
                eprintln!(
                    "{label}, mode {mode}, slant {slant}: off vs exact {worst_off} ulp, on vs exact {worst_on} ulp, on vs off {apart} ulp, {exact} of {} values the same",
                    2 * SIDE * SIDE
                );
                // On the 3090 and on WARP face on every value is the one off (the same f32 sum of the
                // same weights, rounded alike): held exactly, a stray rounding fails.
                assert_eq!(
                    exact,
                    (2 * SIDE * SIDE) as usize,
                    "{label}, mode {mode}, slant {slant}: on vs off"
                );
                assert!(
                    worst_on <= 1 && apart <= 1,
                    "{label}, mode {mode}, slant {slant}: on vs exact {worst_on}, on vs off {apart}; values on matching each order of the vertices {ORDERS:?} (mode's weights, screen weights): {orders:?}"
                );
            }
        }
    }

    /// The quad differences of an interpolated half (perspective, at a slant: what a sample's level
    /// of detail comes from) move by at most their two values' rounding (two f16 ulps of the
    /// larger) when the pixel interpolates by hand; how many pixels a 1024-texel texture would
    /// sample from another mip is counted.
    #[test]
    fn quad_differences_of_interpolated_pairs_move_by_at_most_their_rounding() {
        const SIDE: u32 = 32;
        let vs = steep_vs(2, true);
        let vs = (vs.0, Vec::new(), vs.1);
        for (label, off, on) in off_and_on(&vs, &differencing_ps(), false, SIDE) {
            if label == "warp" {
                // Its barycentrics are wrong at a slant
                // (`the_pixel_gets_the_consoles_barycentrics_and_vertex_values`).
                eprintln!("warp: at a slant, skipped");
                continue;
            }
            let (mut worst, mut other_mip) = (0f64, 0);
            for (n, (o, p)) in off.iter().zip(&on).enumerate() {
                let (x, y) = (n as u32 % SIDE, n as u32 / SIDE);
                let quad = |dx, dy| {
                    f64::from(f32::from_bits(
                        off[((y & !1) + dy) as usize * SIDE as usize + ((x & !1) + dx) as usize][0],
                    ))
                };
                let largest = [quad(0, 0), quad(1, 0), quad(0, 1)]
                    .iter()
                    .fold(0f64, |m, v| m.max(v.abs()));
                let ulp = if largest < 2f64.powi(-14) {
                    2f64.powi(-24)
                } else {
                    2f64.powi(largest.log2().floor() as i32 - 10)
                };
                for c in [1, 2] {
                    let d =
                        (f64::from(f32::from_bits(p[c])) - f64::from(f32::from_bits(o[c]))).abs();
                    worst = worst.max(d / ulp);
                }
                let lod = |v: &[u32; 4]| {
                    let (dx, dy) = (
                        f64::from(f32::from_bits(v[1])).abs(),
                        f64::from(f32::from_bits(v[2])).abs(),
                    );
                    (dx.max(dy) * 1024.0).log2().floor()
                };
                other_mip += usize::from(lod(o) != lod(p));
            }
            eprintln!(
                "{label}: quad differences move by at most {worst} ulp; {other_mip} of {} pixels in another mip",
                SIDE * SIDE
            );
            assert!(worst <= 2.0, "{label}: {worst} ulp");
        }
    }
}
