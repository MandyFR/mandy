//! What is made otherwise for one maker's cards ([`super::set_intel`], [`super::set_radeon`]), and that nobody else's programs change by it.
//!
//! The program here kills one pixel of each quad in whole-quad mode, as the title's see-through surfaces do, and adds a number up over the quad.
use super::container::SigElement;
use super::{Kills, Radeon, TEST_BARYCENTRICS, TEST_INTEL, TEST_RADEON, TEST_NO_WEIGHTS, TEST_SPARING, by_hash, container, kills, lower, shader, translate_built, without_barycentrics};
use crate::native::{NativeProgram, PsInput, StageIo, Usage};
use crate::{HwStage, io, ir, resource, structure};

const V: u32 = 256;
const EXEC: u32 = 126;
/// No program's of the title.
const ANY: u64 = 1;

const fn sop1(op: u32, sdst: u32, ssrc: u32) -> u32 {
    0xBE80_0000 | sdst << 16 | op << 8 | ssrc
}

const fn sop2(op: u32, sdst: u32, s0: u32, s1: u32) -> u32 {
    0x8000_0000 | op << 23 | sdst << 16 | s1 << 8 | s0
}

const fn vop1(op: u32, vdst: u32, src0: u32) -> u32 {
    0x7E00_0000 | vdst << 17 | op << 9 | src0
}

const fn vop2(op: u32, vdst: u32, vsrc1: u32, src0: u32) -> u32 {
    op << 25 | vdst << 17 | vsrc1 << 9 | src0
}

/// `v_mov_b32_dpp vdst, vsrc quad_perm:<pick> bound_ctrl:1 fi:1`.
const fn quad(vdst: u32, vsrc: u32, pick: u32) -> [u32; 2] {
    [vop1(0x01, vdst, 0xFA), 0xFF00_0000 | 0b11 << 18 | pick << 8 | vsrc]
}

/// A pixel program that has its pixel's x as a number in `v7`, kills the pixels whose x and y are both odd, and has `behind` run by those that go
/// on and `before` by all. The target gets `v7`.
fn killing(before: &[u32], behind: &[u32]) -> NativeProgram {
    let end = [sop2(0x0E, EXEC, EXEC, 4), 0xF800_180F, 0x0707_0707, 0xBF81_0000]; // s_and_b32 exec_lo, exec_lo, s4; exp mrt0 done vm; s_endpgm
    let mut words = vec![
        sop1(0x03, 4, EXEC),    // s_mov_b32 s4, exec_lo
        sop1(0x09, EXEC, EXEC), // s_wqm_b32 exec_lo, exec_lo
        vop1(0x07, 4, V + 2),   // v_cvt_u32_f32 v4, v2 (the pixel's x)
        vop1(0x07, 5, V + 3),   // v_cvt_u32_f32 v5, v3 (its y)
        vop1(0x06, 7, V + 4),   // v_cvt_f32_u32 v7, v4
    ];
    words.extend(before);
    words.extend([
        vop2(0x1B, 6, 4, V + 5),                  // v_and_b32 v6, v5, v4
        vop2(0x1B, 6, 6, 0x81),                   // v_and_b32 v6, 1, v6
        sop1(0x03, 0, EXEC),                      // s_mov_b32 s0, exec_lo
        0x7C00_0000 | 0xD2 << 17 | 6 << 9 | 0x81, // v_cmpx_eq_u32 1, v6
        sop2(0x14, 4, 4, EXEC),                   // s_andn2_b32 s4, s4, exec_lo
        0xBF84_0000 | (2 + behind.len() + end.len()) as u32, // s_cbranch_scc0 dead
        sop1(0x09, 1, 4),                         // s_wqm_b32 s1, s4
        sop2(0x0E, EXEC, 0, 1),                   // s_and_b32 exec_lo, s0, s1
    ]);
    words.extend(behind);
    words.extend(end);
    words.extend([sop1(0x03, EXEC, 4), 0xF800_1890, 0, 0xBF81_0000]); // dead: s_mov_b32 exec_lo, s4; exp null done vm; s_endpgm
    NativeProgram {
        stage: HwStage::Ps,
        wave64: false,
        vgprs: 12,
        layout: Vec::new(),
        used: Vec::new(),
        // (i and j in v0 and v1, the pixel's place in v2 and v3.)
        io: StageIo::Ps { inputs: Vec::new(), input_addr: 0x302, db_shader_control: 0, cb_shader_mask: 0xF, patches: Vec::new() },
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    }
}

