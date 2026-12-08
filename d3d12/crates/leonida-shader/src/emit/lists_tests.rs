//! A view table's descriptors through the host's lists of view slots (`shader.rs` `SLOT_TABLES`):
//! hand-written compute programs that read a table's buffer as raw bytes and a table's constants
//! (a scalar load), lowered, run on the host GPU and WARP with lists that name other slots than
//! the table's own, shifts that begin the raw views early, and constants in the heap view. And a
//! pick from the view heap, which stops at the end of the title's slots before the heap view.

use super::host::{Dispatch, Host, Root, Stride, View, lists_root, strides_root};
use super::{HostShader, lower, validator};

fn lowered(native: &super::NativeProgram) -> lower::Lowered {
    let p = crate::ir::build(&native.code, native.wave64, native.vgprs).unwrap();
    let res = crate::resource::track(&p, &native.layout, native.stage, None).unwrap();
    let io = crate::io::raise(&p, native).unwrap();
    let st = crate::structure::structure(&p).unwrap();
    lower::lower(&lower::Parts {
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
    })
    .unwrap()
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

fn program(used: Vec<crate::UsedResource>, code: &[u32], threads: u32) -> super::NativeProgram {
    super::NativeProgram {
        stage: super::HwStage::Cs,
        wave64: false,
        vgprs: 6,
        layout: vec![
            crate::RootParam { root: crate::RootType::Constants, table_offset_dwords: 0, sgprs: 4, base_register: 0, user_data: 0, slot: 0 },
            crate::RootParam { root: crate::RootType::Table, table_offset_dwords: 0, sgprs: 1, base_register: 0, user_data: 4, slot: 1 },
        ],
        used,
        io: crate::native::StageIo::Cs(crate::native::ComputeIo { rsrc2: 5 << 1, threads: [threads, 1, 1] }),
        code: code.iter().flat_map(|w| w.to_le_bytes()).collect(),
    }
}

fn table(kind: crate::ResourceType, at: u32) -> crate::UsedResource {
    crate::UsedResource {
        kind,
        root: crate::RootType::Table,
        table_offset_dwords: at,
        lower_bound: 0,
        stride: 4,
        dwords: 4,
        user_data: 4,
        slot: 1,
    }
}

/// s[8:11] the table's raw SRV, s[12:15] its raw UAV; each of four lanes copies the dword at
/// 4 * lane, lane 0's scalar load of the dword at 4 goes to 16, and each lane adds 5 to the dword
/// at 32 + 4 * lane (the program of `twin_bias_tests`).
const RAW: &[u32] = &[
    0xBE85_0380, // s_mov_b32 s5, 0
    0xF408_0202,
    0xFA00_0000, // s_load_dwordx4 s[8:11], s[4:5], 0x0 (the SRV)
    0xF408_0302,
    0xFA00_0020, // s_load_dwordx4 s[12:15], s[4:5], 0x20 (the UAV)
    0x3408_0082, // v_lshlrev_b32 v4, 2, v0
    0xE030_1000,
    0x8002_0104, // buffer_load_dword v1, v4, s[8:11], 0 offen
    0xE070_1000,
    0x8003_0104, // buffer_store_dword v1, v4, s[12:15], 0 offen
    0xF420_0404,
    0xFA00_0004, // s_buffer_load_dword s16, s[8:11], 0x4
    0x7E04_0210, // v_mov_b32 v2, s16
    0x38 << 26 | 0x1C << 18 | 16,
    0x80 << 24 | 3 << 16 | 2 << 8, // buffer_store_dword v2, off, s[12:15], 0 offset:16
    0x7E06_0285, // v_mov_b32 v3, 5
    0xE0C8_1020,
    0x8003_0304, // buffer_atomic_add v3, v4, s[12:15], 0 offen offset:32
    0xBF81_0000, // s_endpgm
];

fn raw_program() -> super::NativeProgram {
    program(vec![table(crate::ResourceType::Srv, 0), table(crate::ResourceType::Uav, 8)], RAW, 4)
}

/// The shader asks the host for the lists and takes a table's UAV as a slot alone (entry 1); the
/// SRV's buffer loads through a handle that is no raw shader view's (entry 0) too.
#[test]
fn a_table_is_read_through_the_lists() {
    let l = lowered(&raw_program());
    assert!(l.root_srvs.contains(&super::SLOT_TABLES), "the lists of slots");
    assert!(l.root_srvs.contains(&super::SLOT_SHIFTS), "the shifts of the raw views");
    assert!(l.root_cbvs.is_empty() && l.root_uavs.is_empty());
    assert_eq!(l.slot_views, [(1, 0), (1, 1)], "the SRV's vector load and the UAV");
    assert!(l.constant_reads.is_empty());
}

/// The lists name other slots than the table's own, and the raw SRV begins 0, 4, 8 and 12 bytes
/// early (the shift at its slot; a UAV has none): every access lands on the views' own dwords.
/// (No raw twins here: the host binds its view heap's table of strides as `t<SLOT_SHIFTS>`, the
/// shift in a word's bias bits, `VIEW_BIAS_MASK`.)
#[test]
fn accesses_through_the_lists_begin_where_the_view_does() {
    let l = lowered(&raw_program());
    let cs = host_shader(&l);
    let data: Vec<u32> = (0..32u32).map(|i| 0x5100_0000 | (i * 0x0101)).collect();
    let title: Vec<u32> = vec![0xdead_beef; 32];
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut ran = 0;
    for (backend, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else { continue };
        let (root, pso) = host.compute_pipeline(&cs).unwrap_or_else(|e| panic!("{backend}: {e}"));
        for source_shift in [0u32, 4, 8, 12] {
            let views = [
                View::Buffer { data: &title, stride: Stride::Raw },
                View::RawUav(32),
                View::Buffer { data: &data, stride: Stride::Raw },
                View::RawUav(32),
            ];
            let mut roots = vec![(0, Root::Constants(vec![0; 5]))];
            roots.extend(lists_root(&cs, vec![2, 3], vec![0, 0, source_shift << super::VIEW_BIAS_SHIFT, 0]));
            let out = host
                .dispatch(&root, &pso, &Dispatch { roots, views: &views, samplers: &[], groups: [1, 1, 1] })
                .unwrap_or_else(|e| panic!("{backend}: {e}"));
            let (s, t) = ((source_shift / 4) as usize, 0usize);
            let mut want = vec![0u32; 32];
            for lane in 0..4 {
                want[t + lane] = data[s + lane];
                want[t + 8 + lane] = 5;
            }
            want[t + 4] = data[s + 1];
            let label = format!("{backend}, the SRV {source_shift} bytes early");
            assert_eq!(out.len(), 2, "{label}: two UAVs");
            assert_eq!(out[0], vec![0; 32], "{label}: the title's UAV is not written");
            assert_eq!(out[1], want, "{label}");
        }
        ran += 1;
    }
    if ran == 0 {
        eprintln!("no D3D12 device; the dispatch is skipped");
    }
}

/// s[12:15] the table's raw UAV at entry 0; each of four lanes writes 5 at 4 * lane.
const STORE: &[u32] = &[
    0xBE85_0380, // s_mov_b32 s5, 0
    0xF408_0302,
    0xFA00_0000, // s_load_dwordx4 s[12:15], s[4:5], 0x0 (the UAV)
    0x3408_0082, // v_lshlrev_b32 v4, 2, v0
    0x7E06_0285, // v_mov_b32 v3, 5
    0xE070_1000,
    0x8003_0304, // buffer_store_dword v3, v4, s[12:15], 0 offen
    0xBF81_0000, // s_endpgm
];

/// A table descriptor past the lists (index 2^21 or more: a table's user-data dword made of
/// wrong data) is the one the lists' last word names, which is the null slot on the host (there
/// word `i` names slot `i`, and every index stops at the null slot). Not what a read past the
/// lists gives: 0 from the host's one-view table of them, which is the title's slot 0, a live view
/// of any kind.
#[test]
fn a_table_past_the_lists_takes_their_last_word() {
    let l = lowered(&program(vec![table(crate::ResourceType::Uav, 0)], STORE, 4));
    let cs = host_shader(&l);
    let count = super::SLOT_STRIDES_COUNT as usize;
    // The last word names slot 1; every other word, and the words past the lists, slot 0.
    let mut tables = vec![0u32; count + 64];
    tables[count - 1] = 1;
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut ran = 0;
    for (backend, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else { continue };
        let (root, pso) = host.compute_pipeline(&cs).unwrap_or_else(|e| panic!("{backend}: {e}"));
        let views = [View::RawUav(32), View::RawUav(32)];
        // The table's user-data dword: descriptor 2^21, 32 bytes each.
        let mut roots = vec![(0, Root::Constants(vec![0, 0, 0, 0, super::SLOT_STRIDES_COUNT * 32]))];
        roots.extend(lists_root(&cs, tables.clone(), vec![0; 8]));
        let out = host
            .dispatch(&root, &pso, &Dispatch { roots, views: &views, samplers: &[], groups: [1, 1, 1] })
            .unwrap_or_else(|e| panic!("{backend}: {e}"));
        assert_eq!(out.len(), 2, "{backend}: two UAVs");
        assert_eq!(out[0], vec![0; 32], "{backend}: slot 0, what a read past the lists names, is not written");
        assert_eq!(out[1][..4], [5; 4], "{backend}: the slot the lists' last word names is");
        ran += 1;
    }
    if ran == 0 {
        eprintln!("no D3D12 device; the dispatch is skipped");
    }
}

/// Runs a test alone in a child process of the test binary, for a test that sets the translator's
/// view limits (`set_view_heap_limit`, `set_view_title_limit`): they are the process's, and the
/// other tests translate under theirs.
mod alone {
    const CHILD: &str = "LEONIDA_TEST_ALONE";

    /// Whether this process is the child running test `name` alone.
    pub(super) fn is_child(name: &str) -> bool {
        std::env::var(CHILD).is_ok_and(|v| v == name)
    }

    /// Runs test `name` (its path in the crate) alone in a child process; panics unless it passed.
    pub(super) fn run(name: &str) {
        let exe = std::env::current_exe().expect("the test binary");
        let out = std::process::Command::new(exe)
            .env(CHILD, name)
            .args(["--exact", name, "--nocapture", "--test-threads", "1"])
            .output()
            .expect("the child ran");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{name} alone: {:?}\n{stdout}\n{stderr}",
            out.status
        );
    }
}

