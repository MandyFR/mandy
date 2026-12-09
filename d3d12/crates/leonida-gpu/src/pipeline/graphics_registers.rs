#![cfg_attr(not(windows), allow(dead_code))]
//! What the graphics description of device method 0x1c8 holds, read as plain
//! numbers (no D3D12 types, so that it is tested on every platform).
//!
//! Clean-room: written from the repository's own FSPX notes (`docs/fspx.md`,
//! "State blob A") and a behaviour note; the kit was not read by the author of
//! this code.
//!
//! The description is 33 words of 8 bytes: the root signature; the pointer
//! and size of the state packet ("state A": values of the graphics
//! processor's context registers, in the RDNA2 layout) and of the pipeline
//! metadata ("state B": formats, topology, input layout); then seven blocks
//! `{code, code size, stage metadata, metadata size}` for the hardware stages
//! pixel, vertex, mesh, export, hull, load and fetch. A stage is absent when
//! its sizes are zero, whatever its pointers.
//!
//! Numbers that name a D3D12 enum (`blend`, `op`, `cull`, `func`...) are that
//! enum's value, so the caller wraps them without a table.
//!
//! One thing is not settled by the notes and this file decides it, in the
//! open, so that a run can tell: `docs/fspx.md` reads the word at +0x10 of
//! state B as "the size of the per-element field block" and its elements as
//! `name, slot, format, semantic index, offset`; the runtime's C++ reads
//! +0x10 as eight one-byte render target formats and its elements as
//! `length, name, semantic index, format, slot, offset, class, step rate` (the
//! order of `D3D12_INPUT_ELEMENT_DESC`). This code follows the second on both
//! points: the bytes at +0x10 are formats ([`StateB::rtv_formats`], with
//! [`StateB::rtv_inconsistent`] to say where they disagree with the target
//! count), and the element's first and third words are the semantic index and
//! the slot ([`ElementOrder::D3d12`]); [`ElementOrder::SlotFirst`] reads the
//! other order, and [`StateB::order_disagrees`] counts the elements where the
//! two orders give different elements (they agree while slot and semantic
//! index are equal, which is always so in the notes' three examples).

/// Why a piece was refused: a fixed sentence, so a test can name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Why(pub(super) &'static str);

pub(super) type Res<T> = Result<T, Why>;

fn fail<T>(why: &'static str) -> Res<T> {
    Err(Why(why))
}

/// A little-endian word at `at`; 0 past the end (shapes are checked first).
fn word(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .map_or(0, |w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
}

// ------------------------------------------------------------------ the description

/// Bytes of the description read: 33 words.
pub(super) const DESCRIPTION: usize = 0x108;
/// Block `k` of the stages starts at word `5 + 4 * k`.
pub(super) const BLOCKS: usize = 7;
/// The largest state A, state B, stage metadata and code accepted.
pub(super) const MAX_STATE_A: u64 = 520;
pub(super) const MAX_STATE_B: u64 = 16 << 10;
pub(super) const MAX_RECORDS: u64 = 64 << 10;
pub(super) const MAX_CODE: u64 = 16 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Pair {
    pub(super) at: u64,
    pub(super) size: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Block {
    pub(super) code: Pair,
    pub(super) records: Pair,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Description {
    pub(super) root: u64,
    pub(super) state_a: Pair,
    pub(super) state_b: Pair,
    pub(super) blocks: [Block; BLOCKS],
}

/// The description in `bytes` (at least [`DESCRIPTION`] of them).
pub(super) fn parse_description(bytes: &[u8]) -> Option<Description> {
    if bytes.len() < DESCRIPTION {
        return None;
    }
    let w = |i: usize| u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().expect("8 bytes"));
    let pair = |i: usize| Pair { at: w(i), size: w(i + 1) };
    let mut blocks = [Block::default(); BLOCKS];
    for (k, b) in blocks.iter_mut().enumerate() {
        *b = Block { code: pair(5 + 4 * k), records: pair(7 + 4 * k) };
    }
    Some(Description { root: w(0), state_a: pair(1), state_b: pair(3), blocks })
}

/// The hardware stages a pipeline can have here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hw {
    Vertex,
    Pixel,
    Mesh,
}

impl Hw {
    /// The name `Shader::stage` carries.
    pub(super) fn name(self) -> &'static str {
        match self {
            Hw::Vertex => "vertex",
            Hw::Pixel => "pixel",
            Hw::Mesh => "mesh",
        }
    }
}

/// The stages of `d` and where each one's metadata is, vertex or mesh first
/// then pixel (the order a stream lists them in).
///
/// Refused: a block of the export, hull, load or fetch stages (no pipeline
/// of the notes' corpus has one with metadata, and the fetch routine's code is
/// not what a container holds), a vertex and a mesh stage together, neither of
/// them, a stage with code and no metadata or the reverse, a null pointer
/// with a size, a size out of bounds.
pub(super) fn stages(d: &Description) -> Res<Vec<(Hw, Pair)>> {
    let present = |k: usize| d.blocks[k].code.size != 0 || d.blocks[k].records.size != 0;
    if (3..BLOCKS).any(present) {
        return fail("a stage this path does not take (export, hull, load or fetch)");
    }
    let (pixel, vertex, mesh) = (present(0), present(1), present(2));
    if vertex && mesh {
        return fail("a vertex and a mesh stage together");
    }
    if !vertex && !mesh {
        return fail("neither a vertex nor a mesh stage");
    }
    let mut all = Vec::new();
    for (k, hw, there) in [(1, Hw::Vertex, vertex), (2, Hw::Mesh, mesh), (0, Hw::Pixel, pixel)] {
        if !there {
            continue;
        }
        let Block { code, records } = d.blocks[k];
        if code.size == 0 || records.size == 0 {
            return fail("a stage with code and no metadata, or metadata and no code");
        }
        if code.at == 0 || records.at == 0 {
            return fail("a stage with a null pointer");
        }
        if code.size > MAX_CODE || records.size > MAX_RECORDS || records.size < STAGE_MIN {
            return fail("a stage size out of bounds");
        }
        all.push((hw, records));
    }
    Ok(all)
}

// ------------------------------------------------------------------ stage metadata

/// A stage's metadata: a 16-byte head, then records of 32 bytes; the last is
/// tagged 0x43 and holds the 16-byte fingerprint of the container the
/// program was built from.
pub(super) const STAGE_MIN: u64 = 0x30;

/// The fingerprints a stage's metadata names, to try in order: the one the
/// shape puts last, then every other 16 bytes after a 4-aligned 0x43 word
/// (a register number can read 0x43 too, so the index decides).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Fingerprints {
    pub(super) structured: Option<[u8; 16]>,
    pub(super) scanned: Vec<[u8; 16]>,
}

impl Fingerprints {
    pub(super) fn all(&self) -> impl Iterator<Item = ([u8; 16], bool)> + '_ {
        self.structured
            .iter()
            .map(|f| (*f, true))
            .chain(self.scanned.iter().map(|f| (*f, false)))
    }
}

pub(super) fn fingerprints(records: &[u8]) -> Fingerprints {
    let n = records.len();
    let take = |at: usize| -> [u8; 16] { records[at + 4..at + 20].try_into().expect("16 bytes") };
    let mut out = Fingerprints::default();
    if n >= STAGE_MIN as usize && (n - 0x10).is_multiple_of(0x20) && word(records, n - 0x20) == 0x43 {
        out.structured = Some(take(n - 0x20));
    }
    let mut at = 0;
    while at + 20 <= n {
        if word(records, at) == 0x43 {
            let f = take(at);
            if out.structured != Some(f) && !out.scanned.contains(&f) {
                out.scanned.push(f);
            }
        }
        at += 4;
    }
    out
}