/// `v7` added up over the quad.
fn quad_sum() -> Vec<u32> {
    let mut words = quad(8, 7, 0xB1).to_vec();
    words.push(vop2(0x03, 8, 8, V + 7)); // v_add_f32 v8, v7, v8
    words.extend(quad(9, 8, 0x4E));
    words.push(vop2(0x03, 7, 9, V + 8)); // v_add_f32 v7, v8, v9
    words
}

fn built(native: &NativeProgram) -> ir::Program {
    ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build")
}

/// One of Intel's, one of AMD's, or neither.
fn on<R>(intel: bool, radeon: Option<Radeon>, f: impl FnOnce() -> R) -> R {
    (TEST_INTEL.set(Some(intel)), TEST_RADEON.set(radeon));
    let out = f();
    (TEST_INTEL.set(None), TEST_RADEON.set(None));
    out
}

/// The program as [`super::translate_built`] makes it on the card [`on`] says: its code, and what it was made of. Microsoft's compiler looks at it
/// where there is one.
fn made(native: &NativeProgram, hash: u64) -> (Vec<u8>, Vec<String>) {
    let p = built(native);
    let row = |name: &str, kind, interp| SigElement { name: name.into(), index: 0, kind, comp: 9, interp, row: Some(0), col: 0, cols: 4, usage: 0, half: false };
    let one = || {
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, native).expect("io::raise");
        let (inputs, outputs) = (vec![row("SV_Position", 3, 4)], vec![row("SV_Target", 16, 0)]);
        lower::lower(&lower::Parts { native, p: &p, st: &st, io: &io, res: &res, inputs, outputs, prims: Vec::new(), mesh_stride: 0 }).expect("lower")
    };
    let (lowered, ops) = shader::recording(|| match kills(hash, &p) {
        Kills::AskTheirQuad => one(),
        Kills::Leave => structure::without_live_quads(one),
        Kills::GoOn => lower::with_kills_going_on(one),
        Kills::GoOnAskedOnce => lower::with_kills_going_on(|| lower::with_helper_at_entry(one)),
    });
    if let Ok(mut v) = super::validator::Validator::load(super::validator::Validator::default_path().as_deref()) {
        v.validate(&mut lowered.dxil.clone()).expect("DXIL validation failed");
    }
    (lowered.dxil, ops)
}

fn count(ops: &[String], what: &str) -> usize {
    ops.iter().filter(|o| o.contains(what)).count()
}

/// The pack asks this and nothing else for the form that keeps rays without a place, a way or sound ends from the card.
#[test]
fn an_intel_card_is_given_sound_rays_alone() {
    if std::env::var_os("LEONIDA_NATIVE_SHADER_RAY_SOUND").is_none() {
        assert!(on(true, None, super::ray_sound) && !on(false, None, super::ray_sound));
    }
}

/// No lane asks its quad on an Intel card. Where the quad is read behind the kill none leaves before that; else the killed ones leave.
#[test]
fn killed_lanes_do_not_ask_their_quad_on_an_intel_card() {
    let (behind, before) = (killing(&[], &quad_sum()), killing(&quad_sum(), &[]));
    assert!(lower::reads_quad_behind_a_kill(&built(&behind)) && !lower::reads_quad_behind_a_kill(&built(&before)));
    let does = |intel, radeon| [&behind, &before].map(|native| on(intel, radeon, || kills(ANY, &built(native))));
    assert_eq!(does(true, None), [Kills::GoOn, Kills::Leave]);
    // As before: everybody else's.
    assert_eq!(does(false, None), [Kills::AskTheirQuad; 2]);
    assert_eq!([does(false, Some(Radeon::Rdna2)), does(false, Some(Radeon::Later))], [[Kills::Leave; 2], [Kills::GoOn; 2]]);

    for native in [&behind, &before] {
        let (code, ops) = on(true, None, || made(native, ANY));
        assert_eq!((count(&ops, "isHelperLane"), count(&ops, "quadReadLaneAt")), (0, 0), "{ops:#?}");
        let (usual, asks) = on(false, None, || made(native, ANY));
        assert!(count(&asks, "isHelperLane") > 0 && usual != code, "{asks:#?}");
    }
    let (_, ops) = on(true, None, || made(&behind, ANY));
    let (last, discard) = (ops.iter().rposition(|o| o.contains("quad")), ops.iter().position(|o| o.contains("discard")));
    assert!(last.is_some() && last < discard, "{ops:#?}");
}