/// s[12:15] a raw UAV the program picks from the view heap at the slot in s0 (its descriptor at
/// s[4:5] + 32 * s0); each of four lanes writes 5 at 4 * lane.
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

/// A pick from the view heap by an index the program computes stops at the end of the title's
/// slots (`view_title_limit`, a null slot on the host): an index past it, the heap view's
/// (`heap_view_slot`) among them, takes that slot, not the heap view after it nor the null slot
/// at the heap's end; an index below it is left as it is. Alone in a child process: the limits
/// are the translator's for the whole process.
#[test]
fn a_pick_past_the_title_takes_the_end_of_its_slots() {
    const NAME: &str = "emit::lists_tests::a_pick_past_the_title_takes_the_end_of_its_slots";
    if !alone::is_child(NAME) {
        let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        return alone::run(NAME);
    }
    // The host's view heap in small: the title's slot 0, the end of the title's slots 1, the heap
    // view 2 and the null slot 3.
    super::set_view_heap_limit(3);
    super::set_view_title_limit(1);
    assert_eq!(super::heap_view_slot(), 2);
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
    // (Every root view the program reads is bound below: the table of strides, which is also the
    // table of shifts on a host without raw twins, as here.)
    let mut srvs = cs.root_srvs.clone();
    srvs.sort_unstable();
    assert!(
        cs.root_cbvs.is_empty() && srvs == [super::SLOT_SHIFTS, super::SLOT_STRIDES] && cs.root_uavs.is_empty(),
        "root views {:?} {:?} {:?}",
        cs.root_cbvs,
        cs.root_srvs,
        cs.root_uavs
    );
    // A raw view's word in the table of strides is 1, as the host writes it; the words past the
    // heap's four slots are none.
    let mut strides = vec![0u32; 64];
    strides[..4].fill(1);
    let mut ran = 0;
    for (backend, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else { continue };
        let (root, pso) = host.compute_pipeline(&cs).unwrap_or_else(|e| panic!("{backend}: {e}"));
        for (pick, slot) in [(0, 0), (2, 1), (7, 1)] {
            let mut user = vec![0u32; cs.user_data_dwords() as usize];
            for u in &cs.user_data {
                if u.root == crate::RootType::Constants && u.dword == 0 {
                    user[u.index as usize] = pick;
                }
            }
            let views = [View::RawUav(32), View::RawUav(32), View::RawUav(32), View::RawUav(32)];
            let mut roots = vec![(0, Root::Constants(user))];
            roots.extend(strides_root(&cs, strides.clone()));
            roots.extend(lists_root(&cs, Vec::new(), strides.clone()));
            let out = host
                .dispatch(&root, &pso, &Dispatch { roots, views: &views, samplers: &[], groups: [1, 1, 1] })
                .unwrap_or_else(|e| panic!("{backend}: {e}"));
            assert_eq!(out.len(), 4, "{backend}: four UAVs");
            for (at, written) in out.iter().enumerate() {
                let want = if at == slot { [5; 4] } else { [0; 4] };
                assert_eq!(written[..4], want, "{backend}: the pick of slot {pick}, slot {at}");
            }
        }
        ran += 1;
    }
    if ran == 0 {
        eprintln!("no D3D12 device; the dispatch is skipped");
    }
}

