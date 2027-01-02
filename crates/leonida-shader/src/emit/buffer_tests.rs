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

    thread_local! {
        /// The program of [`build_cs_full`] finds its group's number in x in `s12` and in y in `s13`.
        static GROUPS_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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
                rsrc2: (5 << 1) | (u32::from(groups) * (3 << 7)), // 5 user SGPRs: s0..s4, then the group's x and y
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
            static_samplers: l.samplers.iter().map(|&w| super::super::StaticSampler::from_words(w)).collect(),
            samplers: l.samplers,
            root_cbvs: l.root_cbvs,
            table_lists: l.table_lists,
            root_constants: l.root_constants,
            root_srvs: l.root_srvs,
            root_uavs: l.root_uavs,
            root_indexed_views: res.root_indexed_views.clone(),
            half_views: l.half_views,
            half_accesses: l.half_accesses,
            lds_meetings: l.lds_meetings,
            constant_reads: l.constant_reads,
            slot_views: l.slot_views,
            packed_outputs: l.packed_outputs,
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

    #[test]
    fn store_scrub_bounds_typed_float_stores_only_when_on() {
        use super::super::by_hash::{Lowering, enter_lowering};
        use crate::emit::sites::{RT_ALPHA_LOD0, RT_GLOBAL_LOAD_CHECK, RT_STORE_SCRUB};
        let names = crate::emit::lower::int_image_load_tests::dxil_names;
        // buffer_store_format_xyzw v[1:4] through the typed view at table dword 484.
        let mut body = vec![vop1(0x001, 5, 128)]; // element 0
        let mut descriptor = s_load_dwordx4(12, 4);
        descriptor[1] |= 484 * 4;
        body.extend(descriptor);
        body.extend(mubuf(0x07, 1, 5, 12, true, 0));
        let lower = |bits: u8| {
            let _lowering = enter_lowering(Lowering {
                rt_diagnostics: (bits != 0).then_some((1, bits)),
                ..Lowering::default()
            });
            build_cs_with_table_entry(&body, false, Some((480, ResourceType::Uav)), |_| {}).dxil
        };
        let (off, on) = (lower(0), lower(RT_STORE_SCRUB));
        assert_ne!(off, on);
        let count = |d: &[u8], name: &str| names(d).iter().filter(|n| *n == name).count();
        assert_eq!(count(&off, "dx.op.isSpecialFloat.f32"), 0);
        assert!(count(&on, "dx.op.isSpecialFloat.f32") > 0);
        assert!(count(&on, "dx.op.binary.f32") > count(&off, "dx.op.binary.f32"));
        assert_eq!(off, lower(RT_ALPHA_LOD0 | RT_GLOBAL_LOAD_CHECK));
        // A raw dword store (the program's only store here) is left as it is.
        let raw = |bits: u8| {
            let _lowering = enter_lowering(Lowering {
                rt_diagnostics: (bits != 0).then_some((1, bits)),
                ..Lowering::default()
            });
            build_valu_cs(&[vop1(0x001, 0, 256 + 1)]).dxil
        };
        assert_eq!(raw(0), raw(RT_STORE_SCRUB));
    }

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
                let asked = super::super::host::asked_adapter(&factory);
                D3D12CreateDevice(asked.as_ref(), D3D_FEATURE_LEVEL_12_0, &mut device).map_err(err)?;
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
    /// resource view of other memory whose first two dwords are those. With
    /// `texture` (its side, its levels) a view of a square texture of floats
    /// instead ([`texel`]).
    #[derive(Clone, Copy)]
    struct Typed {
        slot: u32,
        format: DXGI_FORMAT,
        stride: u32,
        read: Option<[u32; 2]>,
        texture: Option<(u32, u16)>,
    }

    /// What texel (`x`, `y`) of level `mip` of [`Typed::texture`] holds: never 0, and which one it is.
    fn texel(mip: u32, x: u32, y: u32) -> f32 {
        (1 + x + 100 * y + 10_000 * mip) as f32
    }

    /// The texture of [`Typed::texture`], filled by `list`, which leaves it to be read; and the memory it is filled from.
    ///
    /// # Safety
    /// `list` is open, on `device`, and what is returned outlives its run.
    unsafe fn numbered_texture(device: &ID3D12Device, list: &ID3D12GraphicsCommandList, side: u32, levels: u16) -> Result<Vec<ID3D12Resource>, String> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(side),
            Height: side,
            DepthOrArraySize: 1,
            MipLevels: levels,
            Format: DXGI_FORMAT_R32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        // SAFETY: plain D3D12 calls on live objects, by the contract; the locations borrow pointers the copy never releases.
        unsafe {
            let mut made: Option<ID3D12Resource> = None;
            device
                .CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut made)
                .map_err(|e| e.to_string())?;
            let texture = made.ok_or("a texture")?;
            let mut all = Vec::new();
            for mip in 0..u32::from(levels) {
                let side = (side >> mip).max(1);
                let pitch = (4 * side).next_multiple_of(256);
                let up = buffer(device, u64::from(pitch * side), D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
                let mut q = std::ptr::null_mut();
                up.Map(0, None, Some(&mut q)).map_err(|e| e.to_string())?;
                for (x, y) in (0..side).flat_map(|y| (0..side).map(move |x| (x, y))) {
                    q.cast::<f32>().add((y * pitch / 4 + x) as usize).write(texel(mip, x, y));
                }
                up.Unmap(0, None);
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&up),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: desc.Format, Width: side, Height: side, Depth: 1, RowPitch: pitch },
                        },
                    },
                };
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: mip },
                };
                list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                all.push(up);
            }
            list.ResourceBarrier(&[transition(&texture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)]);
            all.push(texture);
            Ok(all)
        }
    }

    /// Runs `shader` once per case (the case in its root constants) on
    /// `host`; the dword it stores, per case. The table's list (t252), the
    /// shifts (t253) and every other root view the translation declares
    /// read zeros (the table's descriptor is the raw view at heap slot 0),
    /// but the table of strides, which holds `typed`'s.
    fn run(host: &Host, shader: &HostShader, cases: &[[u32; 4]], typed: Option<Typed>) -> Result<Vec<u32>, String> {
        let (root, pso) = host.compute_pipeline(shader).map_err(|e| format!("the pipeline: {e}"))?;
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
            let mut _source = Vec::new();
            if let Some(t) = typed {
                p.cast::<u32>().add(t.slot as usize).write(t.stride);
                let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + t.slot as usize * step };
                match (t.read, t.texture) {
                    (_, Some((side, levels))) => {
                        _source = numbered_texture(device, &list, side, levels)?;
                        device.CreateShaderResourceView(_source.last().expect("the texture"), None, at);
                    }
                    (None, None) => {
                        let view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                            Format: t.format,
                            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                                Buffer: D3D12_BUFFER_UAV { FirstElement: 8, NumElements: 4, ..Default::default() },
                            },
                        };
                        device.CreateUnorderedAccessView(&target, None, Some(&view), at);
                    }
                    (Some(words), None) => {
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
                        _source.push(b);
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
            list.Close().map_err(|e| format!("the list: {e}"))?;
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

    /// `image_gather4_l` and `image_gather4_l_o` through an immediate sampler, over the middle of a level, across each of
    /// its edges and past them, and at a level past the last: the four texels the console takes, in its order. Past an
    /// edge an axis with a border takes the border's colour and one that clamps the edge's texel; the title's depth
    /// pyramid is read with a border of 0, the farthest depth, so that what reaches off the screen is not culled.
    #[test]
    fn a_gather_at_a_level_takes_the_border_past_its_edges() {
        const SIDE: u32 = 8;
        const LEVELS: u16 = 3;
        const CLAMP: u32 = 2;
        const BORDER: u32 = 6;
        // (the address of x, that of y, the border's type: transparent black 0, opaque white 2)
        let samplers = [(BORDER, BORDER, 0u32), (BORDER, CLAMP, 2), (CLAMP, BORDER, 0), (CLAMP, CLAMP, 2)];
        // (the corner the gather stands on in texels of the level, the level, the offset in texels)
        let places = [-3i32, 0, 1, 7, 8, 11].map(|x| [-2i32, 0, 5, 8].map(|y| (x, y))).concat();
        let texel_at = |(ax, ay, border): (u32, u32, u32), mip: u32, x: i32, y: i32| -> f32 {
            let side = (SIDE >> mip) as i32;
            let past = |a: u32, k: i32| a == BORDER && !(0..side).contains(&k);
            if past(ax, x) || past(ay, y) {
                return if border == 2 { 1.0 } else { 0.0 };
            }
            texel(mip, x.clamp(0, side - 1) as u32, y.clamp(0, side - 1) as u32)
        };
        for (sampler, offset) in samplers.into_iter().flat_map(|s| [None, Some((2i32, -1i32))].map(|o| (s, o))) {
            // The console's order: (u0, v1), (u1, v1), (u1, v0), (u0, v0).
            for (k, (dx, dy)) in [(-1, 0), (0, 0), (0, -1), (-1, -1)].into_iter().enumerate() {
                let mut body = vec![s_mov_b32(7, 0x80)];
                // s_load_dwordx8 s[12:19], s[6:7], s3 (the heap's slot 1)
                body.extend([0x3D << 26 | 0x03 << 18 | 12 << 6 | 6 >> 1, 3 << 25]);
                let words = [sampler.0 | sampler.1 << 3 | CLAMP << 6, 12 << 20, 1 << 26 | 1 << 22 | 1 << 20, sampler.2 << 30];
                for (n, word) in words.into_iter().enumerate() {
                    body.extend([s_mov_b32(20 + n as u8, 0xFF), word]);
                }
                let (op, first) = match offset {
                    None => (0x44u32, 1u32),
                    Some((x, y)) => {
                        // v4 the offset, v5..v7 the coordinates and the level
                        body.extend([vop1(0x01, 4, 0xFF), x as u32 & 0x3F | (y as u32 & 0x3F) << 8]);
                        body.extend((1..=3u8).map(|n| vop1(0x01, 4 + n, vgpr(n))));
                        (0x54, 4)
                    }
                };
                body.extend([
                    0x3C << 26 | op << 18 | 1 << 8 | 1 << 3,
                    first | 4 << 8 | 3 << 16 | 5 << 21,
                    0xBF8C_0000, // s_waitcnt 0
                    vop1(0x01, 0, vgpr(4 + k as u8)),
                ]);
                let shader = build_cs(&body, true);
                let view = Typed { slot: 1, format: DXGI_FORMAT_R32_FLOAT, stride: 0, read: None, texture: Some((SIDE, LEVELS)) };
                let cases: Vec<[u32; 4]> = [(0.0f32, 0u32), (1.0, 1), (9.0, 2), (30.0, 2)]
                    .iter()
                    .flat_map(|&(lod, mip)| {
                        let side = (SIDE >> mip) as f32;
                        places.iter().map(move |&(x, y)| [(x as f32 / side).to_bits(), (y as f32 / side).to_bits(), lod.to_bits(), 32])
                    })
                    .collect();
                let (ox, oy) = offset.unwrap_or((0, 0));
                run_cases_with(&shader, &cases, Some(view), |backend, [u, v, lod, _], got| {
                    let lod = f32::from_bits(lod);
                    let mip = (lod as u32).min(u32::from(LEVELS) - 1);
                    let place = |c: u32| (f32::from_bits(c) * (SIDE >> mip) as f32).round() as i32;
                    let want = texel_at(sampler, mip, place(u) + dx + ox, place(v) + dy + oy);
                    assert_eq!(
                        f32::from_bits(got),
                        want,
                        "{backend}: sampler {sampler:?}, offset {offset:?}, texel {k} at ({}, {}) of level {lod}",
                        place(u),
                        place(v)
                    );
                });
            }
        }
    }

    /// A tile classifier as the title writes them, a tile a console wave: a lane is marked or not and holds a record's
    /// number; behind a skip where none is marked, every marked lane's record is compared with the first marked lane's;
    /// after it, the lanes that agree are counted against the marked ones. Every thread stores 100 if the tile holds one
    /// record alone, plus the lanes that agree. The tile is `s0`'s bits: whether the upper half's lanes hold another
    /// record than the lower's, whether the lower half is marked, whether lane 45 holds one of its own, and whether the
    /// upper half is marked.
    fn one_record_cs(rule: Option<super::super::by_hash::Rule>) -> HostShader {
        const fn sop1(op: u32, d: u32, a: u32) -> u32 {
            0xBE80_0000 | d << 16 | op << 8 | a
        }
        /// `b`: a VGPR's number.
        const fn vop2(op: u32, d: u32, a: u32, b: u32) -> u32 {
            op << 25 | d << 17 | b << 9 | a
        }
        /// `v_cmp_<op>_u32 vcc, a, v<b>`
        const fn cmp(op: u32, a: u32, b: u32) -> u32 {
            0x7C00_0000 | op << 17 | b << 9 | a
        }
        const fn k(n: u32) -> u32 {
            128 + n
        }
        const fn v(n: u32) -> u32 {
            256 + n
        }
        const MUL: u32 = 0x0b;
        const LSHR: u32 = 0x16;
        const AND: u32 = 0x1b;
        const ADD: u32 = 0x25;
        const EQ: u32 = 0xc2;
        const NE: u32 = 0xc5;
        const VCC: u32 = 106;
        const EXEC: u32 = 126;
        let body = [
            // (v0 the lane, v1 the tile)
            vop2(LSHR, 2, k(5), 0), // v2 = the half of the wave
            vop2(AND, 3, v(1), 2),
            vop2(ADD, 3, k(7), 3), // v3 = the record, 7, or 8 in an upper half that holds another
            cmp(EQ, k(45), 0),
            0xD501_0004, // v_cndmask_b32 v4, 0, 1, vcc
            k(0) | k(1) << 9 | VCC << 18,
            vop2(LSHR, 5, k(2), 1),
            vop2(AND, 4, v(5), 4),
            vop2(ADD, 3, v(4), 3),
            vop2(ADD, 3, v(4), 3), // two more in lane 45 where it holds its own
            vop2(ADD, 5, v(2), 2),
            vop2(ADD, 5, k(1), 5),
            vop2(LSHR, 5, v(5), 1),
            vop2(AND, 5, k(1), 5),
            vop2(MUL, 3, v(5), 3), // 0 where the half is not marked
            vop1(0x001, 6, 128),   // v6 = 0
            cmp(NE, k(0), 3),
            sop1(0x010, 20, VCC),     // s20 = the marked lanes
            sop1(0x024, 14, VCC),     // s[14:15] = exec, exec &= the marked lanes
            0xBF88_0004,              // s_cbranch_execz over
            vop1(0x002, 21, vgpr(3)), // v_readfirstlane_b32 s21, v3
            cmp(EQ, 21, 3),
            0xD501_0006, // v_cndmask_b32 v6, 0, -1, vcc
            k(0) | 193 << 9 | VCC << 18,
            // over:
            sop1(0x004, EXEC, 14),
            cmp(EQ, 193, 6),
            sop1(0x010, 22, VCC),       // s22 = the lanes that agree
            0xBF06_0000 | 22 << 8 | 20, // s_cmp_eq_u32 s20, s22
            0x8000_0000 | 0x00a << 23 | 23 << 16 | k(0) << 8 | 255, // s_cselect_b32 s23, 100, 0
            100,
            0x8000_0000 | 23 << 16 | 22 << 8 | 23, // s_add_u32 s23, s23, s22
            vop1(0x001, 0, 23),
        ];
        let before = super::super::by_hash::TEST_RULE.replace(rule);
        let wave32 = lower::TEST_HOST_WAVE32.replace(Some(true));
        let shader = build_cs_full(&body, false, [64, 1, 1], true, true, None, |_| {});
        lower::TEST_HOST_WAVE32.set(wave32);
        super::super::by_hash::TEST_RULE.set(before);
        shader
    }

    /// A tile of two records, one to each half of the console wave, is not one of one record: in lane pairs
    /// (`by_hash::Rule::LanePairsFirst`), taken though the program's first form is a 32-lane one, every tile is
    /// stored as a model of the console has it, on a host of 32-lane waves. The first form takes such a tile for one of
    /// one record: that keeps this test from passing without the rule.
    #[test]
    fn a_tile_of_two_records_is_not_one_of_one() {
        let want = |tile: u32| {
            let record = |lane: u32| {
                let upper = lane / 32;
                let marked = tile >> (1 + 2 * upper) & 1;
                marked * (7 + (tile & upper) + 2 * (u32::from(lane == 45) & tile >> 2))
            };
            let records: Vec<u32> = (0..64).map(record).filter(|&r| r != 0).collect();
            let agree = records.iter().filter(|&r| *r == records[0]).count();
            (if agree == records.len() { 100 } else { 0 }) + agree as u32
        };
        let (halves, pairs) = (one_record_cs(None), one_record_cs(Some(super::super::by_hash::Rule::LanePairsFirst)));
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let host = match device(false) {
            Ok(host) => host,
            Err(e) => {
                eprintln!("no SM 6.6 hardware device ({e}); the runs skipped, the translations made");
                return;
            }
        };
        let tiles: Vec<[u32; 4]> = (0..16).map(|tile| [tile, 0, 0, 0]).collect();
        let wrong = |shader: &HostShader| -> Vec<u32> {
            let got = run(&host, shader, &tiles, None).expect("the dispatches");
            (0..16).filter(|&tile| got[tile as usize] != want(tile)).collect()
        };
        assert_eq!(wrong(&pairs), [0u32; 0], "the tiles stored wrong in lane pairs");
        // (11: both halves marked, each with one record, not the same)
        assert!(wrong(&halves).contains(&11), "each half on its own: {:?}", wrong(&halves));
    }

    /// The plain legacy product ([`super::super::lmul`]) runs as the form with the zero test,
    /// bit for bit, on the hardware adapter and WARP, whatever they do with denormals:
    /// `v_mul_legacy_f32` of 2.0 and |x|, of 2^100 and x² (`v_mul_f32 x, x`: a denormal, or a
    /// normal from the square of a denormal-small x), of 2^100 and float(i32 x), and of
    /// float(u32 x) and float(u32 y), over ±0, denormals, infinities, NaNs and others.
    #[test]
    fn plain_legacy_products_run_as_the_zero_test() {
        use super::super::lmul;
        const MUL_LEGACY: u32 = 0x07;
        const fn vop2(op: u32, vdst: u32, vsrc1: u32, src0: u32) -> u32 {
            op << 25 | vdst << 17 | vsrc1 << 9 | src0
        }
        // 2^100, a literal after the instruction.
        let big = 0x7180_0000;
        let programs: [(&str, Vec<u32>); 4] = [
            // VOP3 v_mul_legacy_f32 v0, 2.0, |v1|
            (
                "2.0 × |x|",
                vec![0x35 << 26 | 0x107 << 16 | 0b10 << 8, 257 << 9 | 244],
            ),
            (
                "2^100 × x²",
                vec![vop2(0x08, 6, 1, 257), vop2(MUL_LEGACY, 0, 6, 0xFF), big],
            ),
            (
                "2^100 × float(i32 x)",
                vec![vop1(0x05, 6, vgpr(1)), vop2(MUL_LEGACY, 0, 6, 0xFF), big],
            ),
            (
                "float(u32 x) × float(u32 y)",
                vec![
                    vop1(0x06, 5, vgpr(1)),
                    vop1(0x06, 6, vgpr(2)),
                    vop2(MUL_LEGACY, 0, 6, 256 + 5),
                ],
            ),
        ];
        let mut values = vec![
            0x0000_0000,
            0x0000_0001,
            0x0000_0002,
            0x007F_FFFF,
            0x0040_0000,
            0x0080_0000,
            0x1C80_0000,
            0x1F00_0000,
            0x2000_0000,
            0x3F80_0000,
            0x4000_0000,
            0x7F7F_FFFF,
            0x7F80_0000,
            0x7FC0_0000,
            0x7F80_0001,
            0x7FC1_2345,
            0x0000_0007,
            0x4B80_0001,
        ];
        let negatives: Vec<u32> = values.iter().map(|x| x | 0x8000_0000).collect();
        values.extend(negatives);
        let cases: Vec<[u32; 4]> = values
            .iter()
            .flat_map(|&x| values.iter().map(move |&y| [x, y, 0, 0]))
            .collect();
        for (name, body) in programs {
            let build = |on| {
                let before = lmul::set_test(Some(on));
                let shader = build_valu_cs(&body);
                lmul::set_test(before);
                shader
            };
            let (plain, tested) = (build(true), build(false));
            assert_ne!(
                plain.dxil, tested.dxil,
                "{name}: the plain product is not taken"
            );
            let mut want = Vec::new();
            run_cases(&tested, &cases, |backend, case, got| {
                want.push((backend.to_owned(), case, got))
            });
            let mut next = want.iter();
            run_cases(&plain, &cases, |backend, case, got| {
                let (b, c, w) = next.next().expect("as many results");
                assert_eq!((b.as_str(), c), (backend, &case));
                assert_eq!(
                    got, *w,
                    "{backend}: {name} of {:#010x}, {:#010x}: {got:#010x} plain, {w:#010x} with the zero test",
                    case[0], case[1]
                );
            });
        }
    }

    /// The hardware adapter's vendor and device ids and name, for a test's output.
    fn adapter_of(host: &Host) -> String {
        // SAFETY: plain DXGI calls with valid out pointers on a live device.
        unsafe {
            let desc = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
                .and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter1>(host.device.GetAdapterLuid()))
                .and_then(|a| a.GetDesc1());
            match desc {
                Ok(d) => {
                    let name = String::from_utf16_lossy(&d.Description);
                    format!("{:04x}:{:04x} {}", d.VendorId, d.DeviceId, name.trim_end_matches('\0'))
                }
                Err(e) => format!("unknown adapter ({e})"),
            }
        }
    }

    /// A maximum, a minimum, a three-way maximum and a legacy product beside a value the program
    /// computes never ±0 nor a denormal (`bitcode::Module::float_sign`): `0.5 + float(u32 x)`,
    /// `max(0.5, float(u32 x))`, and `f32::MAX + max(f32::MAX, float(u32 x))`, a sum that
    /// overflows to +∞. The new forms leave out the order of zeros and the computed factor's
    /// compare (`lower.rs` `max_min_in`, `legacy_product_in`); the old forms
    /// (`LEONIDA_LEGACY_MUL=0`) keep them. Both run on the hardware adapter and on WARP with
    /// the other operands ±0, denormals, normals, infinities and quiet and signalling NaNs of
    /// both signs, and give the same bits, whatever each backend does with denormals (printed).
    /// A value that can be +0, `max(0.5, float(u32 x)) - 0.5`, is not taken: both forms are the
    /// same program, the zero test kept (+0 × ∞ is +0, where a plain product gives a NaN).
    #[test]
    fn computed_operands_never_zero_run_as_the_old_forms() {
        use super::super::lmul;
        const ADD: u32 = 0x03;
        const MUL_LEGACY: u32 = 0x07;
        const MIN: u32 = 0x0F;
        const MAX: u32 = 0x10;
        const fn vop2(op: u32, vdst: u32, vsrc1: u32, src0: u32) -> u32 {
            op << 25 | vdst << 17 | vsrc1 << 9 | src0
        }
        // inline constants 0.5 and -0.5, the literal after the instruction, and f32::MAX
        let (half, minus_half, literal, top) = (240, 241, 255, f32::MAX.to_bits());
        let v = |n: u32| 256 + n;
        // v6 from x = v1 (v5 = float(u32 x)): (name, taken as never ±0 nor a denormal, code)
        let operands: [(&str, bool, Vec<u32>); 4] = [
            ("0.5 + float(u32 x)", true, vec![vop1(0x06, 5, vgpr(1)), vop2(ADD, 6, 5, half)]),
            ("max(0.5, float(u32 x))", true, vec![vop1(0x06, 5, vgpr(1)), vop2(MAX, 6, 5, half)]),
            (
                "max + max(max, float(u32 x))",
                true,
                vec![vop1(0x06, 5, vgpr(1)), vop2(MAX, 6, 5, literal), top, vop2(ADD, 6, 6, literal), top],
            ),
            (
                "max(0.5, float(u32 x)) - 0.5",
                false,
                vec![vop1(0x06, 5, vgpr(1)), vop2(MAX, 6, 5, half), vop2(ADD, 6, 6, minus_half)],
            ),
        ];
        // v0 from v6, y = v2 and z = v3: (name, reads z, code)
        let ops: [(&str, bool, Vec<u32>); 4] = [
            ("max(v6, y)", false, vec![vop2(MAX, 0, 2, v(6))]),
            ("min(y, v6)", false, vec![vop2(MIN, 0, 6, v(2))]),
            // VOP3 v_max3_f32 v0, v6, v2, v3
            ("max3(v6, y, z)", true, vec![0x35 << 26 | 0x154 << 16, v(3) << 18 | v(2) << 9 | v(6)]),
            ("legacy(v6, y)", false, vec![vop2(MUL_LEGACY, 0, 2, v(6))]),
        ];
        let xs = [0, 1, 2, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF];
        let mut ys: Vec<u32> = vec![
            0x0000_0000, // ±0
            0x0000_0001, // the least and the greatest denormals
            0x007F_FFFF,
            0x0080_0000, // the least normal
            0x3F00_0000, // 0.5, 1, 2^31, 2^32, the greatest
            0x3F80_0000,
            0x4F00_0000,
            0x4F80_0000,
            0x7F7F_FFFF,
            0x7F80_0000, // ∞
            0x7FC0_0000, // quiet NaNs
            0x7FC1_2345,
            0x7F80_0001, // signalling NaNs
            0x7FA0_0000,
        ];
        let negatives: Vec<u32> = ys.iter().map(|y| y | 0x8000_0000).collect();
        ys.extend(negatives);
        let zs = [0, 0x8000_0000, 0x8000_0001, 0x3F80_0000, 0x7F80_0000, 0xFF80_0000, 0x7FC0_0000, 0x7F80_0001];
        {
            let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            match device(false) {
                Ok(host) => eprintln!("hardware: {}", adapter_of(&host)),
                Err(e) => eprintln!("hardware: none ({e})"),
            }
        }
        let mut flushed: Vec<(String, bool)> = Vec::new();
        for (operand, taken, code) in &operands {
            for (op, reads_z, op_code) in &ops {
                if !taken && *reads_z {
                    continue;
                }
                let name = format!("{op} of v6 = {operand}");
                let mut body = code.clone();
                body.extend(op_code);
                let build = |on| {
                    let before = lmul::set_test(Some(on));
                    let shader = build_valu_cs(&body);
                    lmul::set_test(before);
                    shader
                };
                let (new, old) = (build(true), build(false));
                let cases: Vec<[u32; 4]> = xs
                    .iter()
                    .flat_map(|&x| ys.iter().map(move |&y| (x, y)))
                    .flat_map(|(x, y)| {
                        let zs: &[u32] = if *reads_z { &zs } else { &[0] };
                        zs.iter().map(move |&z| [x, y, z, 0])
                    })
                    .collect();
                let mut want = Vec::new();
                run_cases(&old, &cases, |backend, case, got| want.push((backend.to_owned(), case, got)));
                let mut next = want.iter();
                run_cases(&new, &cases, |backend, case, got| {
                    let (b, c, w) = next.next().expect("as many results");
                    assert_eq!((b.as_str(), c), (backend, &case));
                    assert_eq!(
                        got, *w,
                        "{backend}: {name} of x {:#010x}, y {:#010x}, z {:#010x}: {got:#010x} new, {w:#010x} old",
                        case[0], case[1], case[2]
                    );
                    // min(y, v6) of a negative denormal y below v6: y, or -0 where results flush
                    if *op == "min(y, v6)" && *taken && case[1] == 0x8000_0001 {
                        flushed.push((backend.to_owned(), got == 0x8000_0000));
                    }
                });
                assert_eq!(new.dxil != old.dxil, *taken, "{name}: the new form taken");
            }
        }
        flushed.sort();
        flushed.dedup();
        for (backend, flush) in &flushed {
            eprintln!("{backend}: f32 denormal results {}", if *flush { "flushed" } else { "kept" });
        }
        assert!(!flushed.is_empty(), "no backend ran");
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
                    let typed = Typed { slot, format, stride, read, texture: None };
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

    /// `inputs`, f32 rounded to 16 bits as `v_cvt_f16_f32` rounds them (to nearest even, the
    /// MODE a program starts with) and as `v_cvt_pkrtz_f16_f32` does (toward zero, two
    /// halves), on the host's adapter and on WARP: the bits of the translator's CPU model
    /// (`lower::f16_bits_reference`), whatever the host does with f32 denormals.
    fn f16_rounding_runs_as_its_cpu_model_on(inputs: &[u32]) {
        // v_cvt_f16_f32 v0, v1; v_cvt_pkrtz_f16_f32 v0, v1, v2
        let nearest = build_valu_cs(&[vop1(0x0A, 0, vgpr(1))]);
        let toward_zero = build_valu_cs(&[0x2F << 25 | 2 << 9 | u32::from(vgpr(1))]);
        let cases: Vec<[u32; 4]> = inputs.iter().zip(inputs.iter().rev()).map(|(&x, &y)| [x, y, 0, 0]).collect();
        // how many results are wrong, and the first few
        let (mut wrong, mut first) = (0u64, Vec::new());
        let mut note = |what: String| {
            wrong += 1;
            if first.len() < 40 {
                first.push(what);
            }
        };
        for part in cases.chunks(1 << 16) {
            run_cases(&nearest, part, |backend, [x, ..], got| {
                let want = lower::f16_bits_reference(x, false);
                if got & 0xFFFF != want {
                    note(format!("{backend}: v_cvt_f16_f32 {x:#010x}: {:#06x}, want {want:#06x}", got & 0xFFFF));
                }
            });
            run_cases(&toward_zero, part, |backend, [x, y, ..], got| {
                let want = lower::f16_bits_reference(x, true) | lower::f16_bits_reference(y, true) << 16;
                if got != want {
                    note(format!("{backend}: v_cvt_pkrtz_f16_f32 {x:#010x}, {y:#010x}: {got:#010x}, want {want:#010x}"));
                }
            });
        }
        assert_eq!(wrong, 0, "{wrong} wrong, the first:\n{}", first.join("\n"));
    }

    /// [`f16_rounding_runs_as_its_cpu_model_on`] the edge inputs.
    #[test]
    fn f16_rounding_runs_as_its_cpu_model() {
        f16_rounding_runs_as_its_cpu_model_on(&lower::f16_edge_inputs());
    }

    /// [`f16_rounding_runs_as_its_cpu_model_on`] the sample of `lower::f16_sample_inputs`
    /// (every value of the top 16 bits, with ties and their neighbours below): a minute,
    /// mostly WARP's. `cargo test -p leonida-shader --lib
    /// f16_rounding_runs_as_its_cpu_model_on_the_sample -- --ignored`.
    #[test]
    #[ignore = "1.4 million inputs, a minute on WARP"]
    fn f16_rounding_runs_as_its_cpu_model_on_the_sample() {
        f16_rounding_runs_as_its_cpu_model_on(&lower::f16_sample_inputs());
    }

    /// Threads of a group of [`f16_rounding_shader`], and its groups in a dispatch: two
    /// inputs a thread, 2^26 a dispatch.
    const F16_GROUP: u32 = 1024;
    const F16_GROUPS: u32 = 1 << 15;

    /// A compute program of [`F16_GROUP`] threads that rounds two f32 to 16 bits each, as
    /// the translator emits the rounding (`lower::f16_bits_in`, to nearest even or toward
    /// zero): thread `t` takes `base + 2t` and the one after (`base` user data dword 0) and
    /// stores both halves, the first in the low bits, to dword `t` of root UAV 0.
    fn f16_rounding_shader(rtz: bool) -> HostShader {
        use super::super::UserData;
        use super::super::bitcode::{Attr, Bin, Term};
        use super::super::shader::Shader;

        let mut s = Shader::new(false);
        s.threads = Some([F16_GROUP, 1, 1]);
        s.user_data = 1;
        let b = s.entry;
        let (i32t, void) = (s.t.i32, s.t.void);
        let (zero, one) = (s.m.i32(0), s.m.i32(1));
        let user_data = s.user_data_handle();
        let out = s.root_uav_handle(0);
        let row = s.op(b, "cbufferLoadLegacy.i32", Attr::ReadOnly, s.t.cbuf_ret, 59, &[user_data, zero]);
        let base = s.m.extract(b, row, 0);
        let t = s.op(b, "threadId.i32", Attr::ReadNone, i32t, 93, &[zero]);
        let first = s.m.bin(b, Bin::Shl, t, one);
        let first = s.m.bin(b, Bin::Add, base, first);
        let second = s.m.bin(b, Bin::Or, first, one);
        let low = lower::f16_bits_in(&mut s, b, first, rtz);
        let high = lower::f16_bits_in(&mut s, b, second, rtz);
        let k16 = s.m.i32(16);
        let high = s.m.bin(b, Bin::Shl, high, k16);
        let both = s.m.bin(b, Bin::Or, low, high);
        let k2 = s.m.i32(2);
        let at = s.m.bin(b, Bin::Shl, t, k2);
        let (undef, mask, four) = (s.m.undef(i32t), s.m.i8(1), s.m.i32(4));
        s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[out, at, undef, both, undef, undef, undef, mask, four]);
        s.m.terminate(b, Term::Ret);
        let shader = HostShader {
            stage: HwStage::Cs,
            dxil: s.finish(),
            user_data: vec![UserData { index: 0, slot: 0, root: RootType::Constants, dword: 0 }],
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            table_lists: Vec::new(),
            root_constants: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: vec![0],
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            packed_outputs: false,
        };
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
        shader
    }

    /// [`f16_rounding_shader`] dispatched once per round in [`F16_GROUPS`] groups, user data
    /// dword 0 the round's first input, and the dwords it stored read back into
    /// `check(first input, dwords)`.
    fn run_f16_rounds(host: &Host, shader: &HostShader, rounds: u32, mut check: impl FnMut(u32, &[u32])) -> Result<(), String> {
        let (root, pso) = host.compute_pipeline(shader)?;
        let device = &host.device;
        let threads = u64::from(F16_GROUP) * u64::from(F16_GROUPS);
        let bytes = 4 * threads;
        // SAFETY: D3D12 calls on live objects with valid descriptions; the list's resources
        // outlive each execution (waited for before the next).
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .map_err(|e| e.to_string())?;
            let alloc: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(|e| e.to_string())?;
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .map_err(|e| e.to_string())?;
            let out = buffer(device, bytes, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            let back = buffer(device, bytes, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(|e| e.to_string())?;
            for round in 0..rounds {
                if round > 0 {
                    alloc.Reset().map_err(|e| e.to_string())?;
                    list.Reset(&alloc, None).map_err(|e| e.to_string())?;
                }
                let first = round.wrapping_mul(2 * threads as u32);
                let user_data = [first, 0, 0, 0];
                list.SetComputeRootSignature(&root);
                list.SetPipelineState(&pso);
                list.SetComputeRoot32BitConstants(0, 4, user_data.as_ptr().cast(), 0);
                list.SetComputeRootUnorderedAccessView(1, out.GetGPUVirtualAddress());
                list.Dispatch(F16_GROUPS, 1, 1);
                list.ResourceBarrier(&[transition(&out, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                list.CopyBufferRegion(&back, 0, &out, 0, bytes);
                list.ResourceBarrier(&[transition(&out, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
                list.Close().map_err(|e| e.to_string())?;
                queue.ExecuteCommandLists(&[Some(list.cast().map_err(|e| e.to_string())?)]);
                queue.Signal(&fence, u64::from(round) + 1).map_err(|e| e.to_string())?;
                let start = std::time::Instant::now();
                while fence.GetCompletedValue() < u64::from(round) + 1 {
                    if let Err(e) = device.GetDeviceRemovedReason() {
                        return Err(format!("device removed: {e}"));
                    }
                    if start.elapsed().as_secs() > 600 {
                        return Err(format!("round {round} did not complete"));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                let mut p = std::ptr::null_mut();
                back.Map(0, None, Some(&mut p)).map_err(|e| e.to_string())?;
                check(first, std::slice::from_raw_parts(p.cast::<u32>(), threads as usize));
                back.Unmap(0, None);
            }
        }
        Ok(())
    }

    /// The rounding of an f32 to 16 bits the translator emits (`lower::f16_bits_in`), run
    /// on the host's adapter for every f32, to nearest even and toward zero: the bits of its
    /// CPU model (`lower::f16_bits_reference`). The CPU run of the emitted arithmetic
    /// (`lower::f16_bits_tests`) cannot show how the host's `Round_ne` breaks ties, nor that
    /// its compiler keeps the float steps as written. (WARP takes the sample:
    /// [`f16_rounding_runs_as_its_cpu_model_on_the_sample`].) In a release build: `cargo test
    /// --release -p leonida-shader --lib on_every_input_on_the_gpu -- --ignored`.
    #[test]
    #[ignore = "every f32 twice on the host's adapter: run in a release build"]
    fn f16_rounding_gives_the_references_bits_on_every_input_on_the_gpu() {
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let host = device(false).unwrap_or_else(|e| panic!("no SM 6.6 hardware device: {e}"));
        // SAFETY: plain DXGI calls with valid out pointers.
        let adapter = unsafe {
            CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
                .and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter1>(host.device.GetAdapterLuid()))
                .and_then(|a| a.GetDesc1())
                .map(|d| String::from_utf16_lossy(&d.Description).trim_end_matches('\0').to_owned())
                .unwrap_or_default()
        };
        let per_round = 2 * u64::from(F16_GROUP) * u64::from(F16_GROUPS);
        let rounds = ((1u64 << 32) / per_round) as u32;
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(1, 8));
        let mut failed = Vec::new();
        for rtz in [false, true] {
            let shader = f16_rounding_shader(rtz);
            let start = std::time::Instant::now();
            let (mut differ, mut first) = (0u64, Vec::new());
            run_f16_rounds(&host, &shader, rounds, |base, words| {
                let part = words.len().div_ceil(workers);
                let found: Vec<(u64, Vec<(u32, u32, u32)>)> = std::thread::scope(|scope| {
                    let runs: Vec<_> = words
                        .chunks(part)
                        .enumerate()
                        .map(|(n, chunk)| {
                            scope.spawn(move || {
                                let (mut count, mut some) = (0, Vec::new());
                                for (i, &got) in chunk.iter().enumerate() {
                                    let x = base.wrapping_add(2 * (n * part + i) as u32);
                                    let want =
                                        lower::f16_bits_reference(x, rtz) | lower::f16_bits_reference(x + 1, rtz) << 16;
                                    if got != want {
                                        count += 1;
                                        if some.len() < 8 {
                                            some.push((x, got, want));
                                        }
                                    }
                                }
                                (count, some)
                            })
                        })
                        .collect();
                    runs.into_iter().map(|r| r.join().expect("a worker")).collect()
                });
                for (count, some) in found {
                    differ += count;
                    first.extend(some);
                }
                first.truncate(8);
            })
            .unwrap_or_else(|e| panic!("{adapter}: {e}"));
            let what = format!(
                "{adapter}, toward zero {rtz}: {differ} of 2^32 inputs differ in {:.1} s",
                start.elapsed().as_secs_f64()
            );
            eprintln!("{what}");
            for (x, got, want) in &first {
                eprintln!("  {x:#010x} and the next: {got:#010x}, want {want:#010x}");
            }
            if differ != 0 {
                failed.push(what);
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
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

        /// `LEONIDA_MEDIAN_BITS`: an Intel card's median is chosen by its bits, still so behind the clean-up, and gives what the other gives,
        /// one that is no number in any place included.
        #[test]
        fn a_median_chosen_by_its_bits_is_the_same_median() {
            use crate::emit::amd::{MEDIAN_BITS, TEST_HOST_INTEL};
            if MEDIAN_BITS.asked().is_some() {
                return; // (its switch set where the tests run)
            }
            let body = vop3_med3(0, vgpr(1), vgpr(2), vgpr(3));
            let on = |intel| {
                TEST_HOST_INTEL.set(Some(intel));
                let shader = with_float_bits(0, || build_valu_cs(&body));
                TEST_HOST_INTEL.set(None);
                shader
            };
            let (floats, bits) = (on(false), on(true));
            assert_ne!(floats.dxil, bits.dxil, "the clean-up made the other of it again");
            let mut cases = Vec::new();
            for &a in &EDGE_F32 {
                for &b in &EDGE_F32 {
                    cases.extend(EDGE_F32.map(|c| [a, b, c, 0]));
                }
            }
            let mut were = Vec::new();
            run_cases(&floats, &cases, |label, case, got| were.push((label.to_owned(), case, got)));
            let mut were = were.into_iter();
            run_cases(&bits, &cases, |label, case, got| {
                let (backend, of, was) = were.next().expect("as many");
                assert_eq!((backend.as_str(), of), (label, case));
                assert!(bits_match_nan_aware(got, was), "{label} {case:08x?}: {got:#010x}, and {was:#010x} between floats");
            });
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

    // amd-only: begin
    /// `LEONIDA_DWORD_COMPARES`: every 64-bit compare, and the carry of `v_mad_u64_u32`, gives
    /// on the host what it gives here, with the form on an AMD host has and without, where the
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
            crate::emit::amd::TEST_HOST_AMD.set(Some(amd));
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
            crate::emit::amd::TEST_HOST_AMD.set(None);
            for (op, holds, shader) in &built {
                run_cases(shader, &cases, |label, [a, b, c, d], got| {
                    let want = u32::from(holds(wide(a, b), wide(b, c)));
                    assert_eq!(got, want, "{label}, amd forms {amd}, op {op:#x}, {:#x?}", [a, b, c, d]);
                });
            }
            run_cases(&carry, &cases, |label, [a, b, c, d], got| {
                let want = (u64::from(a) * u64::from(b)).overflowing_add(wide(b, c)).1;
                assert_eq!(got, u32::from(want), "{label}, amd forms {amd}, carry, {:#x?}", [a, b, c, d]);
            });
        }
    }

    /// `LEONIDA_LOOP_EXIT`: a loop that leaves from its middle, with a last block that only
    /// jumps back, gives the same with its limit met in its own exit (an AMD host) and in that
    /// last block; past the limit a lane goes on after the loop there.
    #[test]
    fn a_latch_behind_a_branch_is_counted_by_the_branch_on_an_amd_host() {
        let v_add_v0 = |v: u8| 0x25 << 25 | u32::from(v) << 9 | 0x100;
        let sopp = |op: u32, rel: i16| 0xBF80_0000 | op << 16 | u32::from(rel as u16);
        // v0 = 0, s20 = 0; loop: v0 += v2; s20 += 1; leave if s20 >= s0; v0 += v3; back
        let body = [
            vop1(0x01, 0, 128),
            s_mov_b32(20, 0x80),
            v_add_v0(2),
            0x8000_0000 | 20 << 16 | 129 << 8 | 20,
            0xBF00_0000 | 0x09 << 16 | 20,
            sopp(5, 2),
            v_add_v0(3),
            sopp(2, -6),
        ];
        let cases: Vec<[u32; 4]> = [0u32, 1, 2, 3, 7, 100, 4000].iter().map(|&n| [n, 3, 10_000, 0]).collect();
        for amd in [false, true] {
            crate::emit::amd::TEST_HOST_AMD.set(Some(amd));
            lower::LATCHES_COUNTED.set(0);
            let shader = build_valu_cs(&body);
            crate::emit::amd::TEST_HOST_AMD.set(None);
            assert_eq!(lower::LATCHES_COUNTED.get(), u32::from(amd));
            run_cases(&shader, &cases, |label, [n, a, b, _], got| {
                let n = n.max(1);
                assert_eq!(got, n * a + (n - 1) * b, "{label}, amd forms {amd}, {n} iterations");
            });
            // A loop the limit stops (4,096 in a compute program) ends: the store after it is
            // reached, the limit being met in the loop's one exit on either host
            // (`lower::guard_exits` where the form is off).
            run_cases(&shader, &[[1_000_000, 1, 0, 0]], |label, _, got| {
                assert_eq!(got, 4096, "{label}, amd forms {amd}, the limit");
            });
        }
    }

    /// A lifted limit (`lifted_limits`): what is within it goes as before, what is over it is no longer left out and gets
    /// the entry's results. Where a compare can run without the limit's, nothing is lifted.
    #[test]
    fn what_is_over_a_lifted_limit_is_not_left_out() {
        use super::super::lifted_limits::{Lifted, TEST};
        // v[vdst] = vcc ? 1 (v5) : 0
        let vcc_to = |vdst: u32| 0x0200_0000 | vdst << 17 | 5 << 9 | 128;
        // v0 = v[src] << by | v0
        let into_v0 = |src: u32, by: u32| [0xD76F_0000, 0x100 | src | (128 + by) << 9 | 0x100 << 18];
        for (branch, lifted) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut body = vec![vop1(0x001, 0, 128), vop1(0x001, 5, 129)];
            if branch {
                // s_cmp_eq_u32 s0, 0; s_cbranch_scc1 past the limit's compare and its use
                body.extend([0xBF06_8000, 0xBF85_0002]);
            }
            // (the seven words `build_cs_full` puts first)
            let limit = 4 * (7 + body.len());
            body.extend([0x7C00_0000 | 0x84 << 17 | 2 << 9 | 144, vcc_to(0)]); // 16 > v2 (i32)
            let under_one = 0x7C00_0000 | 0x04 << 17 | 3 << 9 | 242; // 1.0 > v3
            body.extend([under_one, vcc_to(6), under_one, vcc_to(7)]);
            body.extend(into_v0(6, 1));
            body.extend(into_v0(7, 2));
            let over: &'static [(usize, bool)] = Vec::leak(vec![(limit + 8, true), (limit + 16, false)]);
            TEST.set(lifted.then_some(Lifted { limit, over }));
            let shader = build_cs_full(&body, false, [1, 1, 1], false, true, None, |_| {});
            TEST.set(None);
            let mut cases = Vec::new();
            for n in [0u32, 15, 16, 39] {
                for x in [0.5f32, 2.0] {
                    cases.extend([[0, n, x.to_bits(), 0], [1, n, x.to_bits(), 0]]);
                }
            }
            run_cases(&shader, &cases, |backend, [s0, n, x, _], got| {
                let (within, under) = (n < 16, f32::from_bits(x) < 1.0);
                let want = if lifted && !branch {
                    [true, !within || under, within && under]
                } else {
                    [within && !(branch && s0 == 0), under, under]
                };
                let want = (0..3).map(|k| u32::from(want[k]) << k).sum::<u32>();
                assert_eq!(got, want, "{backend}: branch {branch}, lifted {lifted}, n {n}, under one {under}");
            });
        }
    }

    /// [`run`] on Windows' software card alone: whole numbers are the same on every card.
    fn run_on_software(shader: &HostShader, cases: &[[u32; 4]]) -> Vec<u32> {
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let host = device(true).expect("Windows' software card");
        cases.chunks(1024).flat_map(|cases| run(&host, shader, cases, None).expect("ran")).collect()
    }

    /// `body` as it is and with its products made of halves (`halved_products`).
    fn both_products(body: &[u32]) -> [HostShader; 2] {
        use super::super::halved_products::TEST;
        [false, true].map(|halved| {
            TEST.set(halved);
            let shader = build_valu_cs(body);
            TEST.set(false);
            shader
        })
    }

    /// Whether the card is asked for 64-bit whole numbers.
    fn asks_for_64_bits(shader: &HostShader) -> bool {
        let parsed = crate::dxbc::Container::parse(&shader.dxil).expect("a container");
        let features = parsed.part(crate::dxbc::FourCC::SFI0).map_or(0, |part| u64::from_le_bytes(part.data.try_into().expect("eight bytes")));
        features & 0x8000 != 0
    }

    /// The numbers a carry could go wrong at, and `n` others.
    fn numbers(n: usize) -> Vec<u32> {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let edges = [0, 1, 2, 3, 0x7FFF, 0x8000, 0xFFFE, 0xFFFF, 0x1_0000, 0x1_0001, 0x1_FFFF, 0x7FFF_FFFF, 0x8000_0000, 0xFFFE_FFFF, 0xFFFF_0000, 0xFFFF_0001, 0xFFFF_FFFE, u32::MAX];
        let others = std::iter::repeat_with(|| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            // (as many small ones as large ones)
            (state >> 32) as u32 >> (state as u32 % 32)
        });
        edges.into_iter().chain(others.take(n)).collect()
    }

    /// The high half of a product of two numbers, without a 64-bit one in the program: the same for every pair of the edges and
    /// for some thousand others. One with a sign stays as it is.
    #[test]
    fn the_high_half_of_a_product_needs_no_64_bit_number() {
        let [wide, halved] = both_products(&[0xD56A_0000, 257 | 258 << 9]); // v_mul_hi_u32 v0, v1, v2
        assert_eq!([&wide, &halved].map(asks_for_64_bits), [true, false]);
        let edges = numbers(0);
        let others = numbers(8192);
        let mut cases: Vec<[u32; 4]> = edges.iter().flat_map(|&a| edges.iter().map(move |&b| [a, b, 0, 0])).collect();
        cases.extend(others[edges.len()..].chunks(2).map(|n| [n[0], n[1], 0, 0]));
        let want: Vec<u32> = cases.iter().map(|c| ((u64::from(c[0]) * u64::from(c[1])) >> 32) as u32).collect();
        for (what, shader) in [("as it is", &wide), ("of halves", &halved)] {
            let got = run_on_software(shader, &cases);
            if let Some(n) = (0..cases.len()).find(|&n| got[n] != want[n]) {
                panic!("{what}: {:#x} x {:#x} is {:#x}, not {:#x}", cases[n][0], cases[n][1], want[n], got[n]);
            }
        }
        let [wide, same] = both_products(&[0xD56C_0000, 257 | 258 << 9]); // v_mul_hi_i32
        assert_eq!(wide.dxil, same.dxil);
    }

    /// The division the listed program makes, what is left over and what it gives by nought: the same to the bit.
    #[test]
    fn a_division_is_the_same_with_products_of_halves() {
        const fn vop2(op: u32, vdst: u32, vsrc1: u32, src0: u32) -> u32 {
            op << 25 | vdst << 17 | vsrc1 << 9 | src0
        }
        let vop3 = |op: u32, vdst: u32, a: u32, b: u32| [0xD400_0000 | op << 16 | vdst, a | b << 9];
        // v1 by v2: a reciprocal of v2 times the largest float below 2^32, made whole; made better by what it misses; the
        // quotient; what is left (up to two times v2 too much, which the program takes off behind it).
        let mut body = vec![vop1(0x006, 5, vgpr(2)), vop1(0x02A, 5, vgpr(5)), vop2(0x08, 5, 5, 255), 0x4F7F_FFFE, vop1(0x007, 5, vgpr(5)), vop2(0x26, 6, 2, 128)];
        body.extend(vop3(0x169, 6, 256 + 6, 256 + 5)); // v6 = -v2 * v5
        body.extend(vop3(0x16A, 6, 256 + 5, 256 + 6)); // the high half of v5 * v6
        body.push(vop2(0x25, 5, 6, 256 + 5));
        body.extend(vop3(0x16A, 5, 256 + 1, 256 + 5)); // the high half of v1 * v5
        body.extend(vop3(0x169, 5, 256 + 5, 256 + 2));
        body.push(vop2(0x26, 0, 5, 256 + 1));
        let [wide, halved] = both_products(&body);
        assert_eq!([&wide, &halved].map(asks_for_64_bits), [true, false]);
        let numbers = numbers(300);
        // (17 bits: what the program has for the number it divides by.)
        let by = [0u32, 1, 2, 3, 5, 7, 63, 64, 127, 128, 255, 1000, 0xFFFF, 0x1_0000, 0x1_FFFE, 0x1_FFFF];
        let cases: Vec<[u32; 4]> = numbers.iter().flat_map(|&n| by.iter().map(move |&by| [n, by, 0, 0])).collect();
        let [as_it_is, of_halves] = [&wide, &halved].map(|shader| run_on_software(shader, &cases));
        for ((case, was), is) in cases.iter().zip(as_it_is).zip(of_halves) {
            assert_eq!(is, was, "{case:x?}");
            let [n, by, ..] = *case;
            if by != 0 {
                assert!(is % by == n % by && is < 3 * by, "{case:x?}: {is:#x} left");
            }
        }
    }

    /// The history of the indirect light at Low: a multiplication becomes a branch to unused words behind the program's
    /// end, which do it or leave it out and come back to the instruction after it.
    #[test]
    fn the_low_lights_history_goes_past_the_end_and_comes_back() {
        let rules: Vec<_> = super::super::by_hash::CODE.iter().filter(|r| (r.len, r.fnv) == (7808, 0xe36f_ad00_adf6_e332)).collect();
        let [there, detour] = rules[..] else { panic!("a branch and its detour") };
        assert!(there.every_host && detour.every_host && there.to <= detour.from && detour.to <= there.len);
        assert_eq!((there.to - there.from, detour.to - detour.from), (4, 4 * detour.words.len()));
        // where a branch at `at` goes, and which it is
        let branch = |at: usize, word: u32| (word >> 16, at.wrapping_add_signed(4 + 4 * isize::from(word as u16 as i16)));
        assert_eq!(branch(there.from, there.words[0]), (0xBF82, detour.from), "s_branch");
        assert_eq!(branch(detour.from + 4, detour.words[1]), (0xBF85, detour.from + 12), "s_cbranch_scc1");
        assert_eq!(branch(detour.from + 12, detour.words[3]), (0xBF82, there.to), "s_branch");
        // And the replacement keeps the weight there too.
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace/screen_probes_resolve.hlsli");
        let source = std::fs::read_to_string(file).unwrap();
        assert_eq!(source.matches("float accNormalConf = 1.0f;").count(), 1);
    }

    /// The weight of the indirect light's history with the words of its rule in `by_hash::CODE`: times the match of the
    /// surfaces where the tolerance they are compared with is above 0, and left alone where it is not and nothing was
    /// compared. The title's multiplication alone takes the match, 0, there too.
    #[test]
    fn the_lights_history_keeps_its_weight_where_no_surface_was_compared() {
        let rules: Vec<_> = super::super::by_hash::CODE.iter().filter(|r| (r.len, r.fnv) == (7808, 0xe36f_ad00_adf6_e332)).collect();
        let [(at, there), (behind, detour)] = [rules[0], rules[1]].map(|r| (r.from, r.words));
        let body = |ours: bool| {
            let mut body = vec![s_mov_b32(42, 0), vop1(0x001, 35, sgpr(1)), vop1(0x001, 52, sgpr(2))];
            let first = body.len();
            body.push(if ours { there[0] } else { detour[2] });
            body.push(vop1(0x001, 0, vgpr(35)));
            // over the distance the title's program has between the two
            let end = first + (behind - at) / 4 + detour.len();
            body.push(0xBF82_0000 | (end - body.len() - 1) as u32);
            body.resize(end - detour.len(), 0xBF80_0000);
            body.extend(detour);
            body
        };
        let cases = [0.0f32, -0.0, -1.0, 0.25, 1.0e-30].map(|tolerance| {
            [[0.75f32, 0.0], [0.75, 0.5]].map(|[weight, found]| [tolerance.to_bits(), weight.to_bits(), found.to_bits(), 0])
        });
        for ours in [true, false] {
            run_cases(&build_valu_cs(&body(ours)), cases.as_flattened(), |backend, case, got| {
                let [tolerance, weight, found, _] = case.map(f32::from_bits);
                let kept = ours && tolerance <= 0.0;
                let want = if kept { weight } else { weight * found };
                assert_eq!(f32::from_bits(got), want, "{backend}: ours {ours}, tolerance {tolerance}, match {found}");
            });
        }
    }

    /// `LEONIDA_FIRE_ROUNDS`: fewer turns allowed change nothing in a loop that ends within them by itself, on the
    /// card and on the CPU's device, and stop one that would go on, which then goes on behind the loop.
    #[test]
    fn fewer_rounds_stop_only_a_loop_that_goes_past_them() {
        use super::super::by_hash::{Lowering, enter_lowering};
        let v_add_v0 = |v: u8| 0x25 << 25 | u32::from(v) << 9 | 0x100;
        let sopp = |op: u32, rel: i16| 0xBF80_0000 | op << 16 | u32::from(rel as u16);
        // v0 = 0, s20 = 0; loop: v0 += v2; s20 += 1; leave if s20 >= s0; v0 += v3; back
        let body = [
            vop1(0x01, 0, 128),
            s_mov_b32(20, 0x80),
            v_add_v0(2),
            0x8000_0000 | 20 << 16 | 129 << 8 | 20,
            0xBF00_0000 | 0x09 << 16 | 20,
            sopp(5, 2),
            v_add_v0(3),
            sopp(2, -6),
        ];
        let with = |rounds| {
            let _listed = enter_lowering(Lowering { rounds, ..Lowering::default() });
            build_valu_cs(&body)
        };
        let (all, fewer) = (with(None), with(Some(64)));
        assert_ne!(all.dxil, fewer.dxil);
        assert_eq!(all.dxil, build_valu_cs(&body).dxil, "not listed: as it was");
        let within: Vec<[u32; 4]> = [0u32, 1, 2, 7, 63, 64].iter().map(|&n| [n, 3, 10_000, 0]).collect();
        for shader in [&all, &fewer] {
            run_cases(shader, &within, |label, [n, a, b, _], got| {
                let n = n.max(1);
                assert_eq!(got, n * a + (n - 1) * b, "{label}, {n} turns");
            });
        }
        let past = [[65, 1, 0, 0], [1_000_000, 1, 0, 0]];
        run_cases(&all, &past, |label, [n, ..], got| assert_eq!(got, n.min(4096), "{label}"));
        run_cases(&fewer, &past, |label, _, got| assert_eq!(got, 64, "{label}"));
    }

    /// `LEONIDA_OWN_FLOATS`: on an AMD host the maximum and minimum of two floats, and the
    /// conversion to 16 bits toward zero, give what they give elsewhere, but for the sign of a
    /// zero of two (this card's own order, where it is not an AMD one).
    #[test]
    fn the_hosts_own_max_min_and_narrowing_give_the_same_numbers() {
        let on_host = |amd: bool, body: &[u32]| {
            crate::emit::amd::TEST_HOST_AMD.set(Some(amd));
            let shader = build_valu_cs(body);
            crate::emit::amd::TEST_HOST_AMD.set(None);
            shader
        };
        let floats: Vec<u32> = [0.0f32, 1.0, 0.5, 2.0, 1e-5, 6.1e-5, 5.97e-8, 0.333_333_34, 65504.0, 65519.9, 65520.0, 1e6, f32::INFINITY]
            .iter()
            .flat_map(|x| [x.to_bits(), (-x).to_bits()])
            .chain((0..200u32).map(|k| 0x3300_0000 + k * 0x0015_4321))
            .collect();
        let pairs: Vec<[u32; 4]> =
            floats.iter().step_by(5).flat_map(|&a| floats.iter().step_by(7).map(move |&b| [a, b, 0, 0])).collect();
        for (op, max) in [(0x10u32, true), (0x0F, false)] {
            let body = [op << 25 | 2 << 9 | 0x101];
            assert_ne!(on_host(true, &body).dxil, on_host(false, &body).dxil);
            run_cases(&on_host(true, &body), &pairs, |label, [a, b, ..], got| {
                let (a, b) = (f32::from_bits(a), f32::from_bits(b));
                let want = if max { a.max(b) } else { a.min(b) };
                assert_eq!(f32::from_bits(got), want, "{label}, max {max}, {a} {b}");
            });
        }
        // s_round_mode: 16-bit values toward zero; v_cvt_f16_f32 v0, v1
        let body = [0xBF80_0000 | 0x24 << 16 | 0xC, vop1(0x0A, 0, vgpr(1))];
        let cases: Vec<[u32; 4]> = floats.iter().map(|&x| [x, 0, 0, 0]).collect();
        for amd in [false, true] {
            run_cases(&on_host(amd, &body), &cases, |label, [x, ..], got| {
                assert_eq!(got & 0xFFFF, lower::f16_bits_reference(x, true), "{label}, amd forms {amd}, {x:#x}");
            });
        }
    }

    /// `build` with the host an AMD card (`amd`) or not.
    fn on_amd<R>(amd: bool, build: impl FnOnce() -> R) -> R {
        let was = crate::emit::amd::TEST_HOST_AMD.replace(Some(amd));
        let built = build();
        crate::emit::amd::TEST_HOST_AMD.set(was);
        built
    }

    /// A pixel program that gives its target the value the first lane below a mask holds, as the console compiler writes a turn
    /// of a loop over the lanes' values: a compare's mask, its first set bit, that lane's value. In console waves of 64 lanes
    /// (`wave64`) the bit is of both dwords.
    fn first_lanes_value_ps(wave64: bool) -> Vec<u8> {
        // v_mbcnt_lo_u32_b32 v1, -1, 0 (a value of each lane's own); v_cmp_gt_u32 vcc, 3, v1;
        // s_ff1_i32_b32 s0, vcc_lo (or _b64 s0, vcc); v_readlane_b32 s1, v1, s0; v_mov_b32 v4, s1;
        // exp mrt0 v4, v4, v4, v4 done vm
        let first = 0xBE80_0000 | if wave64 { 0x14 } else { 0x13 } << 8 | VCC_LO;
        let words = [
            0x35 << 26 | 0x365 << 16 | 1,
            128 << 9 | 193,
            0x7C00_0000 | 0xC4 << 17 | 1 << 9 | 131,
            first,
            0x35 << 26 | 0x360 << 16 | 1,
            vgpr(1) as u32,
            vop1(0x001, 4, sgpr(1)),
            0xF800_180F,
            0x0404_0404,
            S_ENDPGM,
        ];
        let native = NativeProgram {
            stage: HwStage::Ps,
            wave64,
            vgprs: 8,
            layout: Vec::new(),
            used: Vec::new(),
            io: StageIo::Ps {
                inputs: Vec::new(),
                input_addr: 0,
                db_shader_control: 0,
                cb_shader_mask: 0xF,
                patches: Vec::new(),
            },
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        let target = crate::emit::container::SigElement {
            name: "SV_Target".into(),
            index: 0,
            kind: 16,
            comp: 9,
            interp: 0,
            row: Some(0),
            col: 0,
            cols: 4,
            usage: 15,
            half: false,
        };
        let parts = lower::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &io,
            res: &res,
            inputs: Vec::new(),
            outputs: vec![target],
            prims: Vec::new(),
            mesh_stride: 0,
        };
        let mut dxil = lower::lower(&parts).expect("lower").dxil;
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            v.validate(&mut dxil.clone()).expect("DXIL validation failed");
        }
        dxil
    }

    /// `LEONIDA_UPPER_LANES`: on an AMD host, whose pixel waves may have 64 lanes, a program of 32-lane console waves looks for
    /// a mask's first lane in both dwords of the ballot. On a host of 32 lanes, on another maker's, and in a program of
    /// 64-lane waves, whose own code does so, nothing changes.
    #[test]
    fn a_masks_first_lane_is_found_in_the_upper_half_of_a_radeons_wave() {
        if crate::emit::amd::UPPER_LANES.asked().is_some() {
            return; // (the switch set where the tests run)
        }
        let on = |amd: bool, host_wave32: bool, wave64: bool| {
            let was = lower::TEST_HOST_WAVE32.replace(Some(host_wave32));
            let dxil = on_amd(amd, || first_lanes_value_ps(wave64));
            lower::TEST_HOST_WAVE32.set(was);
            dxil
        };
        let (radeon, other) = (on(true, false, false), on(false, false, false));
        assert!(radeon.len() > other.len(), "the second look and the choice: {} and {}", radeon.len(), other.len());
        assert_eq!(on(true, true, false), on(false, true, false), "a host of 32 lanes at most");
        assert_eq!(on(true, false, true), on(false, false, true), "a program of 64-lane waves");
    }

    /// `LEONIDA_WHOLE_WAVES`: on an RX 9000 card the programs of its list that do not mind the width of a wave ask for 64
    /// lanes, in groups that fill such waves; no other program does, nor any on another card.
    #[test]
    fn some_programs_ask_for_whole_waves_on_an_rx_9000_alone() {
        use crate::emit::amd::{TEST_HOST_RX_9000, WHOLE_WAVES};
        if WHOLE_WAVES.asked().is_some() {
            return; // (the switch set where the tests run)
        }
        const LISTED: u64 = 0x0016_7d58_cc5a_78d7;
        let width = |amd: bool, rx_9000: bool, host_wave32: bool, hash: u64, threads: [u32; 3]| {
            let was = (TEST_HOST_RX_9000.replace(Some(rx_9000)), lower::TEST_HOST_WAVE32.replace(Some(host_wave32)));
            let _program = crate::emit::by_hash::enter_hash(hash);
            let mut asked = None;
            on_amd(amd, || build_cs_full(&[], false, threads, true, false, None, |l| asked = l.wave_size));
            (TEST_HOST_RX_9000.set(was.0), lower::TEST_HOST_WAVE32.set(was.1));
            asked
        };
        assert_eq!(width(true, true, false, LISTED, [8, 8, 1]), Some(64));
        assert_eq!(width(true, true, false, LISTED, [128, 1, 1]), Some(64));
        assert_eq!(width(true, true, false, LISTED, [8, 4, 1]), None, "a group of half a wave");
        assert_eq!(width(true, true, false, LISTED + 1, [8, 8, 1]), None, "another program");
        assert_eq!(width(true, false, false, LISTED, [8, 8, 1]), None, "a Radeon before the RX 9000");
        assert_eq!(width(false, true, false, LISTED, [8, 8, 1]), None, "a card of another maker");
        assert_eq!(width(true, true, true, LISTED, [8, 8, 1]), None, "a host of 32 lanes at most");
    }

    // amd-only: end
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

    /// The same on an AMD host ([`super::super::amd::SPLIT_JOINS`]): the skip is each lane's own, the
    /// handle non-uniform, and the program still translates. No other host's answer moves.
    #[test]
    fn a_join_after_a_per_lane_skip_is_each_lanes_own_on_an_amd_host() {
        use super::super::amd::TEST_HOST_AMD;
        TEST_HOST_AMD.set(Some(true));
        let amd = [
            translated(&per_lane_skip(), 32, false, true),
            translated(&per_lane_skip64(), 64, true, false),
        ];
        TEST_HOST_AMD.set(Some(false));
        let other = translated(&per_lane_skip64(), 64, true, false);
        TEST_HOST_AMD.set(None);
        for (handles, widened) in &amd {
            assert_eq!(*widened, 0, "{handles:?}");
            assert!(all_non_uniform(handles), "{handles:?}");
        }
        assert_eq!(other.1, 1, "{:?}", other.0);
        assert!(all_uniform(&other.0), "{:?}", other.0);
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

    /// A panic inside [`lower::with_split_joins`] (caught, as a test may) leaves the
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

    /// Translates on this thread as for an Intel card under Windows, or as for an NVIDIA one.
    fn on_intel<R>(intel: bool, f: impl FnOnce() -> R) -> R {
        use super::super::amd::TEST_HOST_INTEL;
        TEST_HOST_INTEL.set(Some(intel));
        let r = f();
        TEST_HOST_INTEL.set(None);
        r
    }

    /// `LEONIDA_BYTES_APART`: bytes from several distances are taken one by one on an Intel card, and give the console's
    /// dword; what moves by one distance, or repeats a sign, is made as on every other card.
    #[test]
    fn bytes_put_together_apart_give_the_same_dword() {
        let model = |a: u32, b: u32, sel: u32| {
            (0..4).fold(0, |sum, i| {
                let byte = match sel >> (8 * i) & 0xff {
                    pick @ 0..=3 => b >> (8 * pick) & 0xff,
                    pick @ 4..=7 => a >> (8 * (pick - 4)) & 0xff,
                    12 => 0,
                    13.. => 0xff,
                    sign => 0xff * ([b, a][(sign as usize - 8) / 2] >> [15, 31][sign as usize % 2] & 1),
                };
                sum | byte << (8 * i)
            })
        };
        let cases = [[0x8142_a3c4, 0x1526_f7e8, 0, 0], [0, u32::MAX, 0, 0], [0x0102_0304, 0x7f80_ff00, 0, 0]];
        for (sel, apart) in [
            (0x0001_0203, 4), // the bytes of src1 the other way round
            (0x0405_0607, 4),
            (0x0504_0706, 4),
            (0x0c02_0406, 3),
            (0x0d0c_0301, 2),
            (0x0605_0201, 4),
            (0x0c06_0504, 0), // one distance
            (0x0302_0100, 0),
            (0x0908_0100, 0), // signs
        ] {
            // v_perm_b32 v0, v1, v2, sel
            let body = [0xd744_0000, 0xff << 18 | 258 << 9 | 257, sel];
            let build = |intel| on_intel(intel, || super::super::shader::recording(|| build_valu_cs(&body)));
            let ((shader, ops), (plain, plain_ops)) = (build(true), build(false));
            let fields = |ops: &[String]| ops.iter().filter(|o| o.as_str() == "tertiary.i32").count();
            assert_eq!((fields(&ops), fields(&plain_ops)), (apart, 0), "{sel:#010x}");
            assert_eq!(apart == 0, shader.dxil == plain.dxil, "{sel:#010x}: another program, or the same");
            run_cases(&shader, &cases, |backend, case, got| {
                assert_eq!(got, model(case[0], case[1], sel), "{backend}: {sel:#010x} of {case:x?}");
            });
        }
    }

    /// `LEONIDA_TABLE_ATOMICS`: the histograms' program adds through a typed view of the table on an Intel card alone, and
    /// no other program does on any.
    #[test]
    fn the_histograms_add_through_their_typed_views_on_an_intel_card() {
        use super::super::amd::HISTOGRAMS;
        for (intel, program, typed) in [(true, HISTOGRAMS, true), (false, HISTOGRAMS, false), (true, HISTOGRAMS + 1, false)] {
            let _program = super::super::by_hash::enter_hash(program);
            let ops = on_intel(intel, || atomic_ops(0x32, false));
            assert_eq!(ops.iter().any(|o| o == "handle 0x100a 0x105"), typed, "Intel {intel}, {program:#x}: {ops:?}");
            assert_eq!(ops.iter().filter(|o| *o == "atomicBinOp.i32").count(), 1, "{ops:?}");
            if typed {
                assert_eq!(after(&ops, "handle 0x100a 0x105").iter().find(|o| o.starts_with("atomic")), Some(&"atomicBinOp.i32"));
            }
        }
    }

    /// The same of every program: the atomics of a buffer the title declares with a format are typed ones, at the element,
    /// on an Intel card, whatever they do and whether or not their result is read; those of a buffer without one stay raw,
    /// and nothing changes on another card. (A B580 keeps the first quarter of the raw ones: the lamps of the left quarter of
    /// the screen, whose clusters are numbered by columns.)
    #[test]
    fn atomics_of_a_buffer_with_a_format_are_typed_in_every_program_on_an_intel_card() {
        use super::super::amd::enter_declared_registers;
        // (the table's one view is register 0)
        for (op, name) in [(0x32, "atomicBinOp.i32"), (0x3a, "atomicBinOp.i32"), (0x31, "atomicCompareExchange.i32")] {
            let _program = super::super::by_hash::enter_hash(0x1234);
            let ops = |intel, registers| {
                let _declared = enter_declared_registers(registers);
                on_intel(intel, || atomic_ops(op, false))
            };
            let plain = ops(false, 0);
            assert!(plain.iter().any(|o| o == name) && !plain.iter().any(|o| o == "handle 0x100a 0x105"), "{plain:?}");
            assert_eq!(ops(false, 1), plain, "an NVIDIA or AMD card");
            assert_eq!(ops(true, 0b10), ops(true, 0), "another register is the typed one");
            assert!(!ops(true, 0).iter().any(|o| o == "handle 0x100a 0x105"), "a raw or structured buffer");
            let typed = ops(true, 1);
            assert_eq!(after(&typed, "handle 0x100a 0x105").iter().find(|o| o.starts_with("atomic")), Some(&name), "{typed:?}");
            assert_eq!(typed.iter().filter(|o| *o == name).count(), 1, "{typed:?}");
        }
    }

    /// `LEONIDA_JOINED_ADDITIONS`: in one program of an Intel card a wave adds to a buffer once for each place, through a view with a format as through a raw
    /// one; an addition whose old value is read, any other atomic, any other program and any other card's are what they were.
    #[test]
    fn a_wave_adds_together_in_one_program_of_an_intel_card() {
        use super::super::amd::{BINNED_RAYS, enter_declared_registers};
        const ADD: u8 = 0x32;
        // v5 = 0 (the place), v0 = 7, v1 = 3.
        let ops = |intel, program, op, reads, registers| {
            let _program = super::super::by_hash::enter_hash(program);
            let _declared = enter_declared_registers(registers);
            let mut body = vec![vop1(0x001, 5, 128), vop1(0x001, 0, 135), vop1(0x001, 1, 131)];
            body.extend(buffer_atomic(op, 0, 5, 8, false, reads));
            on_intel(intel, || super::super::shader::recording(|| build_cs(&body, false)).1)
        };
        let of_waves = |ops: &[String]| ops.iter().filter(|o| o.starts_with("wave") || o.starts_with("atomic")).cloned().collect::<Vec<_>>();
        for registers in [0, 1] {
            let joined = ops(true, BINNED_RAYS, ADD, false, registers);
            assert_eq!(of_waves(&joined), ["waveReadLaneFirst.i32", "waveActiveOp.i32", "waveIsFirstLane", "atomicBinOp.i32"], "{joined:?}");
            assert_eq!(joined.iter().any(|o| o == "handle 0x100a 0x105"), registers == 1, "a view with a format");
            for (program, op, reads) in [(BINNED_RAYS, ADD, true), (BINNED_RAYS, 0x3a, false), (BINNED_RAYS, 0x31, false), (BINNED_RAYS + 1, ADD, false)] {
                let own = ops(true, program, op, reads, registers);
                assert_eq!(of_waves(&own).len(), 1, "{program:#x} {op:#x} {reads}: {own:?}");
            }
            let other = ops(false, BINNED_RAYS, ADD, false, registers);
            assert_eq!((other.clone(), of_waves(&other).len()), (ops(false, 1, ADD, false, registers), 1), "NVIDIA's");
        }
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

    /// SMEM `s_buffer_load_dword{,x2,x4} s[dst..], s[base:base+3], offset` (`op` 8, 9, 10), the
    /// offset `imm` or scalar register `soffset` (125: null).
    const fn s_buffer_load(op: u32, dst: u32, base: u32, imm: u32, soffset: u32) -> [u32; 2] {
        [0x3D << 26 | op << 18 | dst << 6 | base >> 1, soffset << 25 | imm]
    }

    /// A one-group program that reads its table's constant view (table byte 0, descriptor in
    /// `s[8:11]`): four dwords at byte `FIXED`, two at byte `s0` and one at byte `s1` (root
    /// constants), stored in that order from byte 0 of the raw view at table byte 32.
    /// `uniform`: translated as with `LEONIDA_CONSTANTS_CBV=1`.
    fn build_constants_cs(uniform: bool) -> HostShader {
        constants_cs(if uniform { super::super::CBV_VIEWS } else { 0 }, false)
    }

    /// [`build_constants_cs`] translated with `LEONIDA_CONSTANTS_CBV=bits`; with `far`, an eighth
    /// dword read at byte [`FAR`] and stored at byte 28.
    fn constants_cs(bits: u32, far: bool) -> HostShader {
        let mut words = vec![s_mov_b32(5, 0x80)];
        words.extend(s_load_dwordx4(8, 4));
        words.extend([s_load_dwordx4(16, 4)[0], 125 << 25 | 0x20]);
        words.extend(s_buffer_load(10, 20, 8, FIXED, 125));
        words.extend(s_buffer_load(9, 24, 8, 0, 0));
        words.extend(s_buffer_load(8, 26, 8, 0, 1));
        if far {
            words.extend(s_buffer_load(8, 27, 8, FAR, 125));
        }
        for k in 0..7 + u8::from(far) {
            words.push(vop1(0x001, k, 20 + u16::from(k)));
            words.extend(buffer_store_dword(k, 16, 4 * u16::from(k)));
        }
        words.push(S_ENDPGM);
        let used = |kind, at: u32| UsedResource {
            kind,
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
            used: vec![used(ResourceType::Cbv, 0), used(ResourceType::Uav, 8)],
            io: StageIo::Cs(ComputeIo { rsrc2: 5 << 1, threads: [32, 1, 1] }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        let c = crate::dxbc::Container { digest: [0; 16], version: (0, 0), size: 0, parts: Vec::new(), raw: &[] };
        super::super::shader::CONSTANTS_CBV_TEST.set(Some(bits));
        let shader = super::super::emit(&c, &native, &p, &st, &io, &res);
        super::super::shader::CONSTANTS_CBV_TEST.set(None);
        let shader = shader.expect("emit");
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
        shader
    }
    const FIXED: u32 = 0x24;
    /// A fixed offset past the first `CONSTANT_WINDOW` bytes of the constants.
    const FAR: u32 = 0x8010;

    /// Which loads `LEONIDA_CONSTANTS_CBV` changes, on hand-written GFX10 code (translated
    /// only, no device): with `CBV_VIEWS` the two rows of the four dwords at byte `FIXED` are
    /// read through the constant buffer view and nothing else is (the dwords at offsets the code
    /// computes, the row at byte `FAR`); with `CBV_UNGUARDED` too, the same loads with fewer
    /// `UMin` bounds (those of the list's dwords), and none without a bound that has one in
    /// `CBV_VIEWS` alone except those.
    #[test]
    fn constants_cbv_changes_only_rows_at_fixed_offsets_and_bounded_offsets() {
        use super::super::{CBV_UNGUARDED, CBV_VIEWS};
        let count = |bits: u32| {
            let (_, names) = super::super::shader::recording(|| constants_cs(bits, true));
            let n = |what: &str| names.iter().filter(|x| *x == what).count();
            (n("rawBufferLoad.f32"), n("cbufferLoadLegacy.i32"), n("binary.i32"))
        };
        let (raw, cb, bounds) = count(0);
        assert!(raw >= 5, "the table's rows and dwords are raw loads: {raw}");
        assert_eq!(count(CBV_VIEWS), (raw - 2, cb + 2, bounds - 2), "two rows through the view");
        let (raw3, cb3, bounds3) = count(CBV_VIEWS | CBV_UNGUARDED);
        assert_eq!((raw3, cb3), (raw - 2, cb + 2));
        assert!(bounds3 < bounds - 2, "the list's dwords lose their bounds: {bounds3} of {bounds}");
        let (raw2, cb2, bounds2) = count(CBV_UNGUARDED);
        assert_eq!((raw2, cb2), (raw, cb));
        assert_eq!(bounds - bounds2, bounds - 2 - bounds3, "the same bounds left out with or without the views");
    }

    /// Runs `shader` ([`build_constants_cs`]) with its table's list dword `entry` and its root
    /// constants `s0` and `s1`: the seven dwords it stores. The constants' memory is 128 KiB
    /// whose dword `i` is [`constant_at`]`(i)`, shown raw at [`heap_view_slot`] and by the windows
    /// of [`constant_window_slot`]; its bytes from 512 on raw at slot [`PAIR`], as a constant
    /// buffer view at the next.
    fn run_constants(host: &Host, shader: &HostShader, entry: u32, offsets: [u32; 2]) -> Result<Vec<u32>, String> {
        run_constants_n(host, shader, entry, offsets, 7)
    }

    /// [`run_constants`], the first `n` dwords it stores (at most 64).
    fn run_constants_n(host: &Host, shader: &HostShader, entry: u32, offsets: [u32; 2], n: usize) -> Result<Vec<u32>, String> {
        use super::super::{CONSTANT_WINDOW, constant_window_slot, heap_view_slot, null_constants_slot};
        const BYTES: u32 = 4 * CONSTANT_WINDOW;
        let err = |e: windows::core::Error| e.message().to_string();
        let (root, pso) = host.compute_pipeline(shader)?;
        let device = &host.device;
        // SAFETY: D3D12 calls on live objects with valid descriptions; what the list uses
        // outlives its execution (waited for below).
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .map_err(err)?;
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err)?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).map_err(err)?;
            let target = buffer(device, 256, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
            let zeros = buffer(device, 1 << 18, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
            let back = buffer(device, 256, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let constants = buffer(device, u64::from(BYTES), D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            let lists = buffer(device, 256, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            for (b, f) in [(&constants, None), (&lists, Some(entry))] {
                let mut p = std::ptr::null_mut();
                b.Map(0, None, Some(&mut p)).map_err(err)?;
                match f {
                    None => (0..BYTES / 4).for_each(|i| p.cast::<u32>().add(i as usize).write(constant_at(i))),
                    Some(entry) => {
                        std::ptr::write_bytes(p.cast::<u8>(), 0, 256);
                        p.cast::<u32>().write(entry);
                    }
                }
                b.Unmap(0, None);
            }
            let made = |kind, n| {
                device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: n,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
            };
            let heap = made(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, PAIR + 2).map_err(err)?;
            let samplers = made(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, 1).map_err(err)?;
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            let at = |slot: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + slot as usize * step };
            let raw = |slot: u32, first: u32| {
                let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_SRV {
                            FirstElement: u64::from(first / 4),
                            NumElements: (BYTES - first) / 4,
                            StructureByteStride: 0,
                            Flags: D3D12_BUFFER_SRV_FLAG_RAW,
                        },
                    },
                };
                device.CreateShaderResourceView(&constants, Some(&desc), at(slot));
            };
            let cbv = |slot: u32, first: Option<u32>| {
                let desc = first.map_or_else(Default::default, |first| D3D12_CONSTANT_BUFFER_VIEW_DESC {
                    BufferLocation: constants.GetGPUVirtualAddress() + u64::from(first),
                    SizeInBytes: (BYTES - first).min(1 << 16),
                });
                device.CreateConstantBufferView(Some(&desc), at(slot));
            };
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV { NumElements: 64, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() },
                },
            };
            device.CreateUnorderedAccessView(&target, None, Some(&uav), at(0));
            raw(heap_view_slot(), 0);
            for k in 0..BYTES / CONSTANT_WINDOW {
                cbv(constant_window_slot() + k, Some(k * CONSTANT_WINDOW));
            }
            cbv(null_constants_slot(), None);
            raw(PAIR, 512);
            cbv(PAIR + 1, Some(512));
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
            for (k, &(slot, kind)) in views.iter().enumerate() {
                let param = 1 + k as u32;
                let va = if slot == super::super::SLOT_TABLES { lists.GetGPUVirtualAddress() } else { zeros.GetGPUVirtualAddress() };
                match kind {
                    0 => list.SetComputeRootConstantBufferView(param, va),
                    1 => list.SetComputeRootShaderResourceView(param, va),
                    _ => return Err("a root UAV".to_owned()),
                }
            }
            // The list, and the constants its entry names (at the view's bytes, or a copy of them
            // on 256 bytes where the code names their rows), through the root.
            let first = if entry & super::super::CONSTANTS_IN_HEAP != 0 { (entry & !super::super::CONSTANTS_IN_HEAP) << 4 } else { 512 };
            let copy = buffer(device, 1 << 16, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut p = std::ptr::null_mut();
            copy.Map(0, None, Some(&mut p)).map_err(err)?;
            (0..1u32 << 14).for_each(|i| p.cast::<u32>().add(i as usize).write(constant_at(first / 4 + i)));
            copy.Unmap(0, None);
            let mut param = 1 + views.len() as u32;
            for _ in &shader.table_lists {
                list.SetComputeRootConstantBufferView(param, lists.GetGPUVirtualAddress());
                param += 1;
            }
            let mut rows = 0;
            for c in &shader.root_constants {
                let there = constants.GetGPUVirtualAddress() + u64::from(first);
                list.SetComputeRootConstantBufferView(param, if c.named { copy.GetGPUVirtualAddress() } else { there & !255 });
                rows |= if c.named { 0 } else { (there as u32 & 255) >> 4 << (4 * u32::from(c.reg)) };
                param += 1;
            }
            let mut ud = vec![0u32; shader.user_data_dwords().max(1) as usize];
            for u in &shader.user_data {
                if let (RootType::Constants, 0, k @ 0..2) = (u.root, u.slot, u.dword as usize) {
                    ud[u.index as usize] = offsets[k];
                } else if u.root == RootType::Other(super::super::USER_CONSTANT_ROWS) {
                    ud[u.index as usize] = rows;
                }
            }
            list.SetComputeRoot32BitConstants(0, ud.len() as u32, ud.as_ptr().cast(), 0);
            list.Dispatch(1, 1, 1);
            list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyBufferRegion(&back, 0, &target, 0, 256);
            list.Close().map_err(err)?;
            queue.ExecuteCommandLists(&[Some(list.cast().map_err(err)?)]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err)?;
            queue.Signal(&fence, 1).map_err(err)?;
            let since = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                device.GetDeviceRemovedReason().map_err(err)?;
                if since.elapsed().as_secs() > 60 {
                    return Err("the dispatch did not complete".to_owned());
                }
                std::thread::yield_now();
            }
            let mut p = std::ptr::null_mut();
            back.Map(0, None, Some(&mut p)).map_err(err)?;
            let out = std::slice::from_raw_parts(p.cast::<u32>(), n).to_vec();
            back.Unmap(0, None);
            Ok(out)
        }
    }
    const PAIR: u32 = 9000;
    const fn constant_at(i: u32) -> u32 {
        i.wrapping_mul(0x9E37_79B1) ^ 0x5A5A_0000
    }

    /// The constants of a table's constant view are the same dwords read raw and read through
    /// constant buffer views (`LEONIDA_CONSTANTS_CBV=1`), the memory's own: in the heap view at
    /// offsets on either side of the windows' edges and where a fixed read, a read across a
    /// row's end and a computed one fall in them; and in a single slot of their own. An entry
    /// that names no place for constants reads zeros.
    #[test]
    fn constants_are_the_same_raw_and_through_constant_buffer_views() {
        let heap = super::super::CONSTANTS_IN_HEAP;
        // The list's dword, and the byte of the memory its constants begin at.
        let entries: Vec<(u32, u32)> = [0u32, 16, 0x7FF0, 0x8000, 0x8010, 0xFFF0, 0x1_2340]
            .iter()
            .map(|&byte| (heap | byte >> 4, byte))
            .chain([(PAIR, 512)])
            .collect();
        let offsets = [[0u32, 0u32], [12, 4], [0x7FF8, 0x7FFC], [100, 0x1234], [0x3C, 0x2000]];
        let forms = [false, true].map(build_constants_cs);
        let mut ran = 0;
        for (backend, warp) in [("hardware", false), ("WARP", true)] {
            let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let Ok(host) = device(warp) else {
                eprintln!("{backend}: no device");
                continue;
            };
            if forms.iter().any(|f| host.compute_pipeline(f).is_err()) {
                eprintln!("{backend}: no pipeline");
                continue;
            }
            for &(entry, byte) in &entries {
                for s in offsets {
                    let at = |off: u32| constant_at((byte + off) / 4);
                    let want = [
                        at(FIXED), at(FIXED + 4), at(FIXED + 8), at(FIXED + 12), at(s[0]), at(s[0] + 4), at(s[1]),
                    ];
                    for (form, what) in forms.iter().zip(["raw", "constant buffer views"]) {
                        let got = run_constants(&host, form, entry, s).unwrap_or_else(|e| panic!("{backend}, {what}: {e}"));
                        assert_eq!(got, want, "{backend}, {what}: list dword {entry:#x}, offsets {s:x?}");
                    }
                }
            }
            let got = run_constants(&host, &forms[1], 0, [0, 0]).unwrap_or_else(|e| panic!("{backend}: {e}"));
            assert_eq!(got, [0; 7], "{backend}: an entry of no constants");
            ran += 1;
        }
        assert!(ran > 0, "no SM 6.6 device");
    }

    /// A one-group program that reads its table's constant view (as [`build_constants_cs`]) with
    /// `s_buffer_load_dword{,x2,x4}` at each fixed byte of `reads` (dword count, byte), and stores
    /// every dword it read, in order, from byte 0 of the raw view at table byte 32.
    fn fixed_reads_cs(bits: u32, reads: &[(u32, u32)]) -> HostShader {
        let mut words = vec![s_mov_b32(5, 0x80)];
        words.extend(s_load_dwordx4(8, 4));
        words.extend([s_load_dwordx4(16, 4)[0], 125 << 25 | 0x20]);
        let mut sgpr = 20u32;
        let mut loaded = Vec::new();
        for &(count, byte) in reads {
            sgpr = sgpr.next_multiple_of(count);
            let op = match count {
                1 => 8,
                2 => 9,
                _ => 10,
            };
            words.extend(s_buffer_load(op, sgpr, 8, byte, 125));
            loaded.extend(sgpr..sgpr + count);
            sgpr += count;
        }
        for (k, &s) in loaded.iter().enumerate() {
            words.push(vop1(0x001, 0, s as u16));
            words.extend(buffer_store_dword(0, 16, 4 * k as u16));
        }
        constants_program(bits, words)
    }

    /// As [`fixed_reads_cs`], one dword of each of the constants' first `rows` rows, stored in order.
    fn rows_cs(rows: u16) -> HostShader {
        let mut words = vec![s_mov_b32(5, 0x80)];
        words.extend(s_load_dwordx4(8, 4));
        words.extend([s_load_dwordx4(16, 4)[0], 125 << 25 | 0x20]);
        for k in 0..rows {
            words.extend(s_buffer_load(8, 20, 8, ROW_READ * u32::from(k), 125));
            words.push(vop1(0x001, 0, 20));
            words.extend(buffer_store_dword(0, 16, 4 * k));
        }
        constants_program(super::super::CONSTANTS_CBV_DEFAULT, words)
    }
    /// The bytes from one read of [`rows_cs`] to the next: another dword of the next row.
    const ROW_READ: u32 = 20;

    /// The program of `words` over the table [`fixed_reads_cs`] says, translated with
    /// `LEONIDA_CONSTANTS_CBV=bits`.
    fn constants_program(bits: u32, words: Vec<u32>) -> HostShader {
        constants_program_lds(bits, words, 0)
    }

    /// [`constants_program`] with `lds` times 512 bytes of group memory.
    fn constants_program_lds(bits: u32, mut words: Vec<u32>, lds: u32) -> HostShader {
        words.push(S_ENDPGM);
        let used = |kind, at: u32| UsedResource {
            kind,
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
            used: vec![used(ResourceType::Cbv, 0), used(ResourceType::Uav, 8)],
            io: StageIo::Cs(ComputeIo { rsrc2: 5 << 1 | lds << 15, threads: [32, 1, 1] }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        let c = crate::dxbc::Container { digest: [0; 16], version: (0, 0), size: 0, parts: Vec::new(), raw: &[] };
        super::super::shader::CONSTANTS_CBV_TEST.set(Some(bits));
        let shader = super::super::emit(&c, &native, &p, &st, &io, &res);
        super::super::shader::CONSTANTS_CBV_TEST.set(None);
        let shader = shader.expect("emit");
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
        shader
    }

    /// [`rows_cs`] with its list and constants read as without a root, through the root at rows the
    /// host gives, and at rows the code names.
    fn rows_forms(rows: u16) -> [HostShader; 3] {
        use crate::emit::shader::{NAMED_CONSTANTS_TEST, ROOT_TABLES_TEST};
        [(false, false), (true, false), (true, true)].map(|(root, named)| {
            ROOT_TABLES_TEST.set(Some(root));
            NAMED_CONSTANTS_TEST.set(Some(named));
            let shader = rows_cs(rows);
            (ROOT_TABLES_TEST.set(None), NAMED_CONSTANTS_TEST.set(None));
            shader
        })
    }

    /// A compute program of many constant rows names them, with the switch on, and asks the host for
    /// no row they begin at; one of fewer, or with the switch off, asks.
    #[test]
    fn a_program_of_many_constant_rows_names_them() {
        use crate::emit::shader::NAMED_ROWS_LEAST;
        let asks = |s: &HostShader| s.user_data.iter().any(|u| u.root == RootType::Other(super::super::USER_CONSTANT_ROWS));
        let of = |s: &HostShader| (s.root_constants.iter().map(|c| c.named).collect::<Vec<_>>(), asks(s));
        let most = NAMED_ROWS_LEAST as u16;
        let [plain, given, named] = rows_forms(most);
        assert_eq!((of(&plain), of(&given), of(&named)), ((vec![], false), (vec![false], true), (vec![true], false)));
        assert_eq!(named.root_constants[0].end, ROW_READ * u32::from(most - 1) + 4);
        let [_, _, few] = rows_forms(most - 1);
        assert_eq!(of(&few), (vec![false], true), "fewer rows");
    }

    /// The three forms of [`rows_forms`] store the same dwords, the memory's own, on the hardware and
    /// on WARP, for constants that begin on 256 bytes and between.
    #[test]
    fn constants_are_the_same_at_rows_the_code_names() {
        let heap = super::super::CONSTANTS_IN_HEAP;
        let forms = rows_forms(64);
        let mut ran = 0;
        for (backend, warp) in [("hardware", false), ("WARP", true)] {
            let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let Ok(host) = device(warp) else {
                eprintln!("{backend}: no device");
                continue;
            };
            for (entry, byte) in [(heap, 0u32), (heap | 1, 16), (heap | 0x7FF, 0x7FF0), (heap | 0x1234, 0x1_2340), (PAIR, 512)] {
                let want: Vec<u32> = (0..64).map(|k| constant_at((byte + ROW_READ * k) / 4)).collect();
                for (form, what) in forms.iter().zip(["no root", "rows given", "rows named"]) {
                    let got = run_constants_n(&host, form, entry, [0, 0], 64).unwrap_or_else(|e| panic!("{backend}, {what}: {e}"));
                    assert_eq!(got, want, "{backend}, {what}: list dword {entry:#x}");
                }
            }
            ran += 1;
        }
        assert!(ran > 0, "no SM 6.6 device");
    }

    /// A program of 32 lanes that stores at each lane's dword 12 rounds of `x * 1.5 + 1` from the
    /// lane's number where that is under `s0`, else the number.
    fn one_sided_cs(gated: bool) -> HostShader {
        const fn vop2(op: u32, dst: u32, src0: u32, src1: u32) -> u32 {
            op << 25 | dst << 17 | src1 << 9 | src0
        }
        const VGPR: u32 = 256;
        // s_mov_b32 s5, 0; the raw view at table byte 32; v1 = v2 = float(v0); v4 = 1.5
        let mut words = vec![s_mov_b32(5, 0x80), s_load_dwordx4(16, 4)[0], 125 << 25 | 0x20];
        words.extend([vop1(0x006, 1, 256), vop1(0x001, 2, 256 + 1), vop1(0x001, 4, 255), 1.5f32.to_bits()]);
        for _ in 0..12 {
            // v_mul_f32 v2, v2, v4; v_add_f32 v2, 1.0, v2
            words.extend([vop2(0x08, 2, VGPR + 2, 4), vop2(0x03, 2, 242, 2)]);
        }
        // v_cmp_gt_u32 vcc, s0, v0; v_cndmask_b32 v3, v1, v2, vcc; v5 = 4 * v0
        words.extend([0x7C00_0000 | 0xC4 << 17, vop2(0x01, 3, VGPR + 1, 2), vop2(0x1A, 5, 130, 0)]);
        // buffer_store_dword v3, v5, s[16:19], 0 offen
        let [a, b] = buffer_store_dword(3, 16, 0);
        words.extend([a | 1 << 12, b | 5]);
        super::super::passes::with_work_gates(gated, || constants_program(super::super::CONSTANTS_CBV_DEFAULT, words))
    }

    /// Lanes that leave a loop one by one, then meet at a barrier and take the sum of `v1` over the
    /// wave (the compiler's whole-wave code); each stores the sum and its own `v1`, added.
    fn sum_after_a_loop_cs(joined: bool, wave: bool) -> HostShader {
        const fn vop2(op: u32, dst: u32, src0: u32, src1: u32) -> u32 {
            op << 25 | dst << 17 | src1 << 9 | src0
        }
        const VGPR: u32 = 256;
        const EXEC: u32 = 126;
        const VCC: u32 = 106;
        const DPP: u32 = 250;
        let mut words = vec![s_mov_b32(5, 0x80), s_load_dwordx4(16, 4)[0], 125 << 25 | 0x20];
        // v1 = v0; v2 = 0; s11 = exec
        words.extend([vop1(0x001, 1, 256), vop1(0x001, 2, 128), s_mov_b32(11, EXEC as u8)]);
        // the loop: v2 += 1; v1 += v0; vcc = v2 < v0; exec &= vcc; again while a lane is left
        words.extend([vop2(0x25, 2, 129, 2), vop2(0x25, 1, VGPR, 1), 0x7C00_0000 | 0xC1 << 17 | VGPR + 2]);
        words.extend([0x8000_0000 | 0x0E << 23 | EXEC << 16 | VCC << 8 | EXEC, 0xBF89_0000 | 0xFFFB]);
        words.extend([s_mov_b32(EXEC as u8, 11), 0xBF8A_0000]);
        // s_or_saveexec_b32 s10, -1; v3 = s10 ? v1 : 0; four sums of rows by dpp row_xmask, one of the halves
        words.extend([0xBE80_0000 | 10 << 16 | 0x3D << 8 | 193, 0xD501_0003, 128 | (VGPR + 1) << 9 | 10 << 18]);
        for x in [1, 2, 4, 8] {
            words.extend([vop2(0x25, 3, DPP, 3), 0xFF00_0000 | (0x160 + x) << 8 | 3]);
        }
        words.extend([0xD778_0004, VGPR + 3 | 128 << 9 | 128 << 18, vop2(0x25, 3, VGPR + 3, 4), s_mov_b32(EXEC as u8, 10)]);
        // v3 += v1; v5 = 4 * v0; buffer_store_dword v3, v5, s[16:19], 0 offen
        words.extend([vop2(0x25, 3, VGPR + 3, 1), vop2(0x1A, 5, 130, 0)]);
        let [a, b] = buffer_store_dword(3, 16, 0);
        words.extend([a | 1 << 12, b | 5]);
        super::super::passes::with_joined_scans(joined, || {
            super::super::passes::with_wave_scans(wave, || constants_program_lds(super::super::CONSTANTS_CBV_DEFAULT, words, 1))
        })
    }

    /// The sum of a wave behind a loop each lane leaves on its own is the same through group memory
    /// and by the wave's own operation behind a wait of the group (`LEONIDA_WAVE_SCANS`), which reads
    /// no thread's value; on the hardware and on WARP.
    #[test]
    fn a_wave_sum_behind_a_loop_is_the_same_by_the_waves_own_operation() {
        let count = |joined, wave| {
            let (_, ops) = super::super::shader::recording(|| sum_after_a_loop_cs(joined, wave));
            ["waveActiveOp.i32", "barrier"].map(|name| ops.iter().filter(|o| *o == name).count())
        };
        let [plain, memory, wave] = [(false, false), (true, false), (true, true)].map(|(j, w)| count(j, w));
        assert_eq!((plain[0], memory[0], wave[0]), (1, 0, 1), "a wave operation");
        assert_eq!((memory[1], wave[1]), (plain[1] + 2, plain[1] + 1), "waits of the group");
        let forms = [(true, false), (true, true)].map(|(j, w)| sum_after_a_loop_cs(j, w));
        let own = |n: u32| n + n.max(1) * n;
        let sum: u32 = (0..32).map(own).sum();
        let want: Vec<u32> = (0..32).map(|n| sum + own(n)).collect();
        let mut ran = 0;
        for (backend, warp) in [("hardware", false), ("WARP", true)] {
            let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let Ok(host) = device(warp) else {
                eprintln!("{backend}: no device");
                continue;
            };
            for (form, what) in forms.iter().zip(["group memory", "the wave's own"]) {
                for _ in 0..8 {
                    match run_constants_n(&host, form, PAIR, [0, 0], 32) {
                        Ok(got) => assert_eq!(got, want, "{backend}, {what}"),
                        // (WARP runs waves of 4: it refuses a program that asks for 32 lanes)
                        Err(e) if warp => eprintln!("{backend}, {what}: {e}"),
                        Err(e) => panic!("{backend}, {what}: {e}"),
                    }
                }
            }
            ran += 1;
        }
        assert!(ran > 0, "no SM 6.6 device");
    }

    /// Work for one side of a choice behind a branch (`LEONIDA_WORK_GATES`) gives every lane what it
    /// had, where the wave is mixed, none of it takes that side and all of it does; on the hardware
    /// and on WARP.
    #[test]
    fn work_behind_a_branch_gives_each_lane_what_it_had() {
        let [plain, gated] = [false, true].map(one_sided_cs);
        assert_ne!(plain.dxil, gated.dxil, "the work goes behind a branch");
        let mut ran = 0;
        for (backend, warp) in [("hardware", false), ("WARP", true)] {
            let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let Ok(host) = device(warp) else {
                eprintln!("{backend}: no device");
                continue;
            };
            for below in [12u32, 0, 64] {
                let want: Vec<u32> = (0..32u32)
                    .map(|n| if n < below { (0..12).fold(n as f32, |x, _| x * 1.5 + 1.0) } else { n as f32 }.to_bits())
                    .collect();
                for (form, what) in [(&plain, "plain"), (&gated, "behind a branch")] {
                    let got = run_constants_n(&host, form, PAIR, [below, 0], 32).unwrap_or_else(|e| panic!("{backend}, {what}: {e}"));
                    assert_eq!(got, want, "{backend}, {what}, under {below}");
                }
            }
            ran += 1;
        }
        assert!(ran > 0, "no SM 6.6 device");
    }

    /// Fixed reads of a table's constants at every place in a row (bytes 4, 8 and 12 modulo 16),
    /// x2 and x4 reads across two rows, reads across the end of the first `CONSTANT_WINDOW`
    /// bytes (a row through the view, the next raw), and, from constants that begin 0x7ff0 bytes
    /// into a window, reads that end just under 64 KiB into it: the same dwords raw and through
    /// constant buffer views (`LEONIDA_CONSTANTS_CBV=1`), the memory's own, on the hardware and on
    /// WARP. (The constants themselves begin on 16 bytes: a list's dword names them in units of
    /// 16 bytes, `CONSTANTS_IN_HEAP`, or a view of their own that begins with them.)
    #[test]
    fn constants_read_across_rows_and_at_any_dword_of_a_row_are_the_same_through_views() {
        let heap = super::super::CONSTANTS_IN_HEAP;
        const READS: [(u32, u32); 9] = [
            (4, 0x24),
            (2, 0x2C),
            (2, 0x48),
            (4, 0x38),
            (1, 0x54),
            (1, 0x5C),
            (4, 0x7FF8),
            (4, 0x7FE8),
            (2, 0x7FFC),
        ];
        let n: usize = READS.iter().map(|r| r.0 as usize).sum();
        let entries: Vec<(u32, u32)> = [0u32, 16, 0x7FF0, 0x8000, 0xFFF0, 0x1_2340]
            .iter()
            .map(|&byte| (heap | byte >> 4, byte))
            .chain([(PAIR, 512)])
            .collect();
        let forms = [0, super::super::CBV_VIEWS].map(|bits| fixed_reads_cs(bits, &READS));
        let mut ran = 0;
        for (backend, warp) in [("hardware", false), ("WARP", true)] {
            let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let Ok(host) = device(warp) else {
                eprintln!("{backend}: no device");
                continue;
            };
            if forms.iter().any(|f| host.compute_pipeline(f).is_err()) {
                eprintln!("{backend}: no pipeline");
                continue;
            }
            for &(entry, byte) in &entries {
                let want: Vec<u32> = READS
                    .iter()
                    .flat_map(|&(count, at)| (0..count).map(move |k| constant_at((byte + at + 4 * k) / 4)))
                    .collect();
                for (form, what) in forms.iter().zip(["raw", "constant buffer views"]) {
                    let got = run_constants_n(&host, form, entry, [0, 0], n).unwrap_or_else(|e| panic!("{backend}, {what}: {e}"));
                    assert_eq!(got, want, "{backend}, {what}: list dword {entry:#x}");
                }
            }
            ran += 1;
        }
        assert!(ran > 0, "no SM 6.6 device");
    }

    /// Threads in a group of [`pingpong_cs`].
    const PP_THREADS: u32 = 128;

    /// A hand-written wave64 compute program for `LEONIDA_PINGPONG_EXCHANGE`, in groups of 128
    /// threads (two console waves; four host waves of 32 on a 32-lane host), with `lds_granules`
    /// of 512 bytes of group memory declared and unused. Each thread `t` of group `g` holds
    /// `x = 1000 g + t` and stores, at dword `128 g + t`, `x` plus what its console wave `w`
    /// gives through the exchange dwords:
    /// - `v_readlane_b32` of lanes 40 and 3 (lane 40 in the other host wave of lanes 0..31);
    /// - the lanes below `20 + 8 w`, a mask read as a number (`s_bcnt1_i32_b64` of VCC: the
    ///   halves' ballots exchanged), shifted to bit 20;
    /// - in a loop of three iterations, one `v_readlane_b32` an iteration at lanes 33, 32, 31
    ///   (an odd number of exchanges a loop).
    ///
    /// [`pingpong_expected`] is the same on the CPU.
    fn pingpong_cs(lds_granules: u32) -> HostShader {
        // SOP2 `op sdst, src0, src1`; SOP1 `op sdst, src0`; SOPC; SOPP; VOP2; VOPC.
        const fn sop2(op: u32, d: u32, a: u32, b: u32) -> u32 {
            0x8000_0000 | op << 23 | d << 16 | b << 8 | a
        }
        const fn sop1(op: u32, d: u32, a: u32) -> u32 {
            0xBE80_0000 | d << 16 | op << 8 | a
        }
        /// `b`: a VGPR's number.
        const fn vop2(op: u32, d: u32, a: u32, b: u32) -> u32 {
            op << 25 | d << 17 | b << 9 | a
        }
        const fn readlane(x: u32, n: u32, lane: u32) -> [u32; 2] {
            [0xD760_0000 | x, lane << 9 | (256 + n)]
        }
        const fn k(n: u32) -> u32 {
            128 + n
        }
        const ADD: u32 = 0x000;
        const SUB: u32 = 0x001;
        const LSHL: u32 = 0x01e;
        const MUL: u32 = 0x026;
        const V_LSHR: u32 = 0x016;
        const V_LSHL: u32 = 0x01a;
        const V_ADD: u32 = 0x025;
        let mut w = vec![
            sop1(0x003, 7, 5),        // s_mov_b32 s7, s5 (the group's id)
            sop1(0x003, 5, k(0)),     // s_mov_b32 s5, 0
        ];
        w.extend_from_slice(&s_load_dwordx4(8, 4));
        w.extend([0xD765_0001, 193 | 128 << 9]); // v_mbcnt_lo_u32_b32 v1, -1, 0
        w.extend([0xD766_0001, 193 | 257 << 9]); // v_mbcnt_hi_u32_b32 v1, -1, v1
        w.push(vop2(V_LSHR, 3, k(6), 0)); // v_lshrrev_b32 v3, 6, v0 (the console wave)
        w.extend([sop2(MUL, 12, 7, 255), 1000]); // s_mul_i32 s12, s7, 1000
        w.push(vop2(V_ADD, 4, 12, 0)); // v_add_nc_u32 v4, s12, v0
        w.extend(readlane(20, 4, k(40)));
        w.extend(readlane(21, 4, k(3)));
        w.push(vop2(V_LSHL, 5, k(3), 3)); // v_lshlrev_b32 v5, 3, v3
        w.push(vop2(V_ADD, 5, k(20), 5)); // v_add_nc_u32 v5, 20, v5
        w.push(0x7C00_0000 | 0x0c1 << 17 | 5 << 9 | 257); // v_cmp_lt_u32 vcc, v1, v5
        w.push(sop1(0x010, 22, 106)); // s_bcnt1_i32_b64 s22, vcc
        w.push(sop1(0x003, 23, k(0))); // s_mov_b32 s23, 0
        w.push(sop1(0x003, 24, k(3))); // s_mov_b32 s24, 3
        let top = w.len();
        w.push(sop2(ADD, 25, 24, k(30))); // s_add_u32 s25, s24, 30
        w.extend(readlane(26, 4, 25)); // v_readlane_b32 s26, v4, s25
        w.push(sop2(ADD, 23, 23, 26));
        w.push(sop2(SUB, 24, 24, k(1)));
        w.push(0xBF00_0000 | 0x007 << 16 | k(0) << 8 | 24); // s_cmp_lg_u32 s24, 0
        let back = top as i32 - (w.len() as i32 + 1);
        w.push(0xBF80_0000 | 0x005 << 16 | (back as u32 & 0xFFFF)); // s_cbranch_scc1 top
        w.push(sop2(ADD, 20, 20, 21));
        w.push(sop2(ADD, 20, 20, 23));
        w.push(sop2(LSHL, 22, 22, k(20)));
        w.push(sop2(ADD, 20, 20, 22));
        w.push(vop2(V_ADD, 6, 20, 4)); // v_add_nc_u32 v6, s20, v4
        w.push(vop2(V_LSHL, 7, k(2), 0)); // v_lshlrev_b32 v7, 2, v0
        w.push(sop2(LSHL, 13, 7, k(9))); // s_lshl_b32 s13, s7, 9
        w.push(vop2(V_ADD, 7, 13, 7)); // v_add_nc_u32 v7, s13, v7
        // buffer_store_dword v6, v7, s[8:11], 0 offen
        w.extend([0x38 << 26 | 0x1C << 18 | 1 << 12, 0x80 << 24 | (8 >> 2) << 16 | 6 << 8 | 7]);
        w.push(S_ENDPGM);
        pp_shader(&w, lds_granules)
    }

    /// The program of `w` (a wave64 compute program in groups of [`PP_THREADS`], 5 user SGPRs,
    /// the group's id in s5, `lds_granules` of 512 bytes of group memory, a raw view from the
    /// table at user data 4) lowered once, and validated where `dxil.dll` is.
    fn pp_shader(w: &[u32], lds_granules: u32) -> HostShader {
        shader_of_groups(w, lds_granules, PP_THREADS)
    }

    /// [`pp_shader`] in groups of `threads`.
    fn shader_of_groups(w: &[u32], lds_granules: u32, threads: u32) -> HostShader {
        let native = NativeProgram {
            stage: HwStage::Cs,
            wave64: true,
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
                // 5 user SGPRs (s0..s4), the group's id in s5, LDS granules
                rsrc2: 5 << 1 | 1 << 7 | lds_granules << 15,
                threads: [threads, 1, 1],
            }),
            code: w.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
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
        let shader = HostShader {
            stage: HwStage::Cs,
            dxil: l.dxil,
            user_data: l.user_data,
            static_samplers: Vec::new(),
            samplers: l.samplers,
            root_cbvs: l.root_cbvs,
            table_lists: l.table_lists,
            root_constants: l.root_constants,
            root_srvs: l.root_srvs,
            root_uavs: l.root_uavs,
            root_indexed_views: res.root_indexed_views.clone(),
            half_views: l.half_views,
            half_accesses: l.half_accesses,
            lds_meetings: l.lds_meetings,
            constant_reads: l.constant_reads,
            slot_views: l.slot_views,
            packed_outputs: l.packed_outputs,
        };
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
        shader
    }

    /// What [`pingpong_cs`] stores at each dword for `groups` groups.
    fn pingpong_expected(groups: u32) -> Vec<u32> {
        let mut out = Vec::new();
        for g in 0..groups {
            let x = |t: u32| 1000 * g + t;
            for t in 0..PP_THREADS {
                let base = t / 64 * 64;
                let ballot = 20 + 8 * (t / 64);
                let looped: u32 = [33, 32, 31].iter().map(|&l| x(base + l)).sum();
                out.push(x(t) + x(base + 40) + x(base + 3) + looped + (ballot << 20));
            }
        }
        out
    }

    /// [`pingpong_cs`] lowered on a 32-lane host with the switch `on` (and the group memory
    /// limit `limit`, else the host's): the shader and the barriers its two banks left out
    /// (`None` where it has one bank).
    fn pingpong_lowered(on: bool, lds_granules: u32, limit: Option<u32>) -> (HostShader, Option<usize>) {
        lowered_with(on, limit, || pingpong_cs(lds_granules))
    }

    /// `build` lowered on a 32-lane host as [`pingpong_lowered`] says.
    fn lowered_with(on: bool, limit: Option<u32>, build: impl FnOnce() -> HostShader) -> (HostShader, Option<usize>) {
        let wave32 = lower::TEST_HOST_WAVE32.replace(Some(true));
        let pingpong = lower::TEST_PINGPONG.replace(Some(on));
        let lds = lower::TEST_HOST_LDS_DWORDS.replace(limit);
        lower::TEST_PINGPONG_DROPPED.set(usize::MAX);
        let shader = build();
        let dropped = lower::TEST_PINGPONG_DROPPED.get();
        lower::TEST_HOST_WAVE32.set(wave32);
        lower::TEST_PINGPONG.set(pingpong);
        lower::TEST_HOST_LDS_DWORDS.set(lds);
        (shader, (dropped != usize::MAX).then_some(dropped))
    }

    /// The program whose dispatch is folded ([`super::super::folded_groups`]), by its hash: nothing else turns the rule on here.
    const LEAVES: u64 = 0xe75a_b410_050a_e3e0;

    /// A program of one thread that adds 1 to the dword of its group's number in y, behind one dword of its own, translated as
    /// the one of this `hash`.
    fn counts_its_y(hash: u64) -> HostShader {
        counts(hash, false)
    }

    /// [`counts_its_y`]; `pairs`: to the dword of twice that number and its number in x (0 or 1).
    fn counts(hash: u64, pairs: bool) -> HostShader {
        let mut body = vec![vop1(0x001, 5, sgpr(13))];      // v5 = the group's number in y
        if pairs {
            body.extend([
                vop1(0x001, 7, sgpr(12)),                   // v7 = its number in x
                0x1A << 25 | 5 << 17 | 5 << 9 | (128 + 1),  // v_lshlrev_b32 v5, 1, v5
                0x1C << 25 | 5 << 17 | 5 << 9 | (256 + 7),  // v_or_b32 v5, v7, v5
            ]);
        }
        body.extend([
            0x1A << 25 | 6 << 17 | 5 << 9 | (128 + 2),      // v_lshlrev_b32 v6, 2, v5
            vop1(0x001, 7, 128 + 1),                        // v7 = 1
        ]);
        let [low, high] = mubuf(0x32, 7, 6, 8, false, 4);   // buffer_atomic_add v7, v6, s[8:11], 0 offset:4
        body.extend([low | 1 << 12, high]);                 // (offen)
        let was = GROUPS_READ.replace(true);
        let _program = super::super::by_hash::enter_hash(hash);
        let shader = build_valu_cs(&body);
        GROUPS_READ.set(was);
        shader
    }

    /// How often each number came up in a dispatch of so many groups on the software card, up to the last that could.
    fn numbers_in(shader: &HostShader, groups: [u32; 3]) -> Vec<u32> {
        let host = device(true).expect("WARP");
        let most = groups[2].saturating_sub(1) << 16 | groups[1];
        let found = run_dispatch(&host, shader, groups, 1, u64::from(most) + 1, 0).unwrap_or_else(|e| panic!("WARP: {e}"));
        found[0][1..].to_vec()
    }

    /// The layer's own folds of 65,536, 65,537, 140,559 and 140,950 in y, two of them for more in x: each number once for
    /// each x, none twice and none of a group that is not there.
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
        let host = device(true).expect("WARP");
        let shader = counts(LEAVES, true);
        let found = run_dispatch(&host, &shader, [x, y, z], 1, u64::from(dwords), 0).unwrap_or_else(|e| panic!("WARP: {e}"));
        let pairs = &found[0];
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
        assert_eq!(format!("{:?}", before.user_data), format!("{:?}", now.user_data), "the host gives it the same words");
        for groups in [[1, 1, 1], [2, 52, 1], [17, 1000, 1], [1, 65_535, 1]] {
            let [before, now] = [&before, &now].map(|shader| numbers_in(shader, groups));
            let other = before.iter().zip(&now).enumerate().find(|(_, (before, now))| before != now);
            assert_eq!((other, before.len()), (None, now.len()), "{groups:?}");
        }
    }

    /// `runs` dispatches of `groups` groups of [`pingpong_cs`], the buffer filled with a
    /// sentinel before each: what each stored.
    fn run_groups(host: &Host, shader: &HostShader, groups: u32, runs: u32) -> Result<Vec<Vec<u32>>, String> {
        const SENTINEL: u8 = 0xA5;
        run_dispatch(host, shader, [groups, 1, 1], runs, u64::from(groups * PP_THREADS), SENTINEL)
    }

    /// `runs` dispatches of `groups`, a buffer of `dwords` filled with `filled` before each: what
    /// each stored.
    fn run_dispatch(host: &Host, shader: &HostShader, groups: [u32; 3], runs: u32, dwords: u64, filled: u8) -> Result<Vec<Vec<u32>>, String> {
        let (root, pso) = host.compute_pipeline(shader)?;
        let device = &host.device;
        let bytes = 4 * dwords;
        // SAFETY: D3D12 calls on live objects with valid descriptions; the list's resources
        // outlive its execution (waited for below).
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .map_err(|e| e.to_string())?;
            let alloc: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(|e| e.to_string())?;
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .map_err(|e| e.to_string())?;
            let target = buffer(device, bytes, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            let fill = buffer(device, bytes, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut p = std::ptr::null_mut();
            fill.Map(0, None, Some(&mut p)).map_err(|e| e.to_string())?;
            std::ptr::write_bytes(p.cast::<u8>(), filled, bytes as usize);
            fill.Unmap(0, None);
            let back = buffer(device, bytes * u64::from(runs), D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 1,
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
                        NumElements: dwords as u32,
                        Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                        ..Default::default()
                    },
                },
            };
            device.CreateUnorderedAccessView(&target, None, Some(&uav), heap.GetCPUDescriptorHandleForHeapStart());
            list.SetDescriptorHeaps(&[Some(heap.clone())]);
            list.SetComputeRootSignature(&root);
            list.SetPipelineState(&pso);
            // Root views after the user data, by slot then kind, bound as [`run`] binds them
            // (the host's table of strides zeros: the program reads no typed view). Filled by hand: WARP
            // now and then gives a buffer the memory of one that went, with what stood there.
            let zeros = buffer(device, 1 << 16, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut p = std::ptr::null_mut();
            zeros.Map(0, None, Some(&mut p)).map_err(|e| e.to_string())?;
            std::ptr::write_bytes(p.cast::<u8>(), 0, 1 << 16);
            zeros.Unmap(0, None);
            let mut views: Vec<(u8, u8)> = shader
                .root_cbvs
                .iter()
                .map(|&r| (r, 0))
                .chain(shader.root_srvs.iter().map(|&r| (r, 1)))
                .chain(shader.root_uavs.iter().map(|&r| (r, 2)))
                .collect();
            views.sort_unstable();
            views.dedup();
            let mut scratch = Vec::new();
            for (k, &(_, kind)) in views.iter().enumerate() {
                let param = 1 + k as u32;
                match kind {
                    0 => list.SetComputeRootConstantBufferView(param, zeros.GetGPUVirtualAddress()),
                    1 => list.SetComputeRootShaderResourceView(param, zeros.GetGPUVirtualAddress()),
                    _ => {
                        let b = buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                        list.SetComputeRootUnorderedAccessView(param, b.GetGPUVirtualAddress());
                        scratch.push(b);
                    }
                }
            }
            let mut ud = vec![0u32; shader.user_data_dwords().max(1) as usize];
            for u in &shader.user_data {
                ud[u.index as usize] = match (u.root, u.slot) {
                    (RootType::Constants, 0) | (RootType::Table, 1) => 0,
                    (RootType::Other(crate::emit::USER_ZERO), 0) => 0,
                    // (the groups before this dispatch: none, it is one)
                    (RootType::Other(super::super::shader::USER_GROUP_BASE), 0) => 0,
                    other => return Err(format!("unexpected user data {other:?}")),
                };
            }
            list.SetComputeRoot32BitConstants(0, ud.len() as u32, ud.as_ptr().cast(), 0);
            for run in 0..u64::from(runs) {
                list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_DEST)]);
                list.CopyBufferRegion(&target, 0, &fill, 0, bytes);
                list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
                list.Dispatch(groups[0], groups[1], groups[2]);
                list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                list.CopyBufferRegion(&back, run * bytes, &target, 0, bytes);
                list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
            }
            // (Nothing of the last one is left behind, for whoever gets its memory next.)
            list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_DEST)]);
            list.CopyBufferRegion(&target, 0, &fill, 0, bytes);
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
            let all = std::slice::from_raw_parts(p.cast::<u32>(), (dwords * u64::from(runs)) as usize);
            let out = all.chunks(dwords as usize).map(<[u32]>::to_vec).collect();
            back.Unmap(0, None);
            Ok(out)
        }
    }

    /// `LEONIDA_PINGPONG_EXCHANGE` on [`pingpong_cs`]: off, no barrier is left out; on, the
    /// trailing barrier of each of its four exchange sites (two lane reads, the ballot, the lane
    /// read in the loop, whose one exchange an iteration alternates the banks through the loop).
    /// Both forms validate (where `dxil.dll` is). On the hardware adapter, 64 groups dispatched
    /// 8 times store, thread by thread, what the CPU model gives, bit for bit the same in both
    /// forms. (WARP refuses this form's pipeline with E_INVALIDARG, the switch off as on.)
    #[test]
    fn pingpong_exchange_leaves_out_one_barrier_an_exchange_and_stores_the_same_bits() {
        const GROUPS: u32 = 64;
        const RUNS: u32 = 8;
        let (off, dropped_off) = pingpong_lowered(false, 0, None);
        let (on, dropped_on) = pingpong_lowered(true, 0, None);
        assert_eq!(dropped_off, None);
        assert_eq!(dropped_on, Some(4), "the barriers after the loads of the four exchange sites");
        assert_ne!(off.dxil, on.dxil);
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let host = match device(false) {
            Ok(host) => host,
            Err(e) => {
                eprintln!("no SM 6.6 hardware device ({e}); the runs skipped, the translations checked");
                return;
            }
        };
        let want = pingpong_expected(GROUPS);
        let mut got = Vec::new();
        for (name, shader) in [("off", &off), ("on", &on)] {
            let runs = run_groups(&host, shader, GROUPS, RUNS).unwrap_or_else(|e| panic!("{name}: {e}"));
            for (r, run) in runs.iter().enumerate() {
                if let Some(i) = (0..want.len()).find(|&i| run[i] != want[i]) {
                    panic!("{name}, run {r}: dword {i} (group {}, thread {}) is {:#x}, not {:#x}", i / 128, i % 128, run[i], want[i]);
                }
            }
            got.push(runs);
        }
        assert_eq!(got[0], got[1], "the two forms' bits");
    }

    /// The second bank goes last in the group memory and only where it still fits the host's
    /// 32 KiB: one dword short of it, the switch on translates byte for byte as off (one bank,
    /// both barriers, nothing left out); at the limit, the banks alternate. 63 of the 64 granules
    /// of 512 bytes declared, under the host's own limit, the banks alternate too.
    #[test]
    fn pingpong_exchange_falls_back_to_one_bank_where_the_second_does_not_fit() {
        let (off, _) = pingpong_lowered(false, 0, None);
        // (the program's own: none; two exchange dwords a console wave, two console waves; the
        // `wave_base` counter; then the second bank's four)
        let needed = 4 + 1 + 4;
        let (short, dropped) = pingpong_lowered(true, 0, Some(needed - 1));
        assert_eq!(dropped, None);
        assert_eq!(short.dxil, off.dxil, "the switch on with no room for a second bank");
        let (fits, dropped) = pingpong_lowered(true, 0, Some(needed));
        assert_eq!(dropped, Some(4));
        assert_ne!(fits.dxil, off.dxil);
        let (near, dropped) = pingpong_lowered(true, 63, None);
        assert_eq!(dropped, Some(4), "8064 dwords declared, 8073 with both banks");
        let (near_off, dropped) = pingpong_lowered(false, 63, None);
        assert_eq!(dropped, None);
        assert_ne!(near.dxil, near_off.dxil);
    }

    /// A lane read in the test of a loop each lane leaves on its own (`own_loop_tests`): lane
    /// `l` of a console wave goes around `l & 3` more times, reading lane 40 each time
    /// (`v_readlane_b32` through the exchange dwords), then stores its count plus the read.
    fn loop_test_lane_read_cs() -> HostShader {
        const fn sop1(op: u32, d: u32, a: u32) -> u32 {
            0xBE80_0000 | d << 16 | op << 8 | a
        }
        const fn vop2(op: u32, d: u32, a: u32, b: u32) -> u32 {
            op << 25 | d << 17 | b << 9 | a
        }
        let mut w = vec![sop1(0x003, 7, 5), sop1(0x003, 5, 128)];
        w.extend_from_slice(&s_load_dwordx4(8, 4));
        w.extend([0xD765_0001, 193 | 128 << 9]); // v_mbcnt_lo_u32_b32 v1, -1, 0
        w.extend([0xD766_0001, 193 | 257 << 9]); // v_mbcnt_hi_u32_b32 v1, -1, v1
        w.push(vop2(0x01b, 3, 131, 1)); // v_and_b32 v3, 3, v1
        w.push(vop1(0x001, 2, 128)); // v_mov_b32 v2, 0
        w.push(sop1(0x004, 30, 126)); // s_mov_b64 s[30:31], exec
        let top = w.len();
        w.push(vop2(0x025, 2, 129, 2)); // v_add_nc_u32 v2, 1, v2
        w.extend([0xD760_0000 | 20, (128 + 40) << 9 | (256 + 1)]); // v_readlane_b32 s20, v1, 40
        w.push(0x7C00_0000 | 0x0c4 << 17 | 2 << 9 | 259); // v_cmp_gt_u32 vcc, v3, v2
        w.push(0x8000_0000 | 0x00f << 23 | 126 << 16 | 106 << 8 | 126); // s_and_b64 exec, exec, vcc
        let back = top as i32 - (w.len() as i32 + 1);
        w.push(0xBF80_0000 | 0x009 << 16 | (back as u32 & 0xFFFF)); // s_cbranch_execnz top
        w.push(sop1(0x004, 126, 30)); // s_mov_b64 exec, s[30:31]
        w.push(vop2(0x025, 6, 20, 2)); // v_add_nc_u32 v6, s20, v2
        w.push(vop2(0x01a, 7, 130, 0)); // v_lshlrev_b32 v7, 2, v0
        w.extend([0x38 << 26 | 0x1C << 18 | 1 << 12, 0x80 << 24 | (8 >> 2) << 16 | 6 << 8 | 7]);
        w.push(S_ENDPGM);
        pp_shader(&w, 0)
    }

    /// The guard of `LEONIDA_PINGPONG_EXCHANGE`: an exchange in the test of a loop each lane
    /// leaves on its own, which the host waves of a console wave may pass a different number of
    /// times, keeps the whole program to one bank and both barriers: nothing left out, and the
    /// DXIL byte for byte as with the switch off.
    #[test]
    fn pingpong_exchange_keeps_one_bank_for_an_exchange_in_a_loop_each_lane_leaves() {
        let (off, dropped_off) = lowered_with(false, None, loop_test_lane_read_cs);
        let (on, dropped_on) = lowered_with(true, None, loop_test_lane_read_cs);
        assert_eq!(dropped_off, None);
        assert_eq!(dropped_on, None, "a second bank around an exchange in a loop's own test");
        assert_eq!(on.dxil, off.dxil);
    }

    /// A sum through group memory, half the lanes at a time, as the title's reductions have it: each
    /// thread `t` of group `g` (64 of them, one console wave) writes `x = 1000 g + t` to its dword and
    /// waits; then the lanes below 32 alone, with no branch around them, make the address of their
    /// dword, read it and the one 32 on, and keep the sum. In the other lanes the address register
    /// still holds a float's bits (`v5`, 1.7e38), which is no place of the group's 128 dwords, and so do
    /// all lanes at the last read, thread 0's alone.
    fn sum_of_lanes_below_cs() -> HostShader {
        const fn sop1(op: u32, d: u32, a: u32) -> u32 {
            0xBE80_0000 | d << 16 | op << 8 | a
        }
        const fn vop2(op: u32, d: u32, a: u32, b: u32) -> u32 {
            op << 25 | d << 17 | b << 9 | a
        }
        /// `ds_read_b32 v<d>, v<at> offset:<bytes>`
        const fn read(d: u32, at: u32, bytes: u32) -> [u32; 2] {
            [0x36 << 26 | 0x36 << 18 | bytes, d << 24 | at]
        }
        const V_LSHL: u32 = 0x01a;
        const V_ADD: u32 = 0x025;
        let mut w = vec![sop1(0x003, 7, 5), sop1(0x003, 5, 128)]; // s7 = the group, s5 = 0
        w.extend_from_slice(&s_load_dwordx4(8, 4));
        w.extend([0x8000_0000 | 0x026 << 23 | 12 << 16 | 255 << 8 | 7, 1000]); // s_mul_i32 s12, s7, 1000
        w.push(vop2(V_ADD, 4, 12, 0)); // v_add_nc_u32 v4, s12, v0
        w.push(vop2(V_LSHL, 1, 130, 0)); // v_lshlrev_b32 v1, 2, v0
        w.extend([0x36 << 26 | 0x0d << 18, 4 << 8 | 1]); // ds_write_b32 v1, v4
        w.push(0xBF8A_0000); // s_barrier
        w.extend([vop1(0x001, 5, 255), 0x7F00_0000]); // v_mov_b32 v5, 1.7e38
        w.push(vop1(0x001, 3, 128)); // v_mov_b32 v3, 0
        w.push(sop1(0x004, 30, 126)); // s_mov_b64 s[30:31], exec
        w.push(0x7C00_0000 | 0x0d4 << 17 | (128 + 32)); // v_cmpx_gt_u32 32, v0
        w.push(vop2(V_LSHL, 5, 130, 0)); // v_lshlrev_b32 v5, 2, v0
        w.extend(read(2, 5, 0));
        w.extend(read(6, 5, 128));
        w.push(vop2(V_ADD, 4, 256 + 6, 2)); // v_add_nc_u32 v4, v6, v2
        w.push(sop1(0x004, 126, 30)); // s_mov_b64 exec, s[30:31]
        w.extend([vop1(0x001, 5, 255), 0x7F00_0000]); // v_mov_b32 v5, 1.7e38
        w.push(0x7C00_0000 | 0x0d2 << 17 | 128); // v_cmpx_eq_u32 0, v0
        w.push(vop1(0x001, 5, 128)); // v_mov_b32 v5, 0
        w.extend(read(3, 5, 252)); // the last thread's dword
        w.push(sop1(0x004, 126, 30)); // s_mov_b64 exec, s[30:31]
        w.push(vop2(V_ADD, 6, 256 + 3, 4)); // v_add_nc_u32 v6, v3, v4
        w.push(0x8000_0000 | 0x01e << 23 | 13 << 16 | (128 + 8) << 8 | 7); // s_lshl_b32 s13, s7, 8
        w.push(vop2(V_ADD, 7, 13, 1)); // v_add_nc_u32 v7, s13, v1
        w.extend([0x38 << 26 | 0x1C << 18 | 1 << 12, 0x80 << 24 | (8 >> 2) << 16 | 6 << 8 | 7]); // buffer_store_dword
        w.push(S_ENDPGM);
        shader_of_groups(&w, 1, 64)
    }

    /// `lower::with_idle_lds_reads` on [`sum_of_lanes_below_cs`], as two host waves and as one: the
    /// reads change with it, and only inside it; and every lane then stores what the CPU model gives,
    /// on the hardware adapter: what the lanes without work read is dropped, wherever they read it.
    /// (The form without it is not run: what a card makes of such a read is laid down nowhere.)
    #[test]
    fn lanes_without_work_read_inside_the_groups_memory_and_store_the_same() {
        const GROUPS: u32 = 64;
        let asked = |host_wave32, on| {
            let was = lower::TEST_HOST_WAVE32.replace(Some(host_wave32));
            let shader = lower::with_idle_lds_reads(on, sum_of_lanes_below_cs);
            lower::TEST_HOST_WAVE32.set(was);
            shader
        };
        for host_wave32 in [true, false] {
            let usual = asked(host_wave32, false);
            let inside = asked(host_wave32, true);
            assert_ne!(inside.dxil, usual.dxil, "no read changed (waves of 32: {host_wave32})");
            assert_eq!(asked(host_wave32, false).dxil, usual.dxil, "it stayed on");
        }
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let host = match device(false) {
            Ok(host) => host,
            Err(e) => {
                eprintln!("no SM 6.6 hardware device ({e}); the run skipped, the translations checked");
                return;
            }
        };
        let x = |g: u32, t: u32| 1000 * g + t;
        let want: Vec<u32> = (0..GROUPS)
            .flat_map(|g| {
                (0..64).map(move |t| match t {
                    0 => x(g, 0) + x(g, 32) + x(g, 63),
                    1..32 => x(g, t) + x(g, t + 32),
                    _ => x(g, t),
                })
            })
            .collect();
        // (the buffer has room for groups of [`PP_THREADS`]: the rest of it is left)
        let runs = run_groups(&host, &asked(true, true), GROUPS, 8);
        for run in runs.unwrap_or_else(|e| panic!("{e}")) {
            assert_eq!(run[..want.len()], want[..]);
        }
    }

    /// Two console waves to a group, of which one alone, wave `group & 1`, trades between its halves
    /// what the other jumps over (`LEONIDA_EVEN_WAITS`): lanes 40, 3 and 33 read by
    /// `v_readlane_b32` behind an `s_cbranch_scc0` on a count of the wave's own mask. Then every
    /// thread writes its value to group memory, waits at the program's own `s_barrier`, and reads
    /// the value of the thread 64 on: one of the other wave. It stores that, what it traded and its
    /// own value, added up.
    fn waves_apart_cs() -> HostShader {
        const fn sop2(op: u32, d: u32, a: u32, b: u32) -> u32 {
            0x8000_0000 | op << 23 | d << 16 | b << 8 | a
        }
        const fn sop1(op: u32, d: u32, a: u32) -> u32 {
            0xBE80_0000 | d << 16 | op << 8 | a
        }
        const fn vop2(op: u32, d: u32, a: u32, b: u32) -> u32 {
            op << 25 | d << 17 | b << 9 | a
        }
        const fn readlane(x: u32, n: u32, lane: u32) -> [u32; 2] {
            [0xD760_0000 | x, (128 + lane) << 9 | (256 + n)]
        }
        const ADD: u32 = 0x000;
        const V_LSHR: u32 = 0x016;
        const V_LSHL: u32 = 0x01a;
        const V_XOR: u32 = 0x01d;
        const V_ADD: u32 = 0x025;
        let mut w = vec![sop1(0x003, 7, 5), sop1(0x003, 5, 128)]; // s7 = the group, s5 = 0
        w.extend_from_slice(&s_load_dwordx4(8, 4));
        w.push(vop2(V_LSHR, 3, 128 + 6, 0)); // v_lshrrev_b32 v3, 6, v0 (the console wave)
        w.extend([sop2(0x026, 12, 7, 255), 1000]); // s_mul_i32 s12, s7, 1000
        w.push(vop2(V_ADD, 4, 12, 0)); // v_add_nc_u32 v4, s12, v0
        w.push(sop2(0x00e, 13, 7, 129)); // s_and_b32 s13, s7, 1
        w.push(0x7C00_0000 | 0x0c2 << 17 | 3 << 9 | 13); // v_cmp_eq_u32 vcc, s13, v3
        w.push(sop1(0x003, 20, 128)); // s_mov_b32 s20, 0
        w.push(sop1(0x010, 14, 106)); // s_bcnt1_i32_b64 s14, vcc
        w.push(0xBF80_0000 | 0x004 << 16 | 3 * 3); // s_cbranch_scc0 over
        for lane in [40, 3, 33] {
            w.extend(readlane(21, 4, lane));
            w.push(sop2(ADD, 20, 20, 21));
        }
        // over:
        w.push(vop2(V_LSHL, 1, 130, 0)); // v_lshlrev_b32 v1, 2, v0
        w.extend([0x36 << 26 | 0x0d << 18, 4 << 8 | 1]); // ds_write_b32 v1, v4
        w.push(0xBF8A_0000); // s_barrier
        w.extend([vop2(V_XOR, 2, 255, 1), 256]); // v_xor_b32 v2, 256, v1
        w.extend([0x36 << 26 | 0x36 << 18, 5 << 24 | 2]); // ds_read_b32 v5, v2
        w.push(vop2(V_ADD, 6, 20, 4)); // v_add_nc_u32 v6, s20, v4
        w.push(vop2(V_ADD, 6, 256 + 5, 6)); // v_add_nc_u32 v6, v5, v6
        w.push(sop2(0x01e, 13, 7, 128 + 9)); // s_lshl_b32 s13, s7, 9
        w.push(vop2(V_ADD, 7, 13, 1)); // v_add_nc_u32 v7, s13, v1
        w.extend([0x38 << 26 | 0x1C << 18 | 1 << 12, 0x80 << 24 | (8 >> 2) << 16 | 6 << 8 | 7]); // buffer_store_dword
        w.push(S_ENDPGM);
        pp_shader(&w, 1)
    }

    /// What [`waves_apart_cs`] stores for `groups` groups.
    fn waves_apart_expected(groups: u32) -> Vec<u32> {
        let thread = |g: u32, t: u32| {
            let x = |thread: u32| 1000 * g + thread;
            let traded = if t / 64 == g & 1 { [40, 3, 33].iter().map(|&lane| x(t / 64 * 64 + lane)).sum() } else { 0 };
            traded + x(t) + x(t ^ 64)
        };
        (0..groups).flat_map(|g| (0..PP_THREADS).map(move |t| thread(g, t))).collect()
    }

    /// `LEONIDA_EVEN_WAITS` on [`waves_apart_cs`]: with it, the wave that jumps over the trades
    /// waits as often as the other, and every thread of 512 groups stores what the CPU model gives,
    /// 8 times over, on the hardware adapter. Without it the program's own wait of one wave meets a
    /// trade's of the other, which has not written yet; what is read then is the card's affair, and
    /// how much of it is wrong is only printed.
    #[test]
    fn a_wave_that_jumps_over_a_trade_still_waits_for_what_the_others_write() {
        const GROUPS: u32 = 512;
        const RUNS: u32 = 8;
        for pingpong in [false, true] {
            let made = |even| {
                let build = || crate::emit::passes::with_even_waits(even, waves_apart_cs);
                lowered_with(pingpong, None, build).0
            };
            let (apart, even) = (made(false), made(true));
            assert_ne!(apart.dxil, even.dxil, "no wait was added");
            let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let host = match device(false) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("no SM 6.6 hardware device ({e}); the runs skipped, the translations checked");
                    return;
                }
            };
            let want = waves_apart_expected(GROUPS);
            let wrong = |shader: &HostShader| {
                let runs = run_groups(&host, shader, GROUPS, RUNS).expect("the dispatches");
                runs.iter().map(|run| run.iter().zip(&want).filter(|(got, want)| got != want).count()).collect::<Vec<_>>()
            };
            eprintln!("two banks {pingpong}: wrong of {} dwords a run without the waits: {:?}", want.len(), wrong(&apart));
            assert_eq!(wrong(&even), [0; RUNS as usize], "two banks {pingpong}: with them");
        }
    }

    /// `s_waitcnt_vscnt null, 0`: the wave's stores have landed.
    const STORES_DONE: u32 = 0xBBFD_0000;
    const S_NOP: u32 = 0xBF80_0000;

    const fn vop2_of(op: u32, d: u32, a: u32, b: u32) -> u32 {
        op << 25 | d << 17 | b << 9 | a
    }

    /// `buffer_load_dword` (`store` false) or `buffer_store_dword` of `data` at the byte `at` holds,
    /// through the raw view in s[8:11].
    const fn buffer_dword(store: bool, data: u32, at: u32) -> [u32; 2] {
        let op = if store { 0x1C } else { 0x0C };
        [0x38 << 26 | op << 18 | 1 << 12, 0x80 << 24 | (8 >> 2) << 16 | data << 8 | at]
    }

    /// The start of a program in groups of one console wave with 128 dwords each: thread `t` of group
    /// `g` has `x = 1000 g + t` in v4, `4 t` in v1 and the byte its group's dwords begin at in s13.
    fn one_wave_start() -> Vec<u32> {
        const S_MOV: u32 = 0xBE80_0300;
        let mut w = vec![S_MOV | 7 << 16 | 5, S_MOV | 5 << 16 | 128]; // s7 = the group, s5 = 0
        w.extend_from_slice(&s_load_dwordx4(8, 4));
        w.extend([0x8000_0000 | 0x026 << 23 | 12 << 16 | 255 << 8 | 7, 1000]); // s_mul_i32 s12, s7, 1000
        w.push(vop2_of(0x025, 4, 12, 0)); // v_add_nc_u32 v4, s12, v0
        w.push(0x8000_0000 | 0x01e << 23 | 13 << 16 | (128 + 9) << 8 | 7); // s_lshl_b32 s13, s7, 9
        w.push(vop2_of(0x01a, 1, 130, 0)); // v_lshlrev_b32 v1, 2, v0
        w
    }

    /// Each thread stores `x`, has what stands `between`, and reads the `x` of the thread 32 on: of
    /// the other half of the wave. It stores the two added up 64 dwords on.
    fn half_reads_half_cs(between: u32) -> HostShader {
        let mut w = one_wave_start();
        w.push(vop2_of(0x025, 7, 13, 1)); // v_add_nc_u32 v7, s13, v1
        w.extend(buffer_dword(true, 4, 7));
        w.push(between);
        w.extend([vop2_of(0x01d, 2, 255, 7), 128]); // v_xor_b32 v2, 128, v7
        w.extend(buffer_dword(false, 5, 2));
        w.push(vop2_of(0x025, 6, 256 + 5, 4)); // v_add_nc_u32 v6, v5, v4
        w.extend([vop2_of(0x025, 7, 255, 7), 256]); // v_add_nc_u32 v7, 256, v7
        w.extend(buffer_dword(true, 6, 7));
        w.push(S_ENDPGM);
        shader_of_groups(&w, 0, 64)
    }

    /// Thread `t` reads dword `t / 16` of its group, which nothing has written; then threads 0 to 3
    /// put 7 in those four, as the console's wave does once all its lanes have read (`between` stands
    /// there); and each stores what it read, 64 dwords on. Gives the byte offset of what follows
    /// `between` too.
    fn half_replaces_what_half_reads_cs(between: u32) -> (HostShader, usize) {
        let mut w = one_wave_start();
        w.push(vop2_of(0x016, 2, 128 + 4, 0)); // v_lshrrev_b32 v2, 4, v0
        w.push(vop2_of(0x01a, 2, 130, 2)); // v_lshlrev_b32 v2, 2, v2
        w.push(vop2_of(0x025, 2, 13, 2)); // v_add_nc_u32 v2, s13, v2
        w.extend(buffer_dword(false, 5, 2));
        w.push(between);
        let behind = 4 * w.len();
        w.push(vop2_of(0x025, 7, 13, 1)); // v_add_nc_u32 v7, s13, v1
        w.push(0x7E00_0000 | 6 << 17 | 0x01 << 9 | (128 + 7)); // v_mov_b32 v6, 7
        w.push(0x7C00_0000 | 0x0d4 << 17 | (128 + 4)); // v_cmpx_gt_u32 exec, 4, v0
        w.extend(buffer_dword(true, 6, 7));
        w.push(0xBE80_0400 | 126 << 16 | 193); // s_mov_b64 exec, -1
        w.extend([vop2_of(0x025, 7, 255, 7), 256]); // v_add_nc_u32 v7, 256, v7
        w.extend(buffer_dword(true, 5, 7));
        w.push(S_ENDPGM);
        (shader_of_groups(&w, 0, 64), behind)
    }

    /// Runs `without` and `with` on the hardware adapter, 512 groups 8 times over: every dword
    /// `wanted(group, dword)` names is as it says with `with`; how many are not without is the card's
    /// affair, and only printed.
    fn halves_agree(what: &str, without: &HostShader, with: &HostShader, wanted: impl Fn(u32, u32) -> Option<u32>) {
        const GROUPS: u32 = 512;
        const RUNS: u32 = 8;
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let host = match device(false) {
            Ok(host) => host,
            Err(e) => {
                eprintln!("no SM 6.6 hardware device ({e}); the runs skipped, the translations checked");
                return;
            }
        };
        let wrong = |shader: &HostShader| {
            let runs = run_groups(&host, shader, GROUPS, RUNS).expect("the dispatches");
            let count = |run: &Vec<u32>| {
                let dwords = run.iter().enumerate().map(|(n, &got)| (n as u32 / PP_THREADS, n as u32 % PP_THREADS, got));
                dwords.filter(|&(g, n, got)| wanted(g, n).is_some_and(|want| want != got)).count()
            };
            runs.iter().map(count).collect::<Vec<_>>()
        };
        eprintln!("{what}: wrong dwords a run, of {}, without: {:?}", GROUPS * PP_THREADS, wrong(without));
        assert_eq!(wrong(with), [0; RUNS as usize], "{what}: with it");
    }

    /// `LEONIDA_STORE_WAITS`: where a group is one console wave, the wait for its stores stands without
    /// the group's barrier the console's compiler took out. It is translated as that barrier, and one
    /// half of the wave then reads what the other stored.
    #[test]
    fn a_wait_for_stores_alone_is_the_groups_barrier_it_stood_beside() {
        let made = |on, between| {
            let build = || crate::emit::passes::with_store_waits(on, || half_reads_half_cs(between));
            lowered_with(false, None, build).0
        };
        let (nothing, barrier) = (made(true, S_NOP), made(true, S_BARRIER));
        assert_eq!(made(false, STORES_DONE).dxil, nothing.dxil, "off: the wait is dropped");
        assert_eq!(made(true, STORES_DONE).dxil, barrier.dxil);
        assert_ne!(barrier.dxil, nothing.dxil);
        halves_agree("a wait for stores", &nothing, &made(true, STORES_DONE), |g, n| {
            let x = |t: u32| 1000 * g + t;
            Some(if n < 64 { x(n) } else { x(n - 64) + x((n - 64) ^ 32) })
        });
    }

    /// `LEONIDA_HALVES_MEET` (`by_hash::HALVES_MEET`): in a listed program the halves of the wave meet
    /// ahead of the instruction at the listed offset, as a barrier there makes them: neither replaces
    /// what the other has yet to read.
    #[test]
    fn the_halves_of_a_wave_meet_where_a_program_is_listed_to() {
        use super::super::by_hash::{Lowering, enter_lowering};
        let made = |halves_meet, between| {
            let build = || {
                let _listed = enter_lowering(Lowering { halves_meet, ..Lowering::default() });
                half_replaces_what_half_reads_cs(between)
            };
            let mut behind = 0;
            let shader = lowered_with(false, None, || {
                let (shader, at) = build();
                behind = at;
                shader
            });
            (shader.0, behind)
        };
        let (nothing, behind) = made(&[], S_NOP);
        let there: &'static [usize] = Vec::leak(vec![behind]);
        let meet = made(there, S_NOP).0;
        assert_eq!(meet.dxil, made(&[], S_BARRIER).0.dxil);
        assert_ne!(meet.dxil, nothing.dxil);
        halves_agree("a value replaced", &nothing, &meet, |_, n| match n {
            0..4 => Some(7),
            64.. => Some(0xA5A5_A5A5),
            _ => None,
        });
    }

    // `LEONIDA_CONSTANTS_CBV` bit 8 (`CBV_RAW_GROUPS`): adjacent one-dword raw loads read as one.

    /// Where [`groups_cs`] reads its table's raw view: eight dwords at byte `GROUP_AT`, four at
    /// byte `GROUP_END`, three at `GROUP_THREE` (two loads), two at `GROUP_TWO`, and four at byte 0.
    const GROUP_AT: u32 = 0x20;
    const GROUP_END: u32 = 0x1F8;
    const GROUP_THREE: u32 = 0x40;
    const GROUP_TWO: u32 = 0x60;
    /// The scalar registers [`groups_cs`] stores, in order.
    const GROUP_REGS: [u16; 23] = [20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 38, 39, 40, 41, 42, 43];
    /// The dwords [`groups_cs`] stores.
    const GROUP_DWORDS: usize = GROUP_REGS.len();

    /// A one-group program that reads its table's raw view (an SRV at table byte 0, descriptor in
    /// `s[8:11]`): eight dwords at byte [`GROUP_AT`] (`s_buffer_load_dwordx8`), four at byte
    /// [`GROUP_END`] (`s_buffer_load_dwordx4`), two at byte `s0` (a root constant), three at
    /// [`GROUP_THREE`] (`s_buffer_load_dwordx2` and `s_buffer_load_dword`), two at [`GROUP_TWO`]
    /// and four at byte 0 (the view's shift itself, as the translator reads byte 0), stored in
    /// that order from byte 0 of the raw view at table byte 32; translated with
    /// `LEONIDA_CONSTANTS_CBV=bits`.
    fn groups_cs(bits: u32) -> HostShader {
        let mut words = vec![s_mov_b32(5, 0x80)];
        words.extend(s_load_dwordx4(8, 4));
        words.extend([s_load_dwordx4(16, 4)[0], 125 << 25 | 0x20]);
        words.extend(s_buffer_load(11, 20, 8, GROUP_AT, 125));
        words.extend(s_buffer_load(10, 28, 8, GROUP_END, 125));
        words.extend(s_buffer_load(9, 32, 8, 0, 0));
        words.extend(s_buffer_load(9, 34, 8, GROUP_THREE, 125));
        words.extend(s_buffer_load(8, 36, 8, GROUP_THREE + 8, 125));
        words.extend(s_buffer_load(9, 38, 8, GROUP_TWO, 125));
        words.extend(s_buffer_load(10, 40, 8, 0, 125));
        for (k, reg) in (0u16..).zip(GROUP_REGS) {
            words.push(vop1(0x001, 0, reg));
            words.extend(buffer_store_dword(0, 16, 4 * k));
        }
        words.push(S_ENDPGM);
        let used = |kind, at: u32| UsedResource {
            kind,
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
            used: vec![used(ResourceType::Srv, 0), used(ResourceType::Uav, 8)],
            io: StageIo::Cs(ComputeIo { rsrc2: 5 << 1, threads: [32, 1, 1] }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        let c = crate::dxbc::Container { digest: [0; 16], version: (0, 0), size: 0, parts: Vec::new(), raw: &[] };
        super::super::shader::CONSTANTS_CBV_TEST.set(Some(bits));
        let shader = super::super::emit(&c, &native, &p, &st, &io, &res);
        super::super::shader::CONSTANTS_CBV_TEST.set(None);
        let shader = shader.expect("emit");
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
        shader
    }

    /// The raw loads of the last module `f` finished (component mask, the bound of the offset,
    /// alignment), in block order.
    fn finished_loads<T>(f: impl FnOnce() -> T) -> Vec<(u8, u32, i64)> {
        let (_, mut all) = super::super::shader::finishing(f);
        all.pop().expect("a finished module")
    }

    /// The loads of more than one dword of `loads`.
    fn wide(loads: &[(u8, u32, i64)]) -> Vec<(u8, u32, i64)> {
        loads.iter().filter(|l| l.0 != 1).copied().collect()
    }

    /// With bit 8, the table view's eight dwords at a fixed byte are two loads of four, its four at
    /// another one load, its three (read by two instructions) one load of three, its two one load
    /// of two and its four at byte 0 one load of four, each at the first dword's byte plus the
    /// view's place: a list entry's offset in the heap view, which the program reads as below
    /// 2^30 ([`IN_HEAP_UNITS`]), or the view's shift, at most 0xfc ([`SHIFT_MASK`]). The two dwords
    /// at a byte the code computes (a root constant, any value) stay one load each. Without the
    /// bit every dword is a load of its own.
    #[test]
    fn a_table_view_s_fixed_dwords_are_read_in_fours_with_bit_8() {
        use super::super::shader::{CBV_RAW_GROUPS, CONSTANTS_CBV_DEFAULT, IN_HEAP_UNITS, SHIFT_MASK};
        let place = (IN_HEAP_UNITS << 4).max(SHIFT_MASK);
        let off = finished_loads(|| groups_cs(CONSTANTS_CBV_DEFAULT & !CBV_RAW_GROUPS));
        assert!(wide(&off).is_empty(), "no group without the bit: {off:x?}");
        let on = finished_loads(|| groups_cs(CONSTANTS_CBV_DEFAULT | CBV_RAW_GROUPS));
        assert_eq!(
            wide(&on),
            [
                (15, GROUP_AT + place, 4),
                (15, GROUP_AT + 16 + place, 4),
                (15, GROUP_END + place, 4),
                (7, GROUP_THREE + place, 4),
                (3, GROUP_TWO + place, 4),
                (15, place, 4),
            ],
            "{on:x?}"
        );
        assert_eq!(on.len() + 15, off.len(), "fifteen one-dword loads fewer: {on:x?} of {off:x?}");
    }

    /// With bit 8, four dwords read through a view the program picks from the heap are one load
    /// at the first dword's byte plus the view's shift, which the program reads as at most 0xfc
    /// ([`SHIFT_MASK`]), from a byte inside the view as from its byte 0 (the shift itself); without
    /// it, four.
    #[test]
    fn a_heap_view_s_dwords_are_read_as_one_past_its_shift_with_bit_8() {
        use super::super::shader::{CBV_RAW_GROUPS, CONSTANTS_CBV_DEFAULT, CONSTANTS_CBV_TEST, SHIFT_MASK};
        for at in [GROUP_AT, 0] {
            // s7 = 0 (the heap's high dword); the descriptor at the heap byte in root constant 3.
            let mut body = vec![s_mov_b32(7, 0x80)];
            body.extend(s_load_dwordx4_at(12, 6, 3));
            body.extend(s_buffer_load(10, 20, 12, at, 125));
            // (Every dword stored, to the table's raw view in `s[8:11]`.)
            for k in 0..4 {
                body.push(vop1(0x001, 0, sgpr(20 + k)));
                body.extend(buffer_store_dword(0, 8, 4 * u16::from(k)));
            }
            let loads = |bits| {
                CONSTANTS_CBV_TEST.set(Some(bits));
                let l = finished_loads(|| build_cs(&body, true));
                CONSTANTS_CBV_TEST.set(None);
                l
            };
            let off = loads(CONSTANTS_CBV_DEFAULT & !CBV_RAW_GROUPS);
            assert!(wide(&off).is_empty(), "no group without the bit: {off:x?}");
            let on = loads(CONSTANTS_CBV_DEFAULT | CBV_RAW_GROUPS);
            assert_eq!(wide(&on), [(15, at + SHIFT_MASK, 4)], "byte {at:#x}: {on:x?}");
            assert_eq!(on.len() + 3, off.len(), "byte {at:#x}: three one-dword loads fewer: {on:x?} of {off:x?}");
        }
    }

    /// The bytes of the memory [`run_raw_groups`] reads.
    const GROUP_MEMORY: u32 = 1 << 16;

    /// Runs `shader` ([`groups_cs`]) with its table's list dword `entry` and root constant `s0`;
    /// the raw view at slot [`PAIR`] begins `shift` bytes before byte `first` of the memory and
    /// shows `bytes` bytes from there, as the host makes a view that begins on 4 bytes
    /// (`leonida-gpu` `raw_window`), and the host's table of shifts says `shift` at that slot.
    /// The memory ([`GROUP_MEMORY`] bytes, dword `i` [`constant_at`]`(i)`) is raw at
    /// [`heap_view_slot`] too, whole. The dwords it stores.
    fn run_raw_groups(host: &Host, shader: &HostShader, entry: u32, (first, shift, bytes): (u32, u32, u32), s0: u32) -> Result<Vec<u32>, String> {
        use super::super::heap_view_slot;
        let err = |e: windows::core::Error| e.message().to_string();
        let (root, pso) = host.compute_pipeline(shader)?;
        let device = &host.device;
        // SAFETY: D3D12 calls on live objects with valid descriptions; what the list uses
        // outlives its execution (waited for below).
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .map_err(err)?;
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err)?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).map_err(err)?;
            let target = buffer(device, 256, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
            let zeros = buffer(device, 1 << 18, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
            let back = buffer(device, 256, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let memory = buffer(device, u64::from(GROUP_MEMORY), D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            let lists = buffer(device, 256, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            // (As the host's, a dword for every slot the program may name: an in-heap entry names
            // the last, and a root view has no bounds; WARP removes its device on a read past it.)
            let shift_bytes = 4 * super::super::SLOT_STRIDES_COUNT;
            let shifts = buffer(device, u64::from(shift_bytes), D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            for (b, len) in [(&memory, GROUP_MEMORY), (&lists, 256), (&shifts, shift_bytes)] {
                let mut p = std::ptr::null_mut();
                b.Map(0, None, Some(&mut p)).map_err(err)?;
                std::ptr::write_bytes(p.cast::<u8>(), 0, len as usize);
                let words = p.cast::<u32>();
                if std::ptr::eq(b, &memory) {
                    (0..len / 4).for_each(|i| words.add(i as usize).write(constant_at(i)));
                } else if std::ptr::eq(b, &lists) {
                    // (a word that names the pair's slot holds its view's shift, as the host writes it)
                    words.write(super::super::pack_shift(entry, |slot| if slot == PAIR { shift } else { 0 }));
                } else {
                    words.add(PAIR as usize).write(shift);
                }
                b.Unmap(0, None);
            }
            let heap = device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: PAIR + 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(err)?;
            let samplers = device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(err)?;
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            let at = |slot: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + slot as usize * step };
            let raw = |slot: u32, from: u32, len: u32| {
                let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_SRV {
                            FirstElement: u64::from(from / 4),
                            NumElements: len / 4,
                            StructureByteStride: 0,
                            Flags: D3D12_BUFFER_SRV_FLAG_RAW,
                        },
                    },
                };
                device.CreateShaderResourceView(&memory, Some(&desc), at(slot));
            };
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV { NumElements: 64, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() },
                },
            };
            device.CreateUnorderedAccessView(&target, None, Some(&uav), at(0));
            raw(heap_view_slot(), 0, GROUP_MEMORY);
            raw(PAIR, first - shift, shift + bytes);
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
            for (k, &(slot, kind)) in views.iter().enumerate() {
                let param = 1 + k as u32;
                let va = match slot {
                    s if s == super::super::SLOT_TABLES => lists.GetGPUVirtualAddress(),
                    s if s == super::super::SLOT_SHIFTS => shifts.GetGPUVirtualAddress(),
                    _ => zeros.GetGPUVirtualAddress(),
                };
                match kind {
                    0 => list.SetComputeRootConstantBufferView(param, va),
                    1 => list.SetComputeRootShaderResourceView(param, va),
                    _ => return Err("a root UAV".to_owned()),
                }
            }
            let mut ud = vec![0u32; shader.user_data_dwords().max(1) as usize];
            for u in &shader.user_data {
                if let (RootType::Constants, 0, 0) = (u.root, u.slot, u.dword) {
                    ud[u.index as usize] = s0;
                }
            }
            list.SetComputeRoot32BitConstants(0, ud.len() as u32, ud.as_ptr().cast(), 0);
            list.Dispatch(1, 1, 1);
            list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyBufferRegion(&back, 0, &target, 0, 256);
            list.Close().map_err(err)?;
            queue.ExecuteCommandLists(&[Some(list.cast().map_err(err)?)]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err)?;
            queue.Signal(&fence, 1).map_err(err)?;
            let since = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                device.GetDeviceRemovedReason().map_err(err)?;
                if since.elapsed().as_secs() > 60 {
                    return Err("the dispatch did not complete".to_owned());
                }
                std::thread::yield_now();
            }
            let mut p = std::ptr::null_mut();
            back.Map(0, None, Some(&mut p)).map_err(err)?;
            let out = std::slice::from_raw_parts(p.cast::<u32>(), GROUP_DWORDS).to_vec();
            back.Unmap(0, None);
            Ok(out)
        }
    }

    /// A load of several dwords (`LEONIDA_CONSTANTS_CBV` bit 8) reads what the one-dword loads it
    /// replaces read, on the device and on WARP: through a table's view at a slot of its own whose
    /// raw view begins 0, 4, 8 or 12 bytes early, with the view ending before, inside (two dwords
    /// in, two past it) and after the group at [`GROUP_END`], and before the second group at
    /// [`GROUP_AT`]; and through the heap view, at its start and where the group straddles its
    /// end. The group at byte 0 reads at the view's shift itself. Dwords past a view's end read
    /// zero in both forms.
    #[test]
    fn groups_read_what_their_dwords_read_including_across_a_view_s_end() {
        use super::super::shader::{CBV_RAW_GROUPS, CONSTANTS_CBV_DEFAULT};
        let heap = super::super::BYTES_IN_HEAP;
        // (list dword, the memory's byte the view's byte 0 is, the view's bytes, its shift)
        let mut cases: Vec<(u32, u32, u32, u32)> = Vec::new();
        // (The group at `GROUP_END` with 0 to 4 of its dwords in the view; the second group at
        // `GROUP_AT` and those after it past the view; the group of three with 1 or 2 dwords in, the
        // group of two with 1.)
        let ends = [0, 4, 8, 12, 16].map(|k| GROUP_END + k);
        for shift in [0, 4, 8, 12] {
            for bytes in ends.into_iter().chain([GROUP_AT + 16, GROUP_THREE + 4, GROUP_THREE + 8, GROUP_TWO + 4]) {
                cases.push((PAIR, 0x100 + shift, bytes, shift));
            }
        }
        for byte in [0, GROUP_MEMORY - GROUP_END - 8] {
            cases.push((heap | byte >> 4, byte, GROUP_MEMORY - byte, 0));
        }
        let forms = [CONSTANTS_CBV_DEFAULT & !CBV_RAW_GROUPS, CONSTANTS_CBV_DEFAULT | CBV_RAW_GROUPS].map(groups_cs);
        // (The second form has its groups: six loads of several dwords, the first none.)
        let wide_of = |bits| wide(&finished_loads(|| groups_cs(bits))).iter().map(|l| l.0).collect::<Vec<_>>();
        assert!(wide_of(CONSTANTS_CBV_DEFAULT & !CBV_RAW_GROUPS).is_empty());
        assert_eq!(wide_of(CONSTANTS_CBV_DEFAULT | CBV_RAW_GROUPS), [15, 15, 15, 7, 3, 15]);
        let mut ran = 0;
        for (backend, warp) in [("hardware", false), ("WARP", true)] {
            let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let Ok(host) = device(warp) else {
                eprintln!("{backend}: no device");
                continue;
            };
            // (Which adapter answered: the default one may not be the card meant.)
            eprintln!("{backend}: {}", adapter_of(&host));
            if forms.iter().any(|f| host.compute_pipeline(f).is_err()) {
                eprintln!("{backend}: no pipeline");
                continue;
            }
            for &(entry, base, bytes, shift) in &cases {
                for s0 in [0x40, bytes - 4] {
                    let at = |o: u32| if o < bytes { constant_at((base + o) / 4) } else { 0 };
                    let mut want: Vec<u32> = (0..8).map(|k| at(GROUP_AT + 4 * k)).collect();
                    want.extend((0..4).map(|k| at(GROUP_END + 4 * k)));
                    want.extend([at(s0), at(s0 + 4)]);
                    want.extend((0..3).map(|k| at(GROUP_THREE + 4 * k)));
                    want.extend((0..2).map(|k| at(GROUP_TWO + 4 * k)));
                    want.extend((0..4).map(|k| at(4 * k)));
                    for (form, what) in forms.iter().zip(["one-dword loads", "groups"]) {
                        let got = run_raw_groups(&host, form, entry, (base, shift, bytes), s0)
                            .unwrap_or_else(|e| panic!("{backend}, {what}: {e} (list dword {entry:#x}, view {base:#x}+{bytes:#x} shift {shift}, s0 {s0:#x})"));
                        assert_eq!(got, want, "{backend}, {what}: list dword {entry:#x}, view {base:#x}+{bytes:#x} shift {shift}, s0 {s0:#x}");
                    }
                }
            }
            ran += 1;
        }
        assert!(ran > 0, "no SM 6.6 device");
    }
}