/// Bytes from several distances are taken one by one on an Intel card, and give the console's word; what moves by one distance, or repeats a sign,
/// is made as for every other card.
#[cfg(windows)]
#[test]
fn bytes_put_together_apart_give_the_same_word() {
    use super::buffer_tests::gpu::{build_valu_cs, run_cases};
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
        let build = |intel| on(intel, None, || shader::recording(|| build_valu_cs(&body)));
        let ((shader, ops), (plain, plain_ops)) = (build(true), build(false));
        assert_eq!((count(&ops, "tertiary.i32"), count(&plain_ops, "tertiary.i32")), (apart, 0), "{sel:#010x}");
        assert_eq!(apart == 0, shader.dxil == plain.dxil, "{sel:#010x}: another program, or the same");
        run_cases(&shader, &cases, |backend, case, got| {
            assert_eq!(got, model(case[0], case[1], sel), "{backend}: {sel:#010x} of {case:x?}");
        });
    }
}

/// A fence before each access to the group's memory where a console wave is one of the host's, on an Intel card alone; where the halves of a wave
/// meet around their accesses, the meetings alone.
#[cfg(windows)]
#[test]
fn a_wave_of_an_intel_card_fences_each_access_to_its_groups_memory() {
    use super::buffer_tests::gpu::barriers_at_accesses;
    let barriers = |threads| [true, false].map(|intel| on(intel, None, || barriers_at_accesses(threads)));
    assert_eq!([barriers(32), barriers(8)], [[3, 0]; 2]);
    let [intel, usual] = barriers(64);
    assert!(intel == usual && usual > 0, "{intel}, {usual}: two host waves, which meet");
}

/// On an RX 7000 the six programs named ask once whether a lane is a helper, before anything a lane may not come to; every other program, and every
/// other card, as before.
#[test]
fn an_rx_7000_asks_once_whether_a_lane_is_a_helper() {
    // v_readfirstlane_b32 s6, v4 and s7, v5; v_add_f32 v7, s6, v7 and v7, s7, v7
    let native = killing(&[], &[vop1(0x02, 6, V + 4), vop1(0x02, 7, V + 5), vop2(0x03, 7, 7, 6), vop2(0x03, 7, 7, 7)]);
    let (p, listed) = (built(&native), super::HELPERS);
    let on_card = |card, hash| on(false, Some(card), || kills(hash, &p));
    assert!(listed.iter().all(|&hash| on_card(Radeon::Rdna3, hash) == Kills::GoOnAskedOnce && on_card(Radeon::Later, hash) == Kills::GoOn));
    assert_eq!([on_card(Radeon::Rdna3, ANY), on_card(Radeon::Rdna3, super::TEXTURED_EIGHT), on_card(Radeon::Rdna2, listed[0])], [Kills::GoOn, Kills::Leave, Kills::Leave]);
    // One whose kills are of another kind asks where it did.
    let plain = built(&NativeProgram { code: [0xF800_180F, 0x0707_0707, 0xBF81_0000_u32].iter().flat_map(|w| w.to_le_bytes()).collect(), ..native.clone() });
    assert_eq!(on(false, Some(Radeon::Rdna3), || kills(listed[0], &plain)), Kills::GoOn);

    let ops = |card, hash| on(false, Some(card), || made(&native, hash));
    let ((_, once), (later, usual), (other, _)) = (ops(Radeon::Rdna3, listed[0]), ops(Radeon::Later, listed[0]), ops(Radeon::Rdna3, ANY));
    assert_eq!((count(&once, "isHelperLane"), count(&usual, "isHelperLane")), (1, 2), "{once:#?}");
    assert!(later == other, "an RX 7000 has the later cards' form of every other program");
}

