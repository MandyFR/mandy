//! Title memory accesses of two to four dwords that may run past the end of a 64 KiB page
//! ([`lower::Lower::memory_group`]): a hand-written compute program that loads four dwords from an
//! address the title gives in root constants, as vector and as scalar loads, and stores four back.
//! With the switch on, each grouped access gets a page-fit branch and a second page lookup for
//! the crossing path, so its translation grows; a one-dword access does not change.

use super::lower;

/// s[0:1] the address (root constants), v[4:5] a copy of it.
const GROUPED: &[u32] = &[
    0x7E08_0200, // v_mov_b32 v4, s0
    0x7E0A_0201, // v_mov_b32 v5, s1
    0xDC38_8000,
    0x007D_0004, // global_load_dwordx4 v[0:3], v[4:5], off
    0xF408_0200,
    0xFA00_0000, // s_load_dwordx4 s[8:11], s[0:1], 0x0
    0x7E00_0208, // v_mov_b32 v0, s8
    0xDC78_8000,
    0x007D_0004, // global_store_dwordx4 v[4:5], v[0:3], off
    0xBF81_0000, // s_endpgm
];

/// The same with single dwords: no group, nothing to split.
const SINGLE: &[u32] = &[
    0x7E08_0200, // v_mov_b32 v4, s0
    0x7E0A_0201, // v_mov_b32 v5, s1
    0xDC30_8000,
    0x007D_0004, // global_load_dword v0, v[4:5], off
    0xDC70_8000,
    0x007D_0004, // global_store_dword v[4:5], v0, off
    0xBF81_0000, // s_endpgm
];

fn lowered(code: &[u32], cross: bool) -> lower::Lowered {
    let native = super::NativeProgram {
        stage: super::HwStage::Cs,
        wave64: false,
        vgprs: 8,
        layout: vec![crate::RootParam {
            root: crate::RootType::Constants,
            table_offset_dwords: 0,
            sgprs: 4,
            base_register: 0,
            user_data: 0,
            slot: 0,
        }],
        used: Vec::new(),
        io: crate::native::StageIo::Cs(crate::native::ComputeIo { rsrc2: 4 << 1, threads: [4, 1, 1] }),
        code: code.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let p = crate::ir::build(&native.code, native.wave64, native.vgprs).unwrap();
    let st = crate::structure::structure(&p).unwrap();
    let res = crate::resource::track(&p, &native.layout, native.stage, Some(&st)).unwrap();
    let io = crate::io::raise(&p, &native).unwrap();
    let was = lower::TEST_PAGE_CROSS.replace(Some(cross));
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
        mesh_compute: false,
    });
    lower::TEST_PAGE_CROSS.set(was);
    l.unwrap()
}

#[cfg(windows)]
fn validate(l: &lower::Lowered) {
    if let Ok(mut v) = super::validator::Validator::load(super::validator::Validator::default_path().as_deref()) {
        let mut dxil = l.dxil.clone();
        v.validate(&mut dxil).unwrap();
    }
}

#[cfg(not(windows))]
fn validate(_: &lower::Lowered) {}

#[test]
fn grouped_accesses_reach_title_memory_through_the_directory() {
    let l = lowered(GROUPED, true);
    assert!(l.root_srvs.contains(&super::SLOT_MEMORY), "title memory by address");
    validate(&l);
}

#[test]
fn a_group_that_may_cross_a_page_gets_a_second_lookup() {
    let (on, off) = (lowered(GROUPED, true), lowered(GROUPED, false));
    validate(&off);
    validate(&on);
    assert!(
        on.dxil.len() > off.dxil.len(),
        "the crossing paths ({} bytes) beside the single-page form ({} bytes)",
        on.dxil.len(),
        off.dxil.len()
    );
}

#[test]
fn a_single_dword_is_not_split() {
    let (on, off) = (lowered(SINGLE, true), lowered(SINGLE, false));
    validate(&on);
    assert_eq!(on.dxil, off.dxil, "one dword never crosses a page");
}