/// The image rules by hash, on small programs: what each changes, and nothing while it is off.
#[cfg(test)]
mod image_rule_tests {
    use super::super::by_hash::{Lowering, enter_lowering};
    use super::super::lower::{self, Lowered, Parts, TEST_HOST_WAVE32};
    use crate::native::{
        ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo,
        UsedResource,
    };
    use crate::{io, ir, resource, structure};

    const S_ENDPGM: u32 = 0xBF81_0000;
    const fn vop1(op: u32, vdst: u32, src0: u32) -> u32 {
        0x7E00_0000 | vdst << 17 | op << 9 | src0
    }
    const fn vop2(op: u32, vdst: u32, vsrc1: u32, src0: u32) -> u32 {
        (op << 25) | (vdst << 17) | (vsrc1 << 9) | src0
    }
    const fn vop3(op: u32, vdst: u32, src0: u32, src1: u32, src2: u32) -> [u32; 2] {
        [0xD400_0000 | (op << 16) | vdst, (src2 << 18) | (src1 << 9) | src0]
    }
    const fn ds(op: u32, addr: u32, data0: u32, vdst: u32, off0: u32, off1: u32) -> [u32; 2] {
        [0xD800_0000 | op << 18 | off1 << 8 | off0, vdst << 24 | data0 << 8 | addr]
    }
    const fn s_mov_b32(sdst: u8, src0: u8) -> u32 {
        0xBE80_0000 | (sdst as u32) << 16 | 0x03 << 8 | src0 as u32
    }
    const fn s_load_dwordx4(dst: u8, base: u8) -> [u32; 2] {
        [0x3D << 26 | 0x02 << 18 | (dst as u32) << 6 | (base as u32 >> 1), 125 << 25]
    }
    const fn mubuf_store_raw(vdata: u8, _vaddr: u8, _srsrc: u8) -> [u32; 2] {
        [
            0x38 << 26 | 0x1C << 18,
            0x80 << 24 | ((20u32 >> 2) & 0x1F) << 16 | (vdata as u32) << 8,
        ]
    }
    const fn v(n: u32) -> u32 {
        256 + n
    }
    const fn int(n: u32) -> u32 {
        128 + n
    }