/// A program that asks in each round of a loop does so once on an RX 7000, whichever it is; one that would ask behind an export is left.
#[test]
fn an_rx_7000_asks_once_in_any_program_that_asks_in_rounds() {
    let rounds = [
        sop1(0x03, 2, EXEC),                   // s_mov_b32 s2, exec_lo
        vop1(0x02, 6, V + 4),                  // round: v_readfirstlane_b32 s6, v4
        0x7C00_0000 | 0xD2 << 17 | 4 << 9 | 6, // v_cmpx_eq_u32 s6, v4
        sop2(0x14, 2, 2, EXEC),                // s_andn2_b32 s2, s2, exec_lo
        sop1(0x03, EXEC, 2),                   // s_mov_b32 exec_lo, s2
        0xBF85_FFFB,                           // s_cbranch_scc1 round
        sop1(0x03, EXEC, 1),                   // s_mov_b32 exec_lo, s1
    ];
    let native = killing(&[], &rounds);
    let p = built(&native);
    let on_card = |card, hash| on(false, Some(card), || kills(hash, &p));
    assert_eq!([on_card(Radeon::Rdna3, ANY), on_card(Radeon::Later, ANY), on_card(Radeon::Rdna2, ANY)], [Kills::GoOnAskedOnce, Kills::GoOn, Kills::Leave]);
    assert_eq!(on_card(Radeon::Rdna3, super::TEXTURED_EIGHT), Kills::Leave);
    let mut exported = vec![0xF800_100F, 0x0707_0707];
    exported.extend(rounds);
    let behind = built(&killing(&[], &exported));
    assert_eq!(on(false, Some(Radeon::Rdna3), || kills(ANY, &behind)), Kills::GoOn);
}

/// The programs of NVIDIA's cards, and of every other nobody here has care for, are byte for byte what they were before there was any for Intel's
/// and the RX 7000: their players have nothing to make again. (All 38,120 of a pack were compared, too: pack/README.md.)
#[cfg(windows)]
#[test]
fn everybody_elses_programs_are_what_they_were() {
    use super::buffer_tests::gpu::{barriers_at_accesses, build_valu_cs};
    let digest = |code: &[u8]| blake3::hash(code).to_hex()[..16].to_owned();
    let swap = || build_valu_cs(&[0xd744_0000, 0xff << 18 | 258 << 9 | 257, 0x0001_0203]).dxil;
    let all = on(false, None, || {
        let killed = [killing(&[], &quad_sum()), killing(&quad_sum(), &[])].map(|native| digest(&made(&native, super::HELPERS[0]).0));
        (killed, digest(&swap()), [32, 64].map(barriers_at_accesses))
    });
    assert_eq!(all, (["57be18e9c9099862", "b52a1ece12be6deb"].map(str::to_owned), "fc6c1b948e5c8e97".to_owned(), [0, 3]));
}

/// A program of `by_hash::GROUP_FENCES` has that fence on every card, and no other program there.
#[cfg(windows)]
#[test]
fn a_listed_program_fences_each_access_to_its_groups_memory_on_every_card() {
    use super::buffer_tests::gpu::barriers_at_accesses;
    use super::by_hash::{GROUP_FENCES, Lowering, enter_lowering, fences_its_group, lowering_of};
    let barriers = |group_fence, threads| {
        let _details = enter_lowering(Lowering { group_fence, ..Lowering::default() });
        on(false, None, || barriers_at_accesses(threads))
    };
    assert_eq!([barriers(true, 32), barriers(true, 8), barriers(false, 32), barriers(false, 8)], [3, 3, 0, 0], "one host wave");
    assert_eq!(barriers(true, 64), barriers(false, 64), "two host waves, which meet");
    assert!(!fences_its_group(ANY) && !lowering_of(ANY).group_fence);
    assert!(GROUP_FENCES.iter().all(|&h| lowering_of(h).group_fence));
}

/// One kind of Radeon alone has that program of the fog translated: no other, and no card of another maker.
#[test]
fn the_later_radeons_alone_have_the_fog_translated() {
    for (card, translated) in [(None, false), (Some(Radeon::Rdna2), false), (Some(Radeon::Rdna3), false), (Some(Radeon::Later), true)] {
        TEST_RADEON.set(card);
        let is = super::fog_translated();
        TEST_RADEON.set(None);
        assert_eq!(is, translated, "{card:?}");
    }
}

/// Our march through the fog in bursts is for NVIDIA's cards alone.
#[test]
fn no_radeon_and_no_intel_card_has_the_fog_in_bursts() {
    for card in [Some(Radeon::Rdna2), Some(Radeon::Rdna3), Some(Radeon::Later)] {
        assert!(!on(false, card, super::fog_bursts), "{card:?}");
    }
    assert!(!on(true, None, super::fog_bursts), "an Intel card");
    assert!(crate::SWITCHES.contains(&"LEONIDA_NATIVE_SHADER_FOG_BURSTS"));
}

