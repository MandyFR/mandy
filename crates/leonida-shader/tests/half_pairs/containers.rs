//! Console program containers (the layouts in `native.rs`) whose programs carry 16-bit values two
//! a dword, as `emit/hpairs_tests.rs`'s console programs do, for tests that need a container a
//! translation packs (`leonida-gpu` `shader_cache` and `pipeline`): a vertex program exporting two
//! parameters of 16-bit pairs (rows 1 and 2, rows 3 and 4), and a pixel program reading the
//! second one's first half interpolated. With the switch on their translations pack them.

const V: u32 = 256;

const fn vop1(op: u32, vdst: u32, src0: u32) -> u32 {
    0x7E00_0000 | vdst << 17 | op << 9 | (src0 & 0x1FF)
}

const fn vop2(op: u32, vdst: u32, vsrc1: u32, src0: u32) -> u32 {
    op << 25 | vdst << 17 | vsrc1 << 9 | (src0 & 0x1FF)
}

const fn vop3(op: u32, vdst: u32, src0: u32, src1: u32, src2: u32) -> [u32; 2] {
    [
        0x35 << 26 | (op & 0x3FF) << 16 | vdst,
        (src2 & 0x1FF) << 18 | (src1 & 0x1FF) << 9 | (src0 & 0x1FF),
    ]
}

/// `exp <target> v[srcs]` with the channels `en` enables.
const fn exp(target: u32, en: u32, done: bool, vm: bool, srcs: [u32; 4]) -> [u32; 2] {
    [
        0xF800_0000 | (vm as u32) << 12 | (done as u32) << 11 | target << 4 | en,
        srcs[3] << 24 | srcs[2] << 16 | srcs[1] << 8 | srcs[0],
    ]
}

const S_ENDPGM: u32 = 0xBF81_0000;