    fn lower_cs_wave64(words: &[u32], lds_bytes: u32, lowering: Lowering) -> (Lowered, Vec<String>) {
        lower_cs_wave64_threads(words, lds_bytes, [64, 1, 1], lowering)
    }

    fn lower_cs_wave64_threads(
        words: &[u32],
        lds_bytes: u32,
        threads: [u32; 3],
        lowering: Lowering,
    ) -> (Lowered, Vec<String>) {
        let mut full = vec![s_mov_b32(5, 0x80)];
        full.extend_from_slice(&s_load_dwordx4(20, 4));
        full.extend_from_slice(words);
        full.push(S_ENDPGM);
        let code: Vec<u8> = full.iter().flat_map(|w| w.to_le_bytes()).collect();
        let blocks = lds_bytes.div_ceil(512);
        let native = NativeProgram {
            stage: HwStage::Cs,
            wave64: true,
            vgprs: 32,
            layout: vec![
                RootParam {
                    root: RootType::Constants,
                    slot: 0,
                    user_data: 0,
                    table_offset_dwords: 0,
                    sgprs: 4,
                    base_register: 0,
                },
                RootParam {
                    root: RootType::Table,
                    slot: 1,
                    user_data: 4,
                    table_offset_dwords: 0,
                    sgprs: 1,
                    base_register: 0,
                },
            ],
            used: vec![UsedResource {
                kind: ResourceType::Uav,
                root: RootType::Table,
                slot: 1,
                table_offset_dwords: 0,
                lower_bound: 0,
                stride: 0,
                dwords: 4,
                user_data: 4,
            }],
            io: StageIo::Cs(ComputeIo {
                rsrc2: 5 << 1 | (blocks << 15),
                threads,
            }),
            code,
        };
        let p = ir::build(&native.code, true, 32).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let io_info = io::raise(&p, &native).expect("io");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
        let _guard = enter_lowering(lowering);
        let prev = TEST_HOST_WAVE32.replace(Some(true));
        let (result, ops) = super::super::shader::recording(|| {
            lower::lower(&Parts {
                native: &native,
                p: &p,
                st: &st,
                io: &io_info,
                res: &res,
                inputs: Vec::new(),
                outputs: Vec::new(),
                prims: Vec::new(),
                mesh_stride: 0,
            })
        });
        TEST_HOST_WAVE32.set(prev);
        (result.expect("lower"), ops)
    }

