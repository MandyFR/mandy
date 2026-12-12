//! Typed buffer accesses as the console's buffer unit makes them, after
//! cool_fox 9a6c829d6 (whose `valu_tests` these follow):
//!
//! - Normalized buffer codes load as the float nearest their quotient
//!   (`lower.rs` `norm_quotient`, `exact_norm`; VIctory da82e444). The
//!   method itself is checked for every code of every width it takes, on
//!   the CPU, by a model of the emitted arithmetic (`u32` integers,
//!   conversions of integers below 2^24 to `f32`).
//! - d16 data through a typed view of an integer format the program picks
//!   from the view heap keeps its 16 bits (`lower.rs` `integer_view`,
//!   `shader.rs` `VIEW_INTEGER`; VIctory 4243a96a).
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
mod gpu {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::core::Interface;

    use super::super::host::Host;
    use super::super::{HostShader, lower, validator};
    use crate::native::{ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource};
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
    fn build_valu_cs(body: &[u32]) -> HostShader {
        build_cs(body, false)
    }

    /// [`build_valu_cs`], with `heap` the view heap's address in `s6` (a
    /// `ResourceHeap` parameter; the body sets `s7`), for descriptors the
    /// body picks from it.
    fn build_cs(body: &[u32], heap: bool) -> HostShader {
        build_cs_full(body, heap, [1, 1, 1], false, false, None, |_| {})
    }

    /// [`build_cs`] for `threads`, a wave64 program with `wave64`; `emitted`: through
    /// [`super::super::emit`] (its retries included, such as taking per-lane branches
    /// wave-wide), else lowered once.
    fn build_cs_with(body: &[u32], heap: bool, threads: [u32; 3], wave64: bool, emitted: bool) -> HostShader {
        build_cs_full(body, heap, threads, wave64, emitted, None, |_| {})
    }

    fn build_cs_with_table_entry(
        body: &[u32],
        heap: bool,
        extra_view: Option<(u32, ResourceType)>,
        check: impl FnOnce(&lower::Lowered),
    ) -> HostShader {
        build_cs_full(body, heap, [1, 1, 1], false, false, extra_view, check)
    }