fn word(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn qword(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// A signature part: (name, index, system value, component type, register, mask) each.
fn signature(elements: &[(&str, u32, u32, u32, u32, u8)]) -> Vec<u8> {
    let mut part = vec![0; 8 + 32 * elements.len()];
    word(&mut part, 0, elements.len() as u32);
    word(&mut part, 4, 8);
    let mut names: Vec<(&str, u32)> = Vec::new();
    for (n, &(name, index, system, comp, row, mask)) in elements.iter().enumerate() {
        let at_name = match names.iter().find(|(known, _)| *known == name) {
            Some(&(_, at)) => at,
            None => {
                let at = part.len() as u32;
                part.extend(name.as_bytes());
                part.push(0);
                names.push((name, at));
                at
            }
        };
        let at = 8 + 32 * n;
        word(&mut part, at + 4, at_name);
        word(&mut part, at + 8, index);
        word(&mut part, at + 12, system);
        word(&mut part, at + 16, comp);
        word(&mut part, at + 20, row);
        part[at + 24] = mask;
    }
    part.resize(part.len().next_multiple_of(4), 0);
    part
}

/// The rows between the stages: the position, then four rows of two 16-bit floats.
const VARYINGS: [(&str, u32, u32, u32, u32, u8); 5] = [
    ("SV_Position", 0, 1, 3, 0, 0xF),
    ("TEXCOORD", 0, 0, 6, 1, 0x3),
    ("TEXCOORD", 1, 0, 6, 2, 0x3),
    ("TEXCOORD", 2, 0, 6, 3, 0x3),
    ("TEXCOORD", 3, 0, 6, 4, 0x3),
];

/// A container of one native program: its record at payload slot `slot` (0x28 vertex, 0x30
/// pixel), its stage data (`stage_data`, after the record), its code and VGPR count, its program
/// header's kind and version (`kind`), and the signature parts `parts`.
fn container(
    slot: usize,
    stage_data: &[u8],
    code: &[u32],
    vgprs: u32,
    kind: u32,
    parts: &[(&[u8; 4], Vec<u8>)],
) -> Vec<u8> {
    const RECORD: usize = 0x68;
    let code_at = RECORD + 0x54 + stage_data.len();
    let mut payload = vec![0; RECORD + 0x54];
    qword(&mut payload, 0, 6);
    for at in [0x08, 0x10, 0x18, 0x20, 0x28, 0x30, 0x48, 0x60] {
        qword(
            &mut payload,
            at,
            if at == slot {
                RECORD as u64
            } else {
                0xDEAD_BEEF_DEAD_BEEF
            },
        );
    }
    qword(&mut payload, RECORD, code_at as u64);
    qword(&mut payload, RECORD + 8, (code.len() * 4) as u64);
    word(&mut payload, RECORD + 0x14, 1 << 5); // wave32
    word(&mut payload, RECORD + 0x50, vgprs);
    payload.extend_from_slice(stage_data);
    payload.extend(code.iter().flat_map(|w| w.to_le_bytes()));
    let mut fssm = b"FSSM".to_vec();
    fssm.extend(0x101_u32.to_le_bytes());
    fssm.extend((payload.len() as u64).to_le_bytes());
    fssm.extend(payload);
    let mut compressed = vec![0; zlib_rs::compress_bound(fssm.len())];
    let (packed, status) = zlib_rs::compress_slice(&mut compressed, &fssm, Default::default());
    assert_eq!(status, zlib_rs::ReturnCode::Ok);

    // The DXIL part: program header, XDAT index of one native blob, the blob.
    let mut dxil = vec![0; 48];
    word(&mut dxil, 0, kind);
    dxil[8..12].copy_from_slice(b"DXIL");
    word(&mut dxil, 12, 0x106);
    dxil[24..28].copy_from_slice(b"XDAT");
    word(&mut dxil, 28, 1);
    word(&mut dxil, 32, 0x24);
    word(&mut dxil, 36, 0x0d); // native code
    word(&mut dxil, 40, 48);
    word(&mut dxil, 44, (24 + packed.len()) as u32);
    dxil.extend(b"XBCH");
    dxil.extend(3_u32.to_le_bytes());
    dxil.extend((packed.len() as u64).to_le_bytes());
    dxil.extend((fssm.len() as u64).to_le_bytes());
    dxil.extend_from_slice(packed);
    dxil.resize(dxil.len().next_multiple_of(4), 0);
    let dwords = (dxil.len() / 4) as u32;
    word(&mut dxil, 4, dwords);

    // The container: header, part offsets, the parts.
    let mut all: Vec<(&[u8; 4], &[u8])> = vec![(b"DXIL", &dxil)];
    all.extend(
        parts
            .iter()
            .map(|(fourcc, data)| (*fourcc, data.as_slice())),
    );
    let mut container = vec![0; 32 + 4 * all.len()];
    container[..4].copy_from_slice(b"DXBC");
    word(&mut container, 20, 1);
    word(&mut container, 28, all.len() as u32);
    for (n, (fourcc, data)) in all.into_iter().enumerate() {
        let at = container.len() as u32;
        word(&mut container, 32 + 4 * n, at);
        container.extend(fourcc);
        container.extend((data.len() as u32).to_le_bytes());
        container.extend_from_slice(data);
    }
    let size = container.len() as u32;
    word(&mut container, 24, size);
    container
}

/// The vertex program: the corner of a triangle over the target from the vertex's number (`v0`),
/// then parameter 0 (rows 1 and 2) and parameter 1 (rows 3 and 4), two 16-bit values a dword.
#[allow(dead_code)]
pub(crate) fn packing_vertex_container() -> Vec<u8> {
    let mut code = vec![
        vop2(0x1B, 1, 0, 0x81), // v_and_b32 v1, 1, v0
        vop2(0x1B, 2, 0, 0x82), // v_and_b32 v2, 2, v0
        vop1(0x06, 1, V + 1),   // v_cvt_f32_u32 v1, v1
        vop1(0x06, 2, V + 2),   // v_cvt_f32_u32 v2, v2
    ];
    code.extend(vop3(0x14B, 1, V + 1, 246, 243)); // v_fma_f32 v1, v1, 4.0, -1.0
    code.extend(vop3(0x14B, 2, V + 2, 244, 243)); // v_fma_f32 v2, v2, 2.0, -1.0
    code.push(vop1(0x01, 3, 128)); // v_mov_b32 v3, 0
    code.push(vop1(0x01, 4, 242)); // v_mov_b32 v4, 1.0
    code.extend(exp(12, 0xF, true, false, [1, 2, 3, 4])); // exp pos0 v1, v2, v3, v4 done
    code.extend([vop2(0x1D, 5, 0, 0xFF), 0x8001_7C01]); // v_xor_b32 v5, lit, v0
    code.extend([vop1(0x01, 6, 0xFF), 0x7BFF_8000]);
    code.extend([vop1(0x01, 7, 0xFF), 0x4000_3C00]);
    code.extend([vop1(0x01, 8, 0xFF), 0xBC00_3800]);
    code.extend(exp(32, 0x3, false, false, [5, 6, 0, 0])); // exp param0 v5, v6
    code.extend(exp(33, 0x3, false, false, [7, 8, 0, 0])); // exp param1 v7, v8
    code.push(S_ENDPGM);
    // No input; two outputs of two 16-bit values a dword (usage 6, row, parameter, row, slot,
    // flags 3).
    let mut stage_data = vec![0; 0x18C];
    for (n, entry) in [[6u8, 1, 0, 1, 0, 3], [6, 3, 1, 3, 0, 3]]
        .iter()
        .enumerate()
    {
        let at = 0xC8 + 6 * n;
        stage_data[at..at + 6].copy_from_slice(entry);
    }
    word(&mut stage_data, 0x188, 2);
    container(
        0x28,
        &stage_data,
        &code,
        9,
        0x10066,
        &[(b"OSG1", signature(&VARYINGS))],
    )
}

/// The pixel program: the low half of parameter 1's first dword (row 3) interpolated
/// (`v_interp_p1ll_f16`, `v_interp_p2_f16`, perspective center), written to target 0. Its stage
/// data declares parameter 0 too (flat, not read).
#[allow(dead_code)]
pub(crate) fn packing_pixel_container() -> Vec<u8> {
    pixel_container_after(&[])
}

/// [`packing_pixel_container`] with `head` (hand-written words) before its code.
#[allow(dead_code)]
pub(crate) fn pixel_container_after(head: &[u32]) -> Vec<u8> {
    let mut code = head.to_vec();
    code.push(vop1(0x01, 4, 128)); // v_mov_b32 v4, 0
    code.extend(vop3(0x342, 5, 1, V, 0)); // v_interp_p1ll_f16 v5, v0, attr1.x
    code.extend(vop3(0x35A, 4, 1, V + 1, V + 5)); // v_interp_p2_f16 v4, v1, attr1.x, v5
    code.extend(exp(0, 0xF, true, true, [4, 4, 4, 4])); // exp mrt0 v4, v4, v4, v4 done vm
    code.push(S_ENDPGM);
    // Inputs: usage 6, row, channel mask, attribute, default, second row, slot, flags (bit 0
    // flat, 3 fp16, 4 two fp16 a dword); SPI_PS_INPUT_ADDR (perspective center), the colour
    // mask, no export patch.
    let mut stage_data = vec![0; 0x14C + 8 * (4 + 400)];
    for (n, entry) in [[6u8, 1, 3, 0, 0, 2, 0, 0x19], [6, 3, 3, 1, 0, 4, 0, 0x18]]
        .iter()
        .enumerate()
    {
        let at = 0x24 + 8 * n;
        stage_data[at..at + 8].copy_from_slice(entry);
    }
    word(&mut stage_data, 0x124, 2);
    word(&mut stage_data, 0x134, 1 << 1);
    word(&mut stage_data, 0x13C, 0xF);
    for mrt in 0..8 {
        word(&mut stage_data, 0x14C + mrt * (4 + 400), u32::MAX);
    }
    let target = [("SV_Target", 0, 64, 1, 0, 0xF)];
    container(
        0x30,
        &stage_data,
        &code,
        6,
        0x66,
        &[
            (b"ISG1", signature(&VARYINGS)),
            (b"OSG1", signature(&target)),
        ],
    )
}