    #[test]
    fn shadow_atlas_ir_rewrites_store_and_read_layout_only_when_enabled() {
        // Anchored visibility pack: v_fma_f32(63.0, vis, 0.5) -> v_cvt_u32_f32 -> v_lshl_or_b32(cls, 6, val)
        let mut w = vec![
            vop1(0x01, 8, int(3)),
            vop1(0x01, 7, 240), // v7 = 0.5f
        ];
        w.extend(vop3(0x14b, 7, 255, v(7), 240));
        w.push(63.0f32.to_bits());
        w.push(vop1(0x07, 7, v(7))); // v_cvt_u32_f32 v7, v7
        w.extend(vop3(0x36f, 7, v(8), int(6), v(7)));
        w.push(vop2(0x1b, 6, 7, int(63)));
        w.extend(vop3(0x148, 5, v(7), int(6), int(2)));
        w.push(vop2(0x25, 2, 5, v(6)));
        w.push(vop1(0x01, 3, int(0)));
        w.extend(mubuf_store_raw(2, 3, 0));

        let (plain, _) = lower_cs_wave64(&w, 0, Lowering::default());
        let (rewritten, _) = lower_cs_wave64(
            &w,
            0,
            Lowering { shadow_atlas: true, ..Lowering::default() },
        );
        assert_ne!(
            plain.dxil, rewritten.dxil,
            "shadow_atlas IR rule must transform anchored pack/unpack layout from class<<6|val to val<<2|(class&3)"
        );
    }

