//! Raw views that begin before the console's view on a host without raw twins (the model's `raw_window` and
//! `shifted`, `shader.rs` `SLOT_SHIFTS`): a buffer the program picks from the view heap and a table's raw unordered
//! view read through the lists are read and written at their bytes plus the shift of their slot. There the host binds
//! the view heap's table of strides as `t<SLOT_SHIFTS>`, the shift in its words' bias bits
//! (`shader.rs` `VIEW_BIAS_MASK`), as its view makers write it. Hand-written compute programs, lowered, run on the
//! host GPU and WARP.

use super::host::{Dispatch, Host, Root, Stride, View, lists_root, strides_root};
use super::{HostShader, lower, validator};

fn lowered(native: &super::NativeProgram) -> lower::Lowered {
    // A host without raw twins (NVIDIA: heaps capped at 1,000,000 views).
    super::shader::RAW_VIEWS_HERE.set(Some(0));
    let p = crate::ir::build(&native.code, native.wave64, native.vgprs).unwrap();
    let res = crate::resource::track(&p, &native.layout, native.stage, None).unwrap();
    let io = crate::io::raise(&p, native).unwrap();
    let st = crate::structure::structure(&p).unwrap();
    let l = lower::lower(&lower::Parts {
        native,
        p: &p,
        st: &st,
        io: &io,
        res: &res,
        inputs: Vec::new(),
        outputs: Vec::new(),
        prims: Vec::new(),
        mesh_stride: 0,
        mesh_compute: false,
    });
    super::shader::RAW_VIEWS_HERE.set(None);
    l.unwrap()
}

fn host_shader(l: &lower::Lowered) -> HostShader {
    let mut dxil = l.dxil.clone();
    if let Ok(mut v) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
        v.validate(&mut dxil).unwrap();
    }
    HostShader {
        ray_queries: Default::default(),
        stage: super::HwStage::Cs,
        dxil,
        user_data: l.user_data.clone(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: l.root_cbvs.clone(),
        root_srvs: l.root_srvs.clone(),
        root_uavs: l.root_uavs.clone(),
        root_indexed_views: Vec::new(),
        half_views: Vec::new(),
        slot_views: l.slot_views.clone(),
        constant_reads: l.constant_reads.clone(),
        mesh_out: None,
    }
}

/// A raw buffer's word in the table of strides (1, as the host writes it) with a view that begins `shift` bytes early.
fn word(shift: u32) -> u32 {
    1 | shift << super::VIEW_BIAS_SHIFT
}

/// s[8:11] a raw SRV the program picks from the view heap at the slot in s0, s[12:15] a raw UAV it picks at the slot
/// in s1 (each descriptor at s[4:5] + 32 * its slot); each of four lanes copies the dword at 4 * lane from the first
/// to the second.
const PICKS: &[u32] = &[
    0xBE85_0380, // s_mov_b32 s5, 0
    0x8F06_8500, // s_lshl_b32 s6, s0, 5 (the SRV's slot times 32)
    0x8F07_8501, // s_lshl_b32 s7, s1, 5 (the UAV's)
    0xF408_0202,
    0x06 << 25, // s_load_dwordx4 s[8:11], s[4:5], s6 (the SRV)
    0xF408_0302,
    0x07 << 25,  // s_load_dwordx4 s[12:15], s[4:5], s7 (the UAV)
    0x3408_0082, // v_lshlrev_b32 v4, 2, v0
    0xE030_1000,
    0x8002_0104, // buffer_load_dword v1, v4, s[8:11], 0 offen
    0xE070_1000,
    0x8003_0104, // buffer_store_dword v1, v4, s[12:15], 0 offen
    0xBF81_0000, // s_endpgm
];