// ------------------------------------------------------------------ state B

pub(super) const STATE_B_HEADER: usize = 0x50;
pub(super) const MAX_ELEMENTS: u32 = 32;
pub(super) const MAX_NAME: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ElementOrder {
    /// Semantic index, format, slot, offset, class, step rate.
    D3d12,
    /// Slot, format, semantic index, offset, class, step rate (`docs/fspx.md`). Only the tests read
    /// with it; a run reports where it would differ ([`StateB::order_disagrees`]).
    #[cfg_attr(not(test), allow(dead_code))]
    SlotFirst,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Element {
    /// The semantic name, without its NUL, no NUL inside.
    pub(super) name: Vec<u8>,
    pub(super) semantic_index: u32,
    /// The console's DXGI format value.
    pub(super) format: u32,
    pub(super) slot: u32,
    pub(super) offset: u32,
    /// 0 per vertex, 1 per instance.
    pub(super) class: u32,
    pub(super) step_rate: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StateB {
    /// The bytes at +0x10, one DXGI format per target.
    pub(super) rtv_formats: [u8; 8],
    pub(super) sample_mask: u32,
    pub(super) dsv_format: u8,
    pub(super) rt_count: u8,
    /// D3D12 primitive topology type: 0 undefined, 1 point, 2 line, 3 triangle, 4 patch.
    pub(super) topology: u8,
    pub(super) samples: u8,
    pub(super) elements: Vec<Element>,
    /// Elements whose first and third words differ: where the two orders read different things.
    pub(super) order_disagrees: u32,
    /// A target below `rt_count` with no format, or one at or above it with a format: the bytes at
    /// +0x10 do not read as formats of `rt_count` targets.
    pub(super) rtv_inconsistent: bool,
}

/// State B: formats, topology, samples and the input layout. Bytes after the
/// last element are allowed.
pub(super) fn decode_state_b(b: &[u8], order: ElementOrder) -> Res<StateB> {
    if b.len() < STATE_B_HEADER {
        return fail("pipeline metadata shorter than its header");
    }
    let mut rtv_formats = [0u8; 8];
    rtv_formats.copy_from_slice(&b[0x10..0x18]);
    let rt_count = b[0x25];
    let topology = b[0x26] & 0x0f;
    if rt_count > 8 {
        return fail("more than 8 render targets");
    }
    if topology > 4 {
        return fail("topology type past patch");
    }
    let count = word(b, 0x4c);
    if count > MAX_ELEMENTS {
        return fail("more than 32 input elements");
    }
    let mut elements = Vec::with_capacity(count as usize);
    let mut order_disagrees = 0;
    let mut at = STATE_B_HEADER;
    for _ in 0..count {
        if at + 4 > b.len() {
            return fail("an input element past the end");
        }
        let length = word(b, at);
        at += 4;
        if !(2..=MAX_NAME).contains(&length) || at + length as usize + 24 > b.len() {
            return fail("a semantic name length out of range");
        }
        let text = &b[at..at + length as usize];
        if text[length as usize - 1] != 0 || text[..length as usize - 1].contains(&0) {
            return fail("a semantic name that is not one NUL-terminated string");
        }
        let name = text[..length as usize - 1].to_vec();
        at += length as usize;
        let w: [u32; 6] = std::array::from_fn(|i| word(b, at + 4 * i));
        at += 24;
        if w[0] != w[2] {
            order_disagrees += 1;
        }
        let (semantic_index, slot) = match order {
            ElementOrder::D3d12 => (w[0], w[2]),
            ElementOrder::SlotFirst => (w[2], w[0]),
        };
        if w[4] > 1 {
            return fail("an input class that is neither per vertex nor per instance");
        }
        elements.push(Element {
            name,
            semantic_index,
            format: w[1],
            slot,
            offset: w[3],
            class: w[4],
            step_rate: w[5],
        });
    }
    let rtv_inconsistent = (0..8).any(|i| (rtv_formats[i] != 0) != (i < rt_count as usize));
    Ok(StateB {
        rtv_formats,
        sample_mask: word(b, 0x1c),
        dsv_format: b[0x24],
        rt_count,
        topology,
        samples: if b[0x28] == 0 { 1 } else { b[0x28] },
        elements,
        order_disagrees,
        rtv_inconsistent,
    })
}

// ------------------------------------------------------------------ state A

pub(super) const STATE_A_TAG: u32 = 0x4005_d800;
/// A mesh pipeline's stage block is 84 bytes longer: what follows +0x28 moves.
const MESH_SHIFT: usize = 84;

/// The registers the notes name, as the packet holds them (raw values).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Registers {
    pub(super) shader_mask: u32,
    pub(super) color_control: u32,
    pub(super) target_mask: u32,
    pub(super) blend: [u32; 8],
    pub(super) clip: u32,
    pub(super) mode: u32,
    pub(super) offset_clamp: u32,
    pub(super) offset_scale: u32,
    pub(super) offset_offset: u32,
    pub(super) depth: u32,
    pub(super) stencil: u32,
    pub(super) ref_mask: u32,
    pub(super) ref_mask_bf: u32,
}

/// The registers of state A: 380 + 8k bytes (k 0..=5) for a vertex pipeline,
/// 464 + 8k (k 0..=7) for a mesh pipeline, word 0 the tag with bits 3 and 4 free.
pub(super) fn registers(a: &[u8]) -> Res<Registers> {
    let n = a.len();
    let shift = if (380..=420).contains(&n) && (n - 380).is_multiple_of(8) {
        0
    } else if (464..=520).contains(&n) && (n - 464).is_multiple_of(8) {
        MESH_SHIFT
    } else {
        return fail("state packet of a size that is not one of the measured shapes");
    };
    if word(a, 0) & !0x18 != STATE_A_TAG {
        return fail("state packet tag is not 0x4005d800");
    }
    let r = |at: usize| word(a, at + shift);
    Ok(Registers {
        shader_mask: r(0x78),
        color_control: r(0x7c),
        target_mask: r(0xcc),
        blend: std::array::from_fn(|i| r(0xd0 + 4 * i)),
        clip: r(0x9c),
        mode: r(0xa0),
        offset_clamp: r(0xac),
        offset_scale: r(0xb0),
        offset_offset: r(0xb4),
        depth: r(0xb8),
        stencil: r(0xbc),
        ref_mask: r(0xc0),
        ref_mask_bf: r(0xc4),
    })
}

// D3D12 values used below.
const BLEND_ONE: u8 = 2;
const BLEND_ZERO: u8 = 1;
const OP_ADD: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TargetBlend {
    pub(super) enable: bool,
    pub(super) src: u8,
    pub(super) dst: u8,
    pub(super) op: u8,
    pub(super) src_alpha: u8,
    pub(super) dst_alpha: u8,
    pub(super) op_alpha: u8,
    /// `D3D12_COLOR_WRITE_ENABLE`: R 1, G 2, B 4, A 8.
    pub(super) write_mask: u8,
}

impl Default for TargetBlend {
    fn default() -> Self {
        TargetBlend {
            enable: false,
            src: BLEND_ONE,
            dst: BLEND_ZERO,
            op: OP_ADD,
            src_alpha: BLEND_ONE,
            dst_alpha: BLEND_ZERO,
            op_alpha: OP_ADD,
            write_mask: 0xf,
        }
    }
}

/// An RDNA2 blend factor as a `D3D12_BLEND`; 0 for the two `BOTH_*` factors
/// (11, 12) and anything past 20. For the alpha channel a colour factor
/// takes its alpha twin, which is all D3D12 accepts there.
fn blend_factor(f: u32, alpha: bool) -> u8 {
    const COLOUR: [u8; 21] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 0, 0, 14, 15, 16, 17, 18, 19, 20, 21];
    let Some(&d3d) = COLOUR.get(f as usize) else { return 0 };
    if !alpha {
        return d3d;
    }
    match d3d {
        3 => 5,   // SRC_COLOR -> SRC_ALPHA
        4 => 6,   // INV_SRC_COLOR -> INV_SRC_ALPHA
        9 => 7,   // DEST_COLOR -> DEST_ALPHA
        10 => 8,  // INV_DEST_COLOR -> INV_DEST_ALPHA
        16 => 18, // SRC1_COLOR -> SRC1_ALPHA
        17 => 19, // INV_SRC1_COLOR -> INV_SRC1_ALPHA
        other => other,
    }
}