    #[test]
    fn shadow_atlas_ir_ignores_unanchored_shift_six() {
        let mut w = vec![
            vop1(0x01, 8, int(3)),
            vop2(0x25, 7, 0, int(5)),
        ];
        w.extend(vop3(0x36f, 7, v(8), int(6), v(7)));
        w.push(vop1(0x01, 2, v(7)));
        w.push(vop1(0x01, 3, int(0)));
        w.extend(mubuf_store_raw(2, 3, 0));

        let (plain, _) = lower_cs_wave64(&w, 0, Lowering::default());
        let (checked, _) = lower_cs_wave64(
            &w,
            0,
            Lowering { shadow_atlas: true, ..Lowering::default() },
        );
        assert_eq!(
            plain.dxil, checked.dxil,
            "unanchored v_lshl_or_b32 *, 6, * must not be rewritten by shadow_atlas"
        );
    }

    #[test]
    fn decal_finite_math_guards_emit_is_special_float_only_when_enabled() {
        let mut w = vec![
            vop1(0x2e, 2, v(0)),
            vop1(0x33, 4, v(2)),
            vop1(0x2a, 5, v(4)),
            vop1(0x01, 3, int(0)),
        ];
        w.extend(mubuf_store_raw(5, 3, 0));

        let (_, ops0) = lower_cs_wave64(&w, 0, Lowering::default());
        let (_, ops1) = lower_cs_wave64(&w, 0, Lowering { decal_finite_math: 1, ..Lowering::default() });
        let c0 = ops0.iter().filter(|o| o.contains("isSpecialFloat")).count();
        let c1 = ops1.iter().filter(|o| o.contains("isSpecialFloat")).count();
        assert_eq!(c0, 0, "default lowering must not emit decal finite guards");
        assert!(c1 >= 3, "decal_finite_math=1 must guard rsq and sqrt (got {c1})");
    }