    fn build_cs_full(
        body: &[u32],
        heap: bool,
        threads: [u32; 3],
        wave64: bool,
        emitted: bool,
        extra_view: Option<(u32, ResourceType)>,
        check: impl FnOnce(&lower::Lowered),
    ) -> HostShader {
        let mut words = vec![s_mov_b32(5, 0x80)];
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
            used: vec![UsedResource {
                kind: ResourceType::Uav,
                root: RootType::Table,
                table_offset_dwords: 0,
                lower_bound: 0,
                stride: 0,
                dwords: 4,
                user_data: 4,
                slot: 1,
            }],
            io: StageIo::Cs(ComputeIo {
                rsrc2: 5 << 1, // 5 user SGPRs: s0..s4
                threads,
            }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        if let Some((table_offset_dwords, kind)) = extra_view {
            native.used.push(UsedResource { table_offset_dwords, kind, ..native.used[0] });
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
                rsrc2: 8 << 1, // 8 user SGPRs: s0..s7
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
            slot_views: l.slot_views,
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
    fn scalar_table_srv_reads_at_computed_offsets_take_a_bounded_view_by_hash() {
        use super::super::by_hash::{Lowering, enter_lowering};

        let mut descriptor = s_load_dwordx4(12, 4);
        descriptor[1] |= 32; // table slot 1, entry 1
        // s_buffer_load_dwordx2 s[16:17], s[12:15], immediate 8 or register s0.
        for listed in [false, true] {
            let _lowering = enter_lowering(Lowering {
                bounded_scalar_reads: listed,
                ..Lowering::default()
            });
            for (offset, computed) in [((125 << 25) | 8, false), (0, true)] {
                let mut body = descriptor.to_vec();
                body.extend([0xf424_0406, offset]);
                body.push(vop1(0x001, 0, sgpr(17)));
                build_cs_with_table_entry(&body, false, Some((8, ResourceType::Srv)), |lowered| {
                    // Only a read the code places may pass the view's end, and only a
                    // program `by_hash` names is bound by it: every other keeps the heap form.
                    assert_eq!(
                        lowered.slot_views.contains(&(1, 1)),
                        listed && computed,
                        "listed {listed}, computed {computed}"
                    );
                });
                build_cs_with_table_entry(&body, false, Some((8, ResourceType::Cbv)), |lowered| {
                    assert!(!lowered.slot_views.contains(&(1, 1)));
                });
            }
        }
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
            build_cs_with_table_entry(&body, false, Some((480, ResourceType::Uav)), |lowered| {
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

    /// One GPU test at a time (several at once on WARP have hung or
    /// crashed the test process in cool_fox's runs).
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn device(warp: bool) -> Result<Host, String> {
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

    /// [`run`] on the hardware adapter and WARP (those there are), checking
    /// each result with `check(backend, case, result)`.
    fn run_cases(shader: &HostShader, cases: &[[u32; 4]], check: impl FnMut(&str, [u32; 4], u32)) {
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

    mod host_float_tests {
        use super::*;

        struct ResetFloatBits(Option<u32>);
        impl Drop for ResetFloatBits {
            fn drop(&mut self) {
                crate::emit::lower::set_test_host_float_bits(self.0);
            }
        }

        fn with_float_bits<R>(bits: u32, f: impl FnOnce() -> R) -> R {
            let prev = crate::emit::lower::set_test_host_float_bits(Some(bits));
            let _guard = ResetFloatBits(prev);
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
            assert_ne!(base_w32, nv_w32, "wave32 NVIDIA with LEONIDA_HOST_FLOAT must emit optimized DXIL");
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
            used: vec![used(0), used(8)],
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
    /// `LEONIDA_TEST_GBV` is set: then an error if either cannot be turned on or the device has no
    /// info queue (no debug layer on it), rather than a device without them.
    fn checked_device(warp: bool) -> Result<Host, String> {
        let gbv = std::env::var_os("LEONIDA_TEST_GBV").is_some();
        if gbv {
            // SAFETY: a plain D3D12 call with a valid out pointer, before any device is made.
            unsafe {
                let mut debug: Option<ID3D12Debug1> = None;
                D3D12GetDebugInterface(&mut debug)
                    .map_err(|e| format!("LEONIDA_TEST_GBV: no debug interface: {}", e.message()))?;
                let d = debug.ok_or("LEONIDA_TEST_GBV: no ID3D12Debug1 for GPU-based validation")?;
                d.EnableDebugLayer();
                d.SetEnableGPUBasedValidation(true);
            }
        }
        let host = device(warp)?;
        if gbv {
            host.device
                .cast::<ID3D12InfoQueue>()
                .map_err(|e| format!("LEONIDA_TEST_GBV: the device has no info queue: {}", e.message()))?;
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

    /// Lanes 0..7 of a wave of 32 load the table's second descriptor in a region the others
    /// skip (`s_and_saveexec` of `v_cmp_gt_u32 8, v0`, `s_cbranch_execz`), and after the join
    /// every lane stores 1 at byte `4 * (lane + 1)` through `s[8:11]`. On the console the
    /// region's scalar load runs once for the wave, so every lane stores through the second
    /// view. Per backend (hardware, WARP): the view each lane stored through. With
    /// `LEONIDA_TEST_GBV` (the debug layer and GPU-based validation) the hardware backend must run
    /// and the debug layer must report no corruption, error or warning; WARP may refuse the
    /// console's wave size.
    #[test]
    fn lanes_that_skipped_a_region_store_through_the_descriptor_it_loaded() {
        let gbv = std::env::var_os("LEONIDA_TEST_GBV").is_some();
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
            let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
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
                Err(e) if gbv => panic!("{backend}: LEONIDA_TEST_GBV: {e}"),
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
            assert!(ran.contains(&"hardware"), "LEONIDA_TEST_GBV: the hardware backend did not run ({})", skipped.join("; "));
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

    /// Buffer accesses past the end of a view the program picks from the view heap, translated
    /// with the clamp of their offsets and indices off (`shader::unclamped_heap_views`, tests
    /// only), so that what the host's own bounds checks do with them shows: loads read zeros,
    /// stores and atomics write nothing (inside the views, before and after them in their
    /// buffer, nor in another buffer), and the device stays. On the hardware adapter and WARP,
    /// each case (access, width, offset or index, adapter) on a device of its own, so that one
    /// case that reads wrong, removes its device or fails never hides the others: every case's
    /// outcome (OK, WRONG, DEVICE REMOVED, FAILED) is a row of one table per test, printed at
    /// its end, and the test then asserts that every row is OK. Run alone:
    /// `cargo test -p leonida-shader --target x86_64-pc-windows-msvc --lib --
    /// --ignored --test-threads=1 --nocapture heap_bounds::`.
    ///
    /// What D3D promises (quoted from the specifications and the shader model 5 reference):
    /// - A view picked from the heap is volatile: "the descriptor and data for a resource or
    ///   sampler created from `ResourceDescriptorHeap` [...] must both be considered volatile -
    ///   equivalent to `DESCRIPTORS_VOLATILE | DATA_VOLATILE`" (HLSL SM 6.6 Dynamic Resources,
    ///   "Descriptor and Data Volatility"). Without `DESCRIPTORS_VOLATILE`, "Out of bounds
    ///   accesses to any Buffer views [...] are invalid and produce undefined results, including
    ///   possible device reset" (Resource Binding, "Descriptor Range Flags").
    /// - Root views have no bounds: "Root descriptors don't support any out of bounds checking"
    ///   (the same section), "it is up to the application to stay within the bounds of the
    ///   underlying allocation" ("Using Descriptors Directly in the Root Arguments").
    /// - `ld_raw`: "Out of bounds addressing on u#/t# of any given 32-bit component returns 0
    ///   for that component." `store_raw`: "nothing is written to the out of bounds memory; any
    ///   part that is in bounds is written correctly." `ld` (and `ld_uav_typed`, "the same as
    ///   the ld instruction"): "returns 0 in all non-missing components of the format".
    ///   `store_uav_typed`: "Out of bounds addressing means nothing gets written to memory."
    ///   `imm_atomic_iadd`, `imm_atomic_cmp_exch`: "Out of bounds addressing on u# causes
    ///   nothing to be written to memory" (unless the view is structured and the byte offset
    ///   in the structure is what is out of bounds: the host's buffer views are raw), and
    ///   "causes an undefined result to be returned to the shader": what an atomic past the
    ///   view returns is shown, not checked.
    mod heap_bounds {
        use super::*;
        use crate::emit::shader::{recording, unclamped_heap_views};
        use crate::emit::{SLOT_STRIDES, VIEW_INTEGER};

        /// The data buffer's bytes; the views show `VIEW_BYTES` of them from `VIEW_START`.
        const DATA_BYTES: u32 = 4096;
        const VIEW_START: u32 = 1024;
        const VIEW_BYTES: u32 = 256;
        /// Elements of the typed views of `R32G32B32A32_FLOAT` (16 bytes each).
        const ELEMENTS: u32 = VIEW_BYTES / 16;
        /// Heap slots: the table's raw view of the results, then views of the data buffer's
        /// bytes `VIEW_START..VIEW_START + VIEW_BYTES` (raw: read, written; `R32G32B32A32_FLOAT`:
        /// read, written; `R32_UINT`, written, which the table of strides marks a 32-bit integer
        /// view), last a raw view of the whole other buffer, which no program addresses.
        const SLOT_OUT: u32 = 0;
        const SLOT_RAW_READ: u32 = 1;
        const SLOT_RAW_WRITE: u32 = 2;
        const SLOT_TYPED_READ: u32 = 3;
        const SLOT_TYPED_WRITE: u32 = 4;
        const SLOT_UINT: u32 = 5;
        const SLOT_OTHER: u32 = 6;
        const SLOTS: u32 = 7;
        /// What every program stores at byte 0 of its results (`v0`): it ran.
        const RAN: u32 = 0x600D_F00D;
        /// `v4..v7` before the access: what a load leaves where it loads nothing, what a store
        /// writes.
        const MARK: [u32; 4] = [0x3F80_00A0, 0x3F80_00A1, 0x3F80_00A2, 0x3F80_00A3];
        /// What `buffer_atomic_add` adds; what `buffer_atomic_cmpswap` swaps in.
        const ADD: u32 = 0x10;
        const NEW: u32 = 0x3F80_00B0;
        /// Byte offsets past the views: at and just after their end, around 2^31, and up to
        /// just below 2^32 (an offset computed below 0).
        const PAST_BYTES: [u32; 8] = [
            VIEW_BYTES,
            VIEW_BYTES + 4,
            0x7FFF_FFC0,
            0x7FFF_FFFC,
            0x8000_0000,
            0xC000_0000,
            0xFFFF_FFF0,
            0xFFFF_FFFC,
        ];
        /// Byte offsets at which `width` dwords lie across the views' end: the last 1, 2 or 3
        /// dwords of the views, and the rest past them (none for one dword). A typed element
        /// is whole: inside a view or past it, never across.
        fn straddling(width: u32) -> impl Iterator<Item = u32> {
            (1..width).map(|k| VIEW_BYTES - 4 * k)
        }

        /// Element indices past the typed views.
        const PAST_ELEMENTS: [u32; 6] = [
            ELEMENTS,
            ELEMENTS + 1,
            0x07FF_FFFF,
            0x0800_0000,
            0x8000_0000,
            0xFFFF_FFFF,
        ];

        /// The data buffer's dword `k` before each case: normal floats, all different, none 0.
        fn data_word(k: u32) -> u32 {
            0x4100_0000 | k << 4
        }

        /// The other buffer's dword `k`.
        fn other_word(k: u32) -> u32 {
            0x4200_0000 | k << 4
        }

        /// The data buffer's dword at byte `at` of the views.
        fn view_word(at: u32) -> u32 {
            data_word((VIEW_START + at) / 4)
        }

        /// The data buffer's dwords before each case.
        fn initial() -> Vec<u32> {
            (0..DATA_BYTES / 4).map(data_word).collect()
        }

        /// MUBUF `op vdata, vaddr, s[srsrc:srsrc+3], 0 offen [glc]`: the byte in `vaddr`.
        const fn mubuf_offen(op: u8, vdata: u8, vaddr: u8, srsrc: u8, glc: bool) -> [u32; 2] {
            let [w0, w1] = mubuf(op, vdata, vaddr, srsrc, false, 0);
            [w0 | 1 << 12 | (glc as u32) << 14, w1]
        }

        /// `v_mov_b32 v<vdst>, literal`.
        const fn v_mov_literal(vdst: u8, literal: u32) -> [u32; 2] {
            [vop1(0x001, vdst, 255), literal]
        }

        /// A one-thread program for the cases below (root constants `[offset or index, value,
        /// 0, 32 * heap slot]`, in `v1..v4`): `s[12:15]` the descriptor at byte `s3` of the view
        /// heap, `v0` = [`RAN`], `v4..v7` = [`MARK`], then `access`, then `v4..v7` stored at
        /// byte 16 of the table's view (and `v0` at byte 0, [`build_cs`]). Translated with the
        /// clamps of heap-view accesses off. Its translation by default has exactly `accesses`
        /// clamps more: those of the program's accesses through heap views, the two stores of
        /// the results among them. Root-view reads (the host's tables) keep theirs.
        fn program(access: &[u32], accesses: usize) -> HostShader {
            let mut body = vec![s_mov_b32(7, 0x80)];
            body.extend(s_load_dwordx4_at(12, 6, 3));
            body.extend(v_mov_literal(0, RAN));
            for (k, mark) in (4u8..).zip(MARK) {
                body.extend(v_mov_literal(k, mark));
            }
            body.extend_from_slice(access);
            // buffer_store_dwordx4 v[4:7], off, s[8:11], 0 offset:16
            body.extend(mubuf(0x1E, 4, 0, 8, false, 16));
            let clamps = |ops: &[String]| ops.iter().filter(|o| *o == "binary.i32").count();
            let (clamped, by_default) = recording(|| build_cs(&body, true));
            let (unclamped, ops) = {
                let _unclamped = unclamped_heap_views();
                recording(|| build_cs(&body, true))
            };
            assert_eq!(
                clamps(&by_default),
                clamps(&ops) + accesses,
                "the clamps the test switch takes out"
            );
            assert!(
                clamped.dxil != unclamped.dxil,
                "the test switch left the translation as it was"
            );
            unclamped
        }

        /// `buffer_load_dword`, `_dwordx2` or `_dwordx4 v4.., v1, s[12:15], 0 offen`.
        fn raw_load(width: u32) -> HostShader {
            let op = match width {
                1 => 0x0C,
                2 => 0x0D,
                _ => 0x0E,
            };
            program(&mubuf_offen(op, 4, 1, 12, false), 3)
        }

        /// `buffer_store_dword`, `_dwordx2` or `_dwordx4 v4.., v1, s[12:15], 0 offen`.
        fn raw_store(width: u32) -> HostShader {
            let op = match width {
                1 => 0x1C,
                2 => 0x1D,
                _ => 0x1E,
            };
            program(&mubuf_offen(op, 4, 1, 12, false), 3)
        }

        /// `buffer_load_format_xyzw v[4:7], v1, s[12:15], 0 idxen`.
        fn typed_load() -> HostShader {
            program(&mubuf(0x03, 4, 1, 12, true, 0), 3)
        }

        /// `buffer_store_format_xyzw v[4:7], v1, s[12:15], 0 idxen`.
        fn typed_store() -> HostShader {
            program(&mubuf(0x07, 4, 1, 12, true, 0), 3)
        }

        /// `buffer_atomic_add v4, v1, s[12:15], 0 offen glc`, `v4` = [`ADD`]. Through a view the
        /// table of strides marks a 32-bit integer one a typed atomic at the element (the byte
        /// over 4), through any other a raw one: three atomics through heap views, one taken.
        fn atomic_add() -> HostShader {
            let mut access = v_mov_literal(4, ADD).to_vec();
            access.extend(mubuf_offen(0x32, 4, 1, 12, true));
            program(&access, 5)
        }

        /// `buffer_atomic_cmpswap v[4:5], v1, s[12:15], 0 offen glc`: `v4` = [`NEW`], `v5` the
        /// value compared (`v2`, root constant 1). As [`atomic_add`], three atomics.
        fn atomic_cmpswap() -> HostShader {
            let mut access = v_mov_literal(4, NEW).to_vec();
            access.push(vop1(0x001, 5, vgpr(2)));
            access.extend(mubuf_offen(0x31, 4, 1, 12, true));
            program(&access, 5)
        }

        /// The programs translate (validated where `dxil.dll` is), each without the clamps of
        /// its heap-view accesses and with those of its root-view reads ([`program`] checks
        /// both). No device: this one is not ignored.
        #[test]
        fn heap_bounds_programs_lose_only_their_heap_view_clamps() {
            for width in [1, 2, 4] {
                raw_load(width);
                raw_store(width);
            }
            typed_load();
            typed_store();
            atomic_add();
            atomic_cmpswap();
        }

        /// What one case left: the results' first 8 dwords (`v0` at 0, `v4..v7` at 4..8) and
        /// the data buffer.
        #[derive(Clone)]
        struct Left {
            out: [u32; 8],
            data: Vec<u32>,
        }

        /// A D3D error's code and message.
        fn hresult(e: &windows::core::Error) -> String {
            format!("{:#010x} {}", e.code().0 as u32, e.message())
        }

        /// The error of a call that failed (`what`): the device's removal if it was removed,
        /// which is then what failed.
        fn removed_or(device: &ID3D12Device, what: String) -> RunError {
            // SAFETY: a plain call on a live device.
            match unsafe { device.GetDeviceRemovedReason() } {
                Err(e) => RunError::Removed(hresult(&e)),
                Ok(()) => RunError::Other(what),
            }
        }

        /// A buffer as [`buffer`] makes it, or why not (a removed device fails here, and must
        /// not panic).
        fn make_buffer(
            device: &ID3D12Device,
            bytes: u64,
            heap: D3D12_HEAP_TYPE,
            state: D3D12_RESOURCE_STATES,
        ) -> Result<ID3D12Resource, RunError> {
            let props = D3D12_HEAP_PROPERTIES {
                Type: heap,
                ..Default::default()
            };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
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
            unsafe {
                device.CreateCommittedResource(
                    &props,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    state,
                    None,
                    &mut r,
                )
            }
            .map_err(|e| removed_or(device, format!("CreateCommittedResource: {}", hresult(&e))))?;
            r.ok_or_else(|| RunError::Other("CreateCommittedResource gave no buffer".to_owned()))
        }

        /// An upload buffer holding `words`.
        fn filled(device: &ID3D12Device, words: &[u32]) -> Result<ID3D12Resource, RunError> {
            let b = make_buffer(
                device,
                4 * words.len() as u64,
                D3D12_HEAP_TYPE_UPLOAD,
                D3D12_RESOURCE_STATE_GENERIC_READ,
            )?;
            // SAFETY: the mapping covers the buffer's whole length; written, then unmapped.
            unsafe {
                let mut p = std::ptr::null_mut();
                b.Map(0, None, Some(&mut p))
                    .map_err(|e| removed_or(device, format!("Map: {}", hresult(&e))))?;
                std::ptr::copy_nonoverlapping(words.as_ptr(), p.cast::<u32>(), words.len());
                b.Unmap(0, None);
            }
            Ok(b)
        }

        /// The description of `host`'s adapter.
        fn adapter_name(host: &Host) -> String {
            // SAFETY: plain DXGI calls with the device's own adapter LUID.
            unsafe {
                let Ok(factory) = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
                else {
                    return "?".to_owned();
                };
                match factory
                    .EnumAdapterByLuid::<IDXGIAdapter1>(host.device.GetAdapterLuid())
                    .and_then(|a| a.GetDesc1())
                {
                    Ok(desc) => String::from_utf16_lossy(&desc.Description)
                        .trim_end_matches('\0')
                        .to_owned(),
                    Err(_) => "?".to_owned(),
                }
            }
        }

        /// Runs `shader` once per case on `host`, the data buffer set to [`initial`] before
        /// each: what each case left, and the other buffer after them all. An error if the
        /// device is removed (`GetDeviceRemovedReason`: [`RunError::Removed`]), a call fails or
        /// the work does not complete; never a panic.
        fn run_bounds(
            host: &Host,
            shader: &HostShader,
            cases: &[[u32; 4]],
        ) -> Result<(Vec<Left>, Vec<u32>), RunError> {
            let device = &host.device;
            let (root, pso) = host
                .compute_pipeline(shader)
                .map_err(|e| removed_or(device, format!("pipeline: {e}")))?;
            let e = |e: windows::core::Error| removed_or(device, hresult(&e));
            let n = cases.len() as u64;
            let data_bytes = u64::from(DATA_BYTES);
            // (each case's data buffer then its results, in the readback buffer)
            let stride = data_bytes + 32;
            // SAFETY: D3D12 calls on live objects with valid descriptions; the list's resources
            // outlive its execution (waited for below).
            unsafe {
                let queue: ID3D12CommandQueue = device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                        Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                        ..Default::default()
                    })
                    .map_err(e)?;
                let alloc: ID3D12CommandAllocator = device
                    .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                    .map_err(e)?;
                let list: ID3D12GraphicsCommandList = device
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                    .map_err(e)?;
                let (common, copy_dest, copy_source, uav) = (
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                );
                let target = make_buffer(device, 256, D3D12_HEAP_TYPE_DEFAULT, common)?;
                let zeros = make_buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, common)?;
                let data = make_buffer(device, data_bytes, D3D12_HEAP_TYPE_DEFAULT, common)?;
                let other = make_buffer(device, data_bytes, D3D12_HEAP_TYPE_DEFAULT, common)?;
                let init = filled(device, &initial())?;
                let init_other = filled(
                    device,
                    &(0..DATA_BYTES / 4).map(other_word).collect::<Vec<_>>(),
                )?;
                let mut by_slot = vec![0u32; 1 << 14];
                by_slot[SLOT_TYPED_READ as usize] = 16;
                by_slot[SLOT_TYPED_WRITE as usize] = 16;
                by_slot[SLOT_UINT as usize] = 4 | VIEW_INTEGER;
                let strides = filled(device, &by_slot)?;
                let back = make_buffer(
                    device,
                    n * stride + data_bytes,
                    D3D12_HEAP_TYPE_READBACK,
                    copy_dest,
                )?;
                let heap: ID3D12DescriptorHeap = device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                        NumDescriptors: SLOTS,
                        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                        NodeMask: 0,
                    })
                    .map_err(e)?;
                let samplers: ID3D12DescriptorHeap = device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
                        NumDescriptors: 1,
                        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                        NodeMask: 0,
                    })
                    .map_err(e)?;
                let step = device
                    .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
                    as usize;
                let cpu = heap.GetCPUDescriptorHandleForHeapStart();
                let at = |slot: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: cpu.ptr + slot as usize * step,
                };
                let unordered =
                    |format: DXGI_FORMAT, first: u64, count: u32, flags: D3D12_BUFFER_UAV_FLAGS| {
                        D3D12_UNORDERED_ACCESS_VIEW_DESC {
                            Format: format,
                            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                                Buffer: D3D12_BUFFER_UAV {
                                    FirstElement: first,
                                    NumElements: count,
                                    Flags: flags,
                                    ..Default::default()
                                },
                            },
                        }
                    };
                let resource =
                    |format: DXGI_FORMAT, first: u64, count: u32, flags: D3D12_BUFFER_SRV_FLAGS| {
                        D3D12_SHADER_RESOURCE_VIEW_DESC {
                            Format: format,
                            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                                Buffer: D3D12_BUFFER_SRV {
                                    FirstElement: first,
                                    NumElements: count,
                                    StructureByteStride: 0,
                                    Flags: flags,
                                },
                            },
                        }
                    };
                let (raw, typed) = (DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32G32B32A32_FLOAT);
                let (dword0, dwords) = (u64::from(VIEW_START / 4), VIEW_BYTES / 4);
                let (element0, raw_uav, no_uav) = (
                    u64::from(VIEW_START / 16),
                    D3D12_BUFFER_UAV_FLAG_RAW,
                    D3D12_BUFFER_UAV_FLAG_NONE,
                );
                let view = unordered(raw, 0, 64, raw_uav);
                device.CreateUnorderedAccessView(&target, None, Some(&view), at(SLOT_OUT));
                let view = resource(raw, dword0, dwords, D3D12_BUFFER_SRV_FLAG_RAW);
                device.CreateShaderResourceView(&data, Some(&view), at(SLOT_RAW_READ));
                let view = unordered(raw, dword0, dwords, raw_uav);
                device.CreateUnorderedAccessView(&data, None, Some(&view), at(SLOT_RAW_WRITE));
                let view = resource(typed, element0, ELEMENTS, D3D12_BUFFER_SRV_FLAG_NONE);
                device.CreateShaderResourceView(&data, Some(&view), at(SLOT_TYPED_READ));
                let view = unordered(typed, element0, ELEMENTS, no_uav);
                device.CreateUnorderedAccessView(&data, None, Some(&view), at(SLOT_TYPED_WRITE));
                let view = unordered(DXGI_FORMAT_R32_UINT, dword0, dwords, no_uav);
                device.CreateUnorderedAccessView(&data, None, Some(&view), at(SLOT_UINT));
                let view = unordered(raw, 0, DATA_BYTES / 4, raw_uav);
                device.CreateUnorderedAccessView(&other, None, Some(&view), at(SLOT_OTHER));
                list.ResourceBarrier(&[
                    transition(&data, common, copy_dest),
                    transition(&other, common, copy_dest),
                    transition(&target, common, uav),
                ]);
                list.CopyBufferRegion(&other, 0, &init_other, 0, data_bytes);
                list.ResourceBarrier(&[transition(&other, copy_dest, uav)]);
                list.SetDescriptorHeaps(&[Some(heap.clone()), Some(samplers.clone())]);
                list.SetComputeRootSignature(&root);
                list.SetPipelineState(&pso);
                // Root views after the user data, by slot then kind, as `Host::root_signature_for`
                // declares them: the table of strides, zeros for the other reads.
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
                        1 if slot == SLOT_STRIDES => list.SetComputeRootShaderResourceView(
                            param,
                            strides.GetGPUVirtualAddress(),
                        ),
                        1 => list.SetComputeRootShaderResourceView(param, zero_va),
                        _ => {
                            let b = make_buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, uav)?;
                            list.SetComputeRootUnorderedAccessView(param, b.GetGPUVirtualAddress());
                            scratch.push(b);
                        }
                    }
                }
                let user_dwords = shader.user_data_dwords().max(1) as usize;
                for (i, case) in cases.iter().enumerate() {
                    let state = match case[3] / 32 {
                        SLOT_RAW_READ | SLOT_TYPED_READ => {
                            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
                        }
                        _ => uav,
                    };
                    list.CopyBufferRegion(&data, 0, &init, 0, data_bytes);
                    list.ResourceBarrier(&[transition(&data, copy_dest, state)]);
                    let mut ud = vec![0u32; user_dwords];
                    for u in &shader.user_data {
                        ud[u.index as usize] = match (u.root, u.slot) {
                            (RootType::Constants, 0) => case[u.dword as usize],
                            (RootType::Table, 1) | (RootType::ResourceHeap, 2) => 0,
                            (RootType::Other(crate::emit::USER_ZERO), 0) => 0,
                            other => {
                                return Err(RunError::Other(format!(
                                    "unexpected user data {other:?}"
                                )));
                            }
                        };
                    }
                    list.SetComputeRoot32BitConstants(0, ud.len() as u32, ud.as_ptr().cast(), 0);
                    list.Dispatch(1, 1, 1);
                    list.ResourceBarrier(&[
                        transition(&data, state, copy_source),
                        transition(&target, uav, copy_source),
                    ]);
                    let place = i as u64 * stride;
                    list.CopyBufferRegion(&back, place, &data, 0, data_bytes);
                    list.CopyBufferRegion(&back, place + data_bytes, &target, 0, 32);
                    list.ResourceBarrier(&[
                        transition(&data, copy_source, copy_dest),
                        transition(&target, copy_source, uav),
                    ]);
                }
                list.ResourceBarrier(&[transition(&other, uav, copy_source)]);
                list.CopyBufferRegion(&back, n * stride, &other, 0, data_bytes);
                list.Close().map_err(e)?;
                queue.ExecuteCommandLists(&[Some(list.cast().map_err(e)?)]);
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(e)?;
                queue.Signal(&fence, 1).map_err(e)?;
                let start = std::time::Instant::now();
                while fence.GetCompletedValue() < 1 {
                    if let Err(e) = device.GetDeviceRemovedReason() {
                        return Err(RunError::Removed(hresult(&e)));
                    }
                    if start.elapsed().as_secs() > 60 {
                        return Err(removed_or(device, "not complete after 60 s".to_owned()));
                    }
                    std::thread::yield_now();
                }
                if let Err(e) = device.GetDeviceRemovedReason() {
                    return Err(RunError::Removed(format!(
                        "after the dispatch: {}",
                        hresult(&e)
                    )));
                }
                let mut p = std::ptr::null_mut();
                back.Map(0, None, Some(&mut p)).map_err(e)?;
                let words = std::slice::from_raw_parts(
                    p.cast::<u32>(),
                    ((n * stride + data_bytes) / 4) as usize,
                )
                .to_vec();
                back.Unmap(0, None);
                let (per_case, data_words) = ((stride / 4) as usize, (DATA_BYTES / 4) as usize);
                let left = (0..cases.len())
                    .map(|i| {
                        let case = &words[i * per_case..(i + 1) * per_case];
                        let mut out = [0u32; 8];
                        out.copy_from_slice(&case[data_words..]);
                        Left {
                            out,
                            data: case[..data_words].to_vec(),
                        }
                    })
                    .collect();
                Ok((left, words[cases.len() * per_case..].to_vec()))
            }
        }

        /// Where byte `byte` of the data buffer lies, for messages.
        fn place(byte: u32) -> String {
            if byte < VIEW_START {
                format!("{} bytes before the views", VIEW_START - byte)
            } else if byte >= VIEW_START + VIEW_BYTES {
                format!(
                    "{} bytes past the views' end",
                    byte - VIEW_START - VIEW_BYTES
                )
            } else {
                format!("view byte {}", byte - VIEW_START)
            }
        }

        /// The first dwords of `got` that are not `want`'s, each where it lies (`place` of its
        /// byte).
        fn changed(got: &[u32], want: &[u32], place: impl Fn(u32) -> String) -> Vec<String> {
            let mut out: Vec<String> = (0..)
                .zip(got.iter().zip(want))
                .filter(|(_, (g, w))| g != w)
                .take(8)
                .map(|(k, (g, w))| format!("{} {g:#010x}, want {w:#010x}", place(4 * k)))
                .collect();
            if got.len() != want.len() {
                out.push(format!("{} dwords, want {}", got.len(), want.len()));
            }
            out
        }

        /// What a case must leave: `v4..v7` (`None`: undefined, shown, not checked) and the
        /// data buffer.
        type Want = ([Option<u32>; 4], Vec<u32>);

        /// What a case must leave.
        #[derive(Clone)]
        enum Expect {
            /// Exactly this.
            One(Want),
            /// An access across the views' end: one of the named `results` (the first that
            /// matches names the row), shown by the `read` words it loaded or else by the view
            /// bytes it wrote. The shader model 5 reference makes it per word (`ld_raw`: "of
            /// any given 32-bit component returns 0 for that component"; `store_raw`: "any part
            /// that is in bounds is written correctly"); all or nothing is accepted too, to
            /// learn what drivers do.
            Straddle {
                results: Vec<(&'static str, Want)>,
                read: Option<u32>,
            },
        }

        impl From<Want> for Expect {
            fn from(want: Want) -> Self {
                Expect::One(want)
            }
        }

        /// The names of what an access across the views' end may do: the words inside the
        /// view read or written and the rest read as 0 or dropped; all read as 0; none
        /// written.
        const PER_WORD: &str = "PER-WORD";
        const ALL_ZERO: &str = "ALL-ZERO";
        const NONE_WRITTEN: &str = "NONE-WRITTEN";

        /// Whether `width` dwords at byte `at` lie across the views' end: some inside, some
        /// past it (without wrapping past 2^32).
        fn straddles(at: u32, width: u32) -> bool {
            at < VIEW_BYTES && u64::from(at) + 4 * u64::from(width) > u64::from(VIEW_BYTES)
        }

        /// What a raw load of `width` dwords at byte `at` must leave in `v4..v7` (the
        /// registers past `width` keep [`MARK`]; memory unchanged): inside the view its words;
        /// past its end zeros (also where `at + 4 * k` wraps past 2^32, as on the console);
        /// across the end, per word or all zeros.
        fn raw_load_expect(at: u32, width: u32) -> Expect {
            let read = |inside: &dyn Fn(u32) -> bool| -> Want {
                let out = std::array::from_fn(|k| {
                    let k = k as u32;
                    Some(if k >= width {
                        MARK[k as usize]
                    } else if inside(k) {
                        view_word(at + 4 * k)
                    } else {
                        0
                    })
                });
                (out, initial())
            };
            if straddles(at, width) {
                let results = vec![
                    (PER_WORD, read(&|k| at + 4 * k < VIEW_BYTES)),
                    (ALL_ZERO, read(&|_| false)),
                ];
                Expect::Straddle {
                    results,
                    read: Some(width),
                }
            } else {
                let inside = u64::from(at) + 4 * u64::from(width) <= u64::from(VIEW_BYTES);
                Expect::One(read(&|_| inside))
            }
        }

        /// What a raw store of `width` dwords at byte `at` (of [`MARK`]) must leave in the
        /// data buffer (the registers keep [`MARK`]): inside the view its words written; past
        /// its end nothing (also where `at + 4 * k` wraps past 2^32); across the end, the words
        /// inside the view written, or none.
        fn raw_store_expect(at: u32, width: u32) -> Expect {
            let wrote = |inside: &dyn Fn(u32) -> bool| -> Want {
                let mut data = initial();
                for k in (0..width).filter(|&k| inside(k)) {
                    data[((VIEW_START + at + 4 * k) / 4) as usize] = MARK[k as usize];
                }
                (MARK.map(Some), data)
            };
            if straddles(at, width) {
                let results = vec![
                    (PER_WORD, wrote(&|k| at + 4 * k < VIEW_BYTES)),
                    (NONE_WRITTEN, wrote(&|_| false)),
                ];
                Expect::Straddle {
                    results,
                    read: None,
                }
            } else {
                let inside = u64::from(at) + 4 * u64::from(width) <= u64::from(VIEW_BYTES);
                Expect::One(wrote(&|_| inside))
            }
        }

        /// How one case ended on one adapter.
        #[derive(Debug)]
        enum Outcome {
            /// As it must be (with what it returned that D3D leaves undefined).
            Ok(Vec<String>),
            /// An access across the views' end, as one of the results it may give
            /// ([`Expect::Straddle`]): its name, and the words read or the view bytes written.
            Legal(&'static str, String),
            /// What it read or left that it must not have.
            Wrong(Vec<String>),
            /// The device was removed: its `GetDeviceRemovedReason`.
            Removed(String),
            /// The case did not run to the end: no device, no pipeline, a call that failed, a
            /// panic.
            Failed(String),
        }

        impl std::fmt::Display for Outcome {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    Outcome::Ok(notes) if notes.is_empty() => write!(f, "OK"),
                    Outcome::Ok(notes) => write!(f, "OK ({})", notes.join("; ")),
                    Outcome::Legal(name, shown) => write!(f, "{name}: {shown}"),
                    Outcome::Wrong(what) => write!(f, "WRONG: {}", what.join("; ")),
                    Outcome::Removed(why) => write!(f, "DEVICE REMOVED: {why}"),
                    Outcome::Failed(why) => write!(f, "FAILED: {why}"),
                }
            }
        }

        /// Why a case left nothing to judge.
        #[derive(Debug)]
        enum RunError {
            /// The device was removed: its `GetDeviceRemovedReason`.
            Removed(String),
            /// Anything else.
            Other(String),
        }

        /// One case on one adapter: the adapter, the access, its offset or index, how it ended.
        struct Row {
            adapter: String,
            access: String,
            at: u32,
            outcome: Outcome,
        }

        /// The rows of one test, printed as one table at its end.
        #[derive(Default)]
        struct Table {
            rows: Vec<Row>,
        }

        impl Table {
            /// The table, then a line of counts.
            fn text(&self, title: &str) -> String {
                let width = |f: fn(&Row) -> usize, head: &str| {
                    self.rows.iter().map(f).max().unwrap_or(0).max(head.len())
                };
                let adapter = width(|r| r.adapter.len(), "adapter");
                let access = width(|r| r.access.len(), "access");
                let mut s = format!("{title}: {} cases\n", self.rows.len());
                s += &format!(
                    "{:adapter$}  {:access$}  {:12}  outcome\n",
                    "adapter", "access", "offset/index"
                );
                for r in &self.rows {
                    s += &format!(
                        "{:adapter$}  {:access$}  {:<12}  {}\n",
                        r.adapter,
                        r.access,
                        format!("{:#010x}", r.at),
                        r.outcome
                    );
                }
                let count = |kind: fn(&Outcome) -> bool| {
                    self.rows.iter().filter(|r| kind(&r.outcome)).count()
                };
                s += &format!(
                    "{title}: {} OK, {} {PER_WORD}, {} {ALL_ZERO}, {} {NONE_WRITTEN}, {} WRONG, {} DEVICE REMOVED, {} FAILED",
                    count(|o| matches!(o, Outcome::Ok(_))),
                    count(|o| matches!(o, Outcome::Legal(PER_WORD, _))),
                    count(|o| matches!(o, Outcome::Legal(ALL_ZERO, _))),
                    count(|o| matches!(o, Outcome::Legal(NONE_WRITTEN, _))),
                    count(|o| matches!(o, Outcome::Wrong(_))),
                    count(|o| matches!(o, Outcome::Removed(_))),
                    count(|o| matches!(o, Outcome::Failed(_))),
                );
                s
            }

            /// Prints the table, then asserts that there were cases and every one was OK, or
            /// across the views' end gave one of the results it may give.
            fn assert_all_ok(&self, title: &str) {
                eprintln!("{}", self.text(title));
                let bad = self
                    .rows
                    .iter()
                    .filter(|r| !matches!(r.outcome, Outcome::Ok(_) | Outcome::Legal(..)))
                    .count();
                assert!(
                    bad == 0 && !self.rows.is_empty(),
                    "{title}: {bad} of {} cases not OK (see the table above)",
                    self.rows.len()
                );
            }
        }

        /// How a case ended, from what it left (`left`, and the other buffer `other`) and what
        /// it must leave (`want`): every case ran ([`RAN`]), its registers, the data buffer's
        /// every word, the other buffer's every word.
        fn judge(left: &Left, other: &[u32], (out, data): Want) -> Outcome {
            let mut wrong = Vec::new();
            let mut notes = Vec::new();
            if left.out[0] != RAN {
                wrong.push(format!("did not run ({:#010x})", left.out[0]));
            }
            for (k, want) in out.iter().enumerate() {
                let got = left.out[4 + k];
                match want {
                    Some(w) if got != *w => {
                        wrong.push(format!("v{} {got:#010x}, want {w:#010x}", 4 + k))
                    }
                    None => notes.push(format!("v{} {got:#010x}, undefined past the view", 4 + k)),
                    _ => {}
                }
            }
            for c in changed(&left.data, &data, place) {
                wrong.push(format!("data buffer {c}"));
            }
            let before: Vec<u32> = (0..DATA_BYTES / 4).map(other_word).collect();
            for c in changed(other, &before, |b| format!("byte {b}")) {
                wrong.push(format!("other buffer {c}"));
            }
            if wrong.is_empty() {
                Outcome::Ok(notes)
            } else {
                Outcome::Wrong(wrong)
            }
        }

        /// How a case ended against `expect` ([`judge`] for one result). Across the views'
        /// end: the name of the first result it gave, with the exact words it read or the
        /// bytes it wrote; WRONG (OTHER) if it gave none, with what differs from the first.
        fn judge_expect(left: &Left, other: &[u32], expect: Expect) -> Outcome {
            let (results, read) = match expect {
                Expect::One(want) => return judge(left, other, want),
                Expect::Straddle { results, read } => (results, read),
            };
            let shown = match read {
                Some(width) => {
                    let words: Vec<String> = left.out[4..4 + width as usize]
                        .iter()
                        .map(|w| format!("{w:#010x}"))
                        .collect();
                    format!("read [{}]", words.join(", "))
                }
                None => {
                    let wrote: Vec<String> = (0..)
                        .zip(left.data.iter().zip(initial()))
                        .filter(|&(_, (got, was))| *got != was)
                        .map(|(k, _)| place(4 * k))
                        .collect();
                    if wrote.is_empty() {
                        "wrote nothing".to_owned()
                    } else {
                        format!("wrote [{}]", wrote.join(", "))
                    }
                }
            };
            for (name, want) in &results {
                if matches!(judge(left, other, want.clone()), Outcome::Ok(_)) {
                    return Outcome::Legal(name, shown);
                }
            }
            let names: Vec<&str> = results.iter().map(|r| r.0).collect();
            let mut wrong = vec![format!("OTHER (neither {}): {shown}", names.join(" nor "))];
            if let Some((name, want)) = results.into_iter().next()
                && let Outcome::Wrong(what) = judge(left, other, want)
            {
                wrong.extend(what.into_iter().map(|w| format!("against {name}: {w}")));
            }
            Outcome::Wrong(wrong)
        }

        /// One case's run on one adapter: the adapter's name, and what the case left (with the
        /// other buffer) or why it left nothing.
        type Ran = (String, Result<(Left, Vec<u32>), RunError>);

        /// Runs every case of `cases` (of one `access`) on each of `adapters` (a label, and
        /// whether WARP) through `run`, judges it against `want(case)` and adds its row to
        /// `table`. A case that reads or leaves wrong words, removes its device, fails or
        /// panics gets its row like any other, and the next case runs. Each case's line is
        /// printed as it starts and ends, so that a run the process does not survive still
        /// names its last case.
        fn run_each<E>(
            table: &mut Table,
            adapters: &[(&str, bool)],
            access: &str,
            cases: &[[u32; 4]],
            mut run: impl FnMut((&str, bool), [u32; 4]) -> Ran,
            want: impl Fn([u32; 4]) -> E,
        ) where
            E: Into<Expect>,
        {
            for &adapter in adapters {
                for &case in cases {
                    eprint!("{} {access} {:#010x} ... ", adapter.0, case[0]);
                    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run(adapter, case)
                    }));
                    let (name, outcome) = match ran {
                        Ok((name, Ok((left, other)))) => {
                            (name, judge_expect(&left, &other, want(case).into()))
                        }
                        Ok((name, Err(RunError::Removed(why)))) => (name, Outcome::Removed(why)),
                        Ok((name, Err(RunError::Other(why)))) => (name, Outcome::Failed(why)),
                        Err(panic) => {
                            let why = panic
                                .downcast_ref::<String>()
                                .cloned()
                                .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                                .unwrap_or_else(|| "a panic".to_owned());
                            ("?".to_owned(), Outcome::Failed(format!("panic: {why}")))
                        }
                    };
                    eprintln!("{outcome}");
                    table.rows.push(Row {
                        adapter: format!("{}: {name}", adapter.0),
                        access: access.to_owned(),
                        at: case[0],
                        outcome,
                    });
                }
            }
        }

        /// A case that reads wrong, one that removes its device and one that panics do not keep
        /// the cases after them from running, on either adapter: every case gets its row (the
        /// wrong word, the removal's reason, the panic's message), the others are OK, and the
        /// table then fails its assertion; a table of OK cases passes. (No device: the runs
        /// are made up.)
        #[test]
        fn a_failing_case_never_hides_the_cases_after_it() {
            let cases = [0u32, 4, 8, 12, 16].map(|at| [at, 0, 0, 0]);
            let good = Left {
                out: [RAN, 0, 0, 0, 1, 2, 3, 4],
                data: initial(),
            };
            let other: Vec<u32> = (0..DATA_BYTES / 4).map(other_word).collect();
            let want = |_: [u32; 4]| ([Some(1), Some(2), Some(3), Some(4)], initial());
            let mut ran = Vec::new();
            let mut table = Table::default();
            let adapters = [("first", false), ("second", true)];
            run_each(
                &mut table,
                &adapters,
                "made up",
                &cases,
                |(label, _), [at, ..]| {
                    ran.push((label.to_owned(), at));
                    let left = match at {
                        4 => Left {
                            out: [RAN, 0, 0, 0, 9, 2, 3, 4],
                            ..good.clone()
                        },
                        8 => {
                            return (
                                label.to_owned(),
                                Err(RunError::Removed("0x887a0005 made up".to_owned())),
                            );
                        }
                        12 => panic!("a made-up panic"),
                        _ => good.clone(),
                    };
                    (label.to_owned(), Ok((left, other.clone())))
                },
                want,
            );
            assert_eq!(ran.len(), 10, "every case on both adapters: {ran:?}");
            let text: Vec<String> = table.rows.iter().map(|r| r.outcome.to_string()).collect();
            let kinds: Vec<&str> = text
                .iter()
                .map(|t| t.split([':', ' ']).next().unwrap_or(""))
                .collect();
            assert_eq!(
                kinds,
                ["OK", "WRONG", "DEVICE", "FAILED", "OK"].repeat(2),
                "{text:#?}"
            );
            assert!(
                text[1].contains("v4 0x00000009, want 0x00000001"),
                "{}",
                text[1]
            );
            assert!(text[2].contains("0x887a0005 made up"), "{}", text[2]);
            assert!(text[3].contains("a made-up panic"), "{}", text[3]);
            assert!(
                std::panic::catch_unwind(|| table.assert_all_ok("made up")).is_err(),
                "a table with failed cases passed"
            );
            let mut fine = Table::default();
            run_each(
                &mut fine,
                &adapters,
                "made up",
                &cases,
                |(label, _), _| (label.to_owned(), Ok((good.clone(), other.clone()))),
                want,
            );
            fine.assert_all_ok("made up, all OK");
        }

        /// An access across the views' end is named by the result it gives (per word, all
        /// zeros, none written), shown by the exact words it read or the view bytes it wrote,
        /// and passes; one that gives neither is WRONG (OTHER) and fails the table. With the
        /// expectations of the GPU tests, raw loads of 4 dwords at byte 248 and stores of 2 at
        /// byte 252 (no device: the runs are made up).
        #[test]
        fn a_straddling_access_is_named_by_the_result_it_gives() {
            let other: Vec<u32> = (0..DATA_BYTES / 4).map(other_word).collect();
            let left = |regs: [u32; 4], data: Vec<u32>| {
                let [a, b, c, d] = regs;
                Left {
                    out: [RAN, 0, 0, 0, a, b, c, d],
                    data,
                }
            };
            let written = |words: &[(u32, u32)]| {
                let mut data = initial();
                for &(at, word) in words {
                    data[((VIEW_START + at) / 4) as usize] = word;
                }
                data
            };
            let w = view_word;
            let x = |v: u32| format!("{v:#010x}");
            // (what the run left, what it must leave, the row's outcome)
            let runs: Vec<(Left, Expect, String)> = vec![
                (
                    left([w(248), w(252), 0, 0], initial()),
                    raw_load_expect(248, 4),
                    format!("PER-WORD: read [{}, {}, 0x00000000, 0x00000000]", x(w(248)), x(w(252))),
                ),
                (
                    left([0; 4], initial()),
                    raw_load_expect(248, 4),
                    "ALL-ZERO: read [0x00000000, 0x00000000, 0x00000000, 0x00000000]".to_owned(),
                ),
                (
                    left([w(248), 0, 0, 0], initial()),
                    raw_load_expect(248, 4),
                    format!("WRONG: OTHER (neither PER-WORD nor ALL-ZERO): read [{}, 0x00000000, 0x00000000, 0x00000000]", x(w(248))),
                ),
                (
                    left(MARK, written(&[(252, MARK[0])])),
                    raw_store_expect(252, 2),
                    "PER-WORD: wrote [view byte 252]".to_owned(),
                ),
                (left(MARK, initial()), raw_store_expect(252, 2), "NONE-WRITTEN: wrote nothing".to_owned()),
                (
                    left(MARK, written(&[(252, MARK[0]), (256, MARK[1])])),
                    raw_store_expect(252, 2),
                    "WRONG: OTHER (neither PER-WORD nor NONE-WRITTEN): wrote [view byte 252, 0 bytes past the views' end]".to_owned(),
                ),
            ];
            let cases: Vec<[u32; 4]> = (0..runs.len() as u32).map(|i| [i, 0, 0, 0]).collect();
            let table_of = |which: &[[u32; 4]]| {
                let mut table = Table::default();
                run_each(
                    &mut table,
                    &[("made up", false)],
                    "straddle",
                    which,
                    |(label, _), [i, ..]| {
                        (
                            label.to_owned(),
                            Ok((runs[i as usize].0.clone(), other.clone())),
                        )
                    },
                    |[i, ..]| runs[i as usize].1.clone(),
                );
                table
            };
            let table = table_of(&cases);
            for (row, (_, _, want)) in table.rows.iter().zip(&runs) {
                let got = row.outcome.to_string();
                assert!(got.starts_with(want.as_str()), "got  {got}\nwant {want}");
            }
            let counts = table.text("made up");
            assert!(counts.ends_with("0 OK, 2 PER-WORD, 1 ALL-ZERO, 1 NONE-WRITTEN, 2 WRONG, 0 DEVICE REMOVED, 0 FAILED"), "{counts}");
            assert!(
                std::panic::catch_unwind(|| table.assert_all_ok("made up")).is_err(),
                "a WRONG straddle passed"
            );
            let legal: Vec<[u32; 4]> = [0, 1, 3, 4].map(|i| [i, 0, 0, 0]).to_vec();
            table_of(&legal).assert_all_ok("made up, legal straddles");
        }

        /// Runs `case` on a device of its own (`warp`: WARP, else the hardware adapter), made
        /// for it and dropped after it with everything the case made, so that a removal never
        /// carries over to the next case. The debug layer's messages (`LEONIDA_TEST_GBV`) are
        /// printed.
        fn on_fresh_device(warp: bool, shader: &HostShader, case: [u32; 4]) -> Ran {
            let host = match checked_device(warp) {
                Ok(host) => host,
                Err(e) => {
                    let why = format!("no SM 6.6 device: {e}");
                    return ("(no device)".to_owned(), Err(RunError::Other(why)));
                }
            };
            let name = adapter_name(&host);
            // (D3D12 has one device per adapter while any reference to it lives: a device an
            // earlier case left removed, still held somewhere, would come back here)
            // SAFETY: a plain call on a live device.
            if let Err(e) = unsafe { host.device.GetDeviceRemovedReason() } {
                let why = format!("the new device was removed already ({})", hresult(&e));
                return (name, Err(RunError::Other(why)));
            }
            clear_debug_messages(&host);
            let result =
                run_bounds(&host, shader, &[case]).map(|(mut left, other)| (left.remove(0), other));
            if let Ok(messages) = debug_messages(&host) {
                for (severity, m) in messages {
                    eprintln!("  debug layer ({severity}): {m}");
                }
            }
            (name, result)
        }

        /// Runs `cases` of `access` through `shader` on the hardware adapter and on WARP, each
        /// case on a device of its own ([`on_fresh_device`]), into `table` ([`run_each`]).
        fn on_both_adapters<E: Into<Expect>>(
            table: &mut Table,
            access: &str,
            shader: &HostShader,
            cases: &[[u32; 4]],
            want: impl Fn([u32; 4]) -> E,
        ) {
            let adapters = [("hardware", false), ("WARP", true)];
            run_each(
                table,
                &adapters,
                access,
                cases,
                |(_, warp), case| on_fresh_device(warp, shader, case),
                want,
            );
        }

        /// One GPU test at a time, in this module and the others.
        fn gpu_lock() -> std::sync::MutexGuard<'static, ()> {
            crate::emit::host::GPU_TEST_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner())
        }

        /// Raw loads of 1, 2 and 4 dwords through a raw view picked from the heap: past its
        /// end, at offsets around 2^31 and just below 2^32, every dword reads 0 and nothing
        /// changes; inside (its first, a middle and its last place) they read the view's bytes;
        /// across its end ([`straddling`]) per word or all zeros, the row saying which
        /// ([`raw_load_expect`]).
        #[test]
        #[ignore = "requires a D3D12 hardware adapter and WARP"]
        fn heap_raw_loads_past_the_view_read_zeros() {
            let _one = gpu_lock();
            let mut table = Table::default();
            for width in [1u32, 2, 4] {
                let shader = raw_load(width);
                let last = VIEW_BYTES - 4 * width;
                let cases: Vec<[u32; 4]> = [0, 8, last]
                    .into_iter()
                    .chain(straddling(width))
                    .chain(PAST_BYTES)
                    .map(|at| [at, 0, 0, 32 * SLOT_RAW_READ])
                    .collect();
                let access = format!("raw load x{width}");
                on_both_adapters(&mut table, &access, &shader, &cases, |[at, ..]| {
                    raw_load_expect(at, width)
                });
            }
            table.assert_all_ok("heap raw loads");
        }

        /// Raw stores of 1, 2 and 4 dwords through a raw view picked from the heap: past its
        /// end nothing changes, in the views, before or after them; inside, the dwords stored;
        /// across its end ([`straddling`]) the words inside written or none, the row saying
        /// which, and nothing outside ([`raw_store_expect`]).
        #[test]
        #[ignore = "requires a D3D12 hardware adapter and WARP"]
        fn heap_raw_stores_past_the_view_write_nothing() {
            let _one = gpu_lock();
            let mut table = Table::default();
            for width in [1u32, 2, 4] {
                let shader = raw_store(width);
                let last = VIEW_BYTES - 4 * width;
                let cases: Vec<[u32; 4]> = [8, last]
                    .into_iter()
                    .chain(straddling(width))
                    .chain(PAST_BYTES)
                    .map(|at| [at, 0, 0, 32 * SLOT_RAW_WRITE])
                    .collect();
                let access = format!("raw store x{width}");
                on_both_adapters(&mut table, &access, &shader, &cases, |[at, ..]| {
                    raw_store_expect(at, width)
                });
            }
            table.assert_all_ok("heap raw stores");
        }

        /// Typed loads of 4 channels through an `R32G32B32A32_FLOAT` view picked from the heap:
        /// past its last element every channel reads 0; inside, the element's.
        #[test]
        #[ignore = "requires a D3D12 hardware adapter and WARP"]
        fn heap_typed_loads_past_the_view_read_zeros() {
            let _one = gpu_lock();
            let mut table = Table::default();
            let shader = typed_load();
            let cases: Vec<[u32; 4]> = [0, 1, ELEMENTS - 1]
                .into_iter()
                .chain(PAST_ELEMENTS)
                .map(|i| [i, 0, 0, 32 * SLOT_TYPED_READ])
                .collect();
            on_both_adapters(&mut table, "typed load", &shader, &cases, |[i, ..]| {
                let out = std::array::from_fn(|k| {
                    Some(if i < ELEMENTS {
                        view_word(16 * i + 4 * k as u32)
                    } else {
                        0
                    })
                });
                (out, initial())
            });
            table.assert_all_ok("heap typed loads");
        }

        /// Typed stores of 4 channels through an `R32G32B32A32_FLOAT` view picked from the heap:
        /// past its last element nothing changes; inside, the element's channels.
        #[test]
        #[ignore = "requires a D3D12 hardware adapter and WARP"]
        fn heap_typed_stores_past_the_view_write_nothing() {
            let _one = gpu_lock();
            let mut table = Table::default();
            let shader = typed_store();
            let cases: Vec<[u32; 4]> = [1, ELEMENTS - 1]
                .into_iter()
                .chain(PAST_ELEMENTS)
                .map(|i| [i, 0, 0, 32 * SLOT_TYPED_WRITE])
                .collect();
            on_both_adapters(&mut table, "typed store", &shader, &cases, |[i, ..]| {
                let mut data = initial();
                if i < ELEMENTS {
                    for k in 0..4 {
                        data[(VIEW_START / 4 + 4 * i + k) as usize] = MARK[k as usize];
                    }
                }
                (MARK.map(Some), data)
            });
            table.assert_all_ok("heap typed stores");
        }

        /// Atomic add and compare-exchange through a raw view picked from the heap and through
        /// an `R32_UINT` one (a typed atomic at the element): past the view's end nothing
        /// changes (what they return there is undefined: shown); inside, add adds and returns
        /// what was there, compare-exchange swaps where the value matches and returns it.
        #[test]
        #[ignore = "requires a D3D12 hardware adapter and WARP"]
        fn heap_atomics_past_the_view_write_nothing() {
            let _one = gpu_lock();
            let mut table = Table::default();
            let last = VIEW_BYTES - 4;
            let (add, cmpswap) = (atomic_add(), atomic_cmpswap());
            for (kind, slot) in [("raw", SLOT_RAW_WRITE), ("R32_UINT", SLOT_UINT)] {
                let s = 32 * slot;
                let cases: Vec<[u32; 4]> = [8, last]
                    .into_iter()
                    .chain(PAST_BYTES)
                    .map(|at| [at, 0, 0, s])
                    .collect();
                on_both_adapters(
                    &mut table,
                    &format!("{kind} atomic add"),
                    &add,
                    &cases,
                    |[at, ..]| {
                        let mut data = initial();
                        let old = (at <= last).then(|| {
                            let k = ((VIEW_START + at) / 4) as usize;
                            let old = data[k];
                            data[k] = old.wrapping_add(ADD);
                            old
                        });
                        ([old, Some(MARK[1]), Some(MARK[2]), Some(MARK[3])], data)
                    },
                );
                // inside: two that match (the first and last places), one that does not
                let mut cases = vec![
                    [8, view_word(8), 0, s],
                    [last, view_word(last), 0, s],
                    [12, 0, 0, s],
                ];
                cases.extend(PAST_BYTES.map(|at| [at, 0, 0, s]));
                on_both_adapters(
                    &mut table,
                    &format!("{kind} atomic compare-exchange"),
                    &cmpswap,
                    &cases,
                    |[at, compare, ..]| {
                        let mut data = initial();
                        let old = (at <= last).then(|| {
                            let k = ((VIEW_START + at) / 4) as usize;
                            let old = data[k];
                            if old == compare {
                                data[k] = NEW;
                            }
                            old
                        });
                        ([old, Some(compare), Some(MARK[2]), Some(MARK[3])], data)
                    },
                );
            }
            table.assert_all_ok("heap atomics");
        }
    }
}