/// An RDNA2 `COMB_FCN` as a `D3D12_BLEND_OP`; 0 past 4. 0 is dst + src, 1 src - dst, 2 min, 3 max,
/// 4 dst - src.
fn blend_op(c: u32) -> u8 {
    [1, 2, 4, 5, 3].get(c as usize).copied().unwrap_or(0)
}

/// A DXGI format with unsigned or signed integer channels: a target of one
/// never blends (the colour block bypasses blending there and D3D12 refuses a
/// pipeline that asks for it).
pub(super) fn integer_format(f: u8) -> bool {
    matches!(
        f,
        3 | 4 | 7 | 8 | 12 | 14 | 17 | 18 | 25 | 30 | 32 | 36 | 38 | 42 | 43 | 50 | 52 | 57 | 59 | 62 | 64
    )
}

/// One target: `CB_BLENDn_CONTROL` has COLOR_SRCBLEND [4:0], COLOR_COMB_FCN [7:5], COLOR_DESTBLEND [12:8],
/// ALPHA_SRCBLEND [20:16], ALPHA_COMB_FCN [23:21], ALPHA_DESTBLEND [28:24], SEPARATE_ALPHA_BLEND [29],
/// ENABLE [30]. Without the separate bit the alpha takes the colour fields.
fn target_blend(control: u32, write_mask: u32) -> Res<TargetBlend> {
    let mut t = TargetBlend { write_mask: (write_mask & 0xf) as u8, ..TargetBlend::default() };
    if control >> 30 & 1 == 0 {
        return Ok(t);
    }
    let separate = control >> 29 & 1 == 1;
    let (cs, cf, cd) = (control & 31, control >> 5 & 7, control >> 8 & 31);
    let (a_s, af, ad) = if separate {
        (control >> 16 & 31, control >> 21 & 7, control >> 24 & 31)
    } else {
        (cs, cf, cd)
    };
    t.enable = true;
    t.src = blend_factor(cs, false);
    t.dst = blend_factor(cd, false);
    t.op = blend_op(cf);
    t.src_alpha = blend_factor(a_s, true);
    t.dst_alpha = blend_factor(ad, true);
    t.op_alpha = blend_op(af);
    if [t.src, t.dst, t.op, t.src_alpha, t.dst_alpha, t.op_alpha].contains(&0) {
        return fail("a blend factor or operation D3D12 has no value for");
    }
    Ok(t)
}

