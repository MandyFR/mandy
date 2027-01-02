//! Typed buffer accesses as the console's buffer unit makes them, after
//! cool_fox 9a6c829d6 (whose `valu_tests` these follow):
//!
//! - Normalized buffer codes load as the float nearest their quotient
//!   (`lower.rs` `norm_quotient`, `exact_norm`; an earlier fork da82e444). The
//!   method itself is checked for every code of every width it takes, on
//!   the CPU, by a model of the emitted arithmetic (`u32` integers,
//!   conversions of integers below 2^24 to `f32`).
//! - d16 data through a typed view of an integer format the program picks
//!   from the view heap keeps its 16 bits (`lower.rs` `integer_view`,
//!   `shader.rs` `VIEW_INTEGER`; an earlier fork 4243a96a).
//!
//! On Windows, synthetic console programs are translated and run on the
//! host GPU and on WARP, their results compared bit for bit.

/// `(Q, r)`: `Q = floor(a * 2^32 / d)` as the translation computes it in
/// 32 bits, `d = 2^w - 1`, and the remainder of `a * (2^32 mod d)` by `d`.
fn quotient(a: u32, w: u32) -> (u32, u32) {
    let d = (1u64 << w) - 1;
    let (kk, r) = ((1u64 << 32) / d, (1u64 << 32) % d);
    let mut q = a.wrapping_mul(kk as u32);
    let mut rem = a;
    if r != 1 {
        let t = a.wrapping_mul(r as u32);
        q = q.wrapping_add(t / d as u32);
        rem = t % d as u32;
    }
    (q, rem)
}

/// A model of `Lower::norm_quotient` (widths but 11 and 12).
fn model_quotient(a: u32, w: u32) -> u32 {
    let (q, _) = quotient(a, w);
    let top = ((q >> 8) as f32).to_bits();
    let e = top >> 23;
    let shift = if q < 1 << 24 { 0 } else { e.wrapping_sub(127 + 15) };
    let up = (q << 1) >> shift & 1;
    let m = (q >> shift) + up;
    let scale = f32::from_bits((shift + 127 - 32) << 23);
    (m as f32 * scale).to_bits()
}

/// A model of `Lower::exact_norm`.
fn model_exact(a: u32, w: u32) -> u32 {
    let d = (1u64 << w) - 1;
    let kk = (1u64 << 32) / d;
    let (mut q, mut rem) = quotient(a, w);
    let mut bias = 127 + 23 - 32u32;
    if kk < 1 << 24 && q < 1 << 24 {
        let t = rem << 8;
        q = (q << 8) | (t / d as u32);
        rem = t % d as u32;
        bias = 127 + 23 - 40;
    }
    let shift = 1 + (25..32).filter(|&bit| q >= 1 << bit).count() as u32;
    let mant = q >> shift;
    let half = q >> (shift - 1) & 1;
    let rest = (q & ((1 << (shift - 1)) - 1)) | rem;
    let up = half & if rest != 0 { 1 } else { mant & 1 };
    let mant = mant + up;
    let carry = mant >> 24;
    let mant = mant >> carry;
    let bits = (bias + shift + carry) << 23 | (mant & 0x7F_FFFF);
    if a == 0 { 0 } else { bits }
}

/// The bits of the float nearest to `a / d`, ties to even, by exact
/// integer comparison of the candidates around the host's quotient.
fn nearest(a: u32, d: u32) -> u32 {
    if a == 0 {
        return 0;
    }
    let f = (f64::from(a) / f64::from(d)) as f32;
    // |m * 2^e * d - a| as an exact rational over 2^-e: compare
    // |m * d - a * 2^-e| at a common scale (the floats here lie in (0, 1)).
    let error = |bits: u32| -> u128 {
        let (exp, frac) = (bits >> 23 & 0xFF, bits & 0x7F_FFFF);
        let m = u128::from(frac | 0x80_0000);
        let k = 150 - exp; // value = m / 2^k
        let lhs = m * u128::from(d);
        let rhs = u128::from(a) << k;
        lhs.abs_diff(rhs)
    };
    let b = f.to_bits();
    let mut best = b;
    for c in [b - 1, b + 1] {
        let (ec, eb) = (error(c), error(best));
        if ec < eb || (ec == eb && c & 1 == 0) {
            best = c;
        }
    }
    best
}

/// Every code of every width from 2 to 16 gives the nearest float by the
/// method `norm_quotient` takes for its width, and by `exact_norm` for any.
#[test]
fn normalized_quotients_are_nearest_for_every_code() {
    for w in 2..=16u32 {
        let d = (1u32 << w) - 1;
        for a in 0..d {
            let want = nearest(a, d);
            let exact = model_exact(a, w);
            assert_eq!(exact, want, "exact_norm: {w}-bit code {a}: {exact:#010x}, want {want:#010x}");
            if !matches!(w, 11 | 12) {
                let got = model_quotient(a, w);
                assert_eq!(got, want, "norm_quotient: {w}-bit code {a}: {got:#010x}, want {want:#010x}");
            }
        }
    }
}

#[cfg(windows)]
pub(super) mod gpu {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::core::Interface;

    use super::super::container::SigElement;
    use super::super::host::Host;
    use super::super::{HostShader, lower, validator};
    use crate::native::{ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, Usage, UsedResource, VsOutput};
    use crate::{io, ir, resource, structure};

    const S_ENDPGM: u32 = 0xBF81_0000;

    /// SOP1 `s_mov_b32 sdst, src0`.
    const fn s_mov_b32(sdst: u8, src0: u8) -> u32 {
        0xBE80_0000 | (sdst as u32) << 16 | 0x03 << 8 | src0 as u32
    }

    /// SMEM `s_load_dwordx4 s[dst:dst+3], s[base:base+1], 0` (soffset = null).
    const fn s_load_dwordx4(dst: u8, base: u8) -> [u32; 2] {
        [0x3D << 26 | 0x02 << 18 | (dst as u32) << 6 | (base as u32 >> 1), 125 << 25]
    }

    /// VOP1 `op vdst, src0` (`src0`: 0..105 = SGPR, 256..511 = VGPR).
    const fn vop1(op: u16, vdst: u8, src0: u16) -> u32 {
        0x7E00_0000 | (vdst as u32) << 17 | (op as u32) << 9 | (src0 as u32 & 0x1FF)
    }

    /// MUBUF `buffer_store_dword vdata, off, s[srsrc:srsrc+3], 0 offset:byte_off`.
    const fn buffer_store_dword(vdata: u8, srsrc: u8, byte_off: u16) -> [u32; 2] {
        [
            0x38 << 26 | 0x1C << 18 | (byte_off as u32 & 0xFFF),
            0x80 << 24 | ((srsrc as u32 >> 2) & 0x1F) << 16 | (vdata as u32) << 8,
        ]
    }

    /// MTBUF `op vdata, off, s[srsrc:srsrc+3], 0 format:format` (at byte 0).
    const fn mtbuf(op: u8, vdata: u8, srsrc: u8, format: u8) -> [u32; 2] {
        [
            0x3A << 26 | (format as u32 & 0x7F) << 19 | (op as u32 & 7) << 16,
            0x80 << 24 | (op as u32 >> 3 & 1) << 21 | (srsrc as u32 >> 2 & 0x1F) << 16 | (vdata as u32) << 8,
        ]
    }

    const fn sgpr(n: u8) -> u16 {
        n as u16
    }

    const fn vgpr(n: u8) -> u16 {
        256 + n as u16
    }

    /// MUBUF `op vdata, vaddr, s[srsrc:srsrc+3], 0 [idxen] offset:byte_off`
    /// (soffset the inline constant 0).
    const fn mubuf(op: u8, vdata: u8, vaddr: u8, srsrc: u8, idxen: bool, byte_off: u16) -> [u32; 2] {
        [
            0x38 << 26 | (op as u32 >> 7 & 1) << 25 | (op as u32 & 0x7F) << 18 | (idxen as u32) << 13 | (byte_off as u32 & 0xFFF),
            0x80 << 24 | ((srsrc as u32 >> 2) & 0x1F) << 16 | (vdata as u32) << 8 | vaddr as u32,
        ]
    }

    /// SMEM `s_load_dwordx4 s[dst:dst+3], s[base:base+1], s<soffset>`.
    const fn s_load_dwordx4_at(dst: u8, base: u8, soffset: u8) -> [u32; 2] {
        [0x3D << 26 | 0x02 << 18 | (dst as u32) << 6 | (base as u32 >> 1), (soffset as u32) << 25]
    }

    /// A one-thread console compute program: 4 dwords of root constants in
    /// `s0..s3` (copied to `v1..v4`), the descriptor of a raw buffer from a
    /// table (user data `s4`) in `s[8:11]`; runs `body`, then stores `v0` to
    /// byte 0 of the buffer. Translated, and validated where `dxil.dll` is.
    pub(in crate::emit) fn build_valu_cs(body: &[u32]) -> HostShader {
        build_cs(body, false)
    }

    /// [`build_valu_cs`], with `heap` the view heap's address in `s6` (a
    /// `ResourceHeap` parameter; the body sets `s7`), for descriptors the
    /// body picks from it.
    thread_local! {
        /// The stride the program's own buffer is declared with.
        static STRIDE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        /// The vector registers the program has.
        static VGPRS: std::cell::Cell<u32> = const { std::cell::Cell::new(8) };
        /// The program finds its group's number in x in `s12` and in y in `s13`.
        static GROUPS_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn build_cs(body: &[u32], heap: bool) -> HostShader {
        build_cs_full(body, heap, [1, 1, 1], false, false, 0, None, |_| {})
    }

    /// [`build_cs`] for `threads`, a wave64 program with `wave64`; `emitted`: through
    /// [`super::super::emit`] (its retries included, such as taking per-lane branches
    /// wave-wide), else lowered once.
    fn build_cs_with(body: &[u32], heap: bool, threads: [u32; 3], wave64: bool, emitted: bool) -> HostShader {
        build_cs_full(body, heap, threads, wave64, emitted, 0, None, |_| {})
    }

    fn build_cs_with_table_entry(
        body: &[u32],
        heap: bool,
        extra_uav: Option<u32>,
        check: impl FnOnce(&lower::Lowered),
    ) -> HostShader {
        build_cs_full(body, heap, [1, 1, 1], false, false, 0, extra_uav, check)
    }

    /// `lds`: the group's LDS in steps of 512 bytes.
    #[allow(clippy::too_many_arguments)]
    fn build_cs_full(
        body: &[u32],
        heap: bool,
        threads: [u32; 3],
        wave64: bool,
        emitted: bool,
        lds: u32,
        extra_uav: Option<u32>,
        check: impl FnOnce(&lower::Lowered),
    ) -> HostShader {
        let groups = GROUPS_READ.get();
        let mut words = if groups { vec![s_mov_b32(12, 5), s_mov_b32(13, 6)] } else { Vec::new() };
        words.push(s_mov_b32(5, 0x80));
        words.extend_from_slice(&s_load_dwordx4(8, 4));
        for i in 0..4u8 {
            words.push(vop1(0x001, i + 1, sgpr(i)));
        }
        words.extend_from_slice(body);
        words.extend_from_slice(&buffer_store_dword(0, 8, 0));
        words.push(S_ENDPGM);
        let mut native = NativeProgram {
            stage: HwStage::Cs,
            wave64,
            vgprs: VGPRS.get() as _,
            layout: vec![
                RootParam {
                    root: RootType::Constants,
                    table_offset_dwords: 0,
                    sgprs: 4,
                    base_register: 0,
                    user_data: 0,
                    slot: 0,
                },
                RootParam {
                    root: RootType::Table,
                    table_offset_dwords: 0,
                    sgprs: 1,
                    base_register: 0,
                    user_data: 4,
                    slot: 1,
                },
            ],
            used: vec![UsedResource {
                kind: ResourceType::Uav,
                root: RootType::Table,
                table_offset_dwords: 0,
                lower_bound: 0,
                stride: STRIDE.get() as _,
                dwords: 4,
                user_data: 4,
                slot: 1,
            }],
            io: StageIo::Cs(ComputeIo {
                rsrc2: 5 << 1 | lds << 15 | (u32::from(groups) * (3 << 7)), // 5 user SGPRs: s0..s4, then the group's x and y
                threads,
            }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        if let Some(table_offset_dwords) = extra_uav {
            native.used.push(UsedResource { table_offset_dwords, ..native.used[0] });
        }
        if heap {
            native.layout.push(RootParam {
                root: RootType::ResourceHeap,
                table_offset_dwords: 0,
                sgprs: 1,
                base_register: 0,
                user_data: 6,
                slot: 2,
            });
            native.io = StageIo::Cs(ComputeIo {
                rsrc2: 8 << 1 | lds << 15, // 8 user SGPRs: s0..s7
                threads,
            });
        }
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        if emitted {
            let c = crate::dxbc::Container { digest: [0; 16], version: (0, 0), size: 0, parts: Vec::new(), raw: &[] };
            let shader = super::super::emit(&c, &native, &p, &st, &io, &res).expect("emit");
            if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
                let mut copy = shader.dxil.clone();
                v.validate(&mut copy).expect("DXIL validation failed");
            }
            return shader;
        }
        let l = lower::lower(&lower::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &io,
            res: &res,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("lower");
        check(&l);
        let shader = HostShader {
            stage: HwStage::Cs,
            dxil: l.dxil,
            user_data: l.user_data,
            static_samplers: Vec::new(),
            samplers: l.samplers,
            root_cbvs: l.root_cbvs,
            root_srvs: l.root_srvs,
            root_uavs: l.root_uavs,
            root_indexed_views: res.root_indexed_views.clone(),
            half_views: l.half_views,
            half_accesses: l.half_accesses,
            lds_meetings: l.lds_meetings,
            constant_reads: l.constant_reads,
            slot_views: l.slot_views, rooted: l.rooted, tables: l.tables,
        };
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
        shader
    }

    /// Stores `v1` to the buffer, then reads it back into `v0` with the
    /// tbuffer load `op` in buffer format `format`.
    fn tbuffer_load_of_v1(op: u8, format: u8) -> HostShader {
        let mut body = buffer_store_dword(1, 8, 0).to_vec();
        body.extend(mtbuf(op, 0, 8, format));
        build_valu_cs(&body)
    }

    #[test]
    fn scalar_uint_table_uav_emits_integer_load_and_full_mask_store() {
        use super::super::by_hash::{Lowering, enter_lowering};

        let _lowering = enter_lowering(Lowering {
            uint_buffer: Some((4, 480)),
            ..Lowering::default()
        });
        for (dword, format, ty) in [(480, 0x105, "i32"), (484, 0x409, "f32")] {
            let mut body = vec![vop1(0x001, 5, 128)]; // element 0
            let mut descriptor = s_load_dwordx4(12, 4);
            descriptor[1] |= dword * 4;
            body.extend(descriptor);
            body.extend(mubuf(0x07, 1, 5, 12, true, 0));
            body.extend(mubuf(0x00, 0, 5, 12, true, 0));
            // Put the next descriptor inside the same declared UAV range; it is not the UINT view.
            build_cs_with_table_entry(&body, false, Some(480), |lowered| {
                assert_eq!(
                    lowered.typed_buffer_accesses,
                    [
                        (format!("dx.op.bufferStore.{ty}"), [0x100a, format], Some(15)),
                        (format!("dx.op.bufferLoad.{ty}"), [0x100a, format], None),
                    ],
                    "table dword {dword}"
                );
            });
        }
    }

    fn device(warp: bool) -> Result<Host, String> {
        if !warp && std::env::var("LEONIDA_NATIVE_TEST_CARD").as_deref() != Ok("1") {
            return Err("this PC's card is only for tests by hand (LEONIDA_NATIVE_TEST_CARD=1)".into());
        }
        let err = |e: windows::core::Error| e.message().to_string();
        // SAFETY: plain D3D12/DXGI calls with valid out pointers.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(err)?;
            let mut device: Option<ID3D12Device> = None;
            if warp {
                let adapter: IDXGIAdapter = factory.EnumWarpAdapter().map_err(err)?;
                D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).map_err(err)?;
            } else {
                D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).map_err(err)?;
                if let Some(made) = &device
                    && let Ok(adapter) = factory.EnumAdapterByLuid::<IDXGIAdapter1>(made.GetAdapterLuid())
                    && let Ok(desc) = adapter.GetDesc1()
                    && (desc.Flags & 2 != 0 || (desc.VendorId == 0x1414 && desc.DeviceId == 0x8c))
                {
                    return Err("the default device is the software adapter".to_owned());
                }
            }
            let device = device.ok_or("no device")?;
            let mut sm = D3D12_FEATURE_DATA_SHADER_MODEL { HighestShaderModel: D3D_SHADER_MODEL_6_6 };
            device
                .CheckFeatureSupport(D3D12_FEATURE_SHADER_MODEL, (&raw mut sm).cast(), size_of_val(&sm) as u32)
                .map_err(err)?;
            if sm.HighestShaderModel.0 < D3D_SHADER_MODEL_6_6.0 {
                return Err(format!("SM {:#x} only", sm.HighestShaderModel.0));
            }
            Ok(Host { device })
        }
    }