/// Two constant views of a table read by scalar loads: the first in the heap view (the list's
/// dword has `CONSTANTS_IN_HEAP` and an offset in 16 bytes), the second at the start of a raw view
/// at the slot the dword names.
const CONSTANTS: &[u32] = &[
    0xBE85_0380, // s_mov_b32 s5, 0
    0xF408_0202,
    0xFA00_0000, // s_load_dwordx4 s[8:11], s[4:5], 0x0 (the first constants)
    0xF408_0302,
    0xFA00_0020, // s_load_dwordx4 s[12:15], s[4:5], 0x20 (the second)
    0xF408_0402,
    0xFA00_0040, // s_load_dwordx4 s[16:19], s[4:5], 0x40 (the UAV)
    0xF420_0504,
    0xFA00_0004, // s_buffer_load_dword s20, s[8:11], 0x4
    0xF420_0546,
    0xFA00_0004, // s_buffer_load_dword s21, s[12:15], 0x4
    0x7E04_0214, // v_mov_b32 v2, s20
    0x38 << 26 | 0x1C << 18 | 16,
    0x80 << 24 | 4 << 16 | 2 << 8, // buffer_store_dword v2, off, s[16:19], 0 offset:16
    0x7E06_0215, // v_mov_b32 v3, s21
    0x38 << 26 | 0x1C << 18 | 20,
    0x80 << 24 | 4 << 16 | 3 << 8, // buffer_store_dword v3, off, s[16:19], 0 offset:20
    0xBF81_0000, // s_endpgm
];