    /// Ahead of the words `lower_cs_wave64` is given: `s_mov_b32` and `s_load_dwordx4`.
    const DECAL_TEST_PROLOGUE_BYTES: usize = 4 + 8;

    /// The decal reciprocal guard applies only at the machine offsets it lists: the other
    /// reciprocals of the program stay plain `1/x`, as on the console.
    #[test]
    fn decal_reciprocal_guard_only_at_listed_offsets() {
        let mut w = vec![
            vop1(0x2a, 2, v(0)), // v_rcp_f32 v2, v0
            vop1(0x2a, 4, v(2)), // v_rcp_f32 v4, v2
            vop1(0x2a, 5, v(4)), // v_rcp_f32 v5, v4
            vop1(0x01, 3, int(0)),
        ];
        w.extend(mubuf_store_raw(5, 3, 0));
        const P: usize = DECAL_TEST_PROLOGUE_BYTES;
        let one: &'static [usize] = &[P + 4];
        let two: &'static [usize] = &[P, P + 8];
        let count = |lowering: Lowering| {
            let (_, ops) = lower_cs_wave64(&w, 0, lowering);
            ops.iter().filter(|o| o.contains("isSpecialFloat")).count()
        };
        let none = count(Lowering::default());
        let level1 = count(Lowering { decal_finite_math: 1, ..Lowering::default() });
        let guard1 = count(Lowering { decal_guarded_reciprocals: one, ..Lowering::default() });
        let guard2 = count(Lowering { decal_guarded_reciprocals: two, ..Lowering::default() });
        let off_site = count(Lowering { decal_guarded_reciprocals: &[1, 2, 3], ..Lowering::default() });
        assert_eq!(none, 0, "no guard without the list");
        assert_eq!(level1, 0, "the rsq/sqrt level must not guard reciprocals");
        assert!(guard1 > 0, "a listed reciprocal is guarded");
        assert_eq!(guard2, 2 * guard1, "each listed reciprocal is guarded, and only those");
        assert_eq!(off_site, 0, "offsets that name no reciprocal guard nothing");
    }