/// A pick from the view heap on a host without raw twins reads and writes the slot's own view at the byte the code
/// computes plus the slot's shift (the model's `view_shift` of a heap slot, `shift_at`): the SRV at slot 1 begins
/// `source` bytes before the console's view, the UAV at slot 2 `target` bytes, and every lane copies the view's own
/// dword to the view's own place. Red before: a pick without twins added nothing, and read the bytes before the view.
#[test]
fn a_pick_without_raw_twins_reads_and_writes_at_its_slots_shift() {
    let native = super::NativeProgram {
        stage: super::HwStage::Cs,
        wave64: false,
        vgprs: 6,
        layout: vec![
            crate::RootParam { root: crate::RootType::Constants, table_offset_dwords: 0, sgprs: 4, base_register: 0, user_data: 0, slot: 0 },
            crate::RootParam { root: crate::RootType::ResourceHeap, table_offset_dwords: 0, sgprs: 1, base_register: 4, user_data: 4, slot: 1 },
        ],
        used: Vec::new(),
        io: crate::native::StageIo::Cs(crate::native::ComputeIo { rsrc2: 5 << 1, threads: [4, 1, 1] }),
        code: PICKS.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let cs = host_shader(&lowered(&native));
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut ran = 0;
    for (backend, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else { continue };
        let (root, pso) = host.compute_pipeline(&cs).unwrap_or_else(|e| panic!("{backend}: {e}"));
        for (source, target) in [(0u32, 0u32), (4, 12), (8, 4), (12, 8)] {
            let (s, t) = ((source / 4) as usize, (target / 4) as usize);
            // The bytes before the console's view: poison; the view's own: their place in it.
            let data: Vec<u32> = (0..32).map(|i| if i < s { 0x7f7f_7f7f } else { 0x5100_0000 | (i - s) as u32 }).collect();
            let title = vec![0xdead_beefu32; 32];
            let views = [
                View::Buffer { data: &title, stride: Stride::Raw },
                View::Buffer { data: &data, stride: Stride::Raw },
                View::RawUav(32),
            ];
            let mut user = vec![0u32; cs.user_data_dwords() as usize];
            for u in &cs.user_data {
                if u.root == crate::RootType::Constants && u.dword < 2 {
                    user[u.index as usize] = 1 + u.dword;
                }
            }
            let words = vec![word(0), word(source), word(target), 0];
            let mut roots = vec![(0, Root::Constants(user))];
            roots.extend(strides_root(&cs, words.clone()));
            roots.extend(lists_root(&cs, Vec::new(), words));
            let out = host
                .dispatch(&root, &pso, &Dispatch { roots, views: &views, samplers: &[], groups: [1, 1, 1] })
                .unwrap_or_else(|e| panic!("{backend}: {e}"));
            let mut want = vec![0u32; 32];
            for lane in 0..4 {
                want[t + lane] = 0x5100_0000 | lane as u32;
            }
            assert_eq!(out.len(), 1, "{backend}: one UAV");
            assert_eq!(out[0], want, "{backend}: the SRV {source} bytes early, the UAV {target}");
        }
        ran += 1;
    }
    if ran == 0 {
        eprintln!("no D3D12 device; the dispatch is skipped");
    }
    assert!(cs.root_srvs.contains(&super::SLOT_SHIFTS), "the shifts by heap slot: {:?}", cs.root_srvs);
}

/// s[12:15] a table's raw UAV at entry 0; each of four lanes writes 5 + lane at 4 * lane.
const STORE: &[u32] = &[
    0xBE85_0380, // s_mov_b32 s5, 0
    0xF408_0302,
    0xFA00_0000, // s_load_dwordx4 s[12:15], s[4:5], 0x0 (the UAV)
    0x3408_0082, // v_lshlrev_b32 v4, 2, v0
    0x4A06_0085, // v_add_nc_u32 v3, 5, v0
    0xE070_1000,
    0x8003_0304, // buffer_store_dword v3, v4, s[12:15], 0 offen
    0xBF81_0000, // s_endpgm
];

/// A table's raw unordered view read through the lists on a host without raw twins is written at the byte the code
/// computes plus the shift of the slot its list's word names (the model's `view_shift` of a table's descriptor,
/// `listed_shift`): the UAV at slot 1 begins 0, 4, 8 and 12 bytes before the console's view, and every lane writes
/// the view's own dword. Red before: a table's unordered view took the word as a slot alone and added no shift.
#[test]
fn a_tables_raw_unordered_view_is_written_at_its_slots_shift() {
    let native = super::NativeProgram {
        stage: super::HwStage::Cs,
        wave64: false,
        vgprs: 6,
        layout: vec![
            crate::RootParam { root: crate::RootType::Constants, table_offset_dwords: 0, sgprs: 4, base_register: 0, user_data: 0, slot: 0 },
            crate::RootParam { root: crate::RootType::Table, table_offset_dwords: 0, sgprs: 1, base_register: 0, user_data: 4, slot: 1 },
        ],
        used: vec![crate::UsedResource {
            kind: crate::ResourceType::Uav,
            root: crate::RootType::Table,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 4,
            dwords: 4,
            user_data: 4,
            slot: 1,
        }],
        io: crate::native::StageIo::Cs(crate::native::ComputeIo { rsrc2: 5 << 1, threads: [4, 1, 1] }),
        code: STORE.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let cs = host_shader(&lowered(&native));
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut ran = 0;
    for (backend, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else { continue };
        let (root, pso) = host.compute_pipeline(&cs).unwrap_or_else(|e| panic!("{backend}: {e}"));
        for target in [0u32, 4, 8, 12] {
            let t = (target / 4) as usize;
            let views = [View::RawUav(32), View::RawUav(32)];
            let mut roots = vec![(0, Root::Constants(vec![0; 5]))];
            // The table's entry 0 names slot 1, whose view begins `target` bytes early.
            roots.extend(lists_root(&cs, vec![1], vec![word(0), word(target)]));
            let out = host
                .dispatch(&root, &pso, &Dispatch { roots, views: &views, samplers: &[], groups: [1, 1, 1] })
                .unwrap_or_else(|e| panic!("{backend}: {e}"));
            let mut want = vec![0u32; 32];
            for lane in 0..4 {
                want[t + lane] = 5 + lane as u32;
            }
            assert_eq!(out.len(), 2, "{backend}: two UAVs");
            assert_eq!(out[0], vec![0; 32], "{backend}: the table's own slot is not written");
            assert_eq!(out[1], want, "{backend}: the UAV {target} bytes early");
        }
        ran += 1;
    }
    if ran == 0 {
        eprintln!("no D3D12 device; the dispatch is skipped");
    }
    assert!(cs.root_srvs.contains(&super::SLOT_SHIFTS), "the shifts of the lists' slots: {:?}", cs.root_srvs);
}

/// s[12:15] a raw UAV the program picks from the view heap at the slot in s0 (its descriptor at s[4:5] + 32 * s0);
/// each of four lanes writes 5 at 4 * lane.
const PICK: &[u32] = &[
    0xBE85_0380, // s_mov_b32 s5, 0
    0x8F07_8500, // s_lshl_b32 s7, s0, 5 (the slot times 32)
    0xF408_0302,
    0x07 << 25,  // s_load_dwordx4 s[12:15], s[4:5], s7 (the UAV)
    0x3408_0082, // v_lshlrev_b32 v4, 2, v0
    0x7E06_0285, // v_mov_b32 v3, 5
    0xE070_1000,
    0x8003_0304, // buffer_store_dword v3, v4, s[12:15], 0 offen
    0xBF81_0000, // s_endpgm
];

/// A pick from the view heap that takes its slot's shift on a host without raw twins is still clamped to the heap's
/// null slot (`set_view_heap_limit`): its index is the title's, not a twin's already bounded. The heap here holds
/// eight views and its null slot is 3: a pick of slot 7 writes slot 3. Alone in a child process: the limit is the
/// translator's for the whole process. (No title limit is set, so nothing else stops the index.)
#[test]
fn a_pick_with_its_slots_shift_stops_at_the_heaps_null_slot() {
    const NAME: &str = "emit::raw_shift_tests::a_pick_with_its_slots_shift_stops_at_the_heaps_null_slot";
    const CHILD: &str = "LEONIDA_TEST_ALONE";
    if std::env::var(CHILD).is_ok_and(|v| v == NAME) {
        super::set_view_heap_limit(3);
    } else {
        let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let exe = std::env::current_exe().expect("the test binary");
        let out = std::process::Command::new(exe)
            .env(CHILD, NAME)
            .args(["--exact", NAME, "--nocapture", "--test-threads", "1"])
            .output()
            .expect("the child ran");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{NAME} alone: {:?}\n{stdout}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
    let native = super::NativeProgram {
        stage: super::HwStage::Cs,
        wave64: false,
        vgprs: 6,
        layout: vec![
            crate::RootParam { root: crate::RootType::Constants, table_offset_dwords: 0, sgprs: 4, base_register: 0, user_data: 0, slot: 0 },
            crate::RootParam { root: crate::RootType::ResourceHeap, table_offset_dwords: 0, sgprs: 1, base_register: 4, user_data: 4, slot: 1 },
        ],
        used: Vec::new(),
        io: crate::native::StageIo::Cs(crate::native::ComputeIo { rsrc2: 5 << 1, threads: [4, 1, 1] }),
        code: PICK.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let cs = host_shader(&lowered(&native));
    assert!(cs.root_srvs.contains(&super::SLOT_SHIFTS), "the pick takes its slot's shift: {:?}", cs.root_srvs);
    let words = vec![word(0); 64];
    let mut ran = 0;
    for (backend, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else { continue };
        let (root, pso) = host.compute_pipeline(&cs).unwrap_or_else(|e| panic!("{backend}: {e}"));
        for (pick, slot) in [(2, 2), (7, 3)] {
            let mut user = vec![0u32; cs.user_data_dwords() as usize];
            for u in &cs.user_data {
                if u.root == crate::RootType::Constants && u.dword == 0 {
                    user[u.index as usize] = pick;
                }
            }
            let views: Vec<View> = (0..8).map(|_| View::RawUav(32)).collect();
            let mut roots = vec![(0, Root::Constants(user))];
            roots.extend(strides_root(&cs, words.clone()));
            roots.extend(lists_root(&cs, Vec::new(), words.clone()));
            let out = host
                .dispatch(&root, &pso, &Dispatch { roots, views: &views, samplers: &[], groups: [1, 1, 1] })
                .unwrap_or_else(|e| panic!("{backend}: {e}"));
            assert_eq!(out.len(), 8, "{backend}: eight UAVs");
            let got: Vec<u32> = out.iter().map(|written| written[0]).collect();
            let want: Vec<u32> = (0..8).map(|at| if at == slot { 5 } else { 0 }).collect();
            assert_eq!(got, want, "{backend}: the first dword of each slot after the pick of slot {pick}");
        }
        ran += 1;
    }
    if ran == 0 {
        eprintln!("no D3D12 device; the dispatch is skipped");
    }
}