/// And it alone has that translation with exact floats.
#[test]
fn the_later_radeons_alone_have_the_fog_exact() {
    for (card, exact) in [(None, false), (Some(Radeon::Rdna2), false), (Some(Radeon::Rdna3), false), (Some(Radeon::Later), true)] {
        assert_eq!(on(false, card, super::fog_exact), exact, "{card:?}");
    }
    assert!(!on(true, None, super::fog_exact), "an Intel card");
}

/// Loops that leave by their own end, and the light probes' cells in a loop, are for a card that is said to want them: nobody else's programs change.
#[test]
fn only_a_card_that_is_to_do_with_less_scratch_gets_what_spares_it() {
    use super::{TEST_LESS_SCRATCH, by_hash, loops_leave, probe_loop};
    assert!(!loops_leave() && !probe_loop());
    TEST_LESS_SCRATCH.set(true);
    let there = (loops_leave(), probe_loop());
    TEST_LESS_SCRATCH.set(false);
    assert_eq!(there, (true, true));
    // The probes' program is in no table that holds for every card.
    assert!(by_hash::PROBES.len() == 2 && by_hash::PROBES.iter().all(|p| !by_hash::CODE.iter().any(|c| (c.len, c.fnv) == (p.len, p.fnv))));
    for name in ["LEONIDA_NATIVE_SHADER_LOOPS_LEAVE", "LEONIDA_NATIVE_SHADER_PROBE_LOOP"] {
        assert!(crate::SWITCHES.contains(&name), "{name}");
    }
}

/// Every card that does not get all of the clean-up gets parts of it, none in a program that is to be as it was; a switch puts one on or takes one off.
#[test]
fn the_cards_without_the_whole_clean_up_get_parts_of_it() {
    use super::{TEST_LEAN_PARTS, lean_part, lean_parts, switched_parts};
    assert_eq!(on(false, None, lean_parts), 0);
    TEST_LEAN_PARTS.set(Some(lean_part::USUAL));
    for (intel, card) in [(false, Some(Radeon::Rdna2)), (false, Some(Radeon::Rdna3)), (false, Some(Radeon::Later)), (true, None), (false, None)] {
        assert_eq!(on(intel, card, lean_parts), lean_part::USUAL, "{intel} {card:?}");
        assert_eq!(on(intel, card, || super::without_lean(lean_parts)), 0, "{intel} {card:?}");
        assert!(!on(intel, card, super::lean) && !on(intel, card, super::class_cone), "{intel} {card:?}");
        for held in super::OPT_MORE_HELD {
            assert_eq!(on(intel, card, || { let _held = super::by_hash::enter_hash(held); lean_parts() }), 0, "{intel} {card:?} {held:016x}");
        }
    }
    // One of Intel's or of no known maker has none until a switch asks for one.
    TEST_LEAN_PARTS.set(Some(lean_part::ASKED));
    for intel in [true, false] {
        assert_eq!(on(intel, None, lean_parts), 0, "{intel}");
    }
    TEST_LEAN_PARTS.set(None);
    // A legacy product keeps its rule: nothing says that what a program reads from memory is finite. And two tests stay two.
    assert_eq!(lean_part::USUAL & (lean_part::PRODUCTS | lean_part::REPEATED_TESTS), 0);
    for (part, name) in super::LEAN_SWITCHES {
        assert!(crate::SWITCHES.contains(&name), "{name}");
        let with = |value: &'static str| move |asked: &str| (asked == name).then(|| value.to_owned());
        assert_eq!([switched_parts(u32::MAX, with("0")), switched_parts(0, with("1")), switched_parts(part, |_| None)], [!part, part, part], "{name}");
    }
}

/// VINTRP `op vdst, vsrc, attr0.<chan>` (op 0: `v_interp_p1_f32`, op 1: `v_interp_p2_f32`, op 2: `v_interp_mov_f32`).
const fn vintrp(op: u32, vdst: u32, chan: u32, vsrc: u32) -> u32 {
    0xC800_0000 | vdst << 18 | op << 16 | chan << 8 | vsrc
}

const SCC0: u32 = 0xBF84_0000;
const OUT: [u32; 3] = [0xF800_180F, 0x0707_0707, 0xBF81_0000]; // exp mrt0 v7 done vm; s_endpgm