    #[test]
    fn lds_constant_dwords_apart_drop_redundant_meetings() {
        let mut w = vec![
            vop1(0x01, 1, int(0)),
            vop1(0x01, 2, v(0)),
        ];
        w.extend(ds(13, 1, 2, 0, 0, 0));
        w.extend(ds(13, 1, 2, 0, 4, 0));
        w.extend(ds(54, 1, 0, 4, 8, 0));
        w.push(vop1(0x01, 3, int(0)));
        w.extend(mubuf_store_raw(4, 3, 0));
        let (low, _) = lower_cs_wave64(&w, 64, Lowering::default());
        assert_eq!(low.wave_size, Some(32));
        assert!(
            low.lds_meetings[1] >= 2,
            "expected disjoint constant-offset LDS accesses to leave out meetings, got {:?}",
            low.lds_meetings
        );
    }

    /// `LEONIDA_LDS_WAVE_FENCE`: a fence before each access to the group's memory where a console wave is one host wave,
    /// on an Intel card alone; where the halves of a wave meet around their accesses, the meetings alone.
    #[test]
    fn a_wave_of_an_intel_card_fences_each_access_to_the_groups_memory() {
        use crate::emit::amd::TEST_HOST_INTEL;
        // ds_write_b32 v1, v2; ds_read_b32 v4, v1; ds_add_u32 v1, v2: three accesses at one place.
        let mut w = vec![vop1(0x01, 1, int(0)), vop1(0x01, 2, v(0))];
        w.extend(ds(13, 1, 2, 0, 0, 0));
        w.extend(ds(54, 1, 0, 4, 0, 0));
        w.extend(ds(0, 1, 2, 0, 0, 0));
        w.extend(mubuf_store_raw(4, 3, 0));
        let barriers = |intel, threads| {
            TEST_HOST_INTEL.set(Some(intel));
            let (_, ops) = lower_cs_wave64_threads(&w, 64, [threads, 1, 1], Lowering::default());
            TEST_HOST_INTEL.set(None);
            ops.iter().filter(|o| *o == "barrier").count()
        };
        assert_eq!((barriers(true, 32), barriers(false, 32)), (3, 0), "one host wave");
        assert_eq!((barriers(true, 8), barriers(false, 8)), (3, 0), "a part of one");
        assert_eq!(barriers(true, 64), barriers(false, 64), "two host waves, which meet");
        assert!(barriers(true, 64) > 0);
    }

