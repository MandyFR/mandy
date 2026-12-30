//! A console wave run as two host waves that exchange with one wait of the group instead of two (`LEONIDA_NATIVE_ONE_WAIT_EXCHANGE`,
//! [`super::one_wait_exchange`]): programs written by hand, lowered both ways and run on the host's card, their results held against a model
//! on the CPU. (The classic renderer's tests of the same.)

#[cfg(windows)]
mod gpu {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::core::Interface;

    use super::super::buffer_tests::gpu::{S_ENDPGM, buffer, device, s_load_dwordx4, transition, vop1};
    use super::super::host::Host;
    use super::super::{HostShader, lower, validator};
    use crate::native::{ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource};
    use crate::{io, ir, resource, structure};

    /// Intel's cards have it, and no other unless it is asked for.
    #[test]
    fn it_is_on_for_intel_alone() {
        assert_eq!(super::super::TEST_ONE_WAIT.get(), None);
        for (intel, on) in [(Some(true), true), (Some(false), false)] {
            let was = super::super::TEST_INTEL.replace(intel);
            let said = super::super::one_wait_exchange();
            super::super::TEST_INTEL.set(was);
            assert_eq!(said, on);
        }
    }

    /// Threads in a group of [`exchanges_cs`].
    const PP_THREADS: u32 = 128;