/// Parameter 0's x in `v7`, by the weights in `v0` and `v1`.
const READ: [u32; 2] = [vintrp(0, 7, 0, 0), vintrp(1, 7, 0, 1)];

/// Where the pixel's x is 0 (`s5`), `there` is run, else `else_there`.
fn either(there: &[u32], else_there: &[u32]) -> Vec<u32> {
    let mut words = vec![0xBF06_8005, SCC0 | (there.len() + 1) as u32]; // s_cmp_eq_u32 s5, 0; s_cbranch_scc0
    words.extend(there);
    words.push(0xBF82_0000 | else_there.len() as u32); // s_branch
    words.extend(else_there);
    words
}

/// A pixel program of one parameter (its weights in `v0` and `v1`) that runs `words` with the pixel's x in `s5`, and writes `v7`.
fn weighing(words: &[u32]) -> NativeProgram {
    let mut code = vec![vop1(0x07, 4, V + 2), vop1(0x02, 5, V + 4), vop1(0x01, 7, 0x80)]; // v_cvt_u32_f32 v4, v2; v_readfirstlane_b32 s5, v4; v_mov_b32 v7, 0
    code.extend(words);
    code.extend(OUT);
    let parameter = PsInput { usage: Usage::Generic, row: 1, mask: 0xF, attr: 0, flat: false, fp16: false, pack2: false, row2: 0 };
    NativeProgram {
        stage: HwStage::Ps,
        wave64: false,
        vgprs: 12,
        layout: Vec::new(),
        used: Vec::new(),
        io: StageIo::Ps { inputs: vec![parameter], input_addr: 0x302, db_shader_control: 0, cb_shader_mask: 0xF, patches: Vec::new() },
        code: code.iter().flat_map(|w| w.to_le_bytes()).collect(),
    }
}

/// [`weighing`] as it is made with barycentrics (`there`) or without ([`without_barycentrics`]): its code, what it was made of and what it asks of the
/// card (barycentrics or not); or why it is not made.
fn weighed(there: bool, words: &[u32]) -> Result<(Vec<u8>, Vec<String>, bool), String> {
    let native = weighing(words);
    let make = || {
        let p = built(&native);
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        let row = |name: &str, kind, interp, row| SigElement { name: name.into(), index: 0, kind, comp: 9, interp, row: Some(row), col: 0, cols: 4, usage: 0, half: false };
        let (inputs, outputs) = (vec![row("SV_Position", 3, 4, 0), row("TEXCOORD", 0, 2, 1)], vec![row("SV_Target", 16, 0, 0)]);
        shader::recording(|| lower::lower(&lower::Parts { native: &native, p: &p, st: &st, io: &io, res: &res, inputs, outputs, prims: Vec::new(), mesh_stride: 0 }))
    };
    let (lowered, ops) = if there { make() } else { without_barycentrics(make) };
    let lowered = lowered.map_err(|e| format!("{e:?}"))?;
    if let Ok(mut v) = super::validator::Validator::load(super::validator::Validator::default_path().as_deref()) {
        v.validate(&mut lowered.dxil.clone()).expect("DXIL validation failed");
    }
    let asks = crate::dxbc::Container::parse(&lowered.dxil).expect("a container").part(crate::dxbc::FourCC::SFI0).is_some_and(|p| p.data[2] & 2 != 0);
    Ok((lowered.dxil, ops, asks))
}

/// `v0` and `v1` written over where the pixel's x is 0, and read as weights everywhere else: the title's way to use its registers twice.
fn written_over() -> Vec<u32> {
    let mut words = either(&[vop1(0x01, 0, V + 2), vop1(0x01, 1, V + 3)], &[]);
    words.extend(either(&[vop2(0x03, 7, 1, V)], &READ)); // v_add_f32 v7, v0, v1
    words
}

/// A program that uses its weights' registers again reads by the card's own weights: without barycentrics the rasterizer interpolates, with them the
/// corners are weighed as before.
#[test]
fn a_card_without_barycentrics_has_its_parameters_interpolated() {
    let (_, ops, asks) = weighed(true, &written_over()).expect("made");
    assert!(asks && count(&ops, "attributeAtVertex") > 0, "{ops:?}");
    let (_, ops, asks) = weighed(false, &written_over()).expect("made");
    assert!(!asks && count(&ops, "attributeAtVertex") == 0, "{ops:?}");
    // The parameter is loaded as a plain read has it, beside the position's x and y.
    let plain = count(&weighed(false, &READ).expect("made").1, "loadInput") - 1;
    assert_eq!(count(&ops, "loadInput"), 2 + plain, "{ops:?}");
}