    fn buffer(device: &ID3D12Device, bytes: u64, heap: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let props = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: if heap == D3D12_HEAP_TYPE_DEFAULT {
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
            } else {
                D3D12_RESOURCE_FLAG_NONE
            },
            ..Default::default()
        };
        let mut r: Option<ID3D12Resource> = None;
        // SAFETY: valid descriptions and out pointer.
        unsafe { device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut r) }
            .expect("CreateCommittedResource");
        r.expect("a buffer")
    }

    fn transition(r: &ID3D12Resource, from: D3D12_RESOURCE_STATES, to: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
        D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    // SAFETY: a borrowed pointer the barrier never releases.
                    pResource: unsafe { std::mem::transmute_copy(r) },
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: from,
                    StateAfter: to,
                }),
            },
        }
    }

    /// What the view heap holds besides the raw view of the buffer at slot
    /// 0: at `slot`, a typed view of `format` of 4 elements, and the host's
    /// table of strides by slot ([`super::super::SLOT_STRIDES`]) its
    /// `stride` there. An unordered view of the buffer from byte 64 (for
    /// stores; the translation reads a view the program picks from the heap
    /// and does not write as a shader resource), or with `read` a shader
    /// resource view of other memory whose first two dwords are those.
    #[derive(Clone, Copy)]
    struct Typed {
        slot: u32,
        format: DXGI_FORMAT,
        stride: u32,
        read: Option<[u32; 2]>,
    }

    /// Runs `shader` once per case (the case in its root constants) on
    /// `host`; the dword it stores, per case. The table's list (t252), the
    /// shifts (t253) and every other root view the translation declares
    /// read zeros (the table's descriptor is the raw view at heap slot 0),
    /// but the table of strides, which holds `typed`'s.
    fn run(host: &Host, shader: &HostShader, cases: &[[u32; 4]], typed: Option<Typed>) -> Result<Vec<u32>, String> {
        let (root, pso) = host.compute_pipeline(shader)?;
        let device = &host.device;
        let n = cases.len() as u64;
        // SAFETY: D3D12 calls on live objects with valid descriptions; the
        // list's resources outlive its execution (waited for below).
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .map_err(|e| e.to_string())?;
            let alloc: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(|e| e.to_string())?;
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .map_err(|e| e.to_string())?;
            let target = buffer(device, 256, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            let zeros = buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
            let back = buffer(device, 4 * n.max(1), D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 16,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(|e| e.to_string())?;
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV {
                        FirstElement: 0,
                        NumElements: 64,
                        Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                        ..Default::default()
                    },
                },
            };
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let cpu = heap.GetCPUDescriptorHandleForHeapStart();
            device.CreateUnorderedAccessView(&target, None, Some(&uav), cpu);
            for k in 1..16 {
                let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + k * step };
                device.CreateUnorderedAccessView(&target, None, Some(&uav), at);
            }
            let strides = buffer(device, 1 << 16, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut p = std::ptr::null_mut();
            strides.Map(0, None, Some(&mut p)).map_err(|e| e.to_string())?;
            std::ptr::write_bytes(p.cast::<u8>(), 0, 1 << 16);
            let mut _source = None;
            if let Some(t) = typed {
                p.cast::<u32>().add(t.slot as usize).write(t.stride);
                let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + t.slot as usize * step };
                match t.read {
                    None => {
                        let view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                            Format: t.format,
                            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                                Buffer: D3D12_BUFFER_UAV { FirstElement: 8, NumElements: 4, ..Default::default() },
                            },
                        };
                        device.CreateUnorderedAccessView(&target, None, Some(&view), at);
                    }
                    Some(words) => {
                        let b = buffer(device, 256, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
                        let mut q = std::ptr::null_mut();
                        b.Map(0, None, Some(&mut q)).map_err(|e| e.to_string())?;
                        std::ptr::write_bytes(q.cast::<u8>(), 0, 256);
                        std::ptr::copy_nonoverlapping(words.as_ptr(), q.cast::<u32>(), 2);
                        b.Unmap(0, None);
                        let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
                            Format: t.format,
                            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                                Buffer: D3D12_BUFFER_SRV { FirstElement: 0, NumElements: 4, ..Default::default() },
                            },
                        };
                        device.CreateShaderResourceView(&b, Some(&view), at);
                        _source = Some(b);
                    }
                }
            }
            strides.Unmap(0, None);
            list.SetDescriptorHeaps(&[Some(heap.clone())]);
            list.SetComputeRootSignature(&root);
            list.SetPipelineState(&pso);
            // Root views after the user data, by slot then kind, as
            // `Host::root_signature_for` declares them.
            let mut views: Vec<(u8, u8)> = shader
                .root_cbvs
                .iter()
                .map(|&r| (r, 0))
                .chain(shader.root_srvs.iter().map(|&r| (r, 1)))
                .chain(shader.root_uavs.iter().map(|&r| (r, 2)))
                .collect();
            views.sort_unstable();
            views.dedup();
            let zero_va = zeros.GetGPUVirtualAddress();
            let mut scratch = Vec::new();
            for (k, &(slot, kind)) in views.iter().enumerate() {
                let param = 1 + k as u32;
                match kind {
                    0 => list.SetComputeRootConstantBufferView(param, zero_va),
                    1 if slot == super::super::SLOT_STRIDES => {
                        list.SetComputeRootShaderResourceView(param, strides.GetGPUVirtualAddress())
                    }
                    1 => list.SetComputeRootShaderResourceView(param, zero_va),
                    _ => {
                        let b = buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                        list.SetComputeRootUnorderedAccessView(param, b.GetGPUVirtualAddress());
                        scratch.push(b);
                    }
                }
            }
            let dwords = shader.user_data_dwords().max(1) as usize;
            for (i, case) in cases.iter().enumerate() {
                let mut ud = vec![0u32; dwords];
                for u in &shader.user_data {
                    ud[u.index as usize] = match (u.root, u.slot) {
                        (RootType::Constants, 0) => case[u.dword as usize],
                        (RootType::Table, 1) | (RootType::ResourceHeap, 2) => 0,
                        (RootType::Other(crate::emit::USER_ZERO), 0) => 0,
                        other => return Err(format!("unexpected user data {other:?}")),
                    };
                }
                list.SetComputeRoot32BitConstants(0, ud.len() as u32, ud.as_ptr().cast(), 0);
                list.Dispatch(1, 1, 1);
                list.ResourceBarrier(&[transition(
                    &target,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                list.CopyBufferRegion(&back, 4 * i as u64, &target, 0, 4);
                list.ResourceBarrier(&[transition(
                    &target,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                )]);
            }
            list.Close().map_err(|e| e.to_string())?;
            queue.ExecuteCommandLists(&[Some(list.cast().map_err(|e| e.to_string())?)]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(|e| e.to_string())?;
            queue.Signal(&fence, 1).map_err(|e| e.to_string())?;
            let start = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                if let Err(e) = device.GetDeviceRemovedReason() {
                    return Err(format!("device removed: {e}"));
                }
                if start.elapsed().as_secs() > 60 {
                    return Err("the dispatches did not complete".to_owned());
                }
                std::thread::yield_now();
            }
            let mut p = std::ptr::null_mut();
            back.Map(0, None, Some(&mut p)).map_err(|e| e.to_string())?;
            let out = std::slice::from_raw_parts(p.cast::<u32>(), cases.len()).to_vec();
            back.Unmap(0, None);
            Ok(out)
        }
    }

    /// One dispatch of `groups` on the software card: what it leaves in a buffer of `dwords` noughts.
    fn dispatched(shader: &HostShader, groups: [u32; 3], dwords: u32) -> Vec<u32> {
        let host = device(true).expect("WARP");
        let (root, pso) = host.compute_pipeline(shader).unwrap_or_else(|e| panic!("WARP: {e}"));
        let (device, bytes) = (&host.device, 4 * u64::from(dwords));
        // SAFETY: D3D12 calls on live objects with valid descriptions; the list's resources outlive its execution (waited for below).
        unsafe {
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).unwrap();
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
            // (Filled by hand, what it reads too: the software card now and then gives a buffer the memory of one that went, with what stood there.)
            let target = buffer(device, bytes, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COPY_DEST);
            let noughts = buffer(device, bytes.max(1 << 16), D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut p = std::ptr::null_mut();
            noughts.Map(0, None, Some(&mut p)).unwrap();
            std::ptr::write_bytes(p.cast::<u8>(), 0, bytes.max(1 << 16) as usize);
            noughts.Unmap(0, None);
            list.CopyBufferRegion(&target, 0, &noughts, 0, bytes);
            list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
            let back = buffer(device, bytes, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .unwrap();
            let raw = D3D12_BUFFER_UAV { FirstElement: 0, NumElements: dwords, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() };
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Buffer: raw },
            };
            device.CreateUnorderedAccessView(&target, None, Some(&uav), heap.GetCPUDescriptorHandleForHeapStart());
            list.SetDescriptorHeaps(&[Some(heap.clone())]);
            list.SetComputeRootSignature(&root);
            list.SetPipelineState(&pso);
            // (Root views after the user data, by slot then kind, as [`run`] binds them.)
            let kinds = [(&shader.root_cbvs, 0u8), (&shader.root_srvs, 1), (&shader.root_uavs, 2)];
            let mut views: Vec<(u8, u8)> = kinds.iter().flat_map(|(slots, kind)| slots.iter().map(|&slot| (slot, *kind))).collect();
            views.sort_unstable();
            views.dedup();
            for (param, &(_, kind)) in (1..).zip(&views) {
                match kind {
                    0 => list.SetComputeRootConstantBufferView(param, noughts.GetGPUVirtualAddress()),
                    1 => list.SetComputeRootShaderResourceView(param, noughts.GetGPUVirtualAddress()),
                    _ => panic!("a root view to write"),
                }
            }
            let words = vec![0u32; shader.user_data_dwords().max(1) as usize];
            assert!(shader.user_data.iter().all(|u| matches!(u.root, RootType::Constants | RootType::Table | RootType::Other(crate::emit::USER_ZERO))), "{:?}", shader.user_data);
            list.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
            list.Dispatch(groups[0], groups[1], groups[2]);
            list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyBufferRegion(&back, 0, &target, 0, bytes);
            // (And noughts are left behind, for whoever gets its memory next.)
            list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST)]);
            list.CopyBufferRegion(&target, 0, &noughts, 0, bytes);
            list.Close().expect("the list closes");
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            let began = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                assert!(began.elapsed().as_secs() < 60, "the dispatch did not complete");
                std::thread::yield_now();
            }
            device.GetDeviceRemovedReason().expect("the device is there");
            let mut p = std::ptr::null_mut();
            back.Map(0, None, Some(&mut p)).unwrap();
            let found = std::slice::from_raw_parts(p.cast::<u32>(), dwords as usize).to_vec();
            std::ptr::write_bytes(p.cast::<u8>(), 0, bytes as usize);
            back.Unmap(0, None);
            found
        }
    }

    /// The program whose dispatch is folded ([`super::super::folded_groups`]), by its number: nothing else turns the rule on here.
    const LEAVES: u64 = 0xe75a_b410_050a_e3e0;

    /// A program of one thread that adds 1 to the dword of its group's number in y, behind one dword of its own, translated as the one of this `hash`.
    fn counts_its_y(hash: u64) -> HostShader {
        counts(hash, false)
    }

    /// [`counts_its_y`]; `pairs`: to the dword of twice that number and its number in x (0 or 1).
    fn counts(hash: u64, pairs: bool) -> HostShader {
        let mut body = vec![vop1(0x001, 5, sgpr(13))]; // v5 = the group's number in y
        if pairs {
            body.extend([
                vop1(0x001, 7, sgpr(12)),                  // v7 = its number in x
                0x1A << 25 | 5 << 17 | 5 << 9 | (128 + 1), // v_lshlrev_b32 v5, 1, v5
                0x1C << 25 | 5 << 17 | 5 << 9 | (256 + 7), // v_or_b32 v5, v7, v5
            ]);
        }
        body.extend([
            0x1A << 25 | 6 << 17 | 5 << 9 | (128 + 2), // v_lshlrev_b32 v6, 2, v5
            vop1(0x001, 7, 128 + 1),                   // v7 = 1
        ]);
        let [low, high] = mubuf(0x32, 7, 6, 8, false, 4); // buffer_atomic_add v7, v6, s[8:11], 0 offset:4
        body.extend([low | 1 << 12, high]); // (offen)
        let was = GROUPS_READ.replace(true);
        let _program = super::super::by_hash::enter_hash(hash);
        let shader = build_valu_cs(&body);
        GROUPS_READ.set(was);
        shader
    }

    /// How often each number came up in a dispatch of so many groups, up to the last that could.
    fn numbers_in(shader: &HostShader, groups: [u32; 3]) -> Vec<u32> {
        let most = groups[2].saturating_sub(1) << 16 | groups[1];
        dispatched(shader, groups, most + 1)[1..].to_vec()
    }

    /// The renderer's own folds of 65,536, 65,537, 140,559 and 140,950 in y, two of them for more in x: each number once for each x, none twice and none of a
    /// group that is not there.
    #[test]
    fn each_group_of_a_folded_dispatch_has_a_number_of_its_own() {
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let shader = counts_its_y(LEAVES);
        for (groups, all) in [([1, 32_768, 2], 65_536), ([17, 32_768, 2], 65_536), ([1, 46_853, 3], 140_559), ([2, 46_983, 3], 140_949)] {
            let numbers = numbers_in(&shader, groups);
            let [x, y, z] = groups;
            for (number, &n) in numbers.iter().enumerate() {
                let there = number as u32 & 0xFFFF < y && number as u32 >> 16 < z;
                assert_eq!(n, if there { x } else { 0 }, "{groups:?}: number {number:#x}");
            }
            assert_eq!(numbers.iter().filter(|&&n| n != 0).count(), all, "{groups:?}");
        }
    }

    /// The number in x stays the card's while y is folded: each pair of the two comes up once. (The program takes its plants from x.)
    #[test]
    fn each_pair_of_x_and_a_folded_number_comes_up_once() {
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let [x, y, z] = [2, 46_983, 3];
        let dwords = 2 * ((z - 1) << 16 | y) + 1;
        let pairs = dispatched(&counts(LEAVES, true), [x, y, z], dwords);
        for (pair, &n) in pairs[1..].iter().enumerate() {
            let number = pair as u32 >> 1;
            let there = number & 0xFFFF < y && number >> 16 < z;
            assert_eq!(n, u32::from(there), "x {}, number {number:#x}", pair & 1);
        }
        assert_eq!(pairs[1..].iter().filter(|&&n| n == 1).count(), 2 * 140_949);
    }

    /// What the rule is for: as any other program the groups of every z have the numbers of the first.
    #[test]
    fn without_the_rule_a_folded_dispatch_has_each_number_of_the_first_z_again() {
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for hash in [0, LEAVES ^ 1] {
            let numbers = numbers_in(&counts_its_y(hash), [1, 46_853, 3]);
            let other = numbers.iter().enumerate().find(|&(number, &n)| n != if number < 46_853 { 3 } else { 0 });
            assert_eq!(other, None, "{hash:#x}");
        }
    }

    /// Up to 65,535 in y nothing is folded, and the program leaves the same behind with the rule as without, to the bit.
    #[test]
    fn what_is_not_folded_stays_to_the_bit() {
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let [before, now] = [LEAVES ^ 1, LEAVES].map(counts_its_y);
        assert!(before.dxil != now.dxil, "the rule does nothing");
        assert_eq!(format!("{:?}", before.user_data), format!("{:?}", now.user_data), "the renderer gives it the same words");
        for groups in [[1, 1, 1], [2, 52, 1], [17, 1000, 1], [1, 65_535, 1]] {
            let [before, now] = [&before, &now].map(|shader| numbers_in(shader, groups));
            let other = before.iter().zip(&now).enumerate().find(|(_, (before, now))| before != now);
            assert_eq!((other, before.len()), (None, now.len()), "{groups:?}");
        }
    }

    /// [`run`] on the hardware adapter and WARP (those there are), checking
    /// each result with `check(backend, case, result)`.
    pub(in crate::emit) fn run_cases(shader: &HostShader, cases: &[[u32; 4]], check: impl FnMut(&str, [u32; 4], u32)) {
        run_cases_with(shader, cases, None, check);
    }

    /// [`run_cases`] with a typed view in the heap ([`Typed`]).
    fn run_cases_with(
        shader: &HostShader,
        cases: &[[u32; 4]],
        typed: Option<Typed>,
        mut check: impl FnMut(&str, [u32; 4], u32),
    ) {
        let _one = super::super::host::GPU_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut ran = 0;
        for (label, warp) in [("hardware", false), ("warp", true)] {
            let host = match device(warp) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("no SM 6.6 {label} device ({e}); skipped");
                    continue;
                }
            };
            let got = run(&host, shader, cases, typed).unwrap_or_else(|e| panic!("{label}: {e}"));
            for (case, got) in cases.iter().zip(got) {
                check(label, *case, got);
            }
            ran += 1;
        }
        assert!(ran > 0, "no SM 6.6 device");
    }

    /// Codes of the normalized formats sampled below: every code of up to
    /// 10 bits; for 16 bits a stride, the RX 6700 XT's division misses
    /// (257, 261, ...) and the ends.
    fn normalized_codes(bits: u32) -> Vec<u32> {
        if bits <= 10 {
            return (0..1 << bits).collect();
        }
        let edges = [1, 2, 3, 255, 256, 257, 261, 265, 269, 511, 512, 1000, 0x7FFF, 0x8000, 0x8001, 0xFFFE, 0xFFFF];
        (0..=0xFFFF).step_by(257).chain(edges).collect()
    }

    /// A normalized format's ends load as exactly 1.0 and -1.0, the signed
    /// formats' two lowest codes both -1.0.
    #[test]
    fn normalized_buffer_formats_load_their_ends_exactly() {
        // tbuffer_load_format_x; (format, dword stored, value loaded).
        let cases: &[(u8, u32, f32)] = &[
            (1, 0xFF, 1.0),   // 8_UNORM
            (7, 0xFFFF, 1.0), // 16_UNORM
            (2, 0x7F, 1.0),   // 8_SNORM: the top, the one above the lowest, the lowest
            (2, 0x81, -1.0),
            (2, 0x80, -1.0),
            (8, 0x7FFF, 1.0), // 16_SNORM
            (8, 0x8001, -1.0),
            (8, 0x8000, -1.0),
        ];
        for &(format, stored, want) in cases {
            let shader = tbuffer_load_of_v1(0, format);
            run_cases(&shader, &[[stored, 0, 0, 0]], |backend, _, got| {
                assert_eq!(got, want.to_bits(), "{backend}: format {format} of {stored:#x} = {got:#010x}, want {want}");
            });
        }
    }

    /// Every normalized code loads as the float nearest its exact quotient,
    /// as the console's buffer unit converts it, not as the host divides:
    /// unsigned and signed, 8, 10 (the x channel of 2_10_10_10) and 16
    /// bits, the signed formats' two lowest codes -1.0.
    #[test]
    fn normalized_buffer_formats_load_correctly_rounded_quotients() {
        // (format, bits, signed): 8_UNORM, 16_UNORM, 8_SNORM, 16_SNORM,
        // 2_10_10_10_UNORM and _SNORM.
        for (format, bits, signed) in [(1u8, 8u32, false), (7, 16, false), (2, 8, true), (8, 16, true), (50, 10, false), (51, 10, true)] {
            let shader = tbuffer_load_of_v1(0, format);
            let cases: Vec<[u32; 4]> = normalized_codes(bits).iter().map(|&a| [a, 0, 0, 0]).collect();
            run_cases(&shader, &cases, |backend, [a, ..], got| {
                // The magnitude's nearest quotient, its sign; the ends 1.0
                // and -1.0 (and the lowest code -1.0 too).
                let (m, d, negative) = if signed {
                    let top = (1i32 << (bits - 1)) - 1;
                    let s = (((a << (32 - bits)) as i32) >> (32 - bits)).max(-top);
                    (s.unsigned_abs(), top as u32, s < 0)
                } else {
                    (a, (1u32 << bits) - 1, false)
                };
                let q = if m == d { 1.0f32.to_bits() } else { super::nearest(m, d) };
                let want = if negative { q | 0x8000_0000 } else { q };
                let sign = if signed { "signed" } else { "unsigned" };
                assert_eq!(got, want, "{backend}: {bits}-bit {sign} normalized {a:#x} loads as {got:#010x}, want {want:#010x}");
            });
        }
    }

    /// A title truncates `x * (2^n - 1)` back to the code it stored (a
    /// material index read from a vertex colour's alpha, as
    /// `v_mul_legacy_f32` by 255.0 then `v_cvt_u32_f32`): every code comes
    /// back as itself, which a quotient one ulp low breaks.
    #[test]
    fn normalized_codes_truncate_back_to_themselves() {
        for (format, bits) in [(1u8, 8u32), (7, 16)] {
            let scale = (((1u32 << bits) - 1) as f32).to_bits();
            let mut body = buffer_store_dword(1, 8, 0).to_vec();
            body.extend(mtbuf(0, 0, 8, format));
            // v_mul_legacy_f32 v0, literal, v0; v_cvt_u32_f32 v0, v0.
            body.extend([0x07 << 25 | 0xFF, scale]);
            body.push(vop1(0x07, 0, vgpr(0)));
            let shader = build_valu_cs(&body);
            let cases: Vec<[u32; 4]> = normalized_codes(bits).iter().map(|&a| [a, 0, 0, 0]).collect();
            run_cases(&shader, &cases, |backend, [a, ..], got| {
                assert_eq!(got, a, "{backend}: {bits}-bit code {a} comes back as {got}");
            });
        }
    }

    /// `LEONIDA_NATIVE_SHADER_DWORD_COMPARES`: every 64-bit compare, and the carry of `v_mad_u64_u32`, gives
    /// on the host what it gives here, with the form an AMD card has and without, where the
    /// two sides share a dword too.
    #[test]
    fn dword_compares_of_64_bit_integers_are_exact() {
        let edges = [0, 1, 2, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFE, 0xFFFF_FFFF];
        let mut cases = Vec::new();
        for a in edges {
            for b in edges {
                for c in edges {
                    cases.push([a, b, c, 5]);
                    cases.push([a, b, c, a]);
                }
            }
        }
        let wide = |lo: u32, hi: u32| u64::from(hi) << 32 | u64::from(lo);
        let vop3 = |op: u32, dst: u32, carry: u32, src: [u16; 3]| {
            [0x35 << 26 | op << 16 | carry << 8 | dst, u32::from(src[2]) << 18 | u32::from(src[1]) << 9 | u32::from(src[0])]
        };
        // v_cndmask_b32_e64 v0, 0, 1, s[20:21]'s low half: the compare's result as a number.
        let as_number = vop3(0x101, 0, 0, [128, 129, 20]);
        type Holds = fn(u64, u64) -> bool;
        let compares: [(u32, Holds); 12] = [
            (0xA1, |a, b| (a as i64) < b as i64),
            (0xA2, |a, b| a == b),
            (0xA3, |a, b| a as i64 <= b as i64),
            (0xA4, |a, b| a as i64 > b as i64),
            (0xA5, |a, b| a != b),
            (0xA6, |a, b| a as i64 >= b as i64),
            (0xE1, |a, b| a < b),
            (0xE2, |a, b| a == b),
            (0xE3, |a, b| a <= b),
            (0xE4, |a, b| a > b),
            (0xE5, |a, b| a != b),
            (0xE6, |a, b| a >= b),
        ];
        for amd in [false, true] {
            crate::emit::TEST_RADEON.set(amd.then_some(crate::emit::Radeon::Later));
            // v[1:2] against v[2:3]: v2 is the high dword of one and the low one of the other.
            let built = compares.map(|(op, holds)| {
                let mut body = vop3(op, 20, 0, [vgpr(1), vgpr(2), 0]).to_vec();
                body.extend(as_number);
                (op, holds, build_valu_cs(&body))
            });
            // v[6:7] = v1 * v2 + v[2:3], its carry in s20: the addend shares v2.
            let mut body = vop3(0x176, 6, 20, [vgpr(1), vgpr(2), vgpr(2)]).to_vec();
            body.extend(as_number);
            let carry = build_valu_cs(&body);
            crate::emit::TEST_RADEON.set(None);
            for (op, holds, shader) in &built {
                run_cases(shader, &cases, |label, [a, b, c, d], got| {
                    let want = u32::from(holds(wide(a, b), wide(b, c)));
                    assert_eq!(got, want, "{label}, AMD {amd}, op {op:#x}, {:#x?}", [a, b, c, d]);
                });
            }
            run_cases(&carry, &cases, |label, [a, b, c, d], got| {
                let want = (u64::from(a) * u64::from(b)).overflowing_add(wide(b, c)).1;
                assert_eq!(got, u32::from(want), "{label}, AMD {amd}, carry, {:#x?}", [a, b, c, d]);
            });
        }
    }

    /// d16 data through a typed view the program picks from the view heap,
    /// as the face network keeps its tensors (`R16G16B16A16_UINT`): stored
    /// (`buffer_store_format_d16_xyzw` at element 0 of the unordered view at
    /// slot 1, then the memory read back raw) and loaded
    /// (`buffer_load_format_d16_xyzw` of the view at slot 2), each channel's
    /// 16 bits through a view of an integer format, unsigned or signed, as
    /// they are; through a float view (`R16G16B16A16_FLOAT`) halves, as
    /// before.
    #[test]
    fn d16_data_of_integer_views_picked_from_the_heap_keeps_its_bits() {
        use super::super::{VIEW_INTEGER, VIEW_SIGNED};
        // s7 = 0, the heap address's high half; v_mov_b32 v5, 0: element 0;
        // s[12:15] the descriptor at byte s3 of the view heap.
        let program = |access: [u32; 2], out: [u32; 2]| {
            let mut body = vec![s_mov_b32(7, 0x80), vop1(0x001, 5, 128)];
            body.extend(s_load_dwordx4_at(12, 6, 3));
            body.extend(access);
            body.extend(out);
            build_cs(&body, true)
        };
        // buffer_store_format_d16_xyzw v[1:2], v5, s[12:15] idxen, then
        // buffer_load_dword v0, off, s[8:11] offset:64 / 68.
        let store = mubuf(0x87, 1, 5, 12, true, 0);
        let stores = [mubuf(0x0C, 0, 0, 8, false, 64), mubuf(0x0C, 0, 0, 8, false, 68)];
        // buffer_load_format_d16_xyzw v[6:7], v5, s[12:15] idxen, then
        // v_mov_b32 v0, v6 / v7 (and once more, for two words).
        let load = mubuf(0x83, 6, 5, 12, true, 0);
        let loads = [6, 7].map(|r| [vop1(0x001, 0, vgpr(r)), vop1(0x001, 0, vgpr(r))]);
        // (format, the table's dword, two dwords of data)
        let views = [
            (DXGI_FORMAT_R16G16B16A16_UINT, 8 | VIEW_INTEGER, [0xBEEF_1234u32, 0x8001_7FFF]),
            (DXGI_FORMAT_R16G16B16A16_SINT, 8 | VIEW_INTEGER | VIEW_SIGNED, [0xBEEF_1234, 0x8001_7FFF]),
            (DXGI_FORMAT_R16G16B16A16_FLOAT, 8, [0x4000_3C00, 0x3555_C200]),
        ];
        let mut wrong = Vec::new();
        for (format, stride, data) in views {
            for k in 0..2 {
                for (what, slot, access, out, read) in [
                    ("stored", 1u32, store, stores[k], None),
                    ("loaded", 2, load, loads[k], Some(data)),
                ] {
                    let typed = Typed { slot, format, stride, read };
                    let case = [data[0], data[1], 0, 32 * slot];
                    run_cases_with(&program(access, out), &[case], Some(typed), |backend, _, got| {
                        let want = data[k];
                        if got != want {
                            wrong.push(format!(
                                "{backend}: {format:?} ({stride:#x}), dword {k} {what}: {got:#010x}, want {want:#010x}"
                            ));
                        }
                    });
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// `s[dst..], s[base:base+3], s<soffset>`.
    const fn s_buffer_load_at(op: u32, dst: u8, base: u8, soffset: u8) -> [u32; 2] {
        [0x3D << 26 | (op & 0xFF) << 18 | (dst as u32) << 6 | (base as u32 >> 1), (soffset as u32) << 25]
    }

    /// A program that reads the constant view at entry 1 of a table: four dwords at an offset from s0, and one at a fixed one.
    fn reads_a_tables_constants() -> NativeProgram {
        let mut words = vec![s_mov_b32(5, 0x80)];
        // s[8:11] = UAV (table entry 0), s[12:15] = the constant view (table entry 1).
        words.extend_from_slice(&s_load_dwordx4(8, 4));
        let mut load = s_load_dwordx4(12, 4);
        load[1] |= 32;
        words.extend_from_slice(&load);
        // At an offset from s0, and at a fixed one.
        words.extend_from_slice(&s_buffer_load_at(0x0A, 16, 12, 0));
        let mut fixed = s_buffer_load_at(0x08, 20, 12, 125);
        fixed[1] |= 20;
        words.extend_from_slice(&fixed);
        for k in 0..5u8 {
            words.push(vop1(0x001, k, sgpr(16 + k)));
            words.extend_from_slice(&buffer_store_dword(k, 8, u16::from(k) * 4));
        }
        words.push(S_ENDPGM);
        let table = |kind, table_offset_dwords| UsedResource {
            kind,
            root: RootType::Table,
            table_offset_dwords,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: 4,
            slot: 1,
        };
        let param = |root, sgprs, user_data, slot| RootParam { root, table_offset_dwords: 0, sgprs, base_register: 0, user_data, slot };
        NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 8,
            layout: vec![param(RootType::Constants, 4, 0, 0), param(RootType::Table, 1, 4, 1)],
            used: vec![table(ResourceType::Uav, 0), table(ResourceType::Cbv, 8)],
            io: StageIo::Cs(ComputeIo { rsrc2: 5 << 1, threads: [1, 1, 1] }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        }
    }

    /// Where the host's zero is wanted, no row of a table's constant view that is a root constant buffer is one the driver knows when it compiles
    /// the program: neither a fixed one nor one at a computed address (`USER_ZERO`). Elsewhere nothing is added.
    #[test]
    fn the_rows_of_a_tables_rooted_constants_add_the_host_zero() {
        let native = reads_a_tables_constants();
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        let lowered = |zero: bool, rooted: bool, asked: bool| {
            lower::TEST_USER_ZERO.set(Some(zero));
            let parts = lower::Parts { native: &native, p: &p, st: &st, io: &io, res: &res, inputs: Vec::new(), outputs: Vec::new(), prims: Vec::new(), mesh_stride: 0 };
            let lowered = lower::with_unknown_rows(asked, || lower::with_rooted(rooted, || lower::lower(&parts))).expect("lower");
            lower::TEST_USER_ZERO.set(None);
            if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
                v.validate(&mut lowered.dxil.clone()).expect("DXIL validation failed");
            }
            lowered
        };
        let (with, without) = (lowered(true, true, true), lowered(false, true, true));
        // The four dwords at s0 each and the one at 20.
        assert_eq!((with.rooted_rows, without.rooted_rows), (vec![true; 5], vec![false; 5]));
        let zeros = |l: &[super::super::UserData]| l.iter().filter(|u| u.root == RootType::Other(super::super::USER_ZERO)).count();
        assert_eq!((zeros(&with.user_data), zeros(&without.user_data)), (1, 0));
        assert!(lowered(true, false, true).rooted_rows.is_empty());
        // Nobody asked: as without it.
        assert_eq!(lowered(true, true, false).rooted_rows, vec![false; 5]);
    }

    /// A mesh program on an NVIDIA host reads a table's constants at rows the driver does not know where asked, with the one zero its user data has,
    /// so it binds the same with and without; on another host nothing is added.
    #[test]
    fn a_mesh_programs_rooted_constants_add_the_host_zero_on_nvidia() {
        // s[12:15] = UAV (table entry 0), s[16:19] = the constant view (table entry 1); the table is user data 0, in s8.
        let mut words = vec![s_mov_b32(9, 0x80)];
        words.extend_from_slice(&s_load_dwordx4(12, 8));
        let mut load = s_load_dwordx4(16, 8);
        load[1] |= 32;
        words.extend_from_slice(&load);
        // Two dwords of row 1 and one of row 3 at fixed places, and one at an offset from s3.
        for (dst, at) in [(20, 16), (21, 24), (22, 52)] {
            let mut fixed = s_buffer_load_at(0x08, dst, 16, 125);
            fixed[1] |= at;
            words.extend_from_slice(&fixed);
        }
        words.extend_from_slice(&s_buffer_load_at(0x08, 23, 16, 3));
        for k in 0..4u8 {
            words.push(vop1(0x001, k, sgpr(20 + k)));
            words.extend_from_slice(&buffer_store_dword(k, 12, u16::from(k) * 4));
        }
        words.push(S_ENDPGM);
        let table = |kind, table_offset_dwords| UsedResource {
            kind,
            root: RootType::Table,
            table_offset_dwords,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: 0,
            slot: 0,
        };
        let native = NativeProgram {
            stage: HwStage::Ms,
            wave64: false,
            vgprs: 8,
            layout: vec![RootParam { root: RootType::Table, table_offset_dwords: 0, sgprs: 1, base_register: 0, user_data: 0, slot: 0 }],
            used: vec![table(ResourceType::Uav, 0), table(ResourceType::Cbv, 8)],
            io: StageIo::Ms(crate::native::MeshIo {
                outputs: Vec::new(),
                clip_cntl: 0,
                threads: 32,
                max_vertices: 3,
                max_primitives: 1,
                topology: 2,
                lds_bytes: 0,
            }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        let lowered = |nvidia: bool, asked: bool| {
            lower::TEST_HOST_NVIDIA.set(Some(nvidia));
            let parts = lower::Parts { native: &native, p: &p, st: &st, io: &io, res: &res, inputs: Vec::new(), outputs: Vec::new(), prims: Vec::new(), mesh_stride: 0 };
            let lowered = lower::with_unknown_rows(asked, || lower::with_rooted(true, || lower::lower(&parts))).expect("lower");
            lower::TEST_HOST_NVIDIA.set(None);
            if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
                v.validate(&mut lowered.dxil.clone()).expect("DXIL validation failed");
            }
            lowered
        };
        let (with, without) = (lowered(true, true), lowered(true, false));
        assert_eq!((with.rooted_rows, without.rooted_rows), (vec![true; 4], vec![false; 4]));
        assert_ne!(with.dxil, without.dxil);
        let binds = |l: &lower::Lowered| (format!("{:?}", l.user_data), l.root_cbvs.clone(), l.root_srvs.clone(), l.rooted.clone());
        let words = |l: &lower::Lowered| l.user_data.iter().filter(|u| u.root == RootType::Other(super::super::USER_ZERO)).count();
        assert_eq!(words(&lowered(true, true)), 1);
        assert_eq!(binds(&lowered(true, true)), binds(&lowered(true, false)));
        let (other, plain) = (lowered(false, true), lowered(false, false));
        assert_eq!((words(&other), other.rooted_rows), (0, vec![false; 4]));
        assert_eq!(other.dxil, plain.dxil);
    }

    /// A constant view read from a fixed place of a table: through a root constant buffer where
    /// asked (`HostShader::rooted`), else through the table's list; both validate.
    #[test]
    fn a_tables_constants_through_a_root_constant_buffer() {
        let native = reads_a_tables_constants();
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        let c = crate::dxbc::Container { digest: [0; 16], version: (0, 0), size: 0, parts: Vec::new(), raw: &[] };
        for rooted in [true, false] {
            let shader = lower::with_rooted(rooted, || super::super::emit(&c, &native, &p, &st, &io, &res)).expect("emit");
            assert_eq!(shader.rooted, if rooted { vec![(1, 1)] } else { Vec::new() });
            assert_eq!(shader.root_cbvs.contains(&super::super::ROOTED_CBV), rooted);
            assert!(shader.constant_reads.iter().any(|r| (r.0, r.1, r.2, r.3) == (1, 8, 24, 1)), "{:?}", shader.constant_reads);
            if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
                let mut copy = shader.dxil.clone();
                v.validate(&mut copy).expect("DXIL validation failed");
            }
        }
    }

    /// Two buffers at fixed places of a table: where asked, the table's list is a root constant
    /// buffer (`WHOLE_LIST`) and the program reads no slot from memory; both forms validate.
    #[test]
    fn a_tables_list_through_a_root_constant_buffer() {
        let mut words = vec![s_mov_b32(5, 0x80)];
        // s[8:11] = UAV (table entry 0), s[12:15] = a buffer (table entry 1).
        words.extend_from_slice(&s_load_dwordx4(8, 4));
        let mut load = s_load_dwordx4(12, 4);
        load[1] |= 32;
        words.extend_from_slice(&load);
        // At an offset from s0, and at a fixed one.
        words.extend_from_slice(&s_buffer_load_at(0x0A, 16, 12, 0));
        let mut fixed = s_buffer_load_at(0x08, 20, 12, 125);
        fixed[1] |= 20;
        words.extend_from_slice(&fixed);
        for k in 0..5u8 {
            words.push(vop1(0x001, k, sgpr(16 + k)));
            words.extend_from_slice(&buffer_store_dword(k, 8, u16::from(k) * 4));
        }
        words.push(S_ENDPGM);
        let table = |kind, table_offset_dwords| UsedResource {
            kind,
            root: RootType::Table,
            table_offset_dwords,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: 4,
            slot: 1,
        };
        let param = |root, sgprs, user_data, slot| RootParam { root, table_offset_dwords: 0, sgprs, base_register: 0, user_data, slot };
        let native = NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 8,
            layout: vec![param(RootType::Constants, 4, 0, 0), param(RootType::Table, 1, 4, 1)],
            used: vec![table(ResourceType::Uav, 0), table(ResourceType::Srv, 8)],
            io: StageIo::Cs(ComputeIo { rsrc2: 5 << 1, threads: [1, 1, 1] }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        let c = crate::dxbc::Container { digest: [0; 16], version: (0, 0), size: 0, parts: Vec::new(), raw: &[] };
        for rooted in [true, false] {
            let shader = lower::with_rooted(rooted, || super::super::emit(&c, &native, &p, &st, &io, &res)).expect("emit");
            assert_eq!(shader.rooted, if rooted { vec![(1, super::super::WHOLE_LIST)] } else { Vec::new() });
            assert_eq!(shader.root_cbvs.contains(&super::super::ROOTED_CBV), rooted);
            for slot in [super::super::SLOT_TABLES, super::super::SLOT_SHIFTS] {
                assert_eq!(shader.root_srvs.contains(&slot), !rooted);
            }
            if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
                let mut copy = shader.dxil.clone();
                v.validate(&mut copy).expect("DXIL validation failed");
            }
        }
        // With the tables' views in the root signature no slot comes from memory. A buffer read at an offset the code does not know is in a
        // descriptor table, which bounds it; one read at fixed places alone is bound by its address. Without that, nothing is bound so.
        let mut native = native;
        for raw in [false, true] {
            if raw {
                let first = s_buffer_load_at(0x0A, 16, 12, 0).map(u32::to_le_bytes).concat();
                let at = native.code.windows(8).position(|w| w == first).expect("the read at s0");
                native.code[at..at + 8].copy_from_slice(&s_buffer_load_at(0x0A, 16, 12, 125).map(u32::to_le_bytes).concat());
            }
            let (native, p) = (&native, &ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build"));
            let st = structure::structure(p).expect("structure");
            let res = resource::track(p, &native.layout, native.stage, Some(&st)).expect("resource::track");
            let io = io::raise(p, native).expect("io::raise");
            for tabled in [true, false] {
                let made = || super::super::emit(&c, native, p, &st, &io, &res);
                let shader = lower::with_rooted(tabled, || lower::with_tables(tabled, made)).expect("emit");
                assert_eq!(shader.tables.binds(), tabled);
                if tabled {
                    let by_address: Vec<_> = shader.tables.raw.iter().map(|r| (r.0, r.1, r.2)).collect();
                    let in_tables: Vec<_> = shader.tables.views.iter().map(|v| (v.1, v.2, v.3)).collect();
                    assert_eq!(by_address, if raw { vec![(super::super::TABLED_SRV, 1, 1)] } else { Vec::new() });
                    assert_eq!(in_tables, if raw { Vec::new() } else { vec![(1, 1, 11)] });
                    assert_eq!(shader.tables.unordered.iter().map(|u| (u.1, u.2)).collect::<Vec<_>>(), [(1, 0)]);
                    assert!(shader.slot_views.is_empty() && !shader.tables.packed);
                    assert!(!shader.root_srvs.contains(&super::super::SLOT_TABLES) && !shader.root_srvs.contains(&super::super::SLOT_SHIFTS));
                }
                if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
                    let mut copy = shader.dxil.clone();
                    v.validate(&mut copy).expect("DXIL validation failed");
                }
            }
        }
    }

    /// `LEONIDA_NATIVE_SMEM_VEC`: multi-dword `s_buffer_load_dwordx8` on an SRV emits 2 vectorized
    /// `rawBufferLoad`s instead of 8 scalar ones, and gives the exact same 8 dwords as the scalar
    /// path on both the hardware GPU and WARP across aligned, unaligned, boundary-straddling and
    /// out-of-bounds byte offsets.
    #[test]
    fn smem_vec_matches_scalar_raw_buffer_loads() {
        let mut words = vec![s_mov_b32(5, 0x80)];
        // s[8:11] = UAV (table entry 0), s[12:15] = SRV (table entry 1, offset 32 bytes).
        words.extend_from_slice(&s_load_dwordx4(8, 4));
        let mut load_srv = s_load_dwordx4(12, 4);
        load_srv[1] |= 32;
        words.extend_from_slice(&load_srv);
        // s[16:23] = s_buffer_load_dwordx8(s[12:15], s0)
        words.extend_from_slice(&s_buffer_load_at(0x0B, 16, 12, 0));
        for k in 0..8u8 {
            words.push(vop1(0x001, k, sgpr(16 + k)));
            words.extend_from_slice(&buffer_store_dword(k, 8, u16::from(k) * 4));
        }
        words.push(S_ENDPGM);

        let build = |vec_on: bool| -> (HostShader, Vec<String>) {
            let native = NativeProgram {
                stage: HwStage::Cs,
                wave64: false,
                vgprs: 8,
                layout: vec![
                    RootParam {
                        root: RootType::Constants,
                        table_offset_dwords: 0,
                        sgprs: 4,
                        base_register: 0,
                        user_data: 0,
                        slot: 0,
                    },
                    RootParam {
                        root: RootType::Table,
                        table_offset_dwords: 0,
                        sgprs: 1,
                        base_register: 0,
                        user_data: 4,
                        slot: 1,
                    },
                ],
                used: vec![
                    UsedResource {
                        kind: ResourceType::Uav,
                        root: RootType::Table,
                        table_offset_dwords: 0,
                        lower_bound: 0,
                        stride: 0,
                        dwords: 4,
                        user_data: 4,
                        slot: 1,
                    },
                    UsedResource {
                        kind: ResourceType::Srv,
                        root: RootType::Table,
                        table_offset_dwords: 8,
                        lower_bound: 0,
                        stride: 0,
                        dwords: 4,
                        user_data: 4,
                        slot: 1,
                    },
                ],
                io: StageIo::Cs(ComputeIo { rsrc2: 5 << 1, threads: [1, 1, 1] }),
                code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            };
            let prev = super::super::TEST_SMEM_VEC.replace(Some(vec_on));
            let res = super::super::shader::recording(|| {
                let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
                let st = structure::structure(&p).expect("structure");
                let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
                let io = io::raise(&p, &native).expect("io::raise");
                let c = crate::dxbc::Container { digest: [0; 16], version: (0, 0), size: 0, parts: Vec::new(), raw: &[] };
                let shader = super::super::emit(&c, &native, &p, &st, &io, &res).expect("emit");
                if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
                    let mut copy = shader.dxil.clone();
                    v.validate(&mut copy).expect("DXIL validation failed");
                }
                shader
            });
            super::super::TEST_SMEM_VEC.set(prev);
            res
        };

        let (shader_off, ops_off) = build(false);
        let (shader_on, ops_on) = build(true);
        let loads_off = ops_off.iter().filter(|o| o.as_str() == "rawBufferLoad.f32").count();
        let loads_on = ops_on.iter().filter(|o| o.as_str() == "rawBufferLoad.f32").count();
        assert_eq!(loads_off - loads_on, 6, "x8 load should drop 6 rawBufferLoad calls ({loads_off} -> {loads_on})");

        // 10 dwords (40 bytes) in SRV at heap slot 1; UAV at heap slot 0.
        let src_data: [u32; 10] = std::array::from_fn(|i| 0xA500_0001u32 + (i as u32) * 0x0101_0003);
        let offsets: &[u32] = &[0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 64, 0x7FFF_FFC0, 0xFFFF_FFE0];

        let run_one = |host: &Host, shader: &HostShader| -> Result<Vec<[u32; 8]>, String> {
            let (root, pso) = host.compute_pipeline(shader)?;
            let device = &host.device;
            let n = offsets.len() as u64;
            // SAFETY: D3D12 calls on live objects with valid descriptions; waited before readback.
            unsafe {
                let queue: ID3D12CommandQueue = device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                        Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                        ..Default::default()
                    })
                    .map_err(|e| e.to_string())?;
                let alloc: ID3D12CommandAllocator =
                    device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(|e| e.to_string())?;
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).map_err(|e| e.to_string())?;
                let target = buffer(device, 256, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                let src = buffer(device, 256, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
                let mut sp = std::ptr::null_mut();
                src.Map(0, None, Some(&mut sp)).map_err(|e| e.to_string())?;
                std::ptr::write_bytes(sp.cast::<u8>(), 0, 256);
                std::ptr::copy_nonoverlapping(src_data.as_ptr(), sp.cast::<u32>(), src_data.len());
                src.Unmap(0, None);
                // Table list (t252): entry 0 -> heap slot 0 (UAV), entry 1 -> heap slot 1 (SRV).
                let tables = buffer(device, 256, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
                let mut tp = std::ptr::null_mut();
                tables.Map(0, None, Some(&mut tp)).map_err(|e| e.to_string())?;
                std::ptr::write_bytes(tp.cast::<u8>(), 0, 256);
                tp.cast::<u32>().add(0).write(0);
                tp.cast::<u32>().add(1).write(1);
                tables.Unmap(0, None);
                let zeros = buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
                let back = buffer(device, 32 * n, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);

                let heap: ID3D12DescriptorHeap = device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                        NumDescriptors: 16,
                        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                        NodeMask: 0,
                    })
                    .map_err(|e| e.to_string())?;
                let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
                let cpu = heap.GetCPUDescriptorHandleForHeapStart();
                let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_UAV {
                            FirstElement: 0,
                            NumElements: 64,
                            Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                            ..Default::default()
                        },
                    },
                };
                device.CreateUnorderedAccessView(&target, None, Some(&uav), cpu);
                // Slot 1: raw SRV of exactly 10 dwords (40 bytes) so boundary straddling is tested.
                let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_SRV {
                            FirstElement: 0,
                            NumElements: src_data.len() as u32,
                            Flags: D3D12_BUFFER_SRV_FLAG_RAW,
                            ..Default::default()
                        },
                    },
                };
                let slot1 = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + step };
                device.CreateShaderResourceView(&src, Some(&srv), slot1);
                // Slot 2: raw SRV for t252 table list.
                let tbl_srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_SRV {
                            FirstElement: 0,
                            NumElements: 64,
                            Flags: D3D12_BUFFER_SRV_FLAG_RAW,
                            ..Default::default()
                        },
                    },
                };
                let slot2 = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + 2 * step };
                device.CreateShaderResourceView(&tables, Some(&tbl_srv), slot2);

                list.SetDescriptorHeaps(&[Some(heap.clone())]);
                list.SetComputeRootSignature(&root);
                list.SetPipelineState(&pso);
                let mut views: Vec<(u8, u8)> = shader
                    .root_cbvs
                    .iter()
                    .map(|&r| (r, 0))
                    .chain(shader.root_srvs.iter().map(|&r| (r, 1)))
                    .chain(shader.root_uavs.iter().map(|&r| (r, 2)))
                    .collect();
                views.sort_unstable();
                views.dedup();
                let zero_va = zeros.GetGPUVirtualAddress();
                let tbl_gpu = tables.GetGPUVirtualAddress();
                for (i, &(slot, kind)) in views.iter().enumerate() {
                    let p = 1 + i as u32;
                    if kind == 1 && slot == super::super::SLOT_TABLES {
                        list.SetComputeRootShaderResourceView(p, tbl_gpu);
                    } else if kind == 1 {
                        list.SetComputeRootShaderResourceView(p, zero_va);
                    } else if kind == 0 {
                        list.SetComputeRootConstantBufferView(p, zero_va);
                    } else {
                        list.SetComputeRootUnorderedAccessView(p, target.GetGPUVirtualAddress());
                    }
                }
                let dwords = shader.user_data_dwords().max(1) as usize;
                for (k, &off) in offsets.iter().enumerate() {
                    let mut ud = vec![0u32; dwords];
                    for u in &shader.user_data {
                        if u.root == RootType::Constants && u.dword == 0 {
                            ud[u.index as usize] = off;
                        }
                    }
                    list.SetComputeRoot32BitConstants(0, ud.len() as u32, ud.as_ptr().cast(), 0);
                    list.Dispatch(1, 1, 1);
                    let uav_b = D3D12_RESOURCE_BARRIER {
                        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                        Anonymous: D3D12_RESOURCE_BARRIER_0 {
                            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                                pResource: std::mem::ManuallyDrop::new(Some(target.clone())),
                            }),
                        },
                    };
                    list.ResourceBarrier(&[uav_b]);
                    list.ResourceBarrier(&[transition(
                        &target,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    )]);
                    list.CopyBufferRegion(&back, k as u64 * 32, &target, 0, 32);
                    list.ResourceBarrier(&[transition(
                        &target,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    )]);
                }
                list.Close().map_err(|e| e.to_string())?;
                queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(|e| e.to_string())?;
                queue.Signal(&fence, 1).map_err(|e| e.to_string())?;
                while fence.GetCompletedValue() < 1 {
                    std::thread::yield_now();
                }
                let mut rp = std::ptr::null_mut();
                back.Map(0, None, Some(&mut rp)).map_err(|e| e.to_string())?;
                let mut out = Vec::with_capacity(offsets.len());
                for k in 0..offsets.len() {
                    let mut row = [0u32; 8];
                    std::ptr::copy_nonoverlapping(rp.cast::<u32>().add(k * 8), row.as_mut_ptr(), 8);
                    out.push(row);
                }
                back.Unmap(0, None);
                Ok(out)
            }
        };

        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut ran = 0;
        for (name, warp) in [("hardware", false), ("WARP", true)] {
            let Ok(host) = device(warp) else { continue };
            let got_off = match run_one(&host, &shader_off) {
                Ok(v) => v,
                Err(_) if warp => continue, // WARP may reject pinned WaveSize=32
                Err(e) => panic!("{name} run OFF: {e}"),
            };
            let got_on = run_one(&host, &shader_on).expect("run ON");
            for (i, &off) in offsets.iter().enumerate() {
                let want: [u32; 8] = std::array::from_fn(|k| {
                    let byte = u64::from(off) + (k as u64) * 4;
                    let idx = (byte / 4) as usize;
                    if byte < 40 && idx < src_data.len() { src_data[idx] } else { 0 }
                });
                assert_eq!(got_on[i], got_off[i], "{name} offset {off:#x}: ON != OFF");
                assert_eq!(got_on[i], want, "{name} offset {off:#x}: ON != expected");
            }
            ran += 1;
        }
        assert!(ran > 0, "neither hardware nor WARP ran");
    }

    mod host_float_tests {
        use super::*;

        struct ResetFloatBits(Option<u32>, Option<bool>);
        impl Drop for ResetFloatBits {
            fn drop(&mut self) {
                crate::emit::lower::set_test_host_float_bits(self.0);
                crate::emit::TEST_FAST_FP.set(self.1);
            }
        }

        /// The host float bits alone: `LEONIDA_NATIVE_FAST_FP` (on by default) takes the place of
        /// each of these lowerings, so it is off here.
        fn with_float_bits<R>(bits: u32, f: impl FnOnce() -> R) -> R {
            let prev = crate::emit::lower::set_test_host_float_bits(Some(bits));
            let was_fast = crate::emit::TEST_FAST_FP.replace(Some(false));
            let _guard = ResetFloatBits(prev, was_fast);
            f()
        }

        const fn vop2(op: u32, vdst: u8, vsrc1: u8, src0: u16) -> u32 {
            (op << 25) | ((vdst as u32) << 17) | ((vsrc1 as u32) << 9) | (src0 as u32 & 0x1FF)
        }

        const fn v_mov_lit(vdst: u8, lit: u32) -> [u32; 2] {
            [vop1(0x01, vdst, 0xFF), lit]
        }

        const fn vop3_med3(vdst: u8, src0: u16, src1: u16, src2: u16) -> [u32; 2] {
            [
                (0x35 << 26) | (0x157 << 16) | (vdst as u32),
                ((src2 as u32) << 18) | ((src1 as u32) << 9) | (src0 as u32),
            ]
        }

        fn eval_shader(bits: u32, body: &[u32], cases: &[[u32; 4]]) -> Vec<(&'static str, Vec<u32>)> {
            let shader = with_float_bits(bits, || build_valu_cs(body));
            let mut by_backend: Vec<(&'static str, Vec<u32>)> = Vec::new();
            run_cases(&shader, cases, |label, _, got| {
                let static_label: &'static str = match label {
                    "hardware" => "hardware",
                    "warp" => "warp",
                    other => panic!("unexpected backend {other}"),
                };
                if let Some((_, vec)) = by_backend.iter_mut().find(|(l, _)| *l == static_label) {
                    vec.push(got);
                } else {
                    let mut vec = Vec::with_capacity(cases.len());
                    vec.push(got);
                    by_backend.push((static_label, vec));
                }
            });
            by_backend
        }

        const EDGE_F32: [u32; 13] = [
            0x0000_0000, // +0.0
            0x8000_0000, // -0.0
            0x3F80_0000, // 1.0
            0xBF80_0000, // -1.0
            0x3F00_0000, // 0.5
            0x4000_0000, // 2.0
            f32::MIN_POSITIVE.to_bits(),
            0x0000_0001, // +subnormal
            0x8000_0001, // -subnormal
            f32::INFINITY.to_bits(),
            f32::NEG_INFINITY.to_bits(),
            0x7FC0_0000, // +qNaN
            0xFFC0_0001, // -qNaN
        ];

        fn bits_match_nan_aware(got: u32, want: u32) -> bool {
            if f32::from_bits(got).is_nan() && f32::from_bits(want).is_nan() {
                true
            } else {
                got == want
            }
        }

        #[test]
        fn bitmask_isolates_each_fast_path_in_emitted_dxil() {
            // 1. FMax/FMin: only bit 0 changes emitted DXIL.
            let max_body = [vop2(0x10, 0, 2, vgpr(1))];
            let dxil_0 = with_float_bits(0, || build_valu_cs(&max_body).dxil);
            let dxil_1 = with_float_bits(1, || build_valu_cs(&max_body).dxil);
            let dxil_2 = with_float_bits(2, || build_valu_cs(&max_body).dxil);
            let dxil_4 = with_float_bits(4, || build_valu_cs(&max_body).dxil);
            assert_ne!(dxil_0, dxil_1, "bit 0 must affect v_max_f32 lowering");
            assert_eq!(dxil_0, dxil_2, "bit 1 must not affect v_max_f32 lowering");
            assert_eq!(dxil_0, dxil_4, "bit 2 must not affect v_max_f32 lowering");

            // 2. legacy_mul (dynamic): bit 1 only optimizes constant factors; two dynamic operands stay unchanged.
            let mul_body = [vop2(0x07, 0, 2, vgpr(1))];
            let m0 = with_float_bits(0, || build_valu_cs(&mul_body).dxil);
            let m1 = with_float_bits(1, || build_valu_cs(&mul_body).dxil);
            let m2 = with_float_bits(2, || build_valu_cs(&mul_body).dxil);
            let m4 = with_float_bits(4, || build_valu_cs(&mul_body).dxil);
            assert_eq!(m0, m1, "bit 0 must not affect v_mul_legacy_f32 lowering");
            assert_eq!(m0, m2, "bit 1 must leave dynamic v_mul_legacy_f32 unchanged");
            assert_eq!(m0, m4, "bit 2 must not affect v_mul_legacy_f32 lowering");

            // 3. legacy_mul with inline normal constant vs subnormal literal:
            // normal constant skips its own zero check; subnormal literal must NOT.
            let sub_const_body = [vop2(0x07, 0, 1, 0xFF), 0x0000_0001];
            let norm_const_body = [vop2(0x07, 0, 1, 244)]; // 2.0 inline float
            let sub_dxil = with_float_bits(2, || build_valu_cs(&sub_const_body).dxil);
            let norm_base = with_float_bits(0, || build_valu_cs(&norm_const_body).dxil);
            let norm_dxil = with_float_bits(2, || build_valu_cs(&norm_const_body).dxil);
            assert_ne!(sub_dxil, norm_dxil, "subnormal constant must not use normal-constant shortcut");
            assert!(norm_dxil.len() <= norm_base.len(), "bit 1 constant shortcut must not bloat DXIL");

            // 4. med3 with two non-NaN inline constants in all 3 permutations: only bit 2 changes emitted DXIL.
            for perm in [
                [vgpr(1), 128u16, 242u16], // (v, 0.0, 1.0)
                [128u16, vgpr(1), 242u16], // (0.0, v, 1.0)
                [128u16, 242u16, vgpr(1)], // (0.0, 1.0, v)
            ] {
                let med_body = vop3_med3(0, perm[0], perm[1], perm[2]);
                let d0 = with_float_bits(0, || build_valu_cs(&med_body).dxil);
                let d1 = with_float_bits(1, || build_valu_cs(&med_body).dxil);
                let d2 = with_float_bits(2, || build_valu_cs(&med_body).dxil);
                let d4 = with_float_bits(4, || build_valu_cs(&med_body).dxil);
                assert_eq!(d0, d1, "bit 0 must not affect med3 lowering");
                assert_eq!(d0, d2, "bit 1 must not affect med3 lowering");
                assert_ne!(d0, d4, "bit 2 must affect two-constant med3 lowering");
            }

            // 5. med3 with a NaN constant or 3 dynamic operands stays byte-identical under bit 2.
            let mut nan_med = v_mov_lit(2, 0x7FC0_0000).to_vec();
            nan_med.extend_from_slice(&v_mov_lit(3, 1.0f32.to_bits()));
            nan_med.extend_from_slice(&vop3_med3(0, vgpr(1), vgpr(2), vgpr(3)));
            assert_eq!(
                with_float_bits(0, || build_valu_cs(&nan_med).dxil),
                with_float_bits(4, || build_valu_cs(&nan_med).dxil),
                "NaN constant in med3 must fall back to baseline lowering"
            );
            let dyn_med = vop3_med3(0, vgpr(1), vgpr(2), vgpr(3));
            assert_eq!(
                with_float_bits(0, || build_valu_cs(&dyn_med).dxil),
                with_float_bits(4, || build_valu_cs(&dyn_med).dxil),
                "dynamic med3 must fall back to baseline lowering"
            );
        }

        #[test]
        fn fmax_fmin_bit0_matches_baseline_across_edge_cases() {
            let mut cases = Vec::new();
            for &a in &EDGE_F32 {
                for &b in &EDGE_F32 {
                    cases.push([a, b, 0, 0]);
                }
            }
            for (op, name) in [(0x10u32, "v_max_f32"), (0x0F, "v_min_f32")] {
                let body = [vop2(op, 0, 2, vgpr(1))];
                let base = eval_shader(0, &body, &cases);
                let fast = eval_shader(1, &body, &cases);
                for ((label_b, b_res), (label_f, f_res)) in base.iter().zip(fast.iter()) {
                    assert_eq!(label_b, label_f);
                    for (idx, (&[a, b, ..], (&g0, &g1))) in cases.iter().zip(b_res.iter().zip(f_res.iter())).enumerate() {
                        let both_zero = (a & 0x7FFF_FFFF) == 0 && (b & 0x7FFF_FFFF) == 0;
                        if both_zero && *label_f == "warp" {
                            // DXIL FMax/FMin leaves +0 vs -0 sign unspecified when both inputs are zero;
                            // verify both results are zero.
                            assert_eq!(g1 & 0x7FFF_FFFF, 0, "warp {name} case {idx} ({a:#010x}, {b:#010x}): got {g1:#010x}");
                        } else {
                            assert!(
                                bits_match_nan_aware(g1, g0),
                                "{label_f} {name} mismatch at ({a:#010x}, {b:#010x}): fast={g1:#010x}, base={g0:#010x}"
                            );
                        }
                    }
                }
            }
        }

        #[test]
        fn legacy_mul_bit1_matches_baseline_across_edge_cases_and_constants() {
            let mut pair_cases = Vec::new();
            for &a in &EDGE_F32 {
                for &b in &EDGE_F32 {
                    pair_cases.push([a, b, 0, 0]);
                }
            }
            let dyn_body = [vop2(0x07, 0, 2, vgpr(1))];
            let base = eval_shader(0, &dyn_body, &pair_cases);
            let fast = eval_shader(2, &dyn_body, &pair_cases);
            for ((label_b, b_res), (label_f, f_res)) in base.iter().zip(fast.iter()) {
                assert_eq!(label_b, label_f);
                for (&[a, b, ..], (&g0, &g1)) in pair_cases.iter().zip(b_res.iter().zip(f_res.iter())) {
                    assert!(
                        bits_match_nan_aware(g1, g0),
                        "{label_f} dynamic legacy_mul ({a:#010x}, {b:#010x}): fast={g1:#010x}, base={g0:#010x}"
                    );
                }
            }

            let single_cases: Vec<[u32; 4]> = EDGE_F32.iter().map(|&a| [a, 0, 0, 0]).collect();
            for (cname, cbits) in [
                ("normal +2.0", 2.0f32.to_bits()),
                ("normal -0.5", (-0.5f32).to_bits()),
                ("subnormal", 0x0000_0001),
                ("zero", 0.0f32.to_bits()),
                ("inf", f32::INFINITY.to_bits()),
                ("qNaN", 0x7FC0_0000),
            ] {
                let body = [vop2(0x07, 0, 1, 0xFF), cbits];
                let base_c = eval_shader(0, &body, &single_cases);
                let fast_c = eval_shader(2, &body, &single_cases);
                for ((_, b_res), (label_f, f_res)) in base_c.iter().zip(fast_c.iter()) {
                    for (&[a, ..], (&g0, &g1)) in single_cases.iter().zip(b_res.iter().zip(f_res.iter())) {
                        assert!(
                            bits_match_nan_aware(g1, g0),
                            "{label_f} const({cname}) legacy_mul ({a:#010x}): fast={g1:#010x}, base={g0:#010x}"
                        );
                    }
                }
            }
        }

        #[test]
        fn med3_bit2_matches_baseline_for_all_permutations_and_edge_cases() {
            let single_cases: Vec<[u32; 4]> = EDGE_F32.iter().map(|&a| [a, 0, 0, 0]).collect();
            let configs: [(&str, u32, u32, [u32; 2]); 5] = [
                ("perm0 (v, 0, 1)", 0.0f32.to_bits(), 1.0f32.to_bits(), vop3_med3(0, vgpr(1), 128, 242)),
                ("perm1 (0, v, 1)", 0.0f32.to_bits(), 1.0f32.to_bits(), vop3_med3(0, 128, vgpr(1), 242)),
                ("perm2 (0, 1, v)", 0.0f32.to_bits(), 1.0f32.to_bits(), vop3_med3(0, 128, 242, vgpr(1))),
                ("reversed (v, 1, -1)", 1.0f32.to_bits(), (-1.0f32).to_bits(), vop3_med3(0, vgpr(1), 242, 243)),
                ("signed zeros (v, -0, +0)", 0x8000_0000, 0x0000_0000, vop3_med3(0, vgpr(1), 240, 128)),
            ];
            for (label, c1, c2, body) in configs {
                // For the signed-zeros check use v_mov_lit(-0.0) + inline +0.0 (`128`);
                // for the first four inline-constant configs, emit `vop3_med3` directly.
                let body_vec: Vec<u32> = if c1 == 0x8000_0000 {
                    let mut v = v_mov_lit(2, 0x8000_0000).to_vec();
                    v.extend_from_slice(&vop3_med3(0, vgpr(1), vgpr(2), 128));
                    v
                } else {
                    body.to_vec()
                };
                let base = eval_shader(0, &body_vec, &single_cases);
                let fast = eval_shader(4, &body_vec, &single_cases);
                let lo_bits = if f32::from_bits(c1).total_cmp(&f32::from_bits(c2)).is_le() { c1 } else { c2 };
                for ((_, b_res), (backend, f_res)) in base.iter().zip(fast.iter()) {
                    for (&[a, ..], (&g0, &g1)) in single_cases.iter().zip(b_res.iter().zip(f_res.iter())) {
                        if f32::from_bits(a).is_nan() {
                            if (lo_bits & 0x7FFF_FFFF) == 0 && (c2 & 0x7FFF_FFFF) == 0 && *backend == "warp" {
                                assert_eq!(g1 & 0x7FFF_FFFF, 0, "warp med3 {label} NaN input {a:#010x}: got {g1:#010x}");
                            } else {
                                // For med3(NaN, lo, hi), clamp yields lo (the non-NaN minimum), matching RDNA2.
                                assert_eq!(
                                    g1, lo_bits,
                                    "{backend} med3 {label} NaN input {a:#010x}: expected lo={lo_bits:#010x}, got {g1:#010x}"
                                );
                            }
                        } else if (g0 & 0x7FFF_FFFF) == 0
                            && (g1 & 0x7FFF_FFFF) == 0
                            && (*backend == "warp" || ((c1 & 0x7FFF_FFFF) == 0 && (c2 & 0x7FFF_FFFF) == 0))
                        {
                            // WARP's DXIL FMax/FMin and raw hardware FMin(FMax)/FMax(FMin) on (-0.0, +0.0)
                            // may differ in zero sign.
                        } else {
                            assert_eq!(
                                g1, g0,
                                "{backend} med3 {label} input {a:#010x}: fast={g1:#010x}, base={g0:#010x}"
                            );
                        }
                    }
                }
            }
        }

        /// What the programs behind the traced reflections do with the light of the rays around a pixel, for two rays: each weighs `1 / (1 + light)`, the
        /// light times its weight is added up, and the sum divided by that of the weights. A ray of endless light weighs nothing, and on the console nought
        /// times anything is nought, so it is left out. The clean-up of NVIDIA's cards asks for nought at the light alone, not at the weight, and gives no
        /// number. In the programs of `whole_products` it is the console's answer; and where all light is finite, what it was before, to the bit.
        #[test]
        fn a_ray_of_endless_light_is_left_out_as_on_the_console() {
            use crate::emit::{TEST_FAST_FP, TEST_LEAN, by_hash, with_exact_floats};
            const RCP: u16 = 0x2A;
            let body = [
                vop2(0x03, 5, 1, 242), // v5 = 1.0 + v1
                vop1(RCP, 5, vgpr(5)),
                vop2(0x07, 6, 1, vgpr(5)), // v6 = legacy_mul(v5, v1)
                vop2(0x03, 7, 2, 242), // v7 = 1.0 + v2
                vop1(RCP, 7, vgpr(7)),
                vop2(0x07, 0, 2, vgpr(7)), // v0 = legacy_mul(v7, v2)
                vop2(0x03, 0, 0, vgpr(6)),
                vop2(0x03, 5, 5, vgpr(7)),
                vop1(RCP, 5, vgpr(5)),
                vop2(0x07, 0, 0, vgpr(5)), // v0 = legacy_mul(v5, v0)
            ];
            let times = |a: f32, b: f32| if a == 0.0 || b == 0.0 { 0.0 } else { a * b };
            let console = |x: f32, y: f32| {
                let (wx, wy) = (1.0 / (1.0 + x), 1.0 / (1.0 + y));
                times(times(y, wy) + times(x, wx), 1.0 / (wx + wy))
            };
            let light = [0.0, 0.001, 0.37, 1.0, 5.5, 812.0, 65_504.0];
            let sound = light.iter().flat_map(|&x| light.map(|y| [x, y]));
            let endless = light.iter().flat_map(|&x| [[x, f32::INFINITY], [f32::INFINITY, x]]).chain([[f32::INFINITY; 2]]);
            let pairs: Vec<[f32; 2]> = sound.chain(endless).collect();
            let cases: Vec<[u32; 4]> = pairs.iter().map(|[x, y]| [x.to_bits(), y.to_bits(), 0, 0]).collect();
            let made_of = |body: &[u32], program: u64, exact: bool| {
                let _program = by_hash::enter_hash(program);
                let was = (TEST_LEAN.replace(Some(true)), TEST_FAST_FP.replace(Some(true)));
                let shader = with_exact_floats(exact, || build_valu_cs(body));
                (TEST_LEAN.set(was.0), TEST_FAST_FP.set(was.1));
                let mut got = Vec::new();
                run_cases(&shader, &cases, |_, _, v| got.push(f32::from_bits(v)));
                got
            };
            let made = |program: u64, exact: bool| made_of(&body, program, exact);
            const BEHIND_THE_REFLECTIONS: u64 = 0x81c5_35cf_85fd_9fd5;
            let (was, is, exact) = (made(1, false), made(BEHIND_THE_REFLECTIONS, false), made(1, true));
            assert!(!was.is_empty() && was.len() == is.len() && was.len() == exact.len());
            for (i, ((&was, &is), &exact)) in was.iter().zip(&is).zip(&exact).enumerate() {
                let [x, y] = pairs[i % pairs.len()];
                let wanted = console(x, y);
                let near = |v: f32| (v - wanted).abs() <= wanted.abs() * 3.0e-7;
                assert!(near(is) && near(exact), "light {x} and {y}: {is}, with exact floats {exact}, on the console {wanted}");
                if x.is_finite() && y.is_finite() {
                    assert_eq!(is.to_bits(), was.to_bits(), "light {x} and {y}: {is}, and {was} before");
                } else {
                    assert!(was.is_nan(), "light {x} and {y}: {was} in a program of no list, so this test shows nothing");
                }
            }
            // A weight that is read, that of a neighbour which does not fit, say: nothing in the program tells that either factor can be endless.
            let body = [vop2(0x07, 0, 2, vgpr(1))]; // v0 = legacy_mul(v1, v2)
            let (was, is) = (made_of(&body, 1, false), made_of(&body, BEHIND_THE_REFLECTIONS, false));
            for (i, (&was, &is)) in was.iter().zip(&is).enumerate() {
                let [x, y] = pairs[i % pairs.len()];
                assert_eq!(is.to_bits(), times(x, y).to_bits(), "{x} times {y}");
                assert!(was.to_bits() == is.to_bits() || was.is_nan() && (x == 0.0 || y == 0.0), "{x} times {y}: {is}, and {was} before");
            }
            assert_eq!(was.iter().filter(|v| v.is_nan()).count() * pairs.len(), 2 * was.len(), "nought times endless light, both ways round");
            // A light that is worked out before it is weighed. (That it loses the `fast` flag is for `keep_products_whole`'s own test: this card need not use it.)
            let body = [
                vop2(0x03, 6, 3, vgpr(1)), // v6 = v1 + v3, which is nought
                vop2(0x03, 5, 6, 242),
                vop1(RCP, 5, vgpr(5)),
                vop2(0x07, 0, 6, vgpr(5)), // v0 = legacy_mul(1 / (1 + v6), v6)
            ];
            let (was, is) = (made_of(&body, 1, false), made_of(&body, BEHIND_THE_REFLECTIONS, false));
            for (i, (&was, &is)) in was.iter().zip(&is).enumerate() {
                let [x, _] = pairs[i % pairs.len()];
                let wanted = times(x, 1.0 / (1.0 + x));
                assert!((is - wanted).abs() <= wanted * 3.0e-7, "light {x}: {is}, on the console {wanted}");
                assert!(if x.is_finite() { was.to_bits() == is.to_bits() } else { was.is_nan() }, "light {x}: {is}, and {was} before");
            }
            // A length divided out: the clean-up holds what is under the root above nought, so that a light too small for its square gives a number, and
            // drops the rule. The first is well here too; the second would be wrong for one that is endless.
            let body = [vop2(0x08, 5, 1, vgpr(1)), vop1(0x2E, 5, vgpr(5)), vop2(0x07, 0, 5, vgpr(1))]; // v5 = v1 * v1, v_rsq_f32 v5, v0 = legacy_mul(v1, v5)
            let (was, is) = (made_of(&body, 1, false), made_of(&body, BEHIND_THE_REFLECTIONS, false));
            for (i, (&was, &is)) in was.iter().zip(&is).enumerate() {
                let [x, _] = pairs[i % pairs.len()];
                if x.is_infinite() {
                    assert!(is == 0.0 && was.is_nan(), "{x} by its length: {is}, and {was} before");
                } else {
                    assert!(is.to_bits() == was.to_bits() && (is - f32::from(x != 0.0)).abs() < 1e-3, "{x} by its length: {is}, and {was} before");
                }
            }
            let (small, mut got) = ([1.0e-20f32, 3.0e-23], Vec::new());
            let shader = {
                let _program = by_hash::enter_hash(BEHIND_THE_REFLECTIONS);
                let was = (TEST_LEAN.replace(Some(true)), TEST_FAST_FP.replace(Some(true)));
                let shader = build_valu_cs(&body);
                (TEST_LEAN.set(was.0), TEST_FAST_FP.set(was.1));
                shader
            };
            run_cases(&shader, &small.map(|x| [x.to_bits(), 0, 0, 0]), |_, _, v| got.push(f32::from_bits(v)));
            assert!(!got.is_empty() && got.iter().all(|v| v.is_finite()), "{small:?} by their length: {got:?}");
        }

        #[test]
        fn all_bitmask_combinations_match_baseline_on_combined_shader() {
            // Exercises v_max_f32, v_min_f32, v_mul_legacy_f32, and med3(x, -1.0, 1.0) together.
            let body = [
                vop2(0x10, 5, 2, vgpr(1)), // v5 = max(v1, v2)
                vop2(0x0F, 6, 2, vgpr(1)), // v6 = min(v1, v2)
                vop2(0x07, 7, 6, vgpr(5)), // v7 = legacy_mul(v5, v6)
                vop3_med3(0, vgpr(7), 243, 242)[0], // v0 = med3(v7, -1.0, 1.0)
                vop3_med3(0, vgpr(7), 243, 242)[1],
            ];

            let mut cases = Vec::new();
            for &a in &EDGE_F32 {
                for &b in &EDGE_F32 {
                    cases.push([a, b, 0, 0]);
                }
            }
            let base = eval_shader(0, &body, &cases);
            for mask in 1..=7u32 {
                let fast = eval_shader(mask, &body, &cases);
                for ((_, b_res), (backend, f_res)) in base.iter().zip(fast.iter()) {
                    for (&[a, b, ..], (&g0, &g1)) in cases.iter().zip(b_res.iter().zip(f_res.iter())) {
                        // When bit 2 is set and v7 is NaN, clamp produces -1.0 while baseline returns min = -1.0 too;
                        // if WARP leaves +/-0 sign unspecified under bit 0, check magnitude for all-zero pairs.
                        let both_zero = (a & 0x7FFF_FFFF) == 0 && (b & 0x7FFF_FFFF) == 0;
                        if both_zero && *backend == "warp" && (mask & 1 != 0) {
                            assert_eq!(g1 & 0x7FFF_FFFF, 0);
                        } else if f32::from_bits(g0).is_nan() && (mask & 4 != 0) {
                            assert_eq!(g1, (-1.0f32).to_bits());
                        } else {
                            assert!(
                                bits_match_nan_aware(g1, g0),
                                "{backend} combined mask={mask} ({a:#010x}, {b:#010x}): fast={g1:#010x}, base={g0:#010x}"
                            );
                        }
                    }
                }
            }
        }

        #[test]
        fn wave32_non_nvidia_keeps_host_float_disabled_while_nvidia_enables_it() {
            assert_eq!(crate::emit::lower::resolve_host_float_bits(0b111, false), 0);
            assert_eq!(crate::emit::lower::resolve_host_float_bits(0b111, true), 0b111);
            assert_eq!(crate::emit::lower::resolve_host_float_bits(0b101, true), 0b101);

            let max_body = [vop2(0x10, 0, 2, vgpr(1))];
            let prev_wave = crate::emit::lower::TEST_HOST_WAVE32.replace(Some(true));
            let base_w32 = with_float_bits(0, || build_valu_cs(&max_body).dxil);
            let non_nv_w32 = with_float_bits(
                crate::emit::lower::resolve_host_float_bits(0b111, false),
                || build_valu_cs(&max_body).dxil,
            );
            let nv_w32 = with_float_bits(
                crate::emit::lower::resolve_host_float_bits(0b111, true),
                || build_valu_cs(&max_body).dxil,
            );
            crate::emit::lower::TEST_HOST_WAVE32.set(prev_wave);

            assert_eq!(base_w32, non_nv_w32, "wave32 non-NVIDIA must match baseline DXIL");
            assert_ne!(base_w32, nv_w32, "wave32 NVIDIA with LEONIDA_NATIVE_HOST_FLOAT must emit optimized DXIL");
        }
    }

    const VCC_LO: u32 = 106;
    const EXEC_LO: u32 = 126;
    /// VOPC `v_cmp_eq_u32 vcc_lo, k, v0` (`k` an inline constant 0..=64; v0: the thread's id).
    const fn v_cmp_eq_v0(k: u32) -> u32 {
        0x7C00_0000 | 0xC2 << 17 | (128 + k)
    }
    /// SOP1 `s_and_saveexec_b32 s<sdst>, vcc_lo`.
    const fn s_and_saveexec_vcc(sdst: u32) -> u32 {
        0xBE80_0000 | sdst << 16 | 0x3C << 8 | VCC_LO
    }
    /// SOP2 `s_or_b32 exec_lo, exec_lo, s<s>`.
    const fn s_or_exec(s: u32) -> u32 {
        0x8000_0000 | 0x10 << 23 | EXEC_LO << 16 | s << 8 | EXEC_LO
    }
    /// SOPP `s_cbranch_execz` `skip` dwords ahead of the next instruction.
    const fn s_cbranch_execz(skip: u32) -> u32 {
        0xBF80_0000 | 8 << 16 | skip
    }

    /// SOPP `s_barrier`.
    const S_BARRIER: u32 = 0xBF8A_0000;
    /// SOP1 `s_and_saveexec_b64 s[sdst:sdst+1], vcc`.
    const fn s_and_saveexec_vcc64(sdst: u32) -> u32 {
        0xBE80_0000 | sdst << 16 | 0x24 << 8 | VCC_LO
    }
    /// SOP2 `s_or_b64 exec, exec, s[s:s+1]`.
    const fn s_or_exec64(s: u32) -> u32 {
        0x8000_0000 | 0x11 << 23 | EXEC_LO << 16 | s << 8 | EXEC_LO
    }

    /// The heap handles (`(sampler, nonuniform)`) that translating `body` (a wave64 program
    /// with `wave64`) in a group of `threads` as `emit` does makes, and how many branches it
    /// took wave-wide. `host_wave32`: on a host whose widest wave is 32 lanes.
    fn translated(body: &[u32], threads: u32, wave64: bool, host_wave32: bool) -> (Vec<(bool, bool)>, usize) {
        super::super::shader::HEAP_HANDLES.with(|h| h.borrow_mut().clear());
        super::super::WIDENED.set(0);
        let was = lower::TEST_HOST_WAVE32.replace(Some(host_wave32));
        build_cs_with(body, false, [threads, 1, 1], wave64, true);
        lower::TEST_HOST_WAVE32.set(was);
        let handles = super::super::shader::HEAP_HANDLES.with(|h| h.take());
        assert!(!handles.is_empty(), "no heap handle made");
        (handles, super::super::WIDENED.get())
    }

    /// [`translated`] for a wave32 program in a group of 32 threads.
    fn handles_of(body: &[u32]) -> (Vec<(bool, bool)>, usize) {
        translated(body, 32, false, false)
    }

    fn all_uniform(handles: &[(bool, bool)]) -> bool {
        handles.iter().all(|&(_, nonuniform)| !nonuniform)
    }

    fn all_non_uniform(handles: &[(bool, bool)]) -> bool {
        handles.iter().all(|&(_, nonuniform)| nonuniform)
    }

    /// A descriptor loaded again in a region that lanes skip on their own (`s_and_saveexec`
    /// of a per-lane compare, `s_cbranch_execz`), used after the join: a phi of two edges,
    /// the skip's and the region's.
    fn per_lane_skip() -> Vec<u32> {
        let mut body = vec![v_cmp_eq_v0(0), s_and_saveexec_vcc(20), s_cbranch_execz(2)];
        body.extend_from_slice(&s_load_dwordx4(8, 4));
        body.push(s_or_exec(20));
        body
    }

    /// [`per_lane_skip`] in wave64 form (`s_and_saveexec_b64`, `s_or_b64 exec`).
    fn per_lane_skip64() -> Vec<u32> {
        let mut body = vec![v_cmp_eq_v0(0), s_and_saveexec_vcc64(20), s_cbranch_execz(2)];
        body.extend_from_slice(&s_load_dwordx4(8, 4));
        body.push(s_or_exec64(20));
        body
    }

    /// DS `op`, `addr` its address, `data` what it writes, `vdst` what it reads.
    const fn ds(op: u32, addr: u32, data: u32, vdst: u32, byte_off: u32) -> [u32; 2] {
        [0x36 << 26 | op << 18 | byte_off, vdst << 24 | data << 8 | addr]
    }
    /// `ds_write_b32` / `ds_add_u32` of `v1` to the thread's own 128 bytes (at `v5`).
    const fn own_write(byte_off: u32) -> [u32; 2] {
        ds(0x0D, 5, 1, 0, byte_off)
    }
    const OWN_ADD: [u32; 2] = ds(0x00, 5, 1, 0, 0);
    /// `ds_read_b32` of the dword at `4 * v0` (`v6`) into `v7`: in thread 0's 128 bytes for the
    /// threads below 32, in thread 1's for the others.
    const READ_ANOTHERS: [u32; 2] = ds(0x36, 6, 0, 7, 0);
    /// `v_add_nc_u32 v4, v7, v4`: what was read is used.
    const USE_READ: u32 = 0x25 << 25 | 4 << 17 | 4 << 9 | (256 + 7);

    /// `inner` (no more than 60 dwords) in a region only thread 3 enters.
    fn only_thread_3(inner: &[u32]) -> Vec<u32> {
        let mut body = vec![v_cmp_eq_v0(3), s_and_saveexec_vcc64(20), s_cbranch_execz(inner.len() as u32)];
        body.extend_from_slice(inner);
        body.push(s_or_exec64(20));
        body
    }

    /// `inner` 64 times over, by a counter of the wave's (`s24`).
    fn sixty_four_times(inner: &[u32]) -> Vec<u32> {
        let mut body = vec![s_mov_b32(24, 128)];
        body.extend_from_slice(inner);
        body.push(0x8000_0000 | 0x02 << 23 | 24 << 16 | 129 << 8 | 24); // s_add_i32 s24, s24, 1
        body.push(0xBF00_0000 | 0x08 << 16 | (128 + 63) << 8 | 24); // s_cmp_gt_u32 s24, 63
        let back = -(inner.len() as i32 + 3);
        body.push(0xBF80_0000 | 0x04 << 16 | back as u32 & 0xFFFF); // s_cbranch_scc0
        body
    }

    /// [`build_valu_cs`] as for a card whose loops leave by their own end at the limit.
    fn leaving(body: &[u32]) -> HostShader {
        super::super::TEST_LESS_SCRATCH.set(true);
        let made = build_valu_cs(body);
        super::super::TEST_LESS_SCRATCH.set(false);
        made
    }

    /// [`run_cases`] on the processor alone (WARP): loops at their limit are not for the card somebody sits at.
    fn run_on_software(shader: &HostShader, cases: &[[u32; 4]], mut check: impl FnMut(&str, [u32; 4], u32)) {
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let host = device(true).expect("WARP");
        let got = run(&host, shader, cases, None).unwrap_or_else(|e| panic!("warp: {e}"));
        cases.iter().zip(got).for_each(|(case, got)| check("warp", *case, got));
    }

    /// `inner` over and over, by a counter of the wave's (`s<count>`), until as many rounds are done as `s<rounds>` says; with 0 there, not in
    /// this life. The round's end is a jump back on its own (`jumps`), as the title's compiler mostly has it, or a branch that goes back.
    fn rounds_of(inner: &[u32], count: u8, rounds: u8, jumps: bool) -> Vec<u32> {
        let (count, rounds) = (u32::from(count), u32::from(rounds));
        let mut body = vec![s_mov_b32(count as u8, 128)];
        body.extend_from_slice(inner);
        body.push(0x8000_0000 | 0x02 << 23 | count << 16 | 129 << 8 | count); // s_add_i32 s<count>, s<count>, 1
        body.push(0xBF00_0000 | 0x06 << 16 | rounds << 8 | count); // s_cmp_eq_u32 s<count>, s<rounds>
        let back = -(inner.len() as i32 + 3);
        if jumps {
            body.push(0xBF80_0000 | 0x05 << 16 | 1); // s_cbranch_scc1 behind the loop
            body.push(0xBF80_0000 | 0x02 << 16 | (back - 1) as u32 & 0xFFFF); // s_branch the round
        } else {
            body.push(0xBF80_0000 | 0x04 << 16 | back as u32 & 0xFFFF); // s_cbranch_scc0 the round
        }
        body
    }

    /// A loop with a limit is left through its own end when it gets there, not out of the middle of the program: what comes after it runs, here the
    /// store of the rounds done. The loops around it end with it, so that three without an end are not 4,096 times 4,096 times 4,096 rounds.
    #[test]
    fn a_loop_at_its_limit_leaves_by_its_end_and_so_do_those_around_it() {
        const LIMIT: u32 = 4096;
        for middle_jumps in [true, false] {
            let mut body = vec![vop1(0x001, 0, 128)]; // v_mov_b32 v0, 0
            let inner = rounds_of(&[vop2(V_ADD_NC_U32, 0, 129, 0)], 22, 2, true);
            body.extend(rounds_of(&rounds_of(&inner, 21, 1, middle_jumps), 20, 0, true));
            let shader = leaving(&body);
            let mut cases = vec![[3, 4, 5], [1, 1, 1], [7, 1, 300], [2, 3, 0], [0, 3, 5], [0, 0, 0]];
            // (A branch that goes back stops its own loop alone when that gets to the limit by itself, as ever.)
            if middle_jumps {
                cases.extend([[3, 0, 5], [0, 0, 2]]);
            }
            run_on_software(&shader, &cases.iter().map(|&[a, b, c]| [a, b, c, 0]).collect::<Vec<_>>(), |backend, [a, b, c, _], got| {
                // (The innermost loop without an end is the one that stops them all.)
                let want = match [a, b, c] {
                    [_, _, 0] => LIMIT,
                    [_, 0, c] => LIMIT * c,
                    [0, b, c] => LIMIT * b * c,
                    [a, b, c] => a * b * c,
                };
                assert_eq!(got, want, "{backend}: {a} times {b} times {c}, the middle one jumps back: {middle_jumps}");
            });
        }
    }

    /// Loops that stay below the limit give the same to the bit, left at the limit by their own end or, as before, out of the program: three
    /// inside each other, about a sum that depends on every round and on their order.
    #[test]
    fn loops_below_their_limit_give_what_they_gave() {
        for middle_jumps in [true, false] {
            // v1 = v1 * 0.5 + (the rounds so far, as a float), v0 = those rounds.
            let step = [vop2(V_ADD_NC_U32, 0, 129, 0), vop1(0x006, 2, 256), vop2(0x08, 1, 240, 1), vop2(0x03, 1, 257, 2)];
            let mut body = vec![vop1(0x001, 0, 128), vop1(0x001, 1, 128)];
            let inner = rounds_of(&step, 22, 2, true);
            body.extend(rounds_of(&rounds_of(&inner, 21, 1, middle_jumps), 20, 0, true));
            body.push(vop1(0x001, 0, 257)); // v_mov_b32 v0, v1
            let new = leaving(&body);
            let old = build_valu_cs(&body);
            assert_ne!(new.dxil, old.dxil, "the two forms are one");
            let counts = [1, 2, 3, 7, 16, 33];
            let mut cases: Vec<[u32; 4]> = counts.iter().flat_map(|&a| counts.iter().flat_map(move |&b| counts.map(|c| [a, b, c, 0]))).collect();
            cases.extend([[4095, 1, 1, 0], [1, 4095, 1, 0], [1, 1, 4095, 0], [2, 3, 4095, 0]]);
            let mut gave = Vec::new();
            run_on_software(&old, &cases, |backend, case, got| {
                let want = (1..=case[0] * case[1] * case[2]).fold(0f32, |sum, round| sum * 0.5 + round as f32);
                assert_eq!(got, want.to_bits(), "{backend}: {case:?} rounds as before");
                gave.push(got);
            });
            let mut gave = gave.into_iter();
            run_on_software(&new, &cases, |backend, case, got| {
                assert_eq!(Some(got), gave.next(), "{backend}: {case:?} rounds, the middle one jumps back: {middle_jumps}");
            });
            assert!(gave.next().is_none());
        }
    }

    /// SOP1 `op s<sdst>, ssrc`, VOPC `op src0, v<vsrc1>` and SOPP `op imm`.
    const fn sop1(op: u32, sdst: u32, ssrc: u32) -> u32 {
        0xBE80_0000 | sdst << 16 | op << 8 | ssrc
    }
    const fn vopc(op: u32, src0: u32, vsrc1: u32) -> u32 {
        0x7C00_0000 | op << 17 | vsrc1 << 9 | src0
    }
    const fn sopp(op: u32, imm: i32) -> u32 {
        0xBF80_0000 | op << 16 | imm as u32 & 0xFFFF
    }

    /// The program that balances what the tiles of the sun's ray traced shadows cost (`7b2c3c1db2298f44`), by its code.
    const TILE_BALANCE: (usize, u64) = (11648, 0xeb7c_72a6_9ce3_49c3);
    /// The two words of it that are others, by where they are: whether the range is one at all (`v_cmp_gt_u32 vcc, v28, v29`), and a zero into a register
    /// that has it already (`v_mov_b32 v42, v32`).
    const BALANCE_WORDS: [(usize, u32); 2] = [(0x114C, vopc(0xC4, 256 + 28, 29)), (0x116C, vop1(0x001, 42, 256 + 32))];

    /// The loop over the slices of a range, `s0` to `s1`, built here as that program has it: twelve registers from `v11` on, one a slice, and in each round
    /// the one of the round's number. `two`: what stands where [`BALANCE_WORDS`] are. In the registers is a bit of its own each. What comes out: the
    /// rounds in the upper half, and in the lower the sum of what they read.
    fn round_the_slices(two: [u32; 2]) -> Vec<u32> {
        const M0: u32 = 124;
        const S_MOV_B64: u32 = 0x04;
        const S_XOR_B64: u32 = 0x13;
        // (The round's number in one lane: s8 there, where the buffer's description is here.)
        const ONE: u32 = 16;
        let v = |n: u32| 256 + n;
        let mut body = vec![vop1(0x001, 28, sgpr(0)), vop1(0x001, 29, sgpr(1)), vop1(0x001, 0, 128), vop1(0x001, 32, 128)];
        (0..12u8).for_each(|n| body.extend([vop1(0x001, 11 + n, 255), 1 << n]));
        body.extend([two[0], two[1]]);
        // The register of the round's number, for the lanes of one number after the other.
        let of_one_number = [
            vop1(0x002, ONE as u8, 256 + 28),              // v_readfirstlane_b32 s16, v28
            0xD4C2_0000, v(28) << 9 | ONE,                 // v_cmp_eq_u32 s[0:1], s16, v28
            sop1(0x24, 0, 0),                              // s_and_saveexec_b64 s[0:1], s[0:1]
            sop1(0x03, M0, ONE),                           // s_mov_b32 m0, s16
            vop1(0x043, 56, 256 + 11),                     // v_movrels_b32 v56, v11
            sop2(S_XOR_B64, EXEC_LO, EXEC_LO, 0),          // s_xor_b64 exec, exec, s[0:1]
        ];
        let mut round = vec![sop1(S_MOV_B64, 2, EXEC_LO)]; // s_mov_b64 s[2:3], exec
        round.extend(of_one_number);
        round.extend([
            sopp(9, -(of_one_number.len() as i32 + 1)),    // s_cbranch_execnz the first of them
            sop1(S_MOV_B64, EXEC_LO, 2),                   // s_mov_b64 exec, s[2:3]
            vop2(V_ADD_NC_U32, 0, v(56), 0),
            vop2(V_ADD_NC_U32, 32, 129, 32),
            vop2(V_ADD_NC_U32, 28, 129, 28),
            sop1(S_MOV_B64, 0, EXEC_LO),                   // s_mov_b64 s[0:1], exec
            vopc(0xD4, v(28), 29),                         // v_cmpx_gt_u32 v28, v29
            sop2(0x15, 22, 22, EXEC_LO),                   // s_andn2_b64 s[22:23], s[22:23], exec
        ]);
        let length = round.len() as i32;
        body.extend([
            sop2(S_XOR_B64, VCC_LO, VCC_LO, 193),          // s_xor_b64 vcc, vcc, -1
            s_and_saveexec_vcc64(20),
            s_cbranch_execz(4 + length as u32),
            sop1(S_MOV_B64, 22, EXEC_LO),                  // s_mov_b64 s[22:23], exec
            sopp(2, 1),                                    // s_branch the round
            sop2(0x0F, EXEC_LO, 0, 22),                    // s_and_b64 exec, s[0:1], s[22:23]
        ]);
        body.extend(round);
        body.extend([
            sopp(5, -(length + 2)),                        // s_cbranch_scc1 the and
            s_or_exec64(20),
            vop2(0x1B, 0, 255, 0), 0xFFFF,                 // v_and_b32 v0, 0xffff, v0
            vop2(0x1A, 32, 128 + 16, 32),                  // v_lshlrev_b32 v32, 16, v32
            vop2(0x1C, 0, v(32), 0),                       // v_or_b32 v0, v32, v0
        ]);
        body
    }

    /// The range comes out of a texture, and may go past the twelve slices there are: then it ends with the twelfth, on a card whose loops leave by their
    /// own end at the limit and on one where a lane leaves the program. Inside the twelve every range gives what it gave with the title's words.
    /// (It does not know the program: that the two places are the right ones was read in its code, and held with the whole of it in the renderer's bench.)
    #[test]
    fn the_tile_balance_goes_round_its_twelve_slices_and_no_further() {
        let words = BALANCE_WORDS.map(|(at, title)| {
            let mut rules = super::super::by_hash::CODE.iter().filter(|r| (r.len, r.fnv) == TILE_BALANCE && r.every_host);
            rules.find(|r| (r.from, r.to, r.words.len()) == (at, at + 4, 1)).map_or(title, |r| r.words[0])
        });
        let mut inside: Vec<[u32; 4]> = (0..12).flat_map(|first| (0..12).map(move |last| [first, last, 0, 0])).collect();
        // (None of them, each behind another: a lane that stores nothing would leave what the one before it stored.)
        inside.extend([[12, 3, 0, 0], [0xFFFF, 0, 0, 0]]);
        let past = [[0, 12], [0, 11], [4, 13], [3, 3], [11, 40], [0, 0], [0, 4095], [1, 2], [0, 4096], [5, 6], [0, 0xFFFF], [7, 7], [12, 12], [9, 9], [20, 0xFFFF]];
        let past = past.map(|[first, last]| [first, last, 0, 0]);
        let want = |[first, last, ..]: [u32; 4]| (first..=last.min(11)).fold(0u32, |sum, n| sum + (1 << 16 | 1 << n));
        let mut wrong = Vec::new();
        for less_scratch in [true, false] {
            let made = |words| {
                super::super::TEST_LESS_SCRATCH.set(less_scratch);
                VGPRS.set(64);
                let made = build_cs_full(&round_the_slices(words), false, [1, 1, 1], true, false, 0, None, |_| {});
                VGPRS.set(8);
                super::super::TEST_LESS_SCRATCH.set(false);
                made
            };
            let (title, ours) = (made(BALANCE_WORDS.map(|(_, word)| word)), made(words));
            for (what, shader) in [("the title's words", &title), ("as the pack has it", &ours)] {
                run_on_software(shader, &inside, |backend, case, got| {
                    assert_eq!(got, want(case), "{backend}: slices {} to {}, {what}, leaves by its end: {less_scratch}", case[0], case[1]);
                });
            }
            run_on_software(&ours, &past, |_, case, got| {
                if got != want(case) {
                    let [is, wanted] = [got, want(case)].map(|n| format!("{} rounds and {:#x}", n >> 16, n & 0xFFFF));
                    wrong.push(format!("slices {} to {}: {is}, not {wanted} (leaves by its end: {less_scratch})", case[0], case[1]));
                }
            });
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// The LDS meetings (made, left out) of `body` in a group that is one console wave64, on a
    /// host of 32-lane waves; `own_part`: as a program of `by_hash::OWN_PART_LDS`.
    fn meetings(body: &[u32], own_part: bool) -> [u32; 2] {
        use super::super::by_hash::{Lowering, enter_lowering};

        let mut words = vec![
            0x1A << 25 | 5 << 17 | (128 + 7), // v_lshlrev_b32 v5, 7, v0
            0x1A << 25 | 6 << 17 | (128 + 2), // v_lshlrev_b32 v6, 2, v0
            vop1(0x001, 7, 128),            // v_mov_b32 v7, 0
        ];
        words.extend_from_slice(body);
        words.push(vop1(0x001, 0, vgpr(4)));
        let _lowering = enter_lowering(Lowering { own_part, ..Lowering::default() });
        let was = lower::TEST_HOST_WAVE32.replace(Some(true));
        // 64 threads of 128 bytes: 16 steps of 512
        let shader = build_cs_full(&words, false, [64, 1, 1], true, false, 16, None, |_| {});
        lower::TEST_HOST_WAVE32.set(was);
        shader.lds_meetings
    }

    /// The barriers of a program that writes, reads and counts at one place of its group's memory, in a group of `threads`.
    pub(in crate::emit) fn barriers_at_accesses(threads: u32) -> usize {
        let mut words = vec![vop1(0x001, 5, 128)]; // v_mov_b32 v5, 0
        words.extend(ds(0x0D, 5, 1, 0, 0));
        words.extend(ds(0x36, 5, 0, 7, 0));
        words.extend(OWN_ADD);
        words.push(vop1(0x001, 0, vgpr(7)));
        let was = lower::TEST_HOST_WAVE32.replace(Some(true));
        let (_, ops) = super::super::shader::recording(|| build_cs_full(&words, false, [threads, 1, 1], true, false, 1, None, |_| {}));
        lower::TEST_HOST_WAVE32.set(was);
        ops.iter().filter(|o| *o == "barrier").count()
    }

    /// Each thread stores to the program's buffer, has what stands `between`, and reads there: translated for a group of 64 (one console wave) on
    /// a host whose waves have 32 lanes.
    fn stores_and_reads(between: u32, threads: u32) -> HostShader {
        let mut body = buffer_store_dword(1, 8, 0).to_vec();
        body.push(between);
        body.extend(mubuf(0x0C, 0, 0, 8, false, 0)); // buffer_load_dword v0, s[8:11], 0
        let was = lower::TEST_HOST_WAVE32.replace(Some(true));
        let shader = build_cs_full(&body, false, [threads, 1, 1], true, false, 0, None, |_| {});
        lower::TEST_HOST_WAVE32.set(was);
        shader
    }

    /// `s_waitcnt_vscnt null, 0` (the wave's stores have landed) with no `s_barrier` beside it: where a group is one console wave, the console's
    /// compiler took the group's barrier out there. It is translated as that barrier.
    #[test]
    fn a_wait_for_stores_alone_is_the_groups_barrier_it_stood_beside() {
        const STORES_DONE: u32 = 0xBBFD_0000;
        const S_NOP: u32 = 0xBF80_0000;
        let (nothing, barrier) = (stores_and_reads(S_NOP, 64), stores_and_reads(S_BARRIER, 64));
        assert_ne!(barrier.dxil, nothing.dxil);
        assert_eq!(stores_and_reads(STORES_DONE, 64).dxil, barrier.dxil);
        lower::store_waits::TEST_DROPPED.set(true);
        let dropped = stores_and_reads(STORES_DONE, 64);
        lower::store_waits::TEST_DROPPED.set(false);
        assert_eq!(dropped.dxil, nothing.dxil, "as it was");
        // In a group of several waves the others may never come there: only the views are fenced.
        let several = stores_and_reads(STORES_DONE, 128);
        assert!(several.dxil != stores_and_reads(S_BARRIER, 128).dxil && several.dxil != stores_and_reads(S_NOP, 128).dxil);
    }

    /// `by_hash::HALVES_MEET`: in a listed program the halves of the wave meet ahead of the instruction at the listed offset, as a barrier there makes
    /// them.
    #[test]
    fn the_halves_of_a_wave_meet_where_a_program_is_listed_to() {
        use super::super::by_hash::{Lowering, enter_lowering, lowering_of};
        const S_NOP: u32 = 0xBF80_0000;
        // (Behind seven dwords of the start, the store and what stands between.)
        const BEHIND: &[usize] = &[4 * (7 + 2 + 1)];
        let listed = |halves_meet| {
            let _details = enter_lowering(Lowering { halves_meet, ..Lowering::default() });
            stores_and_reads(S_NOP, 64)
        };
        assert_eq!(listed(BEHIND).dxil, stores_and_reads(S_BARRIER, 64).dxil);
        assert_eq!(listed(&[]).dxil, stores_and_reads(S_NOP, 64).dxil);
        let was = lower::TEST_HOST_WAVE32.replace(Some(true));
        let culls = lowering_of(0x1c4b_3c05_47e3_e6fa).halves_meet;
        lower::TEST_HOST_WAVE32.set(Some(false));
        let whole = lowering_of(0x1c4b_3c05_47e3_e6fa).halves_meet;
        lower::TEST_HOST_WAVE32.set(was);
        assert_eq!((culls, whole), (&[0x51f8][..], &[][..]), "a host wave of 64 lanes is the console's");
    }

    /// Clears, a loop of atomics in a region not every lane enters, and a read of another
    /// thread's part behind it, as the program `by_hash::OWN_PART_LDS` names. By hand, the
    /// meetings asked for: before each of the two clears, before the loop's region and behind it,
    /// before the reading region and behind it. In general the first four stay, and the last
    /// two are left out (the halves met at the end of the loop's round, and then only read).
    /// With every write the thread's own, the one before the reading region alone is needed.
    #[test]
    fn writes_to_the_threads_own_part_of_lds_meet_once_before_anothers_is_read() {
        let mut body = own_write(0).to_vec();
        body.extend(own_write(4));
        body.extend(sixty_four_times(&only_thread_3(&OWN_ADD)));
        let mut read = READ_ANOTHERS.to_vec();
        read.push(USE_READ);
        body.extend(only_thread_3(&read));
        assert_eq!(meetings(&body, false), [4, 2]);
        assert_eq!(meetings(&body, true), [1, 5]);
    }

    /// Where a thread reads another's part before a write, the write keeps its meeting though it
    /// goes to the thread's own part: the other half may not have read yet. Only what holds for
    /// every program is left out.
    #[test]
    fn a_write_after_a_read_of_anothers_part_of_lds_keeps_its_meeting() {
        let mut turn = READ_ANOTHERS.to_vec();
        turn.push(USE_READ);
        turn.extend(own_write(0));
        // read (nothing written yet: left out), write, read, write
        let twice = [&turn[..], &turn[..]].concat();
        // read and write in a loop: the read has the round before's write before it
        let looped = sixty_four_times(&turn);
        // read (left out), write in a region (a meeting before it), read: with the thread's
        // own part the meeting behind the region is the read's
        let mut region = READ_ANOTHERS.to_vec();
        region.push(USE_READ);
        region.extend(only_thread_3(&OWN_ADD));
        region.extend(READ_ANOTHERS);
        region.push(USE_READ);
        for own_part in [false, true] {
            assert_eq!(meetings(&twice, own_part), [3, 1], "own part {own_part}");
            assert_eq!(meetings(&looped, own_part), [2, 0], "own part {own_part}");
            assert_eq!(meetings(&region, own_part), [2, 2], "own part {own_part}");
        }
    }

    /// A read of group memory for one thread alone, with no skip around it, so that every lane comes to it: where the caller asks for it, the lanes
    /// without work read at an address of their own no more, and only there.
    #[test]
    fn lanes_without_work_read_inside_the_groups_memory_where_asked() {
        let mut body = vec![0x1A << 25 | 5 << 17 | (128 + 7), 0x1A << 25 | 6 << 17 | (128 + 2), vop1(0x001, 7, 128)];
        body.extend(own_write(0));
        body.extend([v_cmp_eq_v0(3), s_and_saveexec_vcc64(20), READ_ANOTHERS[0], READ_ANOTHERS[1], USE_READ, s_or_exec64(20)]);
        body.extend(MASK_AS_A_NUMBER);
        let build = || {
            let was = lower::TEST_HOST_WAVE32.replace(Some(true));
            let shader = build_cs_full(&body, false, [64, 1, 1], true, false, 16, None, |_| {});
            lower::TEST_HOST_WAVE32.set(was);
            shader.dxil
        };
        let usual = build();
        assert!(lower::with_idle_lds_reads(false, &build) == usual);
        assert!(lower::with_idle_lds_reads(true, &build) != usual);
        assert!(build() == usual, "it stayed on");
    }

    /// The group barriers added for the exchanges of `body` in a group that is one console wave64, on a host of 32-lane waves; `turns`: with
    /// `lower::with_own_turns`. Behind `body` a mask is read as a number: without such a read the halves have nothing to say to each other, and no
    /// program is cut in two that way.
    fn exchanges(body: &[u32], turns: bool) -> u32 {
        let mut body = body.to_vec();
        body.extend(MASK_AS_A_NUMBER);
        let build = || build_cs_full(&body, false, [64, 1, 1], true, false, 0, None, |_| {});
        let was = lower::TEST_HOST_WAVE32.replace(Some(true));
        lower::TEST_MEETINGS.set(0);
        if turns { lower::with_own_turns(build) } else { build() };
        lower::TEST_HOST_WAVE32.set(was);
        lower::TEST_MEETINGS.get()
    }

    /// Both halves of a console wave go by one answer where they load for themselves what a branch asks and meet behind it: the lower half's, for
    /// one more exchange. Not where the branch asks what the root signature gives, which no one writes meanwhile, or where no meeting follows.
    #[test]
    fn a_branch_on_what_was_loaded_with_a_meeting_behind_it_is_the_lower_halfs() {
        let load = s_buffer_load_at(0x08, 22, 8, 125);
        let equal = |a: u32, b: u32| 0xBF00_0000 | 0x06 << 16 | b << 8 | a; // s_cmp_eq_u32
        let over = |inner: &[u32]| [&[0xBF80_0000 | 0x05 << 16 | inner.len() as u32][..], inner].concat(); // s_cbranch_scc1
        let asked = |on: bool, body: &[u32]| lower::with_agreed_branches(on, || exchanges(body, false));

        let loaded = [&load[..], &[equal(22, 128)], &over(&MASK_AS_A_NUMBER)].concat();
        let given = [&load[..], &[equal(0, 128)], &over(&MASK_AS_A_NUMBER)].concat();
        let alone = [&load[..], &[equal(22, 128)], &over(&[s_mov_b32(23, 129)])].concat();
        // as many rounds as the number says, with a meeting in each
        let mut rounds = [&load[..], &[s_mov_b32(26, 128)], &MASK_AS_A_NUMBER].concat();
        rounds.push(0x8000_0000 | 0x02 << 23 | 26 << 16 | 129 << 8 | 26); // s_add_i32 s26, s26, 1
        rounds.push(equal(26, 22));
        rounds.push(0xBF80_0000 | 0x04 << 16 | -(MASK_AS_A_NUMBER.len() as i32 + 3) as u32 & 0xFFFF); // s_cbranch_scc0

        // (Two barriers for an exchange. With the rule the program is made twice, the second time with one more.)
        for (what, body, one_more) in [("loaded", &loaded, true), ("given", &given, false), ("alone", &alone, false), ("rounds", &rounds, true)] {
            let usual = asked(false, body);
            assert!(usual > 0, "{what}: the halves do not meet");
            assert_eq!(asked(true, body), if one_more { usual + usual + 2 } else { usual }, "{what}, {usual} without the rule");
            assert_eq!(asked(false, body), usual, "{what}: it stayed on");
        }
    }

    /// A number without a set bit has its lowest at 0 where that was asked for, and every other number where it was.
    #[test]
    fn a_number_without_a_bit_has_its_lowest_at_0_where_asked() {
        let body = [0xBE80_0000 | 26 << 16 | 0x13 << 8, vop1(0x001, 0, sgpr(26))]; // s_ff1_i32_b32 s26, s0
        let build = |on: bool| lower::with_first_bits_of_nothing(on, || build_cs(&body, false));
        for (on, none) in [(false, u32::MAX), (true, 0), (false, u32::MAX)] {
            let shader = build(on);
            for (number, want) in [(0, none), (1, 0), (0x400, 10), (0x600, 9), (1 << 31, 31), (u32::MAX, 0)] {
                run_cases(&shader, &[[number, 0, 0, 0]], |backend, _, got| {
                    assert_eq!(got, want, "{backend}: of {number:#x}, asked for: {on}");
                });
            }
        }
    }

    /// Three times a point's number, reckoned with floats: at the place that is named every one comes out whole, up to a picture of 11 million
    /// points, and nothing else of the program changes.
    #[test]
    fn three_times_a_number_is_exact_where_named() {
        // v_cvt_f32_u32 v0, v1; v_mul_legacy_f32 v0, 3.0, v0; v_cvt_u32_f32 v0, v0
        let body = [vop1(0x06, 0, vgpr(1)), 0x07 << 25 | 0xFF, 3f32.to_bits(), vop1(0x07, 0, vgpr(0))];
        let build = |place| lower::with_exact_thirds(place, || build_valu_cs(&body));
        let first = 1 << 24;
        let points = [0, 1, 1000, first / 3 - 1, first / 3, first / 3 + 1, first / 3 + 2, first / 3 + 3, 3840 * 2160 - 2, 3840 * 2160 - 1, 11_184_809, 11_184_810];
        let cases = points.map(|n| [n, 0, 0, 0]);
        let named = (0..64).step_by(4).filter(|&at| {
            let mut right = true;
            run_cases(&build(Some(at)), &cases, |_, [n, ..], got| right &= got == 3 * n);
            right
        });
        assert_eq!(named.count(), 1, "one place of the program alone");
        run_cases(&build(None), &cases, |backend, [n, ..], got| {
            assert_eq!(got, (n as f32 * 3.0) as u32, "{backend}: {n} without the rule");
        });
    }

    /// The lanes whose `v4` is their `v5`, both words of the mask in one, in `v0`.
    const MASK_AS_A_NUMBER: [u32; 4] = [
        0x7C00_0000 | 0xC2 << 17 | 5 << 9 | (256 + 4), // v_cmp_eq_u32 vcc, v4, v5
        sop2(0x0F, 24, VCC_LO, EXEC_LO),               // s_and_b64 s[24:25], vcc, exec
        sop2(0x0E, 24, 24, 25),                        // s_and_b32 s24, s24, s25
        vop1(0x001, 0, sgpr(24)),                      // v_mov_b32 v0, s24
    ];

    /// A loop whose lanes take turns by the value in `v5` (the thread's id, its lowest bit alone): the first lane's is compared with `v<with>`,
    /// and the lanes that hold it add it to `v4` and leave. `at_once`: compared by an instruction that sets EXEC itself, as the game's compiler
    /// has it where nothing else decides who leaves.
    fn turns_by_v5(with: u32, at_once: bool) -> Vec<u32> {
        if at_once {
            return vec![
                vop2(0x1B, 5, 129, 0),                            // v_and_b32 v5, 1, v0
                vop1(0x001, 6, vgpr(0)),                          // v_mov_b32 v6, v0
                0xBE80_0000 | 26 << 16 | 0x04 << 8 | EXEC_LO,     // s_mov_b64 s[26:27], exec
                0xBE80_0000 | 28 << 16 | 0x04 << 8 | EXEC_LO,     // s_mov_b64 s[28:29], exec
                vop1(V_READFIRSTLANE_B32, 22, vgpr(5)),           // the loop: v_readfirstlane_b32 s22, v5
                0x7C00_0000 | 0xD2 << 17 | with << 9 | 22,        // v_cmpx_eq_u32 s22, v<with>
                vop2(V_ADD_NC_U32, 4, 22, 4),                     // v_add_nc_u32 v4, s22, v4
                0xBE80_0000 | 28 << 16 | 0x3A << 8 | 28,          // s_andn2_wrexec_b64 s[28:29], s[28:29]
                0xBF80_0000 | 9 << 16 | (-5i32 as u32 & 0xFFFF),  // s_cbranch_execnz the loop
                0xBE80_0000 | EXEC_LO << 16 | 0x04 << 8 | 26,     // s_mov_b64 exec, s[26:27]
                vop1(0x001, 0, vgpr(4)),                          // v_mov_b32 v0, v4
            ];
        }
        vec![
            vop2(0x1B, 5, 129, 0),                                    // v_and_b32 v5, 1, v0
            vop1(0x001, 6, vgpr(0)),                                  // v_mov_b32 v6, v0
            0xBE80_0000 | 26 << 16 | 0x04 << 8 | EXEC_LO,             // s_mov_b64 s[26:27], exec
            vop1(V_READFIRSTLANE_B32, 22, vgpr(5)),                   // the loop: v_readfirstlane_b32 s22, v5
            0x7C00_0000 | 0xC2 << 17 | with << 9 | 22,                // v_cmp_eq_u32 vcc, s22, v<with>
            s_and_saveexec_vcc64(20),                                 // s_and_saveexec_b64 s[20:21], vcc
            vop2(V_ADD_NC_U32, 4, 22, 4),                             // v_add_nc_u32 v4, s22, v4
            sop2(0x13, EXEC_LO, EXEC_LO, 20),                         // s_xor_b64 exec, exec, s[20:21]
            0xBF80_0000 | 9 << 16 | (-6i32 as u32 & 0xFFFF),          // s_cbranch_execnz the loop
            0xBE80_0000 | EXEC_LO << 16 | 0x04 << 8 | 26,             // s_mov_b64 exec, s[26:27]
            vop1(0x001, 0, vgpr(4)),                                  // v_mov_b32 v0, v4
        ]
    }

    /// Lanes leave such a loop one after the other, so no meeting of the group may stand in it: with two values in the group, those that left
    /// would wait at another barrier than those still in it. Each half takes the first lane of its own; the exchange stays where the comparison is
    /// not with the lane's own value, and without `with_own_turns` every program is as it was.
    #[test]
    fn lanes_that_take_turns_in_a_loop_ask_their_own_half() {
        for at_once in [false, true] {
            let body = |with| turns_by_v5(with, at_once);
            let without = body(5)[..3].iter().chain(&body(5)[9..]).copied().collect::<Vec<_>>();
            let straight = exchanges(&without, true);
            let loops = exchanges(&body(5), false);
            assert!(loops > straight, "{loops} with the loop, {straight} without it (at once: {at_once})");
            assert_eq!(exchanges(&body(5), true), straight, "at once: {at_once}");
            assert_eq!(exchanges(&body(6), true), exchanges(&body(6), false), "at once: {at_once}");
            assert!(exchanges(&body(6), true) > straight, "at once: {at_once}");
        }
    }

    /// 64 threads in the loop of [`turns_by_v5`], whose first 32 hold the values 0 and 1 and whose others 2 and 3, on the card where its waves can
    /// have 32 lanes: which lanes of the console's wave came out of it with their own value, both words of the mask in one. That mask is
    /// exchanged between the halves behind the loop.
    fn came_out_right(turns: bool, at_once: bool) -> Option<u32> {
        let mut body = turns_by_v5(5, at_once);
        body[0] = vop2(0x16, 5, 132, 0); // v_lshrrev_b32 v5, 4, v0
        body.pop();
        body.extend(MASK_AS_A_NUMBER);
        let build = || build_cs_full(&body, false, [64, 1, 1], true, false, 0, None, |_| {});
        let was = lower::TEST_HOST_WAVE32.replace(Some(true));
        let shader = if turns { lower::with_own_turns(build) } else { build() };
        lower::TEST_HOST_WAVE32.set(was);
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let host = device(false).map_err(|e| eprintln!("no SM 6.6 card ({e}); skipped")).ok()?;
        let mut lanes = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
        // SAFETY: a live device and the structure this feature fills.
        unsafe { host.device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS1, (&raw mut lanes).cast(), size_of_val(&lanes) as u32) }.expect("options");
        if !(lanes.WaveLaneCountMin..=lanes.WaveLaneCountMax).contains(&32) {
            eprintln!("no waves of 32 lanes; skipped");
            return None;
        }
        // (`v4` begins as the last of them.)
        Some(run(&host, &shader, &[[0; 4]], None).expect("a run")[0])
    }

    #[test]
    fn halves_that_go_round_a_different_number_of_times_agree_behind_the_loop() {
        for at_once in [false, true] {
            assert!(matches!(came_out_right(true, at_once), None | Some(u32::MAX)), "at once: {at_once}");
        }
    }

    /// What it was like, for whoever wants to see it: the group's waits in the loop are undefined then, so nothing is promised.
    #[test]
    #[ignore = "shows what a card makes of the undefined form"]
    fn halves_that_meet_in_such_a_loop_read_each_others_leftovers() {
        for at_once in [false, true] {
            eprintln!("lanes that came out right: {:#010x?} (at once: {at_once})", came_out_right(false, at_once));
        }
    }

    /// [`per_lane_skip`]: the descriptor phi joins the skip's edge and the region's. On the
    /// console the region's scalar load runs once for the wave; the lowering asks for the skip
    /// to be the wave's, the retry takes that one branch wave-wide, and the joined descriptor
    /// is the wave's one, a uniform handle.
    #[test]
    fn a_descriptor_joined_from_two_edges_after_a_per_lane_skip_takes_the_skip_wave_wide() {
        let (handles, widened) = handles_of(&per_lane_skip());
        assert_eq!(widened, 1, "{handles:?}");
        assert!(all_uniform(&handles), "{handles:?}");
    }

    /// Per-lane skips one inside the other, each loading the descriptor: both taken
    /// wave-wide, uniform.
    #[test]
    fn a_descriptor_joined_after_nested_per_lane_skips_takes_both_wave_wide() {
        let mut body = vec![v_cmp_eq_v0(0), s_and_saveexec_vcc(20), s_cbranch_execz(8)];
        body.extend_from_slice(&s_load_dwordx4(8, 4));
        body.extend([v_cmp_eq_v0(1), s_and_saveexec_vcc(21), s_cbranch_execz(2)]);
        body.extend_from_slice(&s_load_dwordx4(8, 4));
        body.extend([s_or_exec(21), s_or_exec(20)]);
        let (handles, widened) = handles_of(&body);
        assert_eq!(widened, 2, "{handles:?}");
        assert!(all_uniform(&handles), "{handles:?}");
    }

    /// A wave32 program on a wave32 host in a group of one wave: the console wave is the
    /// host's, the skip is taken wave-wide.
    #[test]
    fn a_wave32_join_on_a_wave32_host_takes_the_skip_wave_wide() {
        let (handles, widened) = translated(&per_lane_skip(), 32, false, true);
        assert_eq!(widened, 1, "{handles:?}");
        assert!(all_uniform(&handles), "{handles:?}");
    }

    /// A wave64 program on a host of 64-lane waves in a group of one wave: the console wave is
    /// the host's, the skip is taken wave-wide.
    #[test]
    fn a_wave64_join_on_a_wave64_host_takes_the_skip_wave_wide() {
        let (handles, widened) = translated(&per_lane_skip64(), 64, true, false);
        assert_eq!(widened, 1, "{handles:?}");
        assert!(all_uniform(&handles), "{handles:?}");
    }

    /// The same joins in groups of several console waves (four of 32 lanes, on either host;
    /// two of 64 on a wave64 host): each wave would take the skip on its own, so it is not
    /// taken wave-wide. Each lane keeps its own descriptor (non-uniform), nothing is asked of
    /// the retry, and the program is still translated.
    #[test]
    fn a_join_in_a_group_of_several_waves_falls_back_to_non_uniform() {
        for (body, threads, wave64, host_wave32) in [
            (per_lane_skip(), 128, false, true),
            (per_lane_skip(), 128, false, false),
            (per_lane_skip64(), 128, true, false),
        ] {
            let (handles, widened) = translated(&body, threads, wave64, host_wave32);
            let case = format!("{threads} threads, wave64 {wave64}, wave32 host {host_wave32}");
            assert_eq!(widened, 0, "{case}: {handles:?}");
            assert!(all_non_uniform(&handles), "{case}: {handles:?}");
        }
    }

    /// [`per_lane_skip`] with a group barrier (`s_barrier`) in the skipped region, in a group of
    /// four waves: taking the skip wave-wide would leave the barrier to the waves with a lane
    /// in the region, and the group would wait for the others forever. Not widened: each
    /// lane's own descriptor, non-uniform, and still a translation.
    #[test]
    fn a_join_after_a_skip_holding_a_group_barrier_in_several_waves_falls_back_to_non_uniform() {
        let mut body = vec![v_cmp_eq_v0(0), s_and_saveexec_vcc(20), s_cbranch_execz(3)];
        body.extend_from_slice(&s_load_dwordx4(8, 4));
        body.extend([S_BARRIER, s_or_exec(20)]);
        for host_wave32 in [true, false] {
            let (handles, widened) = translated(&body, 128, false, host_wave32);
            assert_eq!(widened, 0, "wave32 host {host_wave32}: {handles:?}");
            assert!(all_non_uniform(&handles), "wave32 host {host_wave32}: {handles:?}");
        }
    }

    /// A panic inside [`lower::with_split_joins`] (caught, as a compile worker does) leaves the
    /// setting it found: the next program on the thread is widened again, and inside an outer
    /// `with_split_joins` it stays per-lane.
    #[test]
    fn a_panic_inside_with_split_joins_restores_the_setting_before() {
        let caught = std::panic::catch_unwind(|| lower::with_split_joins(|| panic!("a lowering that panics")));
        assert!(caught.is_err());
        let (handles, widened) = handles_of(&per_lane_skip());
        assert_eq!(widened, 1, "{handles:?}");
        assert!(all_uniform(&handles), "{handles:?}");
        lower::with_split_joins(|| {
            let caught = std::panic::catch_unwind(|| lower::with_split_joins(|| panic!("a lowering that panics")));
            assert!(caught.is_err());
            let (handles, widened) = handles_of(&per_lane_skip());
            assert_eq!(widened, 0, "{handles:?}");
            assert!(all_non_uniform(&handles), "{handles:?}");
        });
    }

    /// A console mesh program of one wave of 32 lanes with a raw buffer view in its table (user
    /// data 0, so `s8` after the 8 system SGPRs: [`HwStage::user_sgpr`]): `s[12:15]` holds the
    /// view's descriptor, the lane's number is in `v0`, then `body` runs and every lane stores
    /// `v0` through `s[12:15]`. It exports nothing. Translated as `emit` does, and validated
    /// where `dxil.dll` is. The heap handles it made.
    fn mesh_handles_of(body: &[u32]) -> Vec<(bool, bool)> {
        let mut words = vec![s_mov_b32(9, 0x80)];
        words.extend_from_slice(&s_load_dwordx4(12, 8));
        // v_mbcnt_lo_u32_b32 v0, -1, 0
        words.extend([0xD765_0000, 193 | 128 << 9]);
        words.extend_from_slice(body);
        words.extend_from_slice(&buffer_store_dword(0, 12, 0));
        words.push(S_ENDPGM);
        let native = NativeProgram {
            stage: HwStage::Ms,
            wave64: false,
            vgprs: 8,
            layout: vec![RootParam {
                root: RootType::Table,
                table_offset_dwords: 0,
                sgprs: 1,
                base_register: 0,
                user_data: 0,
                slot: 0,
            }],
            used: vec![UsedResource {
                kind: ResourceType::Uav,
                root: RootType::Table,
                table_offset_dwords: 0,
                lower_bound: 0,
                stride: 0,
                dwords: 4,
                user_data: 0,
                slot: 0,
            }],
            io: StageIo::Ms(crate::native::MeshIo {
                outputs: Vec::new(),
                clip_cntl: 0,
                threads: 32,
                max_vertices: 3,
                max_primitives: 1,
                topology: 2,
                lds_bytes: 0,
            }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        let c = crate::dxbc::Container { digest: [0; 16], version: (0, 0), size: 0, parts: Vec::new(), raw: &[] };
        super::super::shader::HEAP_HANDLES.with(|h| h.borrow_mut().clear());
        super::super::WIDENED.set(0);
        let shader = super::super::emit(&c, &native, &p, &st, &io, &res).expect("emit");
        assert_eq!(shader.stage, HwStage::Ms);
        assert_eq!(super::super::WIDENED.get(), 0, "a mesh program is not widened");
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
        let handles = super::super::shader::HEAP_HANDLES.with(|h| h.take());
        assert!(!handles.is_empty(), "no heap handle made");
        handles
    }

    /// [`per_lane_skip`] in a mesh program (the descriptor `s[12:15]`, loaded again in the
    /// region from the table at `s[8:9]`): only compute programs take a skip wave-wide, so each
    /// lane keeps its own descriptor (non-uniform) and the mesh program still translates.
    #[test]
    fn a_descriptor_joined_after_a_per_lane_skip_in_a_mesh_program_is_non_uniform() {
        let mut body = vec![v_cmp_eq_v0(0), s_and_saveexec_vcc(20), s_cbranch_execz(2)];
        body.extend_from_slice(&s_load_dwordx4(12, 8));
        body.push(s_or_exec(20));
        let handles = mesh_handles_of(&body);
        assert!(all_non_uniform(&handles), "{handles:?}");
    }

    /// The control for [`a_descriptor_joined_after_a_per_lane_skip_in_a_mesh_program_is_non_uniform`]:
    /// the same mesh program without the skip makes a uniform handle.
    #[test]
    fn a_descriptor_loaded_once_in_a_mesh_program_is_uniform() {
        let handles = mesh_handles_of(&[]);
        assert!(all_uniform(&handles), "{handles:?}");
    }

    /// SOP2 `op sdst, ssrc0, ssrc1` (sources by operand code: 128 + n the integer n).
    const fn sop2(op: u32, sdst: u32, ssrc0: u32, ssrc1: u32) -> u32 {
        0x8000_0000 | op << 23 | sdst << 16 | ssrc1 << 8 | ssrc0
    }
    /// VOP2 `op vdst, src0, v<vsrc1>`.
    const fn vop2(op: u32, vdst: u32, src0: u32, vsrc1: u32) -> u32 {
        op << 25 | vdst << 17 | vsrc1 << 9 | src0
    }
    /// VOPC `v_cmp_gt_u32 vcc_lo, s<n>, v0`.
    const fn v_cmp_gt_v0(n: u32) -> u32 {
        0x7C00_0000 | 0xC4 << 17 | n
    }
    const S_ADD_U32: u32 = 0x00;
    const S_OR_B32: u32 = 0x10;
    const S_LSHL_B32: u32 = 0x1E;
    const V_ADD_NC_U32: u32 = 0x25;
    const V_READFIRSTLANE_B32: u16 = 0x002;
    /// `s_or_b32 m0, s20, s23; s_sendmsg GS_ALLOC_REQ`.
    const ALLOC_REQ: [u32; 2] = [sop2(S_OR_B32, 124, 20, 23), 0xBF90_0009];

    /// A console mesh program of 128 threads (four waves of 32), at most 128 vertices and 128
    /// primitives, that draws a strip over the target. User data: four root constants in
    /// `s8..s11`, a table of one buffer in `s12`. The thread's number is in `v0` and its wave's
    /// first in `s4`; `counts` then makes the vertex count in `s20` and the primitive count in
    /// `s21`, thread 0 sends them, thread n exports primitive n if it is below `s21` and vertex
    /// n if it is below `s20`.
    fn mesh_words(counts: &[u32]) -> Vec<u32> {
        let mut words = vec![s_mov_b32(13, 0x80)];
        // v_mbcnt_lo_u32_b32 v0, -1, 0
        words.extend([0xD765_0000, 193 | 128 << 9]);
        // s_bfe_u32 s4, s3, 0x40018 (the wave's index); s_lshl_b32 s4, s4, 5
        words.extend([sop2(0x27, 4, 3, 255), 0x0004_0018, sop2(S_LSHL_B32, 4, 4, 133)]);
        words.push(vop2(V_ADD_NC_U32, 0, 4, 0));
        words.extend_from_slice(counts);
        words.extend([v_cmp_eq_v0(0), s_and_saveexec_vcc(22), s_cbranch_execz(3)]);
        words.push(sop2(S_LSHL_B32, 23, 21, 140));
        words.extend(ALLOC_REQ);
        words.push(s_or_exec(22));
        // v6 = v0 | (v0 + 1) << 10 | (v0 + 2) << 20
        words.extend([vop2(V_ADD_NC_U32, 6, 129, 0), vop2(0x1A, 6, 138, 6), vop2(V_ADD_NC_U32, 7, 130, 0)]);
        words.extend([vop2(0x1A, 7, 148, 7), vop2(0x1C, 6, 256 + 6, 7), vop2(0x1C, 6, 256 + 6, 0)]);
        // the position: x = v0 / 64 - 1, y = 1 or -1 (v0 odd or even), z = 0, w = 1
        words.extend([vop1(0x006, 1, vgpr(0)), vop2(0x08, 1, 255, 1), 0x3C80_0000, vop2(0x03, 1, 243, 1)]);
        words.extend([vop2(0x1B, 2, 129, 0), vop1(0x006, 2, vgpr(2)), vop2(0x08, 2, 244, 2), vop2(0x03, 2, 243, 2)]);
        words.extend([vop1(0x001, 3, 128), vop1(0x001, 4, 242)]);
        // exp prim v6; exp pos0 v1, v2, v3, v4 done
        words.extend([v_cmp_gt_v0(21), s_and_saveexec_vcc(22), 0xF800_0141, 6, s_or_exec(22)]);
        words.extend([v_cmp_gt_v0(20), s_and_saveexec_vcc(22), 0xF800_08CF, 0x0403_0201, s_or_exec(22)]);
        words.push(S_ENDPGM);
        words
    }

    /// `words` as [`mesh_words`]' program, translated as `emit` does with `LEONIDA_NATIVE_MESH_EXACT`
    /// `on` or not, and validated where `dxil.dll` is: the shader, the `dx.op` calls it made,
    /// and what became of its counts (`exact`, or why it keeps the maxima).
    fn mesh_shader(words: &[u32], on: bool) -> (HostShader, Vec<String>, &'static str) {
        mesh_shader_of(words, on, Vec::new(), &position())
    }

    /// An output signature of one element, the position (float4 in row 0).
    fn position() -> Vec<u8> {
        let mut position: Vec<u8> = [1u32, 8, 0, 40, 0, 1, 3, 0, 0xF, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
        position.extend_from_slice(b"SV_Position\0");
        position
    }

    /// [`mesh_shader`] of a program with these parameter exports and this output signature (`OSG1`).
    fn mesh_shader_of(words: &[u32], on: bool, outputs: Vec<VsOutput>, signature: &[u8]) -> (HostShader, Vec<String>, &'static str) {
        let native = NativeProgram {
            stage: HwStage::Ms,
            wave64: false,
            vgprs: 8,
            layout: vec![
                RootParam { root: RootType::Constants, table_offset_dwords: 0, sgprs: 4, base_register: 0, user_data: 0, slot: 0 },
                RootParam { root: RootType::Table, table_offset_dwords: 0, sgprs: 1, base_register: 0, user_data: 4, slot: 1 },
            ],
            used: vec![UsedResource {
                kind: ResourceType::Srv,
                root: RootType::Table,
                table_offset_dwords: 0,
                lower_bound: 0,
                stride: 0,
                dwords: 4,
                user_data: 4,
                slot: 1,
            }],
            io: StageIo::Ms(crate::native::MeshIo {
                outputs,
                clip_cntl: 0,
                threads: 128,
                max_vertices: 128,
                max_primitives: 128,
                topology: 2,
                lds_bytes: 4,
            }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let c = crate::dxbc::Container {
            digest: [0; 16],
            version: (0, 0),
            size: 0,
            parts: vec![crate::dxbc::Part { fourcc: crate::dxbc::FourCC::OSG1, offset: 0, data: signature }],
            raw: &[],
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        super::super::meshexact::OUTCOME.set("off");
        let was = super::super::TEST_MESH_EXACT.replace(Some(on));
        let (shader, ops) =
            super::super::shader::recording(|| super::super::emit(&c, &native, &p, &st, &io, &res).expect("emit"));
        super::super::TEST_MESH_EXACT.set(was);
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
        (shader, ops, super::super::meshexact::OUTCOME.get())
    }

    /// Counts straight from user data.
    fn counts_of_user_data() -> Vec<u32> {
        vec![s_mov_b32(20, 8), s_mov_b32(21, 9)]
    }

    /// Counts loaded by the group's number (`v5` through a first-lane read), as a meshlet's
    /// header is: scalar loads from the table's buffer.
    fn counts_of_the_groups_record() -> Vec<u32> {
        let mut c = vec![vop1(V_READFIRSTLANE_B32, 6, vgpr(5)), sop2(S_LSHL_B32, 7, 6, 130)];
        c.extend_from_slice(&s_load_dwordx4(16, 12));
        c.extend_from_slice(&s_buffer_load_at(0x08, 20, 16, 6));
        c.extend_from_slice(&s_buffer_load_at(0x08, 21, 16, 7));
        c
    }

    /// The vertex count of one of two user-data dwords, by a branch on a third.
    fn counts_joined(test: u32) -> Vec<u32> {
        vec![
            s_mov_b32(20, 8),
            s_mov_b32(21, 9),
            // s_cmp_eq_u32 s<test>, 0; s_cbranch_scc1 over the move
            0xBF00_0000 | 0x06 << 16 | 128 << 8 | test,
            0xBF80_0000 | 5 << 16 | 1,
            s_mov_b32(20, 10),
        ]
    }

    /// Counts every thread of the group makes alike are the ones the host is given: one call,
    /// before any output is written.
    #[test]
    fn a_mesh_program_sends_its_own_counts_where_the_group_has_them_alike() {
        let through_vgprs = vec![
            vop1(0x001, 1, sgpr(8)),
            vop2(V_ADD_NC_U32, 1, 129, 1),
            vop1(V_READFIRSTLANE_B32, 20, vgpr(1)),
            s_mov_b32(21, 9),
        ];
        // v_cmp_eq_u32 vcc, 0, v2 of a user-data dword; v_cndmask_b32 v1, s9, v1, vcc
        let selected = vec![
            vop1(0x001, 1, sgpr(8)),
            vop1(0x001, 2, sgpr(10)),
            0x7C00_0000 | 0xC2 << 17 | 2 << 9 | 128,
            vop2(0x01, 1, 9, 1),
            vop1(V_READFIRSTLANE_B32, 20, vgpr(1)),
            s_mov_b32(21, 9),
        ];
        for (name, counts) in [
            ("user data", counts_of_user_data()),
            ("the group's record", counts_of_the_groups_record()),
            ("a join by user data", counts_joined(11)),
            ("a first-lane read of a uniform VGPR", through_vgprs),
            ("a select by a uniform compare", selected),
        ] {
            let words = mesh_words(&counts);
            let (exact, ops, outcome) = mesh_shader(&words, true);
            assert_eq!(outcome, "exact", "{name}");
            assert_eq!(ops.iter().filter(|o| *o == "setMeshOutputCounts").count(), 1, "{name}: {ops:?}");
            let call = ops.iter().position(|o| o == "setMeshOutputCounts");
            let write = ops.iter().position(|o| o == "emitIndices" || o.starts_with("storeVertexOutput"));
            assert!(call < write, "{name}: {ops:?}");
            assert_ne!(exact.dxil, mesh_shader(&words, false).0.dxil, "{name}");
        }
    }

    /// Counts that may differ between two threads or waves of the group, or that are not made
    /// where every lane goes before any export: the translation of the switch off, byte for byte.
    #[test]
    fn a_mesh_program_whose_counts_are_not_the_groups_keeps_the_maxima() {
        let primitives = s_mov_b32(21, 9);
        let not_alike = "counts not the group's";
        // a VGPR some lanes write anew: v_cmp_eq_u32 vcc, 0, v0 and EXEC around the write
        let mut part_written = vec![vop1(0x001, 1, sgpr(8)), v_cmp_eq_v0(0), s_and_saveexec_vcc(22)];
        part_written.extend([vop1(0x001, 1, sgpr(10)), s_or_exec(22), vop1(V_READFIRSTLANE_B32, 20, vgpr(1)), primitives]);
        // v_mov_b32 v1, 0; ds_read_b32 v2, v1
        let shared = vec![vop1(0x001, 1, 128), 0x36 << 26 | 0x36 << 18, 2 << 24 | 1, vop1(V_READFIRSTLANE_B32, 20, vgpr(2)), primitives];
        // v_cndmask_b32 v1, 3, v1, vcc by v_cmp_eq_u32 vcc, 0, v0
        let selected = vec![v_cmp_eq_v0(0), vop1(0x001, 1, 128), vop2(0x01, 1, 131, 1), vop1(V_READFIRSTLANE_B32, 20, vgpr(1)), primitives];
        let mut twice = counts_of_user_data();
        twice.extend([sop2(S_LSHL_B32, 23, 21, 140), ALLOC_REQ[0], ALLOC_REQ[1]]);
        let mut exported = counts_of_user_data();
        exported.extend([vop1(0x001, 6, 128), 0xF800_0141, 6]);
        for (name, counts, why) in [
            ("the wave's index", vec![sop2(S_ADD_U32, 20, 8, 4), primitives], not_alike),
            ("the first lane's thread number", vec![vop1(V_READFIRSTLANE_B32, 20, vgpr(0)), primitives], not_alike),
            ("a join by the wave's index", counts_joined(4), not_alike),
            ("a VGPR written in some lanes", part_written, not_alike),
            ("group-shared memory", shared, not_alike),
            ("a select by a lane mask", selected, not_alike),
            ("two requests", twice, "requests"),
            ("an export before the request", exported, "export not behind"),
        ] {
            let words = mesh_words(&counts);
            let (on, _, outcome) = mesh_shader(&words, true);
            assert_eq!(outcome, why, "{name}");
            let (off, _, outcome) = mesh_shader(&words, false);
            assert_eq!(outcome, "off", "{name}");
            assert!(on.dxil == off.dxil, "{name}: not the translation of the switch off");
        }
    }

    /// An output of four 16-bit floats, two to a dword as the console packs them. Metal's converter (a Mac, behind D3DMetal) makes one write of
    /// an element's channels, where the first of them is stored: a half widened between two of those stores is used there before it is made, and
    /// with enough values at once Apple's compiler dies of it. So on a Mac all four are widened first; on any other host each is where it was,
    /// just before its own store.
    #[test]
    fn a_mac_gets_every_value_of_an_export_before_its_first_store() {
        // After the position of `mesh_words`, for the same vertices: exp param0 v1, v2.
        let mut words = mesh_words(&counts_of_user_data());
        assert_eq!(words.pop(), Some(S_ENDPGM));
        words.extend([v_cmp_gt_v0(20), s_and_saveexec_vcc(22), 0xF800_0203, 0x0000_0201, s_or_exec(22), S_ENDPGM]);
        let outputs = vec![VsOutput { usage: Usage::Generic, row: 1, param: 0, fp16: true, pack2: true }];
        // SV_Position (float4, row 0) and TEXCOORD0 (four 16-bit floats, row 1).
        let mut signature: Vec<u8> =
            [2u32, 8, 0, 72, 0, 1, 3, 0, 0xF, 0, 0, 84, 0, 0, 6, 1, 0xF, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
        signature.extend_from_slice(b"SV_Position\0TEXCOORD\0");
        let order = |mac| {
            let was = lower::TEST_HOST_MAC.replace(Some(mac));
            let ops = mesh_shader_of(&words, false, outputs.clone(), &signature).1;
            lower::TEST_HOST_MAC.set(was);
            // (From the first widened half on: the position's four stores are before.)
            let first = ops.iter().position(|o| o.starts_with("legacyF16ToF32")).expect("a widened half");
            ops[first..].iter().map(|o| o.split('.').next().unwrap().to_owned()).collect::<Vec<_>>()
        };
        let (widened, stored) = ("legacyF16ToF32", "storeVertexOutput");
        assert_eq!(order(false), [widened, stored].repeat(4));
        assert_eq!(order(true), [[widened; 4], [stored; 4]].concat());
    }

    /// D3DMetal (a Mac) finds what it compiled before by a program's `HASH` part and its length: two of one length with nought there are one to it,
    /// and the second is drawn with the first's code. So there each says its own. On any other host the part stays nought, as it was.
    #[test]
    fn a_mac_gets_a_hash_of_each_program() {
        let of = |mac, count: u8| {
            let was = lower::TEST_HOST_MAC.replace(Some(mac));
            let dxil = mesh_shader_of(&mesh_words(&[s_mov_b32(20, 128 + count), s_mov_b32(21, 129)]), true, Vec::new(), &position()).0.dxil;
            lower::TEST_HOST_MAC.set(was);
            let c = crate::dxbc::Container::parse(&dxil).unwrap();
            let part = |name: &[u8; 4]| c.part(crate::dxbc::FourCC(*name)).unwrap().data.to_vec();
            (part(b"HASH"), part(b"DXIL"))
        };
        let [(a, program), (b, other), (again, _)] = [4, 3, 4].map(|count| of(true, count));
        assert!(program != other && program.len() == other.len(), "two programs of one length");
        assert_eq!((a.len(), &a[..4]), (20, &[0; 4][..]), "no source goes with it");
        assert_ne!(a, b);
        assert_eq!(a, again);
        assert_eq!([4, 3].map(|count| of(false, count).0), [vec![0; 20], vec![0; 20]]);
    }

    /// A pixel shader that takes the position and values of these many components (TEXCOORD0 and on, in the rows from 1 on), and writes the sum
    /// of 1 times the first component, 2 times the second and so on through them all.
    fn weighing_ps(widths: &[u8]) -> HostShader {
        use super::super::bitcode::{Attr, Bin, Term};
        let element = |name: &str, index, kind, interp, row, cols| SigElement {
            name: name.into(),
            index,
            kind,
            comp: 9,
            interp,
            row: Some(row),
            col: 0,
            cols,
            usage: (1 << cols) - 1,
            half: false,
        };
        let mut s = super::super::shader::Shader::new(true);
        let b = s.entry;
        s.inputs = vec![SigElement { usage: 0, ..element("SV_Position", 0, 3, 4, 0, 4) }];
        s.inputs.extend(widths.iter().zip(0..).map(|(&cols, k)| element("TEXCOORD", k, 0, 2, k + 1, cols)));
        let (mut sum, mut weight) = (s.m.f32(0), 0);
        for (id, &cols) in (1..).zip(widths) {
            for col in 0..cols {
                weight += 1;
                let args = [s.m.i32(id), s.m.i32(0), s.m.i8(col), s.m.undef(s.t.i32)];
                let x = s.op(b, "loadInput.f32", Attr::ReadNone, s.t.f32, 4, &args);
                let by = s.m.f32((weight as f32).to_bits());
                let x = s.m.bin(b, Bin::Mul, x, by);
                sum = s.m.bin(b, Bin::Add, sum, x);
            }
        }
        s.outputs = vec![element("SV_Target", 0, 16, 0, 0, 4)];
        for col in 0..4 {
            let args = [s.m.i32(0), s.m.i32(0), s.m.i8(col), sum];
            s.op(b, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &args);
        }
        s.m.terminate(b, Term::Ret);
        HostShader { dxil: s.finish(), ..super::super::host::stub_ps() }
    }

    /// [`mesh_words`]' program that also hands on values of these many components (TEXCOORD0 and on), whose components, counted from 1 on through
    /// them all, hold their numbers; with `distances` (the four VGPRs they are in once the place is handed on) also as many clip distances, declared
    /// before them. Its code, its parameter exports and its output signature.
    fn weighed_mesh(widths: &[u8], distances: Option<[u8; 4]>) -> (Vec<u32>, Vec<VsOutput>, Vec<u8>) {
        let mut words = mesh_words(&counts_of_user_data());
        assert_eq!(words.pop(), Some(S_ENDPGM));
        let (mut outputs, mut elements) = (Vec::new(), vec![[0, 0, 0, 1, 3, 0, 0xF, 0]]);
        let mut names = b"SV_Position\0TEXCOORD\0SV_ClipDistance\0".to_vec();
        let hand_on = |words: &mut Vec<u32>, target: u32, from: [u8; 4]| {
            words.extend([v_cmp_gt_v0(20), s_and_saveexec_vcc(22), 0xF800_0000 | target, u32::from_le_bytes(from), s_or_exec(22)]);
        };
        if let Some(from) = distances {
            // exp pos1
            hand_on(&mut words, 0xDF, from);
            elements.push([0, 21, 0, 2, 3, 1, 0xF, 0]);
        }
        let first = elements.len() as u8;
        let mut number = 0;
        for (k, &cols) in (0u8..).zip(widths) {
            // v_mov_b32 v1.., n; exp param<k> v1, v2, v3, v4
            for c in 0..cols {
                number += 1;
                words.extend([vop1(0x001, 1 + c, 255), (number as f32).to_bits()]);
            }
            hand_on(&mut words, 0x200 | u32::from(k) << 4 | ((1 << cols) - 1), [1, 2, 3, 4]);
            outputs.push(VsOutput { usage: Usage::Generic, row: k + first, param: k, fp16: false, pack2: false });
            elements.push([0, 12, u32::from(k), 0, 3, u32::from(k + first), (1 << cols) - 1, 0]);
        }
        words.push(S_ENDPGM);
        let table = 8 + 32 * elements.len() as u32;
        elements.iter_mut().for_each(|e| e[1] += table);
        let mut signature: Vec<u8> = [elements.len() as u32, 8].iter().chain(elements.iter().flatten()).flat_map(|w| w.to_le_bytes()).collect();
        signature.append(&mut names);
        (words, outputs, signature)
    }

    /// A [`weighed_mesh`] translated for a Mac or for another host, and what it declares: the row, name, number and components of each value.
    #[allow(clippy::type_complexity)]
    fn made_for(mac: bool, (words, outputs, signature): &(Vec<u32>, Vec<VsOutput>, Vec<u8>)) -> (HostShader, Vec<(Option<u32>, String, u32, u8)>) {
        let was = lower::TEST_HOST_MAC.replace(Some(mac));
        let shader = mesh_shader_of(words, true, outputs.clone(), signature).0;
        lower::TEST_HOST_MAC.set(was);
        let c = crate::dxbc::Container::parse(&shader.dxil).unwrap();
        let declared = super::super::signature(c.part(crate::dxbc::FourCC::OSG1).unwrap().data).unwrap();
        let declared = declared.iter().map(|e| (e.row, e.name.clone(), e.index, e.cols)).collect();
        (shader, declared)
    }

    /// Draws a [`weighed_mesh`] of these widths on the hardware and on WARP: each pixel drawn has the right sum of all the components. Which
    /// pixels of the target's 128 by 128 are drawn, for each of the two that is there.
    fn weighed(shader: &HostShader, widths: &[u8]) -> Vec<Vec<bool>> {
        let ps = weighing_ps(widths);
        let number: u32 = widths.iter().map(|&cols| u32::from(cols)).sum();
        let want: f32 = (1..=number).map(|n| (n * n) as f32).sum();
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for (label, warp) in [("hardware", false), ("warp", true)] {
            let host = match device(warp) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("no SM 6.6 {label} device ({e}); skipped");
                    continue;
                }
            };
            let red = draw_mesh_with(&host, shader, &ps, [128, 126]).unwrap_or_else(|e| panic!("{label}: {e}")).0;
            let drawn: Vec<bool> = red.iter().map(|&x| x != 1f32.to_bits()).collect();
            assert!(drawn.contains(&true), "{label}: nothing is drawn");
            let wrong = red.into_iter().map(f32::from_bits).find(|&x| x != 1.0 && (x - want).abs() > 0.5);
            assert!(wrong.is_none(), "{label}: {wrong:?}, not {want}");
            out.push(drawn);
        }
        out
    }

    /// Metal (a Mac, behind D3DMetal) lays each value of a mesh program at a multiple of its own size, in the order they are declared in, and makes
    /// nothing of a program whose values take more than 32 KB so; D3D12 counts the components alone. Sixteen values of three and four components by
    /// turns take 51,200 bytes of 128 vertices as they stand, and 30,720 with those of four first. So on a Mac they are declared in that order,
    /// and a pixel program, which is not made anew, still finds each of them.
    #[test]
    fn a_mac_draws_a_mesh_program_whose_values_fit_in_another_order() {
        const WIDTHS: [u8; 16] = [3, 4, 3, 4, 3, 4, 3, 4, 3, 4, 3, 4, 3, 4, 3, 4];
        let mesh = weighed_mesh(&WIDTHS, None);
        let value = |row, k: u32| (Some(row), "TEXCOORD".to_owned(), k, WIDTHS[k as usize]);
        let place = (Some(0), "SV_Position".to_owned(), 0, 4);
        let as_they_stand: Vec<_> = std::iter::once(place.clone()).chain((0..16).map(|k| value(k + 1, k))).collect();
        let by_width: Vec<_> = std::iter::once(place).chain((1..).zip((1..16).step_by(2).chain((0..16).step_by(2))).map(|(row, k)| value(row, k))).collect();
        assert_eq!(made_for(false, &mesh).1, as_they_stand);
        let (shader, declared) = made_for(true, &mesh);
        // (Before it is drawn: a list that draws with a program Metal refused may never come to an end.)
        assert_eq!(declared, by_width);
        weighed(&shader, &WIDTHS);
    }

    /// Four clip distances take 32 bytes of each corner there. This program is too much with them in any order (33,280 bytes at best), but three of them
    /// are the constants 0 and 1 and never clip. So on a Mac it hands on the one that can, which cuts what is left of the target's middle.
    #[test]
    fn a_mac_draws_a_mesh_program_that_fits_without_the_distances_that_never_clip() {
        const WIDTHS: [u8; 14] = [1, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4];
        // (its place's x, z and w)
        let mesh = weighed_mesh(&WIDTHS, Some([1, 3, 4, 3]));
        let place = (Some(0), "SV_Position".to_owned(), 0, 4);
        let distances = |row, cols| (Some(row), "SV_ClipDistance".to_owned(), 0, cols);
        let value = |row, k: u32| (Some(row), "TEXCOORD".to_owned(), k, WIDTHS[k as usize]);
        let as_they_stand: Vec<_> = [place.clone(), distances(1, 4)].into_iter().chain((0..14).map(|k| value(k + 2, k))).collect();
        let fewer: Vec<_> = std::iter::once(place).chain((1..14).map(|k| value(k, k))).chain([distances(14, 1), value(15, 0)]).collect();
        assert_eq!(made_for(false, &mesh).1, as_they_stand);
        let (shader, declared) = made_for(true, &mesh);
        // (Before it is drawn, as above.)
        assert_eq!(declared, fewer);
        for drawn in weighed(&shader, &WIDTHS) {
            let half = |right: bool| drawn.iter().enumerate().filter(|&(i, &on)| on && (i % 128 >= 64) == right).count();
            assert_eq!(half(false), 0, "the distance cuts there");
            assert!(half(true) > 1000, "{}", half(true));
        }
    }

    /// The strip of [`mesh_words`] with each pair of counts, drawn on the hardware and on WARP
    /// with the program's own counts and with the maxima: the same picture; and where the device
    /// counts mesh primitives, it is given the program's number of them, not 128.
    #[test]
    fn a_mesh_programs_own_counts_draw_what_the_maxima_draw() {
        let words = mesh_words(&counts_of_user_data());
        let (exact, _, outcome) = mesh_shader(&words, true);
        assert_eq!(outcome, "exact");
        let maxima = mesh_shader(&words, false).0;
        // Counts, and those drawn with the maxima for the same picture: fewer primitives where
        // the last ones name vertices past the count (the maxima form draws them from vertices
        // nobody wrote; the console's program never sends such counts). The last are past the
        // declared maxima.
        let cases = [
            ([128, 126], [128, 126]),
            ([66, 64], [66, 64]),
            ([40, 64], [40, 38]),
            ([3, 1], [3, 1]),
            ([33, 0], [33, 0]),
            ([0, 0], [0, 0]),
            ([0, 5], [0, 0]),
            ([200, 300], [128, 126]),
        ];
        let _one = super::super::host::GPU_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut ran = 0;
        for (label, warp) in [("hardware", false), ("warp", true)] {
            let host = match device(warp) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("no SM 6.6 {label} device ({e}); skipped");
                    continue;
                }
            };
            let mut tier = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
            // SAFETY: the structure the feature names, with its size.
            let known = unsafe {
                host.device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS7, (&raw mut tier).cast(), size_of_val(&tier) as u32)
            };
            if known.is_err() || tier.MeshShaderTier == D3D12_MESH_SHADER_TIER_NOT_SUPPORTED {
                eprintln!("no mesh shaders on the {label} device; skipped");
                continue;
            }
            for (case, plain) in cases {
                let [a, b] = [(&exact, case), (&maxima, plain)]
                    .map(|(s, counts)| draw_mesh(&host, s, counts).unwrap_or_else(|e| panic!("{label} {case:?}: {e}")));
                assert!(a.0 == b.0, "{label} {case:?}: another picture");
                let drawn = a.0.iter().filter(|&&w| w == 0).count();
                assert_eq!(drawn > 0, case[0] >= 3 && case[1] > 0, "{label} {case:?}: {drawn} pixels");
                eprintln!("{label} {case:?}: {drawn} pixels, mesh primitives {:?} against {:?}", a.1, b.1);
                if let (Some(own), Some(most)) = (a.1, b.1) {
                    let want = if case[0] == 0 { 0 } else { u64::from(case[1].min(128)) };
                    assert_eq!((own, most), (GROUPS * want, GROUPS * 128), "{label} {case:?}");
                }
            }
            ran += 1;
        }
        assert!(ran > 0, "no device with mesh shaders");
    }

    /// Thread groups [`draw_mesh`] dispatches.
    const GROUPS: u64 = 3;

    /// Draws `shader` ([`mesh_shader`]) with `counts` in its first two root constants on `host`,
    /// [`GROUPS`] groups, over a target of 128 x 128 pixels cleared to 1, with a pixel shader
    /// that writes 0. The red of every pixel, and the primitives the mesh shader gave out where
    /// the device counts them.
    fn draw_mesh(host: &Host, shader: &HostShader, counts: [u32; 2]) -> Result<(Vec<u32>, Option<u64>), String> {
        draw_mesh_with(host, shader, &super::super::host::stub_ps(), counts)
    }

    /// [`draw_mesh`] with this pixel shader.
    fn draw_mesh_with(host: &Host, shader: &HostShader, ps: &HostShader, counts: [u32; 2]) -> Result<(Vec<u32>, Option<u64>), String> {
        const SIDE: u32 = 128;
        const PITCH: u32 = SIDE * 16;
        let err = |e: windows::core::Error| e.message().to_string();
        let (root, pso) = host.mesh_pipeline(shader, ps)?;
        let device = &host.device;
        // SAFETY: D3D12 calls on live objects with valid descriptions; the list's resources
        // outlive its execution (waited for below).
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .map_err(err)?;
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err)?;
            let list: ID3D12GraphicsCommandList6 =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).map_err(err)?;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(SIDE),
                Height: SIDE,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                ..Default::default()
            };
            let props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let mut target: Option<ID3D12Resource> = None;
            device
                .CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_RENDER_TARGET, None, &mut target)
                .map_err(err)?;
            let target = target.ok_or("no target")?;
            let targets: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: 1,
                    ..Default::default()
                })
                .map_err(err)?;
            let rtv = targets.GetCPUDescriptorHandleForHeapStart();
            device.CreateRenderTargetView(&target, None, rtv);
            // (the root signature indexes both heaps: both must be bound)
            let [views, samplers] = [D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER].map(|kind| {
                device
                    .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: kind,
                        NumDescriptors: 1,
                        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                        NodeMask: 0,
                    })
                    .map_err(err)
            });
            let zeros = buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
            let back = buffer(device, u64::from(PITCH * SIDE), D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let counted = buffer(device, 256, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS9::default();
            let known = device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS9,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            );
            let mut queries: Option<ID3D12QueryHeap> = None;
            if known.is_ok() && options.MeshShaderPipelineStatsSupported.as_bool() {
                let desc = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_PIPELINE_STATISTICS1, Count: 1, NodeMask: 0 };
                device.CreateQueryHeap(&desc, &mut queries).map_err(err)?;
            }
            // Kept until the fence below: a list does not hold its heaps.
            let (view_heap, sampler_heap) = (views?, samplers?);
            list.SetDescriptorHeaps(&[Some(view_heap.clone()), Some(sampler_heap.clone())]);
            list.SetGraphicsRootSignature(&root);
            list.SetPipelineState(&pso);
            let mut ud = vec![0u32; shader.user_data_dwords().max(1) as usize];
            for u in &shader.user_data {
                if u.root == RootType::Constants {
                    ud[u.index as usize] = counts.get(u.dword as usize).copied().unwrap_or(0);
                }
            }
            list.SetGraphicsRoot32BitConstants(0, ud.len() as u32, ud.as_ptr().cast(), 0);
            // Root views after the two stages' user data; every one reads zeros.
            let views = shader.root_cbvs.iter().map(|&r| (r, 0)).chain(shader.root_srvs.iter().map(|&r| (r, 1)));
            let views: std::collections::BTreeSet<(u8, u8)> = views.collect();
            for (k, &(_, kind)) in views.iter().enumerate() {
                match kind {
                    0 => list.SetGraphicsRootConstantBufferView(2 + k as u32, zeros.GetGPUVirtualAddress()),
                    _ => list.SetGraphicsRootShaderResourceView(2 + k as u32, zeros.GetGPUVirtualAddress()),
                }
            }
            list.RSSetViewports(&[D3D12_VIEWPORT { Width: SIDE as f32, Height: SIDE as f32, MaxDepth: 1.0, ..Default::default() }]);
            list.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: SIDE as i32, bottom: SIDE as i32 }]);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.ClearRenderTargetView(rtv, &[1.0; 4], None);
            if let Some(q) = &queries {
                list.BeginQuery(q, D3D12_QUERY_TYPE_PIPELINE_STATISTICS1, 0);
            }
            list.DispatchMesh(GROUPS as u32, 1, 1);
            if let Some(q) = &queries {
                list.EndQuery(q, D3D12_QUERY_TYPE_PIPELINE_STATISTICS1, 0);
                list.ResolveQueryData(q, D3D12_QUERY_TYPE_PIPELINE_STATISTICS1, 0, 1, &counted, 0);
            }
            list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            // (borrowed pointers the locations never release)
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&target),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&back),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                            Width: SIDE,
                            Height: SIDE,
                            Depth: 1,
                            RowPitch: PITCH,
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
            let red = std::slice::from_raw_parts(p.cast::<[u32; 4]>(), (SIDE * SIDE) as usize).iter().map(|t| t[0]).collect();
            back.Unmap(0, None);
            let mut primitives = None;
            if queries.is_some() {
                counted.Map(0, None, Some(&mut p)).map_err(err)?;
                primitives = Some((*p.cast::<D3D12_QUERY_DATA_PIPELINE_STATISTICS1>()).MSPrimitives);
                counted.Unmap(0, None);
            }
            Ok((red, primitives))
        }
    }

    /// A wave64 program on a wave32 host, in a group of one console wave and of two: each
    /// console wave is two host waves, and such programs go through the forms of their own
    /// (`emit_forms`), so the skip is not taken wave-wide. Each lane keeps its own descriptor
    /// (non-uniform), nothing is asked of the retry, and the program is still translated.
    #[test]
    fn a_wave64_join_split_across_wave32_halves_falls_back_to_non_uniform() {
        for threads in [64, 128] {
            let (handles, widened) = translated(&per_lane_skip64(), threads, true, true);
            assert_eq!(widened, 0, "{threads} threads: {handles:?}");
            assert!(all_non_uniform(&handles), "{threads} threads: {handles:?}");
        }
    }

    /// [`per_lane_skip`] where the skip is not taken wave-wide (the form after the retry
    /// failed): each lane's own descriptor, a non-uniform handle, and still a translation.
    #[test]
    fn a_descriptor_joined_after_a_skip_left_per_lane_falls_back_to_non_uniform() {
        let (handles, widened) = lower::with_split_joins(|| handles_of(&per_lane_skip()));
        assert_eq!(widened, 0, "{handles:?}");
        assert!(all_non_uniform(&handles), "{handles:?}");
    }

    /// On an AMD card (`LEONIDA_NATIVE_SHADER_SPLIT_JOINS`) the skip is each lane's own from the start, the handle
    /// non-uniform, and the program is still translated. No other card's answer moves.
    #[test]
    fn a_descriptor_joined_after_a_skip_is_each_lanes_own_on_an_amd_card() {
        use crate::emit::{Radeon, TEST_RADEON};
        let on = |card: Option<Radeon>| {
            TEST_RADEON.set(card);
            let got = [translated(&per_lane_skip(), 32, false, true), translated(&per_lane_skip64(), 64, true, false)];
            TEST_RADEON.set(None);
            got
        };
        for card in [Radeon::Rdna2, Radeon::Rdna3, Radeon::Later] {
            for (handles, widened) in on(Some(card)) {
                assert_eq!(widened, 0, "{card:?}: {handles:?}");
                assert!(!handles.is_empty() && all_non_uniform(&handles), "{card:?}: {handles:?}");
            }
        }
        for (handles, widened) in on(None) {
            assert_eq!(widened, 1, "{handles:?}");
            assert!(!handles.is_empty() && all_uniform(&handles), "{handles:?}");
        }
        // A Mac's card says it is one of AMD's; its programs are what they were.
        let was = lower::TEST_HOST_MAC.replace(Some(true));
        let on_mac = on(Some(Radeon::Later));
        lower::TEST_HOST_MAC.set(was);
        assert!(on_mac.iter().all(|(handles, widened)| *widened == 1 && !handles.is_empty() && all_uniform(handles)), "{on_mac:?}");
    }

    /// The same join after a branch on SCC of a scalar compare: the whole wave goes one way;
    /// uniform, nothing asked.
    #[test]
    fn a_descriptor_joined_after_a_scalar_branch_stays_uniform() {
        let mut body = vec![
            // s_cmp_eq_u32 s0, 0
            0xBF00_0000 | 0x06 << 16 | 128 << 8,
            // s_cbranch_scc0 over the load
            0xBF80_0000 | 4 << 16 | 2,
        ];
        body.extend_from_slice(&s_load_dwordx4(8, 4));
        let (handles, widened) = handles_of(&body);
        assert_eq!(widened, 0, "{handles:?}");
        assert!(all_uniform(&handles), "{handles:?}");
    }

    /// [`per_lane_skip`] with another scalar the region writes (`s12`) read past the join: with
    /// the skip the wave's, every lane holds the wave's `s12` as on the console; uniform.
    #[test]
    fn a_descriptor_joined_beside_another_escaping_scalar_is_uniform_once_the_skip_is_the_waves() {
        let mut body = vec![s_mov_b32(12, 128), v_cmp_eq_v0(0), s_and_saveexec_vcc(20), s_cbranch_execz(3)];
        body.extend_from_slice(&s_load_dwordx4(8, 4));
        body.extend([s_mov_b32(12, 133), s_or_exec(20), vop1(0x001, 0, sgpr(12))]);
        let (handles, widened) = handles_of(&body);
        assert_eq!(widened, 1, "{handles:?}");
        assert!(all_uniform(&handles), "{handles:?}");
    }

    /// [`per_lane_skip`] taken by `s_cbranch_execnz` (the region runs only when no lane is left
    /// in the mask): wave-wide too, uniform.
    #[test]
    fn a_descriptor_joined_after_an_execnz_skip_is_uniform_once_the_skip_is_the_waves() {
        let mut body = vec![v_cmp_eq_v0(0), s_and_saveexec_vcc(20), 0xBF80_0000 | 9 << 16 | 2];
        body.extend_from_slice(&s_load_dwordx4(8, 4));
        body.push(s_or_exec(20));
        let (handles, widened) = handles_of(&body);
        assert_eq!(widened, 1, "{handles:?}");
        assert!(all_uniform(&handles), "{handles:?}");
    }

    /// A one-group console compute program of 32 threads (wave32) with two raw buffer views in
    /// its table, at table bytes 0 and 32 (`s4` the table, `s0..s3` root constants): `s[8:11]`
    /// holds the first view's descriptor, then `body` runs. Translated as `emit` does, and
    /// validated where `dxil.dll` is.
    fn build_two_view_cs(body: &[u32]) -> HostShader {
        build_two_view_cs_of(body, ResourceType::Uav, 4)
    }

    /// [`build_two_view_cs`], the second descriptor of this kind and so many dwords (8: an image's).
    fn build_two_view_cs_of(body: &[u32], second: ResourceType, dwords: u8) -> HostShader {
        let mut words = vec![s_mov_b32(5, 0x80)];
        words.extend_from_slice(&s_load_dwordx4(8, 4));
        words.extend_from_slice(body);
        words.push(S_ENDPGM);
        let used = |at: u32| UsedResource {
            kind: ResourceType::Uav,
            root: RootType::Table,
            table_offset_dwords: at,
            lower_bound: at / 8,
            stride: 0,
            dwords: 4,
            user_data: 4,
            slot: 1,
        };
        let native = NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 8,
            layout: vec![
                RootParam { root: RootType::Constants, table_offset_dwords: 0, sgprs: 4, base_register: 0, user_data: 0, slot: 0 },
                RootParam { root: RootType::Table, table_offset_dwords: 0, sgprs: 1, base_register: 0, user_data: 4, slot: 1 },
            ],
            used: vec![used(0), UsedResource { kind: second, dwords, ..used(8) }],
            io: StageIo::Cs(ComputeIo { rsrc2: 5 << 1, threads: [32, 1, 1] }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        // (as `emit` translates it, its retries included)
        let c = crate::dxbc::Container { digest: [0; 16], version: (0, 0), size: 0, parts: Vec::new(), raw: &[] };
        let shader = super::super::emit(&c, &native, &p, &st, &io, &res).expect("emit");
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
        shader
    }

    /// A device as [`device`] makes it, with the debug layer and GPU-based validation on when
    /// `LEONIDA_NATIVE_TEST_GBV` is set: then an error if either cannot be turned on or the device has no
    /// info queue (no debug layer on it), rather than a device without them.
    fn checked_device(warp: bool) -> Result<Host, String> {
        let gbv = std::env::var_os("LEONIDA_NATIVE_TEST_GBV").is_some();
        if gbv {
            // SAFETY: a plain D3D12 call with a valid out pointer, before any device is made.
            unsafe {
                let mut debug: Option<ID3D12Debug1> = None;
                D3D12GetDebugInterface(&mut debug)
                    .map_err(|e| format!("LEONIDA_NATIVE_TEST_GBV: no debug interface: {}", e.message()))?;
                let d = debug.ok_or("LEONIDA_NATIVE_TEST_GBV: no ID3D12Debug1 for GPU-based validation")?;
                d.EnableDebugLayer();
                d.SetEnableGPUBasedValidation(true);
            }
        }
        let host = device(warp)?;
        if gbv {
            host.device
                .cast::<ID3D12InfoQueue>()
                .map_err(|e| format!("LEONIDA_NATIVE_TEST_GBV: the device has no info queue: {}", e.message()))?;
        }
        Ok(host)
    }

    /// Forgets the debug layer's stored messages on `host`'s device.
    fn clear_debug_messages(host: &Host) {
        if let Ok(queue) = host.device.cast::<ID3D12InfoQueue>() {
            // SAFETY: a plain call on a live info queue.
            unsafe { queue.ClearStoredMessages() };
        }
    }

    /// The debug layer's stored messages on `host`'s device (none without it), each with its
    /// severity (`D3D12_MESSAGE_SEVERITY`: 0 corruption, 1 error, 2 warning, 3 info, 4 message).
    /// An error if the device has no info queue (no debug layer).
    fn debug_messages(host: &Host) -> Result<Vec<(i32, String)>, String> {
        let queue = host.device.cast::<ID3D12InfoQueue>().map_err(|e| format!("no info queue: {}", e.message()))?;
        let mut out = Vec::new();
        // SAFETY: the message is read into a buffer of the length the queue reports.
        unsafe {
            for i in 0..queue.GetNumStoredMessages() {
                let mut len = 0usize;
                let _ = queue.GetMessage(i, None, &mut len);
                let mut buffer = vec![0u64; len.div_ceil(8)];
                let m = buffer.as_mut_ptr().cast::<D3D12_MESSAGE>();
                if queue.GetMessage(i, Some(m), &mut len).is_ok() {
                    let m = &*m;
                    let b = std::slice::from_raw_parts(m.pDescription, m.DescriptionByteLength.saturating_sub(1));
                    out.push((m.Severity.0, String::from_utf8_lossy(b).into_owned()));
                }
            }
        }
        Ok(out)
    }

    /// Runs `shader` (from [`build_two_view_cs`]) as one group of 32 threads on `host`, the
    /// table's first view the raw buffer view of bytes 0..256 of a buffer (heap slot 0), the
    /// second that of bytes 256..512 (slot 1); the table's list (t252) names them. The buffer's
    /// 128 dwords after the run.
    fn run_two_views(host: &Host, shader: &HostShader) -> Result<Vec<u32>, String> {
        run_with_second(host, shader, None)
    }

    /// [`run_two_views`], the second view that of the only level of a writable image of this format, width and height, if one is named.
    fn run_with_second(host: &Host, shader: &HostShader, image: Option<(DXGI_FORMAT, u32, u32)>) -> Result<Vec<u32>, String> {
        let (root, pso) = host.compute_pipeline(shader)?;
        let device = &host.device;
        // SAFETY: D3D12 calls on live objects with valid descriptions; the list's resources
        // outlive its execution (waited for below).
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .map_err(|e| e.to_string())?;
            let alloc: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(|e| e.to_string())?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).map_err(|e| e.to_string())?;
            let target = buffer(device, 512, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
            let zeros = buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
            let back = buffer(device, 512, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 2,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(|e| e.to_string())?;
            // (the root signature indexes the sampler heap too: one must be bound)
            let samplers: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(|e| e.to_string())?;
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let cpu = heap.GetCPUDescriptorHandleForHeapStart();
            for k in 0..2u64 {
                let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_UAV {
                            FirstElement: 64 * k,
                            NumElements: 64,
                            Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                            ..Default::default()
                        },
                    },
                };
                let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + k as usize * step };
                device.CreateUnorderedAccessView(&target, None, Some(&uav), at);
            }
            let mut second: Option<ID3D12Resource> = None;
            if let Some((format, width, height)) = image {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: width.into(),
                    Height: height,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: format,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    ..Default::default()
                };
                let props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                let state = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
                device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut second).map_err(|e| e.to_string())?;
                let view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                };
                device.CreateUnorderedAccessView(second.as_ref(), None, Some(&view), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + step });
            }
            // the table's list: the descriptor at table byte b is the view at the slot in dword b / 32
            let lists = buffer(device, 256, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut p = std::ptr::null_mut();
            lists.Map(0, None, Some(&mut p)).map_err(|e| e.to_string())?;
            std::ptr::write_bytes(p.cast::<u8>(), 0, 256);
            p.cast::<u32>().add(1).write(1);
            lists.Unmap(0, None);
            list.SetDescriptorHeaps(&[Some(heap.clone()), Some(samplers.clone())]);
            list.SetComputeRootSignature(&root);
            list.SetPipelineState(&pso);
            let mut views: Vec<(u8, u8)> = shader
                .root_cbvs
                .iter()
                .map(|&r| (r, 0))
                .chain(shader.root_srvs.iter().map(|&r| (r, 1)))
                .chain(shader.root_uavs.iter().map(|&r| (r, 2)))
                .collect();
            views.sort_unstable();
            views.dedup();
            let zero_va = zeros.GetGPUVirtualAddress();
            let mut scratch = Vec::new();
            for (k, &(slot, kind)) in views.iter().enumerate() {
                let param = 1 + k as u32;
                match kind {
                    0 => list.SetComputeRootConstantBufferView(param, zero_va),
                    1 if slot == super::super::SLOT_TABLES => list.SetComputeRootShaderResourceView(param, lists.GetGPUVirtualAddress()),
                    1 => list.SetComputeRootShaderResourceView(param, zero_va),
                    _ => {
                        let b = buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
                        list.SetComputeRootUnorderedAccessView(param, b.GetGPUVirtualAddress());
                        scratch.push(b);
                    }
                }
            }
            let dwords = shader.user_data_dwords().max(1) as usize;
            let mut ud = vec![0u32; dwords];
            for u in &shader.user_data {
                ud[u.index as usize] = match (u.root, u.slot) {
                    (RootType::Constants, 0) | (RootType::Table, 1) => 0,
                    (RootType::Other(crate::emit::USER_ZERO), 0) => 0,
                    other => return Err(format!("unexpected user data {other:?}")),
                };
            }
            list.SetComputeRoot32BitConstants(0, ud.len() as u32, ud.as_ptr().cast(), 0);
            list.Dispatch(1, 1, 1);
            list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyBufferRegion(&back, 0, &target, 0, 512);
            list.Close().map_err(|e| e.to_string())?;
            queue.ExecuteCommandLists(&[Some(list.cast().map_err(|e| e.to_string())?)]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(|e| e.to_string())?;
            queue.Signal(&fence, 1).map_err(|e| e.to_string())?;
            let start = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                if let Err(e) = device.GetDeviceRemovedReason() {
                    return Err(format!("device removed: {e}"));
                }
                if start.elapsed().as_secs() > 60 {
                    return Err("the dispatch did not complete".to_owned());
                }
                std::thread::yield_now();
            }
            let mut p = std::ptr::null_mut();
            back.Map(0, None, Some(&mut p)).map_err(|e| e.to_string())?;
            let out = std::slice::from_raw_parts(p.cast::<u32>(), 128).to_vec();
            back.Unmap(0, None);
            Ok(out)
        }
    }

    /// Stores the size of the image that is the table's second descriptor: its width and height as `image_get_resinfo` says them, then dwords 1 and
    /// 2 of its descriptor, which hold width - 1 and height - 1. The program writes to the image, or else reads it.
    fn image_size_cs(writes: bool) -> HostShader {
        // MIMG `op v[data..], v[1:2], s[16:23] dim:2D unorm`.
        let image = |op: u32, dmask: u32, data: u32| [0xF000_0008 | op << 18 | 1 << 12 | dmask << 8, (16 >> 2) << 16 | data << 8 | 1];
        // s_load_dwordx8 s[16:23], s[4:5], 32
        let mut body = vec![0xF40C_0000 | 16 << 6 | 4 >> 1, 125 << 25 | 32, vop1(0x001, 1, 128), vop1(0x001, 2, 128)];
        body.extend(image(0x0E, 3, 4));
        body.extend([vop1(0x001, 6, sgpr(17)), vop1(0x001, 7, sgpr(18))]);
        body.extend((0..4).flat_map(|k| buffer_store_dword(4 + k, 8, 4 * u16::from(k))));
        body.extend(if writes { image(0x08, 0xF, 4) } else { image(0x00, 0xF, 4) });
        if !writes {
            body.extend(buffer_store_dword(4, 8, 16));
        }
        build_two_view_cs_of(&body, if writes { ResourceType::Uav } else { ResourceType::Srv }, 8)
    }

    /// A writable image has one level, and HLSL's compiler names none when it asks for the size. D3DMetal (a Mac) says nought by nought to that,
    /// and the size is wrong wherever the program reckons with it: the sun's shadows had the edges of the tiles they are made in. So there the one
    /// level is named. On any other host nothing changes, nor where an image is only read.
    #[test]
    fn a_mac_is_asked_for_the_size_of_a_writable_images_level() {
        let dxil = |mac, writes| {
            let was = lower::TEST_HOST_MAC.replace(Some(mac));
            let shader = image_size_cs(writes);
            lower::TEST_HOST_MAC.set(was);
            crate::dxbc::Container::parse(&shader.dxil).unwrap().part(crate::dxbc::FourCC(*b"DXIL")).unwrap().data.to_vec()
        };
        assert!(dxil(true, true) != dxil(false, true), "one that is written to");
        assert!(dxil(true, false) == dxil(false, false), "one that is only read");
    }

    /// The size is what the image has, on every card there is here.
    #[test]
    fn a_writable_images_size_is_its_own() {
        let was = lower::TEST_HOST_MAC.replace(Some(true));
        let shader = image_size_cs(true);
        lower::TEST_HOST_MAC.set(was);
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for (backend, warp) in [("hardware", false), ("WARP", true)] {
            let host = match device(warp) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("{backend}: no device: {e}");
                    continue;
                }
            };
            if let Err(e) = host.compute_pipeline(&shader) {
                eprintln!("{backend}: no pipeline: {e}");
                continue;
            }
            for (format, width, height) in [(DXGI_FORMAT_R32_FLOAT, 48, 20), (DXGI_FORMAT_R16_UNORM, 512, 2048), (DXGI_FORMAT_R8_UNORM, 2560, 1440)] {
                let got = run_with_second(&host, &shader, Some((format, width, height))).unwrap_or_else(|e| panic!("{backend}: {e}"));
                let fields = (got[2] >> 30 | (got[3] & 0x3FFF) << 2, got[3] >> 14 & 0xFFFF);
                assert_eq!((got[0], got[1], fields), (width, height, (width - 1, height - 1)), "{backend}: {format:?}");
            }
        }
    }

    /// Lanes 0..7 of a wave of 32 load the table's second descriptor in a region the others
    /// skip (`s_and_saveexec` of `v_cmp_gt_u32 8, v0`, `s_cbranch_execz`), and after the join
    /// every lane stores 1 at byte `4 * (lane + 1)` through `s[8:11]`. On the console the
    /// region's scalar load runs once for the wave, so every lane stores through the second
    /// view. Per backend (hardware, WARP): the view each lane stored through. With
    /// `LEONIDA_NATIVE_TEST_GBV` (the debug layer and GPU-based validation) the hardware backend must run
    /// and the debug layer must report no corruption, error or warning; WARP may refuse the
    /// console's wave size.
    #[test]
    fn lanes_that_skipped_a_region_store_through_the_descriptor_it_loaded() {
        let gbv = std::env::var_os("LEONIDA_NATIVE_TEST_GBV").is_some();
        const VCC_LO: u32 = 106;
        const EXEC_LO: u32 = 126;
        let body = [
            // v_cmp_gt_u32 vcc_lo, 8, v0
            0x7C00_0000 | 0xC4 << 17 | (128 + 8),
            // s_mov_b32 s13, 32
            s_mov_b32(13, 128 + 32),
            // s_and_saveexec_b32 s20, vcc_lo
            0xBE80_0000 | 20 << 16 | 0x3C << 8 | VCC_LO,
            // s_cbranch_execz over the load
            0xBF80_0000 | 8 << 16 | 2,
            // s_load_dwordx4 s[8:11], s[4:5], s13 (the table's second descriptor)
            s_load_dwordx4_at(8, 4, 13)[0],
            s_load_dwordx4_at(8, 4, 13)[1],
            // s_or_b32 exec_lo, exec_lo, s20
            0x8000_0000 | 0x10 << 23 | EXEC_LO << 16 | 20 << 8 | EXEC_LO,
            // v_lshlrev_b32 v1, 2, v0; v_add_nc_u32 v1, 4, v1; v_mov_b32 v2, 1
            0x1A << 25 | 1 << 17 | (128 + 2), // (vsrc1 v0: 0 in bits 9..17)
            0x25 << 25 | 1 << 17 | 1 << 9 | (128 + 4),
            vop1(0x001, 2, 128 + 1),
            // buffer_store_dword v2, v1, s[8:11], 0 offen
            0x38 << 26 | 0x1C << 18 | 1 << 12,
            0x80 << 24 | (8 >> 2) << 16 | 2 << 8 | 1,
        ];
        let shader = build_two_view_cs(&body);
        let mut wrong = Vec::new();
        let mut ran = Vec::new();
        let mut skipped = Vec::new();
        for (backend, warp) in [("hardware", false), ("WARP", true)] {
            let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let host = match checked_device(warp) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("{backend}: no device: {e}");
                    skipped.push(format!("{backend}: no device: {e}"));
                    continue;
                }
            };
            // (what the debug layer said of making the device, such as CheckFeatureSupport being
            // superseded under the Agility SDK, is not this program's)
            clear_debug_messages(&host);
            // (WARP's waves are not of 32 lanes: a pipeline that keeps the console's wave of 32
            // is refused there)
            if let Err(e) = host.compute_pipeline(&shader) {
                eprintln!("{backend}: no pipeline: {e}");
                skipped.push(format!("{backend}: no pipeline: {e}"));
                continue;
            }
            let got = run_two_views(&host, &shader);
            let messages = match debug_messages(&host) {
                Ok(messages) => messages,
                Err(e) if gbv => panic!("{backend}: LEONIDA_NATIVE_TEST_GBV: {e}"),
                Err(_) => Vec::new(),
            };
            for (severity, m) in messages {
                eprintln!("{backend} debug layer ({severity}): {m}");
                if gbv && severity <= 2 {
                    wrong.push(format!("{backend}: debug layer message of severity {severity}: {m}"));
                }
            }
            ran.push(backend);
            let words = match got {
                Ok(words) => words,
                Err(e) => panic!("{backend}: {e}"),
            };
            let by: Vec<char> = (0..32)
                .map(|lane| match (words[lane + 1], words[64 + lane + 1]) {
                    (0, 1) => 'B',
                    (1, 0) => 'A',
                    (0, 0) => '-',
                    _ => '?',
                })
                .collect();
            let by: String = by.into_iter().collect();
            eprintln!("{backend}: lanes 0..31 stored through {by}");
            if by != "B".repeat(32) {
                wrong.push(format!("{backend}: a lane that skipped the region stored through another view: {by}"));
            }
        }
        if gbv {
            assert!(ran.contains(&"hardware"), "LEONIDA_NATIVE_TEST_GBV: the hardware backend did not run ({})", skipped.join("; "));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// MUBUF `buffer_atomic_add` (0x32) or `buffer_atomic_cmpswap` (0x31)
    /// `vdata, vaddr, s[srsrc:srsrc+3], 0 [idxen]`, returning the memory's
    /// value with `glc`.
    const fn buffer_atomic(op: u8, vdata: u8, vaddr: u8, srsrc: u8, idxen: bool, glc: bool) -> [u32; 2] {
        let [w0, w1] = mubuf(op, vdata, vaddr, srsrc, idxen, 0);
        [w0 | (glc as u32) << 14, w1]
    }

    /// A buffer atomic (`op`) through a view picked from the heap, at
    /// element 1 of the slot in root constant 3, or at byte 0 of the
    /// table's raw view (`heap` false): the `dx.op` calls and handles it
    /// emits.
    fn atomic_ops(op: u8, heap: bool) -> Vec<String> {
        // s7 = 0 (the heap's high dword), v5 = 1 (the element), v0 = 7, v1 = 3.
        let mut body = vec![s_mov_b32(7, 0x80), vop1(0x001, 5, 129), vop1(0x001, 0, 135), vop1(0x001, 1, 131)];
        let srsrc = if heap {
            body.extend(s_load_dwordx4_at(12, 6, 3));
            12
        } else {
            8
        };
        body.extend(buffer_atomic(op, 0, 5, srsrc, heap, true));
        let (_, ops) = super::super::shader::recording(|| build_cs(&body, heap));
        ops
    }

    fn after<'a>(ops: &'a [String], handle: &str) -> Vec<&'a str> {
        let at = ops.iter().position(|o| o == handle).unwrap_or_else(|| panic!("no {handle} in {ops:?}"));
        ops[at + 1..].iter().map(String::as_str).collect()
    }

    /// An atomic through a view the program picks from the heap is a typed
    /// one at the element where the host's table marks the slot's view as
    /// one of a 32-bit integer format (a typed view on the host, unsigned
    /// or signed as the table says), raw
    /// elsewhere; one through the table's view stays raw alone.
    #[test]
    fn heap_atomics_go_typed_through_integer_views_and_raw_elsewhere() {
        for (op, name) in [(0x32, "atomicBinOp.i32"), (0x31, "atomicCompareExchange.i32")] {
            let ops = atomic_ops(op, true);
            for handle in ["handle 0x100a 0x105", "handle 0x100a 0x104"] {
                let typed = after(&ops, handle);
                assert_eq!(typed.iter().find(|o| o.starts_with("atomic")), Some(&name), "{handle}: {ops:?}");
            }
            assert_eq!(ops.iter().filter(|o| *o == name).count(), 3, "two typed and a raw {name}: {ops:?}");
            assert!(ops.iter().any(|o| o == "handle 0x100b 0x0"), "the raw handle: {ops:?}");

            let ops = atomic_ops(op, false);
            assert!(!ops.iter().any(|o| o.starts_with("handle 0x100a")), "no typed handle: {ops:?}");
            assert_eq!(ops.iter().filter(|o| *o == name).count(), 1, "{ops:?}");
        }
    }

    /// Every view a program opens on an AMD card has the bound of the heap, and one it picks itself that of the title's slots, whichever parts of the
    /// clean-up it gets: cards were lost at reads past the heap's end.
    #[test]
    fn an_amd_cards_programs_bound_their_views_with_every_part_of_the_clean_up_on() {
        use super::super::shader::{TEST_VIEW_LIMITS, bounds_of_views};
        use super::super::{Radeon, TEST_LEAN_PARTS, TEST_RADEON, lean_part, lower::TEST_HOST_WAVE32};
        const LAST: u32 = 999_999;
        const TITLE: u32 = 606_782;
        let bounds = |parts: u32, heap: bool| {
            TEST_VIEW_LIMITS.set(Some((LAST, TITLE)));
            TEST_RADEON.set(Some(Radeon::Later));
            TEST_HOST_WAVE32.set(Some(false));
            TEST_LEAN_PARTS.set(Some(parts));
            let bounds = bounds_of_views(|| {
                atomic_ops(0x32, heap);
            });
            TEST_VIEW_LIMITS.set(None);
            TEST_RADEON.set(None);
            TEST_HOST_WAVE32.set(None);
            TEST_LEAN_PARTS.set(None);
            bounds
        };
        for parts in (0..7).map(|n| 1 << n).chain([0, lean_part::RADEON, u32::MAX]) {
            for heap in [false, true] {
                let bounds = bounds(parts, heap);
                assert!(!bounds.is_empty() && bounds.iter().all(|b| b.is_some_and(|b| b <= u64::from(LAST))), "parts {parts:#x}: {bounds:?}");
                assert_eq!(bounds.contains(&Some(u64::from(TITLE))), heap, "parts {parts:#x}: {bounds:?}");
            }
        }
    }

    /// Atomics through the table's view while the program also reads that view by its format: where the caller asks for it, as through a view
    /// picked from the heap; elsewhere, and without such a read, raw alone.
    #[test]
    fn counts_in_a_table_view_read_by_its_format_go_typed_where_asked() {
        let ops = |on: bool, by_format: bool| {
            let mut body = vec![vop1(0x001, 5, 129), vop1(0x001, 0, 135)];
            body.extend(buffer_atomic(0x32, 0, 5, 8, true, true));
            body.extend(mubuf(if by_format { 0x00 } else { 0x0C }, 6, 5, 8, true, 0));
            let was = STRIDE.replace(4);
            let (_, ops) = super::super::shader::recording(|| lower::with_typed_counts(on, || build_cs(&body, false)));
            STRIDE.set(was);
            ops
        };
        let atomics = |ops: &[String]| ops.iter().filter(|o| *o == "atomicBinOp.i32").count();
        let typed = ops(true, true);
        for handle in ["handle 0x100a 0x105", "handle 0x100a 0x104"] {
            assert_eq!(after(&typed, handle).iter().find(|o| o.starts_with("atomic")), Some(&"atomicBinOp.i32"), "{handle}: {typed:?}");
        }
        assert_eq!(atomics(&typed), 3, "two typed and a raw one: {typed:?}");
        for (on, by_format) in [(false, true), (true, false), (false, false)] {
            let raw = ops(on, by_format);
            assert_eq!(atomics(&raw), 1, "{on} {by_format}: {raw:?}");
            assert!(!raw.iter().any(|o| o == "handle 0x100a 0x105"), "{on} {by_format}: {raw:?}");
        }
    }

    /// On an Intel card every atomic of a table's buffer that the title declares with a format is a typed one where the host's view is one of 32-bit
    /// integers, whether or not the program reads it by the format. Elsewhere, and for a buffer declared without one, the program is what it was.
    #[test]
    fn an_intel_card_counts_in_typed_views_of_the_buffers_declared_with_a_format() {
        use super::super::{TEST_INTEL, typed_counts};
        // (add, umin, umax and or: all the title has in such buffers.)
        for op in [0x32u8, 0x36, 0x38, 0x3A] {
            let made = |intel: bool, declared: u128| {
                let mut body = vec![vop1(0x001, 5, 129), vop1(0x001, 0, 135)];
                body.extend(buffer_atomic(op, 0, 5, 8, true, true));
                TEST_INTEL.set(Some(intel));
                let _declared = typed_counts::enter_registers(declared);
                let was = STRIDE.replace(4);
                let (shader, ops) = super::super::shader::recording(|| build_cs(&body, false));
                (STRIDE.set(was), TEST_INTEL.set(None));
                (shader.dxil, ops)
            };
            let atomics = |ops: &[String]| ops.iter().filter(|o| *o == "atomicBinOp.i32").count();
            let (typed, ops) = made(true, 1);
            for handle in ["handle 0x100a 0x105", "handle 0x100a 0x104"] {
                assert_eq!(after(&ops, handle).iter().find(|o| o.starts_with("atomic")), Some(&"atomicBinOp.i32"), "{op:#x}, {handle}: {ops:?}");
            }
            assert_eq!(atomics(&ops), 3, "{op:#x}: two typed and a raw one: {ops:?}");
            // (The buffer is at register 0.)
            let (raw, ops) = made(false, 1);
            assert!(atomics(&ops) == 1 && !ops.iter().any(|o| o.starts_with("handle 0x100a")), "{op:#x}: {ops:?}");
            assert!(raw != typed && made(true, 0).0 == raw && made(true, 2).0 == raw && made(false, 0).0 == raw, "{op:#x}");
        }
    }

    /// In one program of an Intel card a wave adds to a buffer once for each place; an addition whose old value is read, any other atomic, any other program
    /// and any other card's are what they were.
    #[test]
    fn a_wave_adds_together_in_one_program_of_an_intel_card() {
        use super::super::{BINNED_RAYS, TEST_INTEL};
        if std::env::var_os("LEONIDA_NATIVE_SHADER_JOINED_ADDITIONS").is_some() {
            return;
        }
        const ADD: u8 = 0x32;
        let made = |intel, program, op, reads| {
            let _program = super::super::by_hash::enter_hash(program);
            let mut body = vec![vop1(0x001, 5, 128), vop1(0x001, 0, 135), vop1(0x001, 1, 131)];
            body.extend(buffer_atomic(op, 0, 5, 8, false, reads));
            TEST_INTEL.set(Some(intel));
            let (shader, ops) = super::super::shader::recording(|| build_cs(&body, false));
            TEST_INTEL.set(None);
            let of_waves: Vec<_> = ops.into_iter().filter(|o| o.starts_with("wave") || o.starts_with("atomic")).collect();
            (shader.dxil, of_waves)
        };
        let (dxil, joined) = made(true, BINNED_RAYS, ADD, false);
        assert_eq!(joined, ["waveReadLaneFirst.i32", "waveActiveOp.i32", "waveIsFirstLane", "atomicBinOp.i32"]);
        super::super::validator::Validator::load(None).unwrap().validate(&mut dxil.clone()).unwrap();
        for (program, op, reads) in [(BINNED_RAYS, ADD, true), (BINNED_RAYS, 0x3a, false), (BINNED_RAYS, 0x31, false), (BINNED_RAYS + 1, ADD, false)] {
            assert_eq!(made(true, program, op, reads).1.len(), 1, "{program:#x} {op:#x} {reads}");
        }
        let other = made(false, BINNED_RAYS, ADD, false);
        assert!(other.1.len() == 1 && other == made(false, 1, ADD, false), "another card's");
    }

    /// On an RX 9000 card the programs of the list ask for 64 lanes, in groups that fill such waves; no other program does, nor any on another card.
    #[test]
    fn some_programs_ask_for_whole_waves_on_an_rx_9000_alone() {
        use super::super::{Radeon, TEST_RADEON, WHOLE_WAVE_PROGRAMS, whole_waves};
        if std::env::var_os("LEONIDA_NATIVE_SHADER_WHOLE_WAVES").is_some() || lower::host_uses_wave32() {
            return;
        }
        let mut once = WHOLE_WAVE_PROGRAMS.to_vec();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), WHOLE_WAVE_PROGRAMS.len());
        for card in [None, Some(Radeon::Rdna2), Some(Radeon::Rdna3), Some(Radeon::Later)] {
            TEST_RADEON.set(card);
            let said = (WHOLE_WAVE_PROGRAMS.into_iter().all(whole_waves), whole_waves(1));
            let width = |hash: u64, threads| {
                let _program = super::super::by_hash::enter_hash(hash);
                let mut asked = None;
                build_cs_full(&[], false, threads, true, false, 0, None, |l| asked = l.wave_size);
                asked
            };
            let widths = [width(WHOLE_WAVE_PROGRAMS[0], [8, 8, 1]), width(WHOLE_WAVE_PROGRAMS[0], [8, 4, 1]), width(1, [8, 8, 1])];
            TEST_RADEON.set(None);
            assert_eq!(widths, [(card == Some(Radeon::Later)).then_some(64), None, None], "{card:?}");
            assert_eq!(said, (card == Some(Radeon::Later), false), "{card:?}");
        }
    }

    /// Which way a count goes by the view's mark: where it is one of whole numbers the typed one of its sign, else the raw one. (No run on the cards here
    /// tells them apart: they take a raw count through a typed view as well.)
    #[test]
    fn a_marked_view_is_counted_in_by_the_typed_way() {
        use super::super::{TEST_INTEL, typed_counts};
        let mut body = vec![vop1(0x001, 5, 129), vop1(0x001, 0, 135)];
        body.extend(buffer_atomic(0x32, 0, 5, 8, true, true));
        TEST_INTEL.set(Some(true));
        let _declared = typed_counts::enter_registers(1);
        let was = STRIDE.replace(4);
        let (_, placed) = super::super::shader::placing(|| build_cs(&body, false));
        (STRIDE.set(was), TEST_INTEL.set(None));
        let of = |block: usize| placed.iter().filter(move |(b, _)| *b == block).map(|(_, what)| what.as_str()).collect::<Vec<_>>();
        let goes = |what: &str| {
            let mut to = what.strip_prefix("branch ")?.split(' ').map(|n| n.parse::<usize>().unwrap());
            Some((to.next()?, to.next()?))
        };
        // The branch one side of which counts by itself is the one by the mark; the other side branches by the sign.
        let counts = |block: usize| of(block).contains(&"atomicBinOp.i32");
        let marks: Vec<_> = placed.iter().filter_map(|(_, what)| goes(what)).filter(|&(on, off)| counts(on) != counts(off)).collect();
        assert_eq!(marks.len(), 1, "{placed:?}");
        let (typed, raw) = marks[0];
        assert!(counts(raw) && !of(raw).iter().any(|what| what.starts_with("handle 0x100a")), "the raw way: {placed:?}");
        let (signed, unsigned) = of(typed).iter().find_map(|what| goes(what)).expect("a branch by the sign");
        for (block, handle) in [(signed, "handle 0x100a 0x104"), (unsigned, "handle 0x100a 0x105")] {
            assert!(counts(block) && of(block).contains(&handle), "{handle}: {placed:?}");
        }
    }

    /// What stands in the heap for the buffer the title counts in, [`ELEMENTS`] dwords long.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Counted {
        /// The renderer's view of a `RWBuffer<uint>` (or, signed, `<int>`), with the word its list of strides has for it.
        Typed { signed: bool },
        /// A raw view of all of it.
        Raw,
        /// A raw view of its first quarter: all that an Arc B580 reached of it with raw atomics through the typed view.
        Quarter,
    }
    const ELEMENTS: u32 = 64;

    /// Runs `shader` once for each (element, value) of `cases` on one buffer, which begins as `first` everywhere and is the table's second descriptor, seen
    /// as `view`. The buffer at the end, and what each run stored through the table's first (the counter's value before).
    fn counted(host: &Host, shader: &HostShader, view: Counted, first: u32, cases: &[[u32; 2]]) -> Result<(Vec<u32>, Vec<u32>), String> {
        let (root, pso) = host.compute_pipeline(shader)?;
        let device = &host.device;
        let of = |e: windows::core::Error| e.to_string();
        let upload = |size: u64, words: &[(usize, u32)]| {
            let b = buffer(device, size, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut p = std::ptr::null_mut();
            // SAFETY: memory of `size` bytes, mapped, and each word inside it.
            unsafe {
                b.Map(0, None, Some(&mut p)).unwrap();
                std::ptr::write_bytes(p.cast::<u8>(), 0, size as usize);
                words.iter().for_each(|&(at, word)| p.cast::<u32>().add(at).write(word));
                b.Unmap(0, None);
            }
            b
        };
        let size = u64::from(4 * ELEMENTS);
        // SAFETY: D3D12 calls on live objects with valid descriptions; the list's resources outlive its execution (waited for below).
        unsafe {
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).map_err(of)?;
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(of)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).map_err(of)?;
            let before = buffer(device, 256, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            let counts = buffer(device, size, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COPY_DEST);
            let begin = upload(size, &(0..ELEMENTS as usize).map(|n| (n, first)).collect::<Vec<_>>());
            let back = buffer(device, size + 4 * cases.len() as u64, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let (zeros, lists) = (upload(1 << 16, &[]), upload(256, &[(1, 1)]));
            let word = match view {
                Counted::Typed { signed } => 4 | super::super::shader::VIEW_INTEGER | if signed { super::super::shader::VIEW_SIGNED } else { 0 },
                Counted::Raw | Counted::Quarter => 4,
            };
            let strides = upload(1 << 16, &[(1, word)]);
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 2,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(of)?;
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let raw = |of: u32| (DXGI_FORMAT_R32_TYPELESS, of, D3D12_BUFFER_UAV_FLAG_RAW);
            let seen = match view {
                Counted::Typed { signed } => (if signed { DXGI_FORMAT_R32_SINT } else { DXGI_FORMAT_R32_UINT }, ELEMENTS, D3D12_BUFFER_UAV_FLAG_NONE),
                Counted::Raw => raw(ELEMENTS),
                Counted::Quarter => raw(ELEMENTS / 4),
            };
            for (slot, resource, (format, elements, flags)) in [(0, &before, raw(64)), (1, &counts, seen)] {
                let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Buffer: D3D12_BUFFER_UAV { NumElements: elements, Flags: flags, ..Default::default() } },
                };
                let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + slot * step };
                device.CreateUnorderedAccessView(resource, None, Some(&desc), at);
            }
            let (writes, copies) = (D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
            list.CopyBufferRegion(&counts, 0, &begin, 0, size);
            list.ResourceBarrier(&[transition(&counts, D3D12_RESOURCE_STATE_COPY_DEST, writes)]);
            list.SetDescriptorHeaps(&[Some(heap.clone())]);
            list.SetComputeRootSignature(&root);
            list.SetPipelineState(&pso);
            let kinds = [(&shader.root_cbvs, 0u8), (&shader.root_srvs, 1), (&shader.root_uavs, 2)];
            let mut views: Vec<(u8, u8)> = kinds.into_iter().flat_map(|(slots, kind)| slots.iter().map(move |&slot| (slot, kind))).collect();
            views.sort_unstable();
            views.dedup();
            let mut scratch = Vec::new();
            for (param, &(slot, kind)) in (1u32..).zip(&views) {
                let of = match slot {
                    super::super::SLOT_TABLES => &lists,
                    super::super::SLOT_STRIDES => &strides,
                    _ => &zeros,
                };
                match kind {
                    0 => list.SetComputeRootConstantBufferView(param, zeros.GetGPUVirtualAddress()),
                    1 => list.SetComputeRootShaderResourceView(param, of.GetGPUVirtualAddress()),
                    _ => {
                        let b = buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, writes);
                        list.SetComputeRootUnorderedAccessView(param, b.GetGPUVirtualAddress());
                        scratch.push(b);
                    }
                }
            }
            for (n, case) in cases.iter().enumerate() {
                let mut words = vec![0u32; shader.user_data_dwords().max(1) as usize];
                for u in &shader.user_data {
                    words[u.index as usize] = match (u.root, u.slot) {
                        (RootType::Constants, 0) => case.get(u.dword as usize).copied().unwrap_or(0),
                        (RootType::Table, 1) | (RootType::Other(crate::emit::USER_ZERO), 0) => 0,
                        other => return Err(format!("unexpected user data {other:?}")),
                    };
                }
                list.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
                list.Dispatch(1, 1, 1);
                let all = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
                list.ResourceBarrier(&[all, transition(&before, writes, copies)]);
                list.CopyBufferRegion(&back, size + 4 * n as u64, &before, 0, 4);
                list.ResourceBarrier(&[transition(&before, copies, writes)]);
            }
            list.ResourceBarrier(&[transition(&counts, writes, copies)]);
            list.CopyBufferRegion(&back, 0, &counts, 0, size);
            list.Close().map_err(of)?;
            queue.ExecuteCommandLists(&[Some(list.cast().map_err(of)?)]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(of)?;
            queue.Signal(&fence, 1).map_err(of)?;
            let start = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                device.GetDeviceRemovedReason().map_err(|e| format!("device removed: {e}"))?;
                if start.elapsed().as_secs() > 60 {
                    return Err("the dispatches did not complete".to_owned());
                }
                std::thread::yield_now();
            }
            let mut p = std::ptr::null_mut();
            back.Map(0, None, Some(&mut p)).map_err(of)?;
            let mut out = std::slice::from_raw_parts(p.cast::<u32>(), ELEMENTS as usize + cases.len()).to_vec();
            back.Unmap(0, None);
            let old = out.split_off(ELEMENTS as usize);
            Ok((out, old))
        }
    }

    /// The Intel form of a program that counts leaves the memory the console leaves, and gives back what the counter held, through the renderer's typed view,
    /// unsigned or signed, and through a raw one. On a card made up after the Arc B580, which keeps the first quarter of the raw counts alone, every other
    /// card's form loses the rest, and the Intel form, which counts through the typed view beside it, none.
    #[test]
    fn typed_counts_leave_the_memory_raw_ones_leave_and_lose_none_on_a_card_that_keeps_a_quarter() {
        use super::super::{TEST_INTEL, typed_counts};
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        type Op = fn(u32, u32) -> u32;
        let ops: [(u8, u32, Op); 4] = [(0x32, 0, u32::wrapping_add), (0x36, u32::MAX, u32::min), (0x38, 0, u32::max), (0x3A, 0, |a, b| a | b)];
        let mut seed = 0x2912u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 7
        };
        let cases: Vec<[u32; 2]> = (0..400).map(|_| [next() % ELEMENTS, next() << (next() % 8)]).collect();
        let mut ran = 0;
        for (label, warp) in [("hardware", false), ("WARP", true)] {
            let host = match device(warp) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("{label}: {e}; skipped");
                    continue;
                }
            };
            for (op, first, does) in ops {
                let made = |intel: bool| {
                    // s13 = 32, the table's second descriptor; v0 = the value (s1); the counter at element v1 (s0). What it held goes to v0.
                    let mut body = vec![s_mov_b32(13, 128 + 32)];
                    body.extend(s_load_dwordx4_at(12, 4, 13));
                    body.push(vop1(0x001, 0, 256 + 2));
                    body.extend(buffer_atomic(op, 0, 1, 12, true, true));
                    TEST_INTEL.set(Some(intel));
                    let _declared = typed_counts::enter_registers(1);
                    let was = STRIDE.replace(4);
                    let shader = build_cs_with_table_entry(&body, false, Some(8), |_| ());
                    (STRIDE.set(was), TEST_INTEL.set(None));
                    shader
                };
                // The processor's own: all of it, or of the first quarter alone, where a lost count gives 0 back.
                let right = |kept: u32| {
                    let mut memory = vec![first; ELEMENTS as usize];
                    let old: Vec<u32> = cases
                        .iter()
                        .map(|&[at, value]| match memory.get_mut(at as usize).filter(|_| at < kept) {
                            Some(word) => std::mem::replace(word, does(*word, value)),
                            None => 0,
                        })
                        .collect();
                    (memory, old)
                };
                let (typed, raw) = (made(true), made(false));
                let run = |shader, view| counted(&host, shader, view, first, &cases).unwrap_or_else(|e| panic!("{label}, {op:#x}, {view:?}: {e}"));
                let all = right(ELEMENTS);
                for view in [Counted::Typed { signed: false }, Counted::Typed { signed: true }, Counted::Raw] {
                    // (An unsigned smaller or larger one through a signed view is no operation Direct3D has. The title has neither.)
                    if view == (Counted::Typed { signed: true }) && matches!(op, 0x36 | 0x38) {
                        continue;
                    }
                    assert!(run(&typed, view) == all, "{label}, {op:#x}: the Intel form through {view:?}");
                }
                assert!(run(&raw, Counted::Raw) == all, "{label}, {op:#x}: the others' form");
                let lost = run(&raw, Counted::Quarter);
                assert!(lost == right(ELEMENTS / 4) && lost != all, "{label}, {op:#x}: the made-up card");
            }
            eprintln!("{label}: {} counts of each of four kinds, the same memory and the same old values", cases.len());
            ran += 1;
        }
        assert!(ran > 0, "no SM 6.6 device");
    }

    #[test]
    fn scoped_reachability_witness() {
        let plain: Vec<u32> = Vec::new();
        let skip32 = per_lane_skip();
        let skip64 = per_lane_skip64();
        // `v_mbcnt_lo_u32_b32 v1, -1, 0`: crosses 32-lane halves so wave64>32 on a
        // wave32 host enters split-wave lowering and calls `own_bits::find`.
        let cross_half = [0xD765_0001u32, 193 | (128 << 9)];
        let mut saw_own_positive = false;
        for wave64 in [false, true] {
            let skip = if wave64 { &skip64 } else { &skip32 };
            let bodies: [(&str, &[u32]); 3] = [
                ("plain", &plain),
                ("per_lane_skip", skip),
                ("cross_half", &cross_half),
            ];
            for threads in [32u32, 64, 128] {
                for host_wave32 in [false, true] {
                    for (label, body) in bodies {
                        super::super::own_bits::FIND_HITS.set(0);
                        super::super::alike::FIND_HITS.set(0);
                        lower::rayquery::SYNTHETIC_HITS.set(0);
                        let was = lower::TEST_HOST_WAVE32.replace(Some(host_wave32));
                        let _ = build_cs_with(body, false, [threads, 1, 1], wave64, true);
                        lower::TEST_HOST_WAVE32.set(was);

                        let program = NativeProgram {
                            stage: HwStage::Cs,
                            wave64,
                            vgprs: 8,
                            layout: Vec::new(),
                            used: Vec::new(),
                            io: StageIo::Cs(ComputeIo { rsrc2: 0, threads: [threads, 1, 1] }),
                            code: Vec::new(),
                        };
                        let gate13 = super::super::by_hash::tag13_gate(&program, host_wave32);
                        let own_hits = super::super::own_bits::FIND_HITS.get();
                        let alike_hits = super::super::alike::FIND_HITS.get();
                        let syn_hits = lower::rayquery::SYNTHETIC_HITS.get();
                        assert!(
                            own_hits == 0 || gate13,
                            "own_bits ran without tag 13 gate ({label}, wave64={wave64}, threads={threads}, host32={host_wave32})"
                        );
                        if own_hits > 0 {
                            saw_own_positive = true;
                        }
                        assert_eq!(alike_hits, 0, "alike ran for unlisted shader");
                        assert_eq!(syn_hits, 0, "synthetic ran for unlisted shader");
                    }
                }
            }
        }
        assert!(saw_own_positive, "expected at least one wave64>32 on wave32-host case to run own_bits::find");
    }

    /// Two counters in group memory whose old values the program reads: in one host wave of
    /// lane pairs, with no meeting of two halves between them, on a host of 32-lane waves. One
    /// counter alone keeps the two host waves.
    #[test]
    fn several_group_counters_are_taken_in_one_order_of_the_lanes() {
        let two = [
            0x7E0A_0280, // v_mov_b32 v5, 0
            0xD880_0008,
            0x0600_0005, // ds_add_rtn_u32 v6, v5, v0 offset:8
            0xD880_000C,
            0x0700_0005, // ds_add_rtn_u32 v7, v5, v0 offset:12
            0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
            0x4A00_0F06, // v_add_nc_u32 v0, v6, v7
        ];
        let one = [two[0], two[1], two[2], two[5], 0x7E00_0306]; // v_mov_b32 v0, v6
        let build = |body: &[u32], host_wave32| {
            let was = lower::TEST_HOST_WAVE32.replace(Some(host_wave32));
            let shader = build_cs_full(body, false, [64, 1, 1], true, true, 1, None, |_| {});
            lower::TEST_HOST_WAVE32.set(was);
            shader
        };
        assert_eq!(build(&two, true).lds_meetings, [0, 0], "paired");
        assert!(build(&one, true).lds_meetings[0] > 0, "two host waves");
        assert_eq!(build(&two, false).lds_meetings, [0, 0], "one wave of 64");
    }
}