    /// A hand-written wave64 compute program for `LEONIDA_NATIVE_ONE_WAIT_EXCHANGE`, in groups of 128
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
    /// [`exchanges_expected`] is the same on the CPU.
    fn exchanges_cs(lds_granules: u32) -> HostShader {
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
            root_srvs: l.root_srvs,
            root_uavs: l.root_uavs,
            root_indexed_views: res.root_indexed_views.clone(),
            half_views: l.half_views,
            half_accesses: l.half_accesses,
            lds_meetings: l.lds_meetings,
            constant_reads: l.constant_reads,
            slot_views: l.slot_views,
            rooted: l.rooted,
            tables: l.tables,
        };
        if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy).expect("DXIL validation failed");
        }
        shader
    }

    /// What [`exchanges_cs`] stores at each dword for `groups` groups.
    fn exchanges_expected(groups: u32) -> Vec<u32> {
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

    /// [`exchanges_cs`] lowered on a 32-lane host with the switch `on` (and the group memory
    /// limit `limit`, else the host's): the shader and the barriers its two banks left out
    /// (`None` where it has one bank).
    fn exchanges_lowered(on: bool, lds_granules: u32, limit: Option<u32>) -> (HostShader, Option<usize>) {
        lowered_with(on, limit, || exchanges_cs(lds_granules))
    }

    /// `build` lowered on a 32-lane host as [`exchanges_lowered`] says.
    fn lowered_with(on: bool, limit: Option<u32>, build: impl FnOnce() -> HostShader) -> (HostShader, Option<usize>) {
        let wave32 = lower::TEST_HOST_WAVE32.replace(Some(true));
        let one_wait = super::super::TEST_ONE_WAIT.replace(Some(on));
        let lds = lower::TEST_LDS_DWORDS.replace(limit);
        lower::TEST_WAITS_LEFT_OUT.set(usize::MAX);
        let shader = build();
        let left_out = lower::TEST_WAITS_LEFT_OUT.get();
        lower::TEST_HOST_WAVE32.set(wave32);
        super::super::TEST_ONE_WAIT.set(one_wait);
        lower::TEST_LDS_DWORDS.set(lds);
        (shader, (left_out != usize::MAX).then_some(left_out))
    }

    /// `runs` dispatches of `groups` groups of [`exchanges_cs`], the buffer filled with a
    /// sentinel before each: what each stored.
    fn run_groups(host: &Host, shader: &HostShader, groups: u32, runs: u32) -> Result<Vec<Vec<u32>>, String> {
        const SENTINEL: u8 = 0xA5;
        let (root, pso) = host.compute_pipeline(shader)?;
        let device = &host.device;
        let dwords = u64::from(groups * PP_THREADS);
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
            std::ptr::write_bytes(p.cast::<u8>(), SENTINEL, bytes as usize);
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
            // (the host's table of strides zeros: the program reads no typed view).
            let zeros = buffer(device, 1 << 16, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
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
                list.Dispatch(groups, 1, 1);
                list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                list.CopyBufferRegion(&back, run * bytes, &target, 0, bytes);
                list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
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
            let all = std::slice::from_raw_parts(p.cast::<u32>(), (dwords * u64::from(runs)) as usize);
            let out = all.chunks(dwords as usize).map(<[u32]>::to_vec).collect();
            back.Unmap(0, None);
            Ok(out)
        }
    }

    /// `LEONIDA_NATIVE_ONE_WAIT_EXCHANGE` on [`exchanges_cs`]: off, no barrier is left out; on, the
    /// last barrier of each of its four exchange sites (two lane reads, the ballot, the lane
    /// read in the loop, whose one exchange an iteration alternates the banks through the loop).
    /// Both forms validate (where `dxil.dll` is). On the hardware adapter, 64 groups dispatched
    /// 8 times store, thread by thread, what the CPU model gives, bit for bit the same in both
    /// forms. (WARP refuses this form's pipeline with E_INVALIDARG, the switch off as on.)
    #[test]
    fn one_wait_an_exchange_stores_the_same_bits() {
        const GROUPS: u32 = 64;
        const RUNS: u32 = 8;
        let (off, left_out_off) = exchanges_lowered(false, 0, None);
        let (on, left_out_on) = exchanges_lowered(true, 0, None);
        assert_eq!(left_out_off, None);
        assert_eq!(left_out_on, Some(4), "the barriers after the loads of the four exchange sites");
        assert_ne!(off.dxil, on.dxil);
        let _one = super::super::host::GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let host = match device(false) {
            Ok(host) => host,
            Err(e) => {
                eprintln!("no SM 6.6 hardware device ({e}); the runs skipped, the translations checked");
                return;
            }
        };
        let want = exchanges_expected(GROUPS);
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
    fn one_bank_where_the_second_does_not_fit() {
        let (off, _) = exchanges_lowered(false, 0, None);
        // (the program's own: none; two exchange dwords a console wave, two console waves; the
        // `wave_base` counter; then the second bank's four)
        let needed = 4 + 1 + 4;
        let (short, left_out) = exchanges_lowered(true, 0, Some(needed - 1));
        assert_eq!(left_out, None);
        assert_eq!(short.dxil, off.dxil, "the switch on with no room for a second bank");
        let (fits, left_out) = exchanges_lowered(true, 0, Some(needed));
        assert_eq!(left_out, Some(4));
        assert_ne!(fits.dxil, off.dxil);
        let (near, left_out) = exchanges_lowered(true, 63, None);
        assert_eq!(left_out, Some(4), "8064 dwords declared, 8073 with both banks");
        let (near_off, left_out) = exchanges_lowered(false, 63, None);
        assert_eq!(left_out, None);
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

    /// The guard of `LEONIDA_NATIVE_ONE_WAIT_EXCHANGE`: an exchange in the test of a loop each lane
    /// leaves on its own, which the host waves of a console wave may pass a different number of
    /// times, keeps the whole program to one bank and both barriers: nothing left out, and the
    /// DXIL byte for byte as with the switch off.
    #[test]
    fn one_bank_for_an_exchange_in_a_loop_each_lane_leaves() {
        let (off, left_out_off) = lowered_with(false, None, loop_test_lane_read_cs);
        let (on, left_out_on) = lowered_with(true, None, loop_test_lane_read_cs);
        assert_eq!(left_out_off, None);
        assert_eq!(left_out_on, None, "a second bank around an exchange in a loop's own test");
        assert_eq!(on.dxil, off.dxil);
    }
}