/// What is left of a weight in `v0` where nobody wrote it, added to the pixel's place.
fn left_over() -> Vec<u32> {
    either(&[vop1(0x01, 0, V + 2)], &[]).into_iter().chain([vop2(0x03, 7, 0, V + 2)]).collect() // v_add_f32 v7, v2, v0
}

/// Such a weight is zero there, and nothing is asked of the card for it.
#[test]
fn a_leftover_weight_is_zero_on_a_card_without_barycentrics() {
    let words = left_over();
    assert!(weighed(true, &words).expect("made").2);
    let (_, ops, asks) = weighed(false, &words).expect("made");
    assert!(!asks && count(&ops, "loadInput") == 1, "only the pixel's place: {ops:?}");
}

/// A weight that is reckoned is none the rasterizer knows, a negated one among them, and two that meet are not one: such a program is not made for that
/// card, and says why.
#[test]
fn a_reckoned_weight_makes_no_program_for_a_card_without_barycentrics() {
    let reckoned: Vec<u32> = [vop2(0x03, 0, 0, V + 2)].into_iter().chain(READ).collect(); // v_add_f32 v0, v2, v0
    let other_way_round: Vec<u32> = either(&[vop1(0x01, 0, V + 1)], &[]).into_iter().chain(READ).collect(); // v_mov_b32 v0, v1
    let negated: Vec<u32> = [0xD581_0000, 1 << 29 | V].into_iter().chain(READ).collect(); // v_mov_b32_e64 v0, -v0
    for words in [reckoned, other_way_round, negated] {
        assert!(weighed(true, &words).expect("made").2);
        let why = weighed(false, &words).expect_err("not made");
        assert!(why.contains("barycentrics"), "{why}");
    }
}

/// Weights put aside in other registers and taken back on one path are the card's own still, and so is one that a write leaves in the lanes it does not
/// run in.
#[test]
fn moved_and_kept_weights_are_the_cards_own() {
    let aside = [vop1(0x01, 9, V), vop1(0x01, 10, V + 1)]; // v_mov_b32 v9, v0; v_mov_b32 v10, v1
    let back = either(&[vop1(0x01, 0, V + 9), vop1(0x01, 1, V + 10)], &[]); // v_mov_b32 v0, v9; v_mov_b32 v1, v10
    let moved: Vec<u32> = aside.into_iter().chain(back).chain(READ).collect();
    // s_mov_b32 s6, exec_lo; v_cmpx_eq_u32 1, v4; v_mov_b32 v0, v2; v_mov_b32 v1, v0; s_mov_b32 exec_lo, s6
    let kept = [sop1(0x03, 6, EXEC), 0x7C00_0000 | 0xD2 << 17 | 4 << 9 | 0x81, vop1(0x01, 0, V + 2), vop1(0x01, 1, V), sop1(0x03, EXEC, 6)];
    let kept: Vec<u32> = kept.into_iter().chain(READ).collect();
    for words in [moved, kept] {
        let (_, ops, asks) = weighed(false, &words).expect("made");
        assert!(!asks && count(&ops, "attributeAtVertex") == 0, "{ops:?}");
    }
}

/// A join that is reached behind a move, where the lanes of that move alone count, and once more without one is looked at for each: what a write left there
/// in the other lanes may be another weight.
#[test]
fn a_join_that_is_reached_two_ways_is_looked_at_for_both() {
    // v_mov_b32 v9, v1; v_mov_b32 v10, v0; s_mov_b32 s6, exec_lo; v_cmpx_eq_u32 1, v4; v_mov_b32 v9, v0
    let mut both = vec![vop1(0x01, 9, V + 1), vop1(0x01, 10, V), sop1(0x03, 6, EXEC), 0x7C00_0000 | 0xD2 << 17 | 4 << 9 | 0x81, vop1(0x01, 9, V)];
    both.extend(either(&[vop1(0x01, 9, V)], &[])); // v_mov_b32 v9, v0: a join of two that are v0 in these lanes, and v1 in the others
    both.extend([vop1(0x01, 10, V + 9), sop1(0x03, EXEC, 6)]); // v_mov_b32 v10, v9; s_mov_b32 exec_lo, s6
    for [there, else_there] in [[9, 10], [10, 9]] {
        let words: Vec<u32> = both.iter().copied().chain(either(&[vop1(0x01, 0, V + there)], &[vop1(0x01, 0, V + else_there)])).chain(READ).collect();
        assert!(weighed(true, &words).expect("made").2);
        let why = weighed(false, &words).expect_err("v1 may come to where v0 is read");
        assert!(why.contains("barycentrics"), "{why}");
    }
    // (What went by way of the move alone is v0 in every lane.)
    let words: Vec<u32> = both.iter().copied().chain([vop1(0x01, 0, V + 10)]).chain(READ).collect();
    assert!(!weighed(false, &words).expect("made").2);
}