/// The targets of `r`: the first `count` decoded, the others left at the defaults.
/// A target's write mask is 0 when the colour block is off (`CB_COLOR_CONTROL` mode, bits 6:4, is 0), else the
/// pixel shader's export mask and the target mask, four bits a target.
pub(super) fn blend(r: &Registers, count: usize, formats: &[u8; 8]) -> Res<[TargetBlend; 8]> {
    let mut out = [TargetBlend::default(); 8];
    let mask = if r.color_control & 0x70 == 0 { 0 } else { r.shader_mask & r.target_mask };
    for i in 0..count.min(8) {
        let control = if integer_format(formats[i]) { r.blend[i] & !(1 << 30) } else { r.blend[i] };
        out[i] = target_blend(control, mask >> (4 * i))?;
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stencil {
    /// `D3D12_STENCIL_OP` values.
    pub(super) fail: u8,
    pub(super) depth_fail: u8,
    pub(super) pass: u8,
    /// `D3D12_COMPARISON_FUNC`.
    pub(super) func: u8,
}

impl Default for Stencil {
    fn default() -> Self {
        Stencil { fail: 1, depth_fail: 1, pass: 1, func: 8 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DepthRaster {
    /// `D3D12_CULL_MODE`: 1 none, 2 front, 3 back.
    pub(super) cull: u8,
    pub(super) front_ccw: bool,
    pub(super) depth_clip: bool,
    pub(super) depth_bias: i32,
    /// A bias is on and the depth format is none of those the driver's factor is known for (it was read as 1).
    pub(super) bias_format_unknown: bool,
    pub(super) bias_clamp: f32,
    pub(super) slope_bias: f32,
    pub(super) depth_enable: bool,
    pub(super) depth_write: bool,
    pub(super) depth_func: u8,
    pub(super) stencil_enable: bool,
    pub(super) read_mask: u8,
    pub(super) write_mask: u8,
    pub(super) front: Stencil,
    pub(super) back: Stencil,
}

/// An RDNA2 stencil operation as a `D3D12_STENCIL_OP`; 0 for one D3D12 has none of. The adding and
/// subtracting ones take the operand `STENCILOPVAL`, so they are an increment or decrement only with 1.
fn stencil_op(op: u32, operand: u32) -> u8 {
    match op {
        0 => 1,                          // KEEP
        1 => 2,                          // ZERO
        3 => 3,                          // REPLACE_TEST -> REPLACE
        5 if operand == 1 => 4,          // ADD_CLAMP -> INCR_SAT
        6 if operand == 1 => 5,          // SUB_CLAMP -> DECR_SAT
        7 => 6,                          // INVERT
        8 if operand == 1 => 7,          // ADD_WRAP -> INCR
        9 if operand == 1 => 8,          // SUB_WRAP -> DECR
        _ => 0,
    }
}

/// Depth, stencil and raster state, from
/// `PA_CL_CLIP_CNTL` (DX clip space [19], z clips off [26] near and [27] far),
/// `PA_SU_SC_MODE_CNTL` (cull front [0], back [1], clockwise is front [2], polygon mode [4:3],
/// polygon offset enables [12:11]), the three offset registers (floats: clamp, 16 x slope, bias),
/// `DB_DEPTH_CONTROL` (stencil [0], z [1], z write [2], bounds [3], z func [6:4], two-sided [7],
/// stencil func [10:8] and back [22:20], colour-write flags [31:30]),
/// `DB_STENCIL_CONTROL` (fail [3:0], z pass [7:4], z fail [11:8], the back's 12 higher) and
/// `DB_STENCILREFMASK` (mask [15:8], write mask [23:16], operand [31:24]).
///
/// `depth_format`: the (PC) DXGI format of the depth target, 0 for none; whether it has a stencil plane follows from it.
/// The bias register holds what the driver computed for the format (radeonsi's `si_update_poly_offset`, public:
/// DepthBias x4 for D16, x2 for D24, x1 for float depth), so it is divided back ([`bias_unit`]).
/// Without a depth target depth and stencil are off; a stencil on a target without the plane is off.
///
/// Refused: another clip space, one z clip off and not the other, a polygon mode, culling both
/// faces, depth bounds or the colour-write flags, a non-finite or out-of-range bias, a stencil
/// operation D3D12 lacks, two-sided stencil with different masks.
pub(super) fn depth_raster(r: &Registers, depth_format: u32) -> Res<DepthRaster> {
    let (has_dsv, dsv_stencil) = (depth_format != 0, has_stencil(depth_format));
    let (clip, mode, d) = (r.clip, r.mode, r.depth);
    if clip >> 19 & 1 == 0 {
        return fail("a clip space other than D3D's");
    }
    if clip >> 26 & 1 != clip >> 27 & 1 {
        return fail("one z clip off and not the other");
    }
    if mode >> 3 & 3 != 0 {
        return fail("a polygon mode other than fill");
    }
    if mode & 3 == 3 {
        return fail("culling both faces");
    }
    let mut s = DepthRaster {
        cull: if mode & 1 == 1 {
            2
        } else if mode & 2 == 2 {
            3
        } else {
            1
        },
        front_ccw: mode >> 2 & 1 == 0,
        depth_clip: clip >> 26 & 1 == 0,
        depth_bias: 0,
        bias_format_unknown: false,
        bias_clamp: 0.0,
        slope_bias: 0.0,
        depth_enable: false,
        depth_write: false,
        depth_func: 8,
        stencil_enable: false,
        read_mask: 0xff,
        write_mask: 0xff,
        front: Stencil::default(),
        back: Stencil::default(),
    };
    if mode >> 11 & 3 != 0 {
        let (clamp, scale, bias) = (
            f32::from_bits(r.offset_clamp),
            f32::from_bits(r.offset_scale),
            f32::from_bits(r.offset_offset),
        );
        if !(clamp.is_finite() && scale.is_finite() && bias.is_finite()) {
            return fail("a non-finite depth bias");
        }
        let wide = f64::from(bias);
        if wide < f64::from(i32::MIN) || wide > f64::from(i32::MAX) {
            return fail("a depth bias out of the 32-bit range");
        }
        let unit = bias_unit(depth_format);
        s.bias_format_unknown = has_dsv && unit.is_none();
        s.depth_bias = (bias / unit.unwrap_or(1.0)).round() as i32;
        // Zero, whatever its sign.
        s.bias_clamp = if clamp == 0.0 { 0.0 } else { clamp };
        let slope = scale / 16.0;
        s.slope_bias = if slope == 0.0 { 0.0 } else { slope };
    }
    if d >> 3 & 1 == 1 || d >> 30 != 0 {
        return fail("depth bounds or the colour-write flags");
    }
    let (z_on, z_write, z_func) = (d >> 1 & 1 == 1, d >> 2 & 1 == 1, (d >> 4 & 7) as u8 + 1);
    let stencil_on = d & 1 == 1;
    // Read the stencil whatever the target, so that an operation D3D12 lacks is refused alike.
    let mut stencil = None;
    if stencil_on {
        let two_sided = d >> 7 & 1 == 1;
        if two_sided && r.ref_mask & 0x00ff_ff00 != r.ref_mask_bf & 0x00ff_ff00 {
            return fail("two-sided stencil with different masks");
        }
        let face = |ops: u32, func: u32, operand: u32| -> Res<Stencil> {
            let f = Stencil {
                fail: stencil_op(ops & 15, operand),
                pass: stencil_op(ops >> 4 & 15, operand),
                depth_fail: stencil_op(ops >> 8 & 15, operand),
                func: func as u8 + 1,
            };
            if f.fail == 0 || f.pass == 0 || f.depth_fail == 0 {
                return fail("a stencil operation D3D12 has none of");
            }
            Ok(f)
        };
        let front = face(r.stencil, d >> 8 & 7, r.ref_mask >> 24)?;
        let back = if two_sided {
            face(r.stencil >> 12, d >> 20 & 7, r.ref_mask_bf >> 24)?
        } else {
            front
        };
        stencil = Some((front, back, (r.ref_mask >> 8) as u8, (r.ref_mask >> 16) as u8));
    }
    if has_dsv {
        s.depth_enable = z_on;
        s.depth_write = z_write;
        s.depth_func = z_func;
        if let (Some((front, back, read, write)), true) = (stencil, dsv_stencil) {
            s.stencil_enable = true;
            s.front = front;
            s.back = back;
            s.read_mask = read;
            s.write_mask = write;
        }
    }
    Ok(s)
}

/// What the driver multiplies `DepthBias` by before writing the register, by (PC) depth format:
/// D16_UNORM 4, D24_UNORM_S8_UINT 2, D32_FLOAT and D32_FLOAT_S8X24_UINT 1; `None` for another format.
pub(super) fn bias_unit(pc_format: u32) -> Option<f32> {
    match pc_format {
        55 => Some(4.0),
        45 => Some(2.0),
        40 | 20 => Some(1.0),
        _ => None,
    }
}

/// Whether a (PC) DXGI depth format has a stencil plane: D32_FLOAT_S8X24_UINT, D24_UNORM_S8_UINT.
pub(super) fn has_stencil(pc_format: u32) -> bool {
    matches!(pc_format, 20 | 45)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(b: &mut [u8], at: usize, v: u32) {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// State A of `n` bytes with the tag and every named register at a known value (offsets of
    /// a vertex pipeline; `shift` 84 for a mesh one).
    fn state_a(n: usize, shift: usize) -> Vec<u8> {
        let mut a = vec![0u8; n];
        put(&mut a, 0, 0x4005_d808);
        put(&mut a, 0x78 + shift, 0xf);
        put(&mut a, 0x7c + shift, 0xcc_0010);
        put(&mut a, 0xcc + shift, 0xf);
        for i in 0..8 {
            put(&mut a, 0xd0 + shift + 4 * i, 0x8000_0000);
        }
        put(&mut a, 0x9c + shift, 1 << 19);
        put(&mut a, 0xa0 + shift, 0x1802); // cull back, offsets on, FACE clear
        put(&mut a, 0xb8 + shift, 0x7f0 | 0x2 | 0x4); // z test, z write, func 7 (ALWAYS)... see below
        a
    }

    fn registers_of(n: usize, shift: usize, edit: impl Fn(&mut Vec<u8>)) -> Registers {
        let mut a = state_a(n, shift);
        edit(&mut a);
        registers(&a).expect("accepted")
    }

    // -- the description

    #[test]
    fn description_words_land_in_their_fields() {
        let mut bytes = vec![0u8; DESCRIPTION];
        for i in 0..33 {
            bytes[8 * i..8 * i + 8].copy_from_slice(&(100 + i as u64).to_le_bytes());
        }
        let d = parse_description(&bytes).unwrap();
        assert_eq!(d.root, 100);
        assert_eq!(d.state_a, Pair { at: 101, size: 102 });
        assert_eq!(d.state_b, Pair { at: 103, size: 104 });
        assert_eq!(d.blocks[0].code, Pair { at: 105, size: 106 });
        assert_eq!(d.blocks[0].records, Pair { at: 107, size: 108 });
        assert_eq!(d.blocks[6].records, Pair { at: 131, size: 132 });
        assert!(parse_description(&bytes[..DESCRIPTION - 1]).is_none());
    }

    fn with_blocks(present: &[usize]) -> Description {
        let mut d = Description {
            root: 0,
            state_a: Pair::default(),
            state_b: Pair::default(),
            blocks: [Block::default(); BLOCKS],
        };
        for &k in present {
            d.blocks[k] = Block {
                code: Pair { at: 0x1000, size: 64 },
                records: Pair { at: 0x2000, size: 0x30 },
            };
        }
        d
    }

    #[test]
    fn stages_by_block() {
        let names = |present: &[usize]| -> Vec<&str> {
            stages(&with_blocks(present)).unwrap().iter().map(|s| s.0.name()).collect()
        };
        assert_eq!(names(&[0, 1]), ["vertex", "pixel"]);
        assert_eq!(names(&[0, 2]), ["mesh", "pixel"]);
        assert_eq!(names(&[2]), ["mesh"]);
        assert_eq!(names(&[1]), ["vertex"]);
    }

    #[test]
    fn stages_refusals() {
        for (present, why) in [
            (&[0usize][..], "neither a vertex nor a mesh stage"),
            (&[][..], "neither a vertex nor a mesh stage"),
            (&[1, 2][..], "a vertex and a mesh stage together"),
            (&[1, 3][..], "a stage this path does not take (export, hull, load or fetch)"),
            (&[1, 4][..], "a stage this path does not take (export, hull, load or fetch)"),
            (&[1, 5][..], "a stage this path does not take (export, hull, load or fetch)"),
            (&[0, 1, 6][..], "a stage this path does not take (export, hull, load or fetch)"),
        ] {
            assert_eq!(stages(&with_blocks(present)), Err(Why(why)), "{present:?}");
        }
        let edit = |f: &dyn Fn(&mut Block)| {
            let mut d = with_blocks(&[1]);
            f(&mut d.blocks[1]);
            stages(&d)
        };
        assert!(edit(&|b| b.records.size = 0).is_err());
        assert!(edit(&|b| b.code.size = 0).is_err());
        assert!(edit(&|b| b.code.at = 0).is_err());
        assert!(edit(&|b| b.records.at = 0).is_err());
        assert!(edit(&|b| b.code.size = MAX_CODE + 1).is_err());
        assert!(edit(&|b| b.records.size = MAX_RECORDS + 1).is_err());
        assert!(edit(&|b| b.records.size = STAGE_MIN - 1).is_err());
        assert!(edit(&|b| b.records.size = STAGE_MIN).is_ok());
        // A size, not a pointer, says a stage is absent.
        let mut d = with_blocks(&[1]);
        d.blocks[3].code.at = 0x4000;
        assert!(stages(&d).is_ok());
    }

    // -- the stage metadata

    /// Head, `records` of 0x20 (tag 0x41), then the 0x43 one with `digest`.
    fn stage_meta(records: usize, digest: [u8; 16]) -> Vec<u8> {
        let mut m = vec![0u8; 0x10 + 0x20 * (records + 1)];
        put(&mut m, 0, 2);
        put(&mut m, 8, 0x66);
        put(&mut m, 12, 0x40);
        for i in 0..records {
            put(&mut m, 0x10 + 0x20 * i, 0x41);
        }
        let last = m.len() - 0x20;
        put(&mut m, last, 0x43);
        m[last + 4..last + 20].copy_from_slice(&digest);
        m
    }

    #[test]
    fn fingerprint_of_the_last_record() {
        let digest: [u8; 16] = std::array::from_fn(|i| 0xa0 + i as u8);
        for records in [0, 1, 2, 5, 22] {
            let f = fingerprints(&stage_meta(records, digest));
            assert_eq!(f.structured, Some(digest), "{records}");
            assert!(f.scanned.is_empty());
            assert_eq!(f.all().collect::<Vec<_>>(), [(digest, true)]);
        }
    }

    #[test]
    fn fingerprint_candidates_when_the_shape_is_off() {
        // Two 0x43 words in a blob whose size is not 0x10 + n * 0x20: both are candidates, scan order.
        let mut m = vec![0u8; 0x58];
        put(&mut m, 0x08, 0x43);
        m[0x0c..0x1c].copy_from_slice(&[1; 16]);
        put(&mut m, 0x30, 0x43);
        m[0x34..0x44].copy_from_slice(&[2; 16]);
        let f = fingerprints(&m);
        assert_eq!(f.structured, None);
        assert_eq!(f.scanned, [[1; 16], [2; 16]]);
        // A 0x43 word whose 16 bytes do not fit is no candidate.
        let mut m = vec![0u8; 0x20];
        put(&mut m, 0x10, 0x43);
        assert!(fingerprints(&m).scanned.is_empty());
        // The structured one is not listed twice, and a scan one comes after it.
        let mut m = stage_meta(2, [7; 16]);
        put(&mut m, 0x10, 0x43);
        m[0x14..0x24].copy_from_slice(&[9; 16]);
        let f = fingerprints(&m);
        assert_eq!(f.structured, Some([7; 16]));
        assert_eq!(f.scanned, [[9; 16]]);
    }

    // -- state B

    /// The 188-byte metadata of the notes' first boot pipelines: one target R8G8B8A8 (28), POSITION,
    /// COLOR and TEXCOORD.
    fn state_b(order_values: [[u32; 6]; 3]) -> Vec<u8> {
        let names: [&[u8]; 3] = [b"POSITION\0", b"COLOR\0", b"TEXCOORD\0"];
        let mut b = vec![0u8; 0x50];
        b[0x10] = 28;
        put(&mut b, 0x1c, 0xffff_ffff);
        b[0x24] = 0;
        b[0x25] = 1;
        b[0x26] = 0x13;
        b[0x28] = 1;
        put(&mut b, 0x4c, 3);
        for (name, w) in names.iter().zip(order_values) {
            b.extend_from_slice(&(name.len() as u32).to_le_bytes());
            b.extend_from_slice(name);
            for v in w {
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
        b
    }

    #[test]
    fn state_b_of_the_boot_pipelines() {
        let b = state_b([[0, 6, 0, 0, 0, 0], [0, 28, 0, 12, 0, 0], [0, 16, 0, 16, 0, 0]]);
        // POSITION ends at 0x5d, COLOR at 0x7f, TEXCOORD at 0xbc: the notes' offsets.
        assert_eq!(b.len(), 0xbc);
        let s = decode_state_b(&b, ElementOrder::D3d12).unwrap();
        assert_eq!(s.rtv_formats, [28, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!((s.rt_count, s.dsv_format, s.topology, s.samples), (1, 0, 3, 1));
        assert_eq!(s.sample_mask, u32::MAX);
        assert_eq!(s.elements.len(), 3);
        assert_eq!(s.elements[1].name, b"COLOR");
        assert_eq!((s.elements[1].format, s.elements[1].offset), (28, 12));
        assert_eq!((s.elements[2].name.as_slice(), s.elements[2].format), (&b"TEXCOORD"[..], 16));
        assert!(!s.rtv_inconsistent);
        assert_eq!(s.order_disagrees, 0);
        // Both orders read the same where slot and semantic index are equal.
        assert_eq!(s, decode_state_b(&b, ElementOrder::SlotFirst).unwrap());
    }

    #[test]
    fn state_b_depth_only_has_no_target_format() {
        let mut b = state_b([[0, 6, 0, 0, 0, 0]; 3]);
        b[0x10] = 0;
        b[0x25] = 0;
        b[0x24] = 0x37;
        let s = decode_state_b(&b, ElementOrder::D3d12).unwrap();
        assert_eq!((s.rt_count, s.dsv_format), (0, 0x37));
        assert!(!s.rtv_inconsistent);
    }

    /// The contradiction of `docs/fspx.md` and the C++ runtime: an element with a semantic index 1
    /// on slot 2 reads differently in the two orders, and the count says so.
    #[test]
    fn state_b_element_order_is_a_choice_the_counter_exposes() {
        // First word 1, third word 2.
        let b = state_b([[0, 6, 0, 0, 0, 0], [1, 28, 2, 12, 0, 0], [0, 16, 0, 16, 0, 0]]);
        let d3d = decode_state_b(&b, ElementOrder::D3d12).unwrap();
        let slot_first = decode_state_b(&b, ElementOrder::SlotFirst).unwrap();
        assert_eq!((d3d.elements[1].semantic_index, d3d.elements[1].slot), (1, 2));
        assert_eq!((slot_first.elements[1].semantic_index, slot_first.elements[1].slot), (2, 1));
        assert_eq!(d3d.order_disagrees, 1);
        assert_eq!(slot_first.order_disagrees, 1);
        // Only those two fields move.
        let mut swapped = slot_first.clone();
        swapped.elements[1].semantic_index = 1;
        swapped.elements[1].slot = 2;
        swapped.order_disagrees = 1;
        assert_eq!(swapped, d3d);
    }

    /// The word at +0x10 is a size block under the other reading: a pipeline of three targets tells
    /// the readings apart, since only one byte of a size would be set.
    #[test]
    fn state_b_target_formats_against_the_count() {
        let mut b = state_b([[0, 6, 0, 0, 0, 0]; 3]);
        b[0x10..0x13].copy_from_slice(&[28, 10, 24]);
        b[0x25] = 3;
        assert!(!decode_state_b(&b, ElementOrder::D3d12).unwrap().rtv_inconsistent);
        // Three targets counted but only the first byte set, as a size block would leave it.
        b[0x11] = 0;
        b[0x12] = 0;
        assert!(decode_state_b(&b, ElementOrder::D3d12).unwrap().rtv_inconsistent);
        // A format past the count.
        b[0x25] = 1;
        b[0x13] = 5;
        assert!(decode_state_b(&b, ElementOrder::D3d12).unwrap().rtv_inconsistent);
    }

    #[test]
    fn state_b_topology_samples_and_targets() {
        let mut b = state_b([[0, 6, 0, 0, 0, 0]; 3]);
        for (byte, want) in [(0x11u8, 1u8), (0x12, 2), (0x13, 3), (0x14, 4), (0x10, 0)] {
            b[0x26] = byte;
            assert_eq!(decode_state_b(&b, ElementOrder::D3d12).unwrap().topology, want & 0xf);
        }
        b[0x26] = 0x15;
        assert_eq!(decode_state_b(&b, ElementOrder::D3d12), Err(Why("topology type past patch")));
        b[0x26] = 0x13;
        for (raw, want) in [(0u8, 1u8), (1, 1), (2, 2), (4, 4), (8, 8)] {
            b[0x28] = raw;
            assert_eq!(decode_state_b(&b, ElementOrder::D3d12).unwrap().samples, want);
        }
        b[0x25] = 9;
        assert_eq!(decode_state_b(&b, ElementOrder::D3d12), Err(Why("more than 8 render targets")));
    }

    #[test]
    fn state_b_without_elements_is_a_mesh_pipeline_s_80_bytes() {
        let mut b = vec![0u8; 0x50];
        b[0x25] = 1;
        b[0x10] = 28;
        b[0x26] = 3;
        let s = decode_state_b(&b, ElementOrder::D3d12).unwrap();
        assert!(s.elements.is_empty());
        assert_eq!(s.samples, 1);
    }

    #[test]
    fn state_b_refusals() {
        let good = state_b([[0, 6, 0, 0, 0, 0], [0, 28, 0, 12, 0, 0], [0, 16, 0, 16, 0, 0]]);
        let refused = |b: &[u8]| decode_state_b(b, ElementOrder::D3d12).is_err();
        assert!(!refused(&good));
        // Shorter than the header.
        assert!(refused(&good[..0x4f]));
        // Truncated inside the last element, by one byte or by the whole of it.
        assert!(refused(&good[..good.len() - 1]));
        assert!(refused(&good[..0xa0]));
        // Bytes after the last element are allowed.
        let mut longer = good.clone();
        longer.extend_from_slice(&[0xee; 7]);
        assert!(!refused(&longer));
        // Element count: too many, and more than the bytes hold.
        let mut b = good.clone();
        put(&mut b, 0x4c, 33);
        assert!(refused(&b));
        put(&mut b, 0x4c, 4);
        assert!(refused(&b));
        // A name without its NUL, with one inside, too short, too long.
        let mut b = good.clone();
        b[0x54 + 8] = b'X';
        assert!(refused(&b));
        let mut b = good.clone();
        b[0x54 + 3] = 0;
        assert!(refused(&b));
        let mut b = good.clone();
        put(&mut b, 0x50, 1);
        assert!(refused(&b));
        put(&mut b, 0x50, 0);
        assert!(refused(&b));
        put(&mut b, 0x50, MAX_NAME + 1);
        assert!(refused(&b));
        // An input class that is neither.
        let mut b = good.clone();
        put(&mut b, 0x5d + 16, 2);
        assert!(refused(&b));
        // The same class 1 is accepted.
        put(&mut b, 0x5d + 16, 1);
        assert!(!refused(&b));
    }

    // -- state A

    #[test]
    fn state_a_shapes() {
        for n in [380, 388, 396, 404, 412, 420] {
            assert!(registers(&state_a(n, 0)).is_ok(), "{n}");
        }
        for n in [464, 472, 488, 504, 512, 520] {
            assert!(registers(&state_a(n, MESH_SHIFT)).is_ok(), "{n}");
        }
        for n in [0, 379, 381, 384, 428, 460, 468, 476 + 1, 528, 1000] {
            let mut a = vec![0u8; n.max(4)];
            put(&mut a, 0, 0x4005_d808);
            assert_eq!(
                registers(&a),
                Err(Why("state packet of a size that is not one of the measured shapes")),
                "{n}"
            );
        }
        // Tag: bits 3 and 4 are free, nothing else.
        for tag in [0x4005_d800u32, 0x4005_d808, 0x4005_d810, 0x4005_d818] {
            let mut a = state_a(388, 0);
            put(&mut a, 0, tag);
            assert!(registers(&a).is_ok());
        }
        for tag in [0, 0x4005_d801, 0x4005_d900, 0xc005_d800] {
            let mut a = state_a(388, 0);
            put(&mut a, 0, tag);
            assert_eq!(registers(&a), Err(Why("state packet tag is not 0x4005d800")));
        }
    }

    #[test]
    fn state_a_registers_move_by_84_in_a_mesh_pipeline() {
        let vertex = registers_of(388, 0, |a| {
            put(a, 0xd4, 0x1234_5678);
            put(a, 0xc0, 0xaa);
        });
        let mesh = registers_of(472, MESH_SHIFT, |a| {
            put(a, 0xd4 + MESH_SHIFT, 0x1234_5678);
            put(a, 0xc0 + MESH_SHIFT, 0xaa);
        });
        assert_eq!(vertex, mesh);
        assert_eq!(vertex.blend[1], 0x1234_5678);
        assert_eq!(vertex.ref_mask, 0xaa);
    }

    // -- blend

    #[test]
    fn blend_off_writes_what_the_masks_allow() {
        let r = registers_of(388, 0, |_| {});
        let t = blend(&r, 1, &[28, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(t[0], TargetBlend::default());
        // Mode 0 (no colour writes): no component, whatever the masks.
        let r = registers_of(388, 0, |a| put(a, 0x7c, 0xcc_0000));
        assert_eq!(blend(&r, 1, &[28; 8]).unwrap()[0].write_mask, 0);
        // The effective mask is the shader's and the target's, four bits a target.
        let r = registers_of(388, 0, |a| {
            put(a, 0x78, 0x00ff_00ff);
            put(a, 0xcc, 0x0030_00a5);
        });
        let t = blend(&r, 4, &[28; 8]).unwrap();
        assert_eq!([t[0].write_mask, t[1].write_mask, t[2].write_mask, t[3].write_mask], [5, 0xa, 0, 0]);
        assert!(!t[0].enable);
    }

    /// `0xe5010504`: colour SRC_ALPHA / INV_SRC_ALPHA, alpha ONE / INV_SRC_ALPHA, enabled, separate.
    #[test]
    fn blend_alpha_over() {
        let r = registers_of(388, 0, |a| put(a, 0xd0, 0xe501_0504));
        let t = blend(&r, 1, &[28; 8]).unwrap()[0];
        assert!(t.enable);
        assert_eq!((t.src, t.dst, t.op), (5, 6, 1));
        assert_eq!((t.src_alpha, t.dst_alpha, t.op_alpha), (2, 6, 1));
        // Dual source: colour ONE / SRC1_COLOR, alpha ONE / SRC1_ALPHA.
        let r = registers_of(388, 0, |a| put(a, 0xd0, 0xf101_0f01));
        let t = blend(&r, 1, &[28; 8]).unwrap()[0];
        assert_eq!((t.src, t.dst, t.src_alpha, t.dst_alpha), (2, 16, 2, 18));
    }

    #[test]
    fn blend_every_factor_and_operation() {
        // RDNA2 factor -> D3D12 factor for colour, and for alpha.
        let colour = [
            (0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 7), (7, 8), (8, 9), (9, 10), (10, 11),
            (13, 14), (14, 15), (15, 16), (16, 17), (17, 18), (18, 19), (19, 20), (20, 21),
        ];
        let alpha = [(2, 5), (3, 6), (8, 7), (9, 8), (15, 18), (16, 19)];
        for (rdna, d3d) in colour {
            let expect_alpha = alpha.iter().find(|a| a.0 == rdna).map_or(d3d, |a| a.1);
            // Not separate: alpha takes the colour fields (source in [4:0], destination in [12:8]).
            let control = 1 << 30 | rdna | (rdna << 8);
            let t = target_blend(control, 0xf).unwrap();
            assert_eq!((t.src, t.dst), (d3d, d3d), "factor {rdna}");
            assert_eq!((t.src_alpha, t.dst_alpha), (expect_alpha, expect_alpha), "alpha factor {rdna}");
        }
        for (rdna, d3d) in [(0u32, 1u8), (1, 2), (2, 4), (3, 5), (4, 3)] {
            let t = target_blend(1 << 30 | rdna << 5 | 1 | 1 << 8, 0xf).unwrap();
            assert_eq!((t.op, t.op_alpha), (d3d, d3d), "operation {rdna}");
        }
        // Separate alpha uses its own fields.
        let control = 1 << 30 | 1 << 29 | 4 | 5 << 8 | 1 << 16 | 2 << 21 | 7 << 24;
        let t = target_blend(control, 0xf).unwrap();
        assert_eq!((t.src, t.dst, t.op), (5, 6, 1));
        assert_eq!((t.src_alpha, t.dst_alpha, t.op_alpha), (2, 8, 4));
    }

    #[test]
    fn blend_refuses_what_d3d12_cannot_say() {
        for bad in [11u32, 12, 21, 31] {
            for control in [1 << 30 | bad, 1 << 30 | bad << 8, 1 << 30 | 1 << 29 | bad << 16, 1 << 30 | 1 << 29 | bad << 24] {
                assert!(target_blend(control, 0xf).is_err(), "{control:#x}");
            }
        }
        for op in [5u32, 6, 7] {
            assert!(target_blend(1 << 30 | op << 5, 0xf).is_err());
        }
        // Not enabled: nothing is read, however odd the rest.
        assert!(!target_blend(0x1fff_ffff, 0xf).unwrap().enable);
    }

    #[test]
    fn blend_an_integer_target_never_blends() {
        let r = registers_of(388, 0, |a| {
            put(a, 0xd0, 0xe501_0504);
            put(a, 0xd4, 0xe501_0504);
            put(a, 0x78, 0xff);
            put(a, 0xcc, 0xff);
        });
        // R8_UINT (62) then R8G8B8A8_UNORM.
        let t = blend(&r, 2, &[62, 28, 0, 0, 0, 0, 0, 0]).unwrap();
        assert!(!t[0].enable);
        assert_eq!(t[0].write_mask, 0xf);
        assert!(t[1].enable);
        // An integer target's blend that D3D12 has no value for does not refuse it.
        let r = registers_of(388, 0, |a| put(a, 0xd0, 1 << 30 | 11));
        assert!(blend(&r, 1, &[62; 8]).is_ok());
        assert!(blend(&r, 1, &[28; 8]).is_err());
        for f in [3u8, 4, 30, 32, 57, 59, 62, 64] {
            assert!(integer_format(f), "{f}");
        }
        for f in [2u8, 10, 24, 28, 31, 40, 55, 61, 65] {
            assert!(!integer_format(f), "{f}");
        }
    }

    #[test]
    fn blend_decodes_only_the_targets_counted() {
        // Target 1 has an unsupported factor; with one target counted it is not read.
        let r = registers_of(388, 0, |a| put(a, 0xd4, 1 << 30 | 11));
        assert!(blend(&r, 1, &[28; 8]).is_ok());
        assert!(blend(&r, 2, &[28; 8]).is_err());
    }

    // -- depth, stencil, raster

    fn depth_of(edit: impl Fn(&mut Vec<u8>)) -> Res<DepthRaster> {
        let r = registers_of(388, 0, edit);
        depth_raster(&r, 20)
    }

    #[test]
    fn raster_cull_front_face_and_clip() {
        let at = |mode: u32, clip: u32| {
            depth_of(|a| {
                put(a, 0xa0, mode);
                put(a, 0x9c, clip);
            })
        };
        let clip_on = 1 << 19;
        // None, back, front.
        assert_eq!(at(0, clip_on).unwrap().cull, 1);
        assert_eq!(at(2, clip_on).unwrap().cull, 3);
        assert_eq!(at(1, clip_on).unwrap().cull, 2);
        assert_eq!(at(3, clip_on), Err(Why("culling both faces")));
        // FACE set: clockwise is front.
        assert!(at(0, clip_on).unwrap().front_ccw);
        assert!(!at(4, clip_on).unwrap().front_ccw);
        // Z clips.
        assert!(at(0, clip_on).unwrap().depth_clip);
        assert!(!at(0, clip_on | 3 << 26).unwrap().depth_clip);
        assert!(at(0, clip_on | 1 << 26).is_err());
        assert!(at(0, clip_on | 1 << 27).is_err());
        assert!(at(0, 0).is_err());
        // A polygon mode other than fill.
        assert!(at(1 << 3, clip_on).is_err());
        assert!(at(2 << 3, clip_on).is_err());
    }

    #[test]
    fn raster_depth_bias() {
        let bias = |mode: u32, clamp: f32, scale: f32, offset: f32| {
            depth_of(|a| {
                put(a, 0x9c, 1 << 19);
                put(a, 0xa0, mode);
                put(a, 0xac, clamp.to_bits());
                put(a, 0xb0, scale.to_bits());
                put(a, 0xb4, offset.to_bits());
            })
        };
        let s = bias(0x1800, 0.003, 32.0, 5.0).unwrap();
        assert_eq!((s.depth_bias, s.bias_clamp, s.slope_bias), (5, 0.003, 2.0));
        // Either enable bit is enough; neither leaves the bias at zero whatever the registers hold.
        assert_eq!(bias(0x0800, 0.0, 16.0, 1.0).unwrap().depth_bias, 1);
        assert_eq!(bias(0x1000, 0.0, 16.0, 1.0).unwrap().slope_bias, 1.0);
        let off = bias(0, 0.5, 16.0, 7.0).unwrap();
        assert_eq!((off.depth_bias, off.bias_clamp, off.slope_bias), (0, 0.0, 0.0));
        // Negative zero reads as zero.
        let s = bias(0x1800, -0.0, -0.0, 0.0).unwrap();
        assert!(s.bias_clamp.is_sign_positive() && s.slope_bias.is_sign_positive());
        // Non-finite and out of range.
        assert!(bias(0x1800, f32::NAN, 0.0, 0.0).is_err());
        assert!(bias(0x1800, 0.0, f32::INFINITY, 0.0).is_err());
        assert!(bias(0x1800, 0.0, 0.0, f32::NEG_INFINITY).is_err());
        assert!(bias(0x1800, 0.0, 0.0, 3.0e9).is_err());
        assert!(bias(0x1800, 0.0, 0.0, -3.0e9).is_err());
        assert_eq!(bias(0x1800, 0.0, 0.0, -2.0e9).unwrap().depth_bias, -2_000_000_000);
    }

    /// The register holds DepthBias x4 on D16 and x2 on D24 (radeonsi): it is divided back.
    #[test]
    fn depth_bias_register_is_scaled_by_the_format() {
        let r = registers_of(388, 0, |a| {
            put(a, 0x9c, 1 << 19);
            put(a, 0xa0, 0x1800);
            put(a, 0xb4, 8.0f32.to_bits());
        });
        for (format, want) in [(55u32, 2), (45, 4), (40, 8), (20, 8)] {
            let s = depth_raster(&r, format).unwrap();
            assert_eq!((s.depth_bias, s.bias_format_unknown), (want, false), "{format}");
        }
        // A format with no known factor reads as 1 and says so; without a depth target it does not count.
        let s = depth_raster(&r, 56).unwrap();
        assert_eq!((s.depth_bias, s.bias_format_unknown), (8, true));
        assert!(!depth_raster(&r, 0).unwrap().bias_format_unknown);
        // A shadow bias of 1 on D24 is 2 in the register.
        let r = registers_of(388, 0, |a| {
            put(a, 0x9c, 1 << 19);
            put(a, 0xa0, 0x1800);
            put(a, 0xb4, 2.0f32.to_bits());
        });
        assert_eq!(depth_raster(&r, 45).unwrap().depth_bias, 1);
    }

    #[test]
    fn depth_test_write_and_function() {
        let at = |d: u32| {
            depth_of(|a| {
                put(a, 0x9c, 1 << 19);
                put(a, 0xb8, d);
            })
        };
        // Z on, write on, GEQUAL (6): the reversed depth range.
        let s = at(0x2 | 0x4 | 6 << 4).unwrap();
        assert!(s.depth_enable && s.depth_write);
        assert_eq!(s.depth_func, 7);
        // Test off, write off: the notes' 0x007007f0 has both clear.
        let s = at(0x0070_07f0).unwrap();
        assert!(!s.depth_enable && !s.depth_write);
        for (raw, d3d) in [(0u32, 1u8), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 7), (7, 8)] {
            assert_eq!(at(0x2 | raw << 4).unwrap().depth_func, d3d, "{raw}");
        }
        // Depth bounds, the colour-write flags.
        assert!(at(0x8).is_err());
        assert!(at(1 << 30).is_err());
        assert!(at(1 << 31).is_err());
        // Without a depth target nothing is on, with a depth target without a plane no stencil.
        let r = registers_of(388, 0, |a| {
            put(a, 0x9c, 1 << 19);
            put(a, 0xb8, 0x1 | 0x2 | 0x4 | 6 << 4);
        });
        let none = depth_raster(&r, 0).unwrap();
        assert!(!none.depth_enable && !none.depth_write && !none.stencil_enable);
        let d16 = depth_raster(&r, 55).unwrap();
        assert!(d16.depth_enable && !d16.stencil_enable);
        assert!(depth_raster(&r, 20).unwrap().stencil_enable);
        assert!(has_stencil(45) && has_stencil(20));
        assert!(!has_stencil(55) && !has_stencil(40));
    }

    #[test]
    fn stencil_operations_function_and_masks() {
        // Stencil on, front only: fail KEEP(0), z pass REPLACE_TEST(3), z fail INVERT(7); func 6 (GEQUAL).
        let r = registers_of(388, 0, |a| {
            put(a, 0x9c, 1 << 19);
            put(a, 0xb8, 0x1 | 6 << 8);
            put(a, 0xbc, 3 << 4 | 7 << 8);
            put(a, 0xc0, 0x0100_3355 & !0xff | 0x1 << 24);
        });
        let s = depth_raster(&r, 20).unwrap();
        assert!(s.stencil_enable);
        assert_eq!((s.front.fail, s.front.pass, s.front.depth_fail, s.front.func), (1, 3, 6, 7));
        // Without the two-sided bit the back face copies the front.
        assert_eq!(s.back, s.front);
        assert_eq!((s.read_mask, s.write_mask), (0x33, 0x00));
        // Every operation with an operand of 1.
        for (rdna, d3d) in [(0u32, 1u8), (1, 2), (3, 3), (5, 4), (6, 5), (7, 6), (8, 7), (9, 8)] {
            assert_eq!(stencil_op(rdna, 1), d3d, "{rdna}");
        }
        // With another operand the arithmetic ones have no D3D12 value; ONES, REPLACE_OP and the logic ones never do.
        for rdna in [5u32, 6, 8, 9] {
            assert_eq!(stencil_op(rdna, 2), 0);
        }
        for rdna in [2u32, 4, 10, 11, 15] {
            assert_eq!(stencil_op(rdna, 1), 0);
        }
    }

    #[test]
    fn stencil_two_sided() {
        let make = |bf_mask: u32, back_ops: u32| {
            let r = registers_of(388, 0, |a| {
                put(a, 0x9c, 1 << 19);
                // Two-sided, front func 2 (EQUAL), back func 5 (NOTEQUAL).
                put(a, 0xb8, 0x1 | 1 << 7 | 2 << 8 | 5 << 20);
                put(a, 0xbc, 3 << 4 | back_ops << 12);
                put(a, 0xc0, 1 << 24 | 0xff << 16 | 0x0f << 8);
                put(a, 0xc4, 1 << 24 | bf_mask);
            });
            depth_raster(&r, 20)
        };
        let s = make(0xff << 16 | 0x0f << 8, 8 << 4).unwrap();
        assert_eq!((s.front.func, s.back.func), (3, 6));
        assert_eq!((s.front.pass, s.back.pass), (3, 7));
        // Masks that differ between the faces: D3D12's description has one pair.
        assert!(make(0xff << 16 | 0x0e << 8, 0).is_err());
        // A back operation D3D12 has none of.
        assert!(make(0xff << 16 | 0x0f << 8, 2 << 4).is_err());
        // The back registers are not read without the two-sided bit.
        let r = registers_of(388, 0, |a| {
            put(a, 0x9c, 1 << 19);
            put(a, 0xb8, 0x1);
            put(a, 0xc0, 1 << 24);
            put(a, 0xc4, 0x00ff_ffff);
            put(a, 0xbc, 2 << 16);
        });
        assert!(depth_raster(&r, 20).is_ok());
        // A front operation D3D12 has none of is refused even where the target has no plane.
        let r = registers_of(388, 0, |a| {
            put(a, 0x9c, 1 << 19);
            put(a, 0xb8, 0x1);
            put(a, 0xbc, 2 << 4);
        });
        assert!(depth_raster(&r, 40).is_err());
    }

    #[test]
    fn a_whole_packet_of_the_notes_forms() {
        // The 388-byte forms the notes name: back culling, depth test off (0x007007f0), blending off.
        let mut a = state_a(388, 0);
        put(&mut a, 0xa0, 0x1802);
        put(&mut a, 0xb8, 0x0070_07f0);
        put(&mut a, 0xb4, 1.0f32.to_bits());
        let r = registers(&a).unwrap();
        let d = depth_raster(&r, 40).unwrap();
        assert_eq!((d.cull, d.depth_bias, d.depth_enable, d.stencil_enable), (3, 1, false, false));
        assert!(blend(&r, 1, &[28; 8]).unwrap()[0].write_mask == 0xf);
    }
}