#[test]
fn a_tables_constants_are_read_where_the_list_says() {
    let native = program(
        vec![
            table(crate::ResourceType::Cbv, 0),
            table(crate::ResourceType::Cbv, 8),
            table(crate::ResourceType::Uav, 16),
        ],
        CONSTANTS,
        1,
    );
    let l = lowered(&native);
    assert_eq!(l.constant_reads, [(1, 0, 8, 0), (1, 8, 8, 0)], "each view's bytes read, to the end of the dword");
    assert_eq!(l.slot_views, [(1, 2)], "the UAV alone takes the word as a slot");
    let cs = host_shader(&l);
    // The heap view is at the slot after the title's (no limit set: slot 1).
    assert_eq!(super::heap_view_slot(), 1);
    let heap: Vec<u32> = (0..64u32).map(|i| 0x7000_0000 + i).collect();
    let own: Vec<u32> = (0..8u32).map(|i| 0xA000_0000 + i).collect();
    let title = vec![0xdead_beefu32; 16];
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut ran = 0;
    for (backend, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else { continue };
        let (root, pso) = host.compute_pipeline(&cs).unwrap_or_else(|e| panic!("{backend}: {e}"));
        let views = [
            View::Buffer { data: &title, stride: Stride::Raw },
            View::Buffer { data: &heap, stride: Stride::Raw },
            View::Buffer { data: &title, stride: Stride::Raw },
            View::Buffer { data: &own, stride: Stride::Raw },
            View::RawUav(32),
        ];
        let mut roots = vec![(0, Root::Constants(vec![0; 5]))];
        // 2 * 16 bytes into the heap view; a raw view at slot 3; the UAV at slot 4.
        roots.extend(lists_root(&cs, vec![super::CONSTANTS_IN_HEAP | 2, 3, 4], vec![0; 8]));
        let out = host
            .dispatch(&root, &pso, &Dispatch { roots, views: &views, samplers: &[], groups: [1, 1, 1] })
            .unwrap_or_else(|e| panic!("{backend}: {e}"));
        assert_eq!(out.len(), 1, "{backend}: one UAV");
        assert_eq!(out[0][4], heap[(32 + 4) / 4], "{backend}: the constants in the heap view");
        assert_eq!(out[0][5], own[1], "{backend}: the constants of the slot the word names");
        ran += 1;
    }
    if ran == 0 {
        eprintln!("no D3D12 device; the dispatch is skipped");
    }
}