/// Cards with barycentrics get what they always got, and a plain read is the same program on both.
#[test]
fn a_plain_read_is_one_program_for_cards_with_and_without_barycentrics() {
    let (with, _, asks) = weighed(true, &READ).expect("made");
    assert!(!asks);
    assert_eq!(with, weighed(false, &READ).expect("made").0);
}

/// [`weighing`] through all of [`super::translate`] behind the container, for a card with barycentrics or one without: its code. `listed`: whether it
/// counts as one of the programs of [`by_hash::NO_WEIGHTS`].
fn translated(there: bool, listed: bool, words: &[u32]) -> Result<Vec<u8>, String> {
    let native = weighing(words);
    let row = |name: &str, kind, interp, row| SigElement { name: name.into(), index: 0, kind, comp: 9, interp, row: Some(row), col: 0, cols: 4, usage: 0, half: false };
    let inputs = container::signature(&[row("SV_Position", 3, 4, 0), row("TEXCOORD", 0, 2, 1)], true);
    let outputs = container::signature(&[row("SV_Target", 16, 0, 0)], false);
    let raw = container::build(&[(b"ISG1", &inputs), (b"OSG1", &outputs)]);
    let c = crate::dxbc::Container::parse(&raw).expect("a container");
    TEST_BARYCENTRICS.set(Some(there));
    TEST_NO_WEIGHTS.set(listed.then(|| by_hash::hash(&c)));
    TEST_SPARING.set(true);
    let made = translate_built(&c, &native, &built(&native));
    (TEST_BARYCENTRICS.set(None), TEST_NO_WEIGHTS.set(None), TEST_SPARING.set(false));
    made.map(|shader| shader.dxil).map_err(|e| format!("{e:?}"))
}

/// The whole way: what asks for none is one program for every card. What does is made once more for a card without them if it is known to do without, by
/// its own name in the list, whether it weighs by hand or keeps a leftover; and else not made.
#[test]
fn a_program_is_made_without_barycentrics_only_where_it_asks_for_them_and_the_card_has_none() {
    let asks = |dxil: &[u8]| super::asks_for_barycentrics(dxil);
    let with = |words: &[u32]| translated(true, false, words).expect("made");
    assert_eq!(translated(false, false, &READ).expect("made"), with(&READ));
    // A weight that a register keeps and nobody reads is not asked for in the end: the program stays what it is.
    let kept: Vec<u32> = either(&[vop1(0x01, 9, V)], &[]).into_iter().chain(READ).collect(); // v_mov_b32 v9, v0
    assert!(!asks(&with(&kept)));
    for words in [READ.to_vec(), kept] {
        for listed in [false, true] {
            assert_eq!(translated(false, listed, &words).expect("made"), with(&words));
        }
    }
    for words in [written_over(), left_over()] {
        assert!(asks(&with(&words)));
        let why = translated(false, false, &words).expect_err("not listed");
        assert!(why.contains("not known to do without"), "{why}");
        assert!(!asks(&translated(false, true, &words).expect("listed")));
        assert_eq!(translated(true, true, &words).expect("made"), with(&words), "the list is for cards without them alone");
    }
    // Three of the title's may show a leftover, and nobody has compared the picture.
    let open = [0x1a61_01f0_2414_8411, 0x1e94_7a3e_61b4_69b7, 0x84da_f764_998e_c15e];
    assert!(by_hash::NO_WEIGHTS.len() == 337 && !open.iter().any(|h| by_hash::NO_WEIGHTS.contains(h)));
}