    /// `LEONIDA_HALVES_MEET` (`by_hash::GROUP_FENCES`): a listed program fences each access to its
    /// group's memory where a console wave is one host wave, on any card.
    #[test]
    fn a_listed_program_fences_its_groups_memory_on_every_card() {
        // ds_write_b32 v1, v2; ds_read_b32 v4, v1
        let mut w = vec![vop1(0x01, 1, int(0)), vop1(0x01, 2, v(0))];
        w.extend(ds(13, 1, 2, 0, 0, 0));
        w.extend(ds(54, 1, 0, 4, 0, 0));
        w.extend(mubuf_store_raw(4, 3, 0));
        let barriers = |group_fence, threads| {
            let (_, ops) = lower_cs_wave64_threads(&w, 64, [threads, 1, 1], Lowering { group_fence, ..Lowering::default() });
            ops.iter().filter(|o| *o == "barrier").count()
        };
        assert_eq!((barriers(true, 32), barriers(false, 32)), (2, 0), "one host wave");
        assert_eq!(barriers(true, 64), barriers(false, 64), "two host waves, which meet");
    }

    /// With its tables in the root, a program reads the word of an entry at a fixed place through
    /// the list's root constant buffer, and no list through a raw view.
    #[test]
    fn a_fixed_entry_is_read_through_the_root() {
        let w = mubuf_store_raw(0, 3, 0);
        let (plain, _) = lower_cs_wave64(&w, 0, Lowering::default());
        crate::emit::shader::ROOT_TABLES_TEST.set(Some(true));
        let (rooted, _) = lower_cs_wave64(&w, 0, Lowering::default());
        crate::emit::shader::ROOT_TABLES_TEST.set(None);
        assert_eq!((plain.table_lists.len(), plain.root_srvs.contains(&crate::emit::SLOT_TABLES)), (0, true));
        assert_eq!((rooted.table_lists, rooted.root_srvs.contains(&crate::emit::SLOT_TABLES)), (vec![1], false));
        assert!(rooted.root_constants.is_empty(), "the table names no constants");
    }

    /// A program with a replacement keeps the form replacements are written for: its lists through
    /// one raw view and the shifts from the host's own table, whatever the other programs take.
    #[test]
    fn a_program_with_a_replacement_reads_plain_lists() {
        use crate::emit::shader::{REPLACED_TEST, ROOT_TABLES_TEST};
        use crate::emit::{SLOT_SHIFTS, SLOT_TABLES};
        // (outside [`by_hash::enter_hash`] the program lowered has the hash 0)
        let w = mubuf_store_raw(0, 3, 0);
        let lowered = |replaced: Option<u64>| {
            ROOT_TABLES_TEST.set(Some(true));
            REPLACED_TEST.set(replaced);
            let low = lower_cs_wave64(&w, 0, Lowering::default()).0;
            (ROOT_TABLES_TEST.set(None), REPLACED_TEST.set(None));
            low
        };
        let (own, theirs, other) = (lowered(None), lowered(Some(0)), lowered(Some(1)));
        for low in [&own, &other] {
            assert_eq!(low.table_lists, [1]);
            assert!(!low.root_srvs.contains(&SLOT_TABLES) && !low.root_srvs.contains(&SLOT_SHIFTS), "{:?}", low.root_srvs);
        }
        assert!(theirs.table_lists.is_empty() && theirs.root_constants.is_empty());
        assert!(theirs.root_srvs.contains(&SLOT_TABLES) && theirs.root_srvs.contains(&SLOT_SHIFTS), "{:?}", theirs.root_srvs);
    }

    /// The lists through the root: every compute program; of a draw's, the pixel programs listed,
    /// every pixel program or every one, as [`draw_roots`] says, but for one past its share of the
    /// root; and no program with a replacement.
    #[test]
    fn the_stages_that_read_their_lists_through_the_root() {
        use crate::emit::shader::{
            DRAW_ROOTS_TEST, DrawRoots, REPLACED_TEST, ROOT_TABLES_TEST, root_lists, without_root_lists,
        };
        const STAGES: [HwStage; 4] = [HwStage::Cs, HwStage::Ps, HwStage::Ms, HwStage::Vs];
        let of = |root_lists_on: bool, replaced: Option<u64>| {
            let _listed = enter_lowering(Lowering { root_lists: root_lists_on, ..Lowering::default() });
            ROOT_TABLES_TEST.set(Some(true));
            REPLACED_TEST.set(replaced);
            let of = STAGES.map(root_lists);
            (ROOT_TABLES_TEST.set(None), REPLACED_TEST.set(None));
            of
        };
        assert_eq!(of(false, None), [true, false, false, false]);
        assert_eq!(of(true, None), [true, true, false, false]);
        assert_eq!(of(true, Some(0)), [false; 4], "a replacement's program");
        assert_eq!(STAGES.map(root_lists), [false; 4], "the switch off (as in tests)");
        let drawn = |roots: DrawRoots, on: bool| {
            DRAW_ROOTS_TEST.set(Some(roots));
            ROOT_TABLES_TEST.set(Some(on));
            let of = (STAGES.map(root_lists), without_root_lists(|| STAGES.map(root_lists)));
            (ROOT_TABLES_TEST.set(None), DRAW_ROOTS_TEST.set(Some(DrawRoots::Listed)));
            of
        };
        let compute = [true, false, false, false];
        assert_eq!(drawn(DrawRoots::Listed, true), (compute, compute));
        assert_eq!(drawn(DrawRoots::Pixel, true), ([true, true, false, false], compute));
        assert_eq!(drawn(DrawRoots::Every, true), ([true; 4], compute));
        assert_eq!(drawn(DrawRoots::Every, false), ([false; 4], [false; 4]), "LEONIDA_ROOT_TABLES=0");
    }

    /// The switch's levels, and the first for anything else.
    #[test]
    fn the_levels_of_the_draws_switch() {
        use crate::emit::shader::{DrawRoots, parse_draw_roots};
        for (value, roots) in [
            (None, DrawRoots::Listed),
            (Some("0"), DrawRoots::Listed),
            (Some("1"), DrawRoots::Pixel),
            (Some(" 2 "), DrawRoots::Every),
            (Some("3"), DrawRoots::Listed),
            (Some(""), DrawRoots::Listed),
        ] {
            assert_eq!(parse_draw_roots(value), roots, "{value:?}");
        }
    }

    /// The cache keeps the two forms of a program apart, and every program without a replacement
    /// keeps its key.
    #[test]
    fn a_program_with_a_replacement_has_a_key_of_its_own() {
        use crate::emit::shader::{REPLACED_TEST, replaced_keyed};
        let rules = [7; 32];
        REPLACED_TEST.set(Some(5));
        let (theirs, other) = (replaced_keyed(rules, 5), replaced_keyed(rules, 6));
        REPLACED_TEST.set(None);
        assert_ne!(theirs, rules);
        assert_eq!(other, rules);
        assert_eq!(replaced_keyed(rules, 5), rules, "no replacement: its key");
    }
}
