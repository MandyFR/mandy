//! A pixel program that reads its quad behind a kill ([`super::kills_go_on`]): one pixel of each quad is killed, then
//! every lane makes a number of its own place and the quad's four are added up, as the title's see-through surfaces add
//! up the corners of the light grid each lane took by its number. On the console the killed lanes go on with their
//! quad, so the sum is that of four.

use super::amd::{NO_LIVE_QUADS, TEST_HOST_AMD, TEST_HOST_INTEL};
use super::container::SigElement;
use super::hpairs_tests::{S_ENDPGM, exp, float_ps, shader, vop1, vop2};
use super::{HostShader, kills_go_on, lower, shader};
use crate::native::{NativeProgram, StageIo};
use crate::{ir, structure};

const V: u32 = 256;
const EXEC: u32 = 126;

const fn sop1(op: u32, sdst: u32, ssrc: u32) -> u32 {
    0xBE80_0000 | sdst << 16 | op << 8 | ssrc
}

const fn sop2(op: u32, sdst: u32, s0: u32, s1: u32) -> u32 {
    0x8000_0000 | op << 23 | sdst << 16 | s1 << 8 | s0
}

/// `v_mov_b32_dpp vdst, vsrc quad_perm:<pick> bound_ctrl:1 fi:1`.
const fn quad(vdst: u32, vsrc: u32, pick: u32) -> [u32; 2] {
    [vop1(0x01, vdst, 0xFA), 0xFF00_0000 | 0b11 << 18 | pick << 8 | vsrc]
}

/// The number in `v7` added up over the quad into `v9`, by way of `v8`.
fn quad_sum(words: &mut Vec<u32>) {
    words.extend(quad(8, 7, 0xB1)); // quad_perm:[1,0,3,2]
    words.push(vop2(0x03, 8, 8, V + 7)); // v_add_f32 v8, v7, v8
    words.extend(quad(9, 8, 0x4E)); // quad_perm:[2,3,0,1]
    words.push(vop2(0x03, 9, 9, V + 8)); // v_add_f32 v9, v8, v9
}

/// The kill of the pixels whose x and y are both odd, in whole-quad mode, the live mask in `s4`.
fn kill(words: &mut Vec<u32>, to_dead: u32) {
    words.extend([
        vop2(0x1B, 6, 4, V + 5),       // v_and_b32 v6, v5, v4
        vop2(0x1B, 6, 6, 0x81),        // v_and_b32 v6, 1, v6
        sop1(0x03, 0, EXEC),           // s_mov_b32 s0, exec_lo
        0x7C00_0000 | 0xD2 << 17 | 6 << 9 | 0x81, // v_cmpx_eq_u32 1, v6
        sop2(0x14, 4, 4, EXEC),        // s_andn2_b32 s4, s4, exec_lo
        0xBF84_0000 | to_dead,         // s_cbranch_scc0 dead
        sop1(0x09, 1, 4),              // s_wqm_b32 s1, s4
        sop2(0x0E, EXEC, 0, 1),        // s_and_b32 exec_lo, s0, s1
    ]);
}

/// The rounds of [`number`], too many for a compiler to run for the killed lanes too, whose registers then hold it.
const ROUNDS: u32 = 40;

/// The number a lane at column `x` makes: 40 rounds of a shift, an addition and an exclusive or, the low byte.
fn number(x: u32) -> u32 {
    (0..ROUNDS).fold(x, |v, _| v << 1 ^ v.wrapping_add(x)) & 0xFF
}

/// The program: the sum behind the kill, or before it. The target holds the sum, then the lane's own number.
fn program(behind: bool) -> (NativeProgram, Vec<SigElement>, Vec<SigElement>) {
    let mut words = vec![
        sop1(0x03, 4, EXEC),    // s_mov_b32 s4, exec_lo
        sop1(0x09, EXEC, EXEC), // s_wqm_b32 exec_lo, exec_lo
        vop1(0x07, 4, V + 2),   // v_cvt_u32_f32 v4, v2 (the pixel's x)
        vop1(0x07, 5, V + 3),   // v_cvt_u32_f32 v5, v3 (its y)
    ];
    let mut sum = vec![
        vop1(0x01, 7, V + 4),                 // v_mov_b32 v7, v4
        sop1(0x03, 2, 128),                   // s_mov_b32 s2, 0
        vop2(0x1A, 8, 7, 0x81),               // round: v_lshlrev_b32 v8, 1, v7
        vop2(0x25, 9, 7, V + 4),              // v_add_nc_u32 v9, v4, v7
        vop2(0x1D, 7, 9, V + 8),              // v_xor_b32 v7, v8, v9
        sop2(0x00, 2, 2, 0x81),               // s_add_u32 s2, s2, 1
        0xBF0A_0000 | (128 + ROUNDS) << 8 | 2, // s_cmp_lt_u32 s2, 40
        0xBF85_FFFA,                          // s_cbranch_scc1 round
        vop2(0x1B, 7, 7, 0xFF),               // v_and_b32 v7, 0xff, v7
        0xFF,
        vop1(0x06, 7, V + 7),                 // v_cvt_f32_u32 v7, v7
    ];
    quad_sum(&mut sum);
    let mut end = vec![sop2(0x0E, EXEC, EXEC, 4)]; // s_and_b32 exec_lo, exec_lo, s4
    end.extend(exp(0, 0xF, true, true, [9, 7, 7, 7]));
    end.push(S_ENDPGM);
    if !behind {
        words.extend(&sum);
    }
    // (past the wqm, the and, what follows them)
    let skipped = 2 + end.len() + if behind { sum.len() } else { 0 };
    kill(&mut words, skipped as u32);
    if behind {
        words.extend(&sum);
    }
    words.extend(&end);
    words.push(sop1(0x03, EXEC, 4)); // dead: s_mov_b32 exec_lo, s4
    words.extend(exp(9, 0, true, true, [0; 4]));
    words.push(S_ENDPGM);
    let (mut native, mut inputs, outputs) = float_ps(2, 0x302, &words);
    if let StageIo::Ps { inputs: read, .. } = &mut native.io {
        read.clear();
    }
    inputs.truncate(1);
    (native, inputs, outputs)
}

fn on_host<R>(amd: bool, intel: bool, f: impl FnOnce() -> R) -> R {
    (TEST_HOST_AMD.set(Some(amd)), TEST_HOST_INTEL.set(Some(intel)));
    let r = f();
    (TEST_HOST_AMD.set(None), TEST_HOST_INTEL.set(None));
    r
}

/// `program` in the form [`super::translate_built`] picks for this host, with what it wrote.
fn translated((native, inputs, outputs): &(NativeProgram, Vec<SigElement>, Vec<SigElement>)) -> (HostShader, Vec<String>) {
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
    let run = || shader::recording(|| shader(native, inputs.clone(), outputs.clone()));
    if kills_go_on(&p) {
        lower::with_kills_going_on(run)
    } else if NO_LIVE_QUADS.on() {
        structure::without_live_quads(run)
    } else {
        run()
    }
}

#[test]
fn killed_lanes_go_on_where_an_intel_card_reads_the_quad_behind_the_kill() {
    if NO_LIVE_QUADS.asked().is_some() || super::amd::KILLS_GO_ON.asked().is_some() {
        return; // (set where the tests run)
    }
    let built = |behind| {
        let native = program(behind).0;
        ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build")
    };
    assert!(lower::reads_quad_behind_a_kill(&built(true)) && !lower::reads_quad_behind_a_kill(&built(false)));
    // An Intel card: that program alone; an AMD one: any program with a kill, as before; another: none.
    assert_eq!([true, false].map(|b| on_host(false, true, || kills_go_on(&built(b)))), [true, false]);
    assert_eq!([true, false].map(|b| on_host(true, false, || kills_go_on(&built(b)))), [true, true]);
    assert_eq!([true, false].map(|b| on_host(false, false, || kills_go_on(&built(b)))), [false, false]);
    // No lane leaves before the sum: the discard comes behind the quad's last read, and no lane asks whether it is one
    // of a quad's live ones, which Intel's compiler did not take.
    let (_, ops) = on_host(false, true, || translated(&program(true)));
    let at = |what: &str| ops.iter().position(|o| o.contains(what)).unwrap_or(usize::MAX);
    let last = ops.iter().rposition(|o| o.contains("quadOp")).expect("the sum");
    assert!(last < at("discard") && at("isHelperLane") == usize::MAX, "{ops:#?}");
}

/// The living pixels hold the sum of all four of their quad, on the card the tests run on ([`Host::new`]). With the
/// lanes leaving at the kill (`LEONIDA_KILLS_GO_ON=0`) an RTX 4070 adds nothing for the killed one, and this fails there;
/// the graphics of a Core Ultra 7 155H give this short program the right sum all the same, and the title's own a wrong one.
#[cfg(windows)]
#[test]
fn a_quads_sum_behind_a_kill_has_its_killed_lanes() {
    use super::host::{GPU_TEST_LOCK, Host};
    use super::hpairs_tests::{gpu, steep_vs};
    const SIDE: u32 = 64;
    let (vs, vs_out) = steep_vs(2, false);
    let first = shader(&vs, Vec::new(), vs_out);
    let (ps, _) = on_host(false, true, || translated(&program(true)));
    let _one = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let host = match Host::new() {
        Ok(host) => host,
        Err(e) => {
            eprintln!("no device ({e}); skipped");
            return;
        }
    };
    let pixels = gpu::draw(&host, &first, &ps, false, SIDE).expect("the draw");
    for (n, got) in pixels.iter().enumerate() {
        let (x, y) = (n as u32 % SIDE, n as u32 / SIDE);
        if x & y & 1 == 1 {
            continue;
        }
        let want = [2 * (number(x & !1) + number(x | 1)), number(x), number(x), number(x)].map(|v| v as f32);
        assert_eq!(got.map(f32::from_bits), want, "pixel {x}, {y}");
    }
}

/// A pixel's lanes taken apart by a number: each round has those with the first one's, `behind` an export or before it.
fn rounds(behind: bool) -> ir::Program {
    let mut words = vec![sop1(0x03, 4, EXEC)]; // s_mov_b32 s4, exec_lo
    let done = exp(0, 0xF, true, true, [V; 4]);
    if behind {
        words.extend(done);
    }
    words.extend([
        vop1(0x02, 2, V + 4),                     // round: v_readfirstlane_b32 s2, v4
        0x7C00_0000 | 0xD2 << 17 | 4 << 9 | 2,    // v_cmpx_eq_u32 s2, v4
        sop2(0x14, 4, 4, EXEC),                   // s_andn2_b32 s4, s4, exec_lo
        sop1(0x03, EXEC, 4),                      // s_mov_b32 exec_lo, s4
        0xBF85_FFFB,                              // s_cbranch_scc1 round
    ]);
    if !behind {
        words.extend(done);
    }
    words.push(S_ENDPGM);
    let code: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    ir::build(&code, false, 12).expect("ir::build")
}

/// Asked once at the entry only where that is the same: in a loop, before any export.
#[test]
fn a_program_that_asks_in_rounds_is_known_and_one_behind_an_export_is_left() {
    assert!(super::amd::asks_in_rounds(&rounds(false)));
    assert!(!super::amd::asks_in_rounds(&rounds(true)));
    let (straight, ..) = program(true);
    let straight = ir::build(&straight.code, false, straight.vgprs).expect("ir::build");
    assert!(!super::amd::asks_in_rounds(&straight), "a loop, and no first lane's value");
}

/// How many of the title's pixel programs whose lanes go on past a kill ask in a loop whether a lane is a helper: the first
/// ones a Radeon was lost in are among them. With `LEONIDA_NO_LIVE_QUADS=1`, `LEONIDA_KILLS_GO_ON=1` and
/// `LEONIDA_HELPER_AT_ENTRY=1` (or `0`, to compare) each is translated so, too, and Microsoft's validator reads it. Those it
/// refuses are said, and those that cannot have their killed lanes go on, and so ask in rounds still.
#[test]
#[ignore = "reads the user's carved shaders (LEONIDA_CORPUS_DIR)"]
fn the_titles_programs_that_ask_in_rounds() {
    let Some(dir) = std::env::var_os("LEONIDA_CORPUS_DIR") else {
        println!("SKIP: LEONIDA_CORPUS_DIR is not set");
        return;
    };
    let mut files: Vec<_> = std::fs::read_dir(dir).expect("the corpus folder").flatten().map(|e| e.path()).collect();
    files.retain(|f| f.extension().is_some_and(|x| x == "dxbc"));
    let (next, found) = (std::sync::atomic::AtomicUsize::new(0), std::sync::Mutex::new((0, std::collections::BTreeSet::new())));
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                let mut check = super::amd::NO_LIVE_QUADS.on().then(|| {
                    use super::validator::Validator;
                    Validator::load(Validator::default_path().as_deref()).expect("the validator")
                });
                while let Some(file) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let bytes = std::fs::read(file).expect("a carved shader");
                    let Ok(c) = crate::dxbc::Container::parse(&bytes) else { continue };
                    let Ok(native) = super::translated_program(&c) else { continue };
                    if native.stage != crate::native::HwStage::Ps {
                        continue;
                    }
                    let Ok(p) = crate::spill::build(&native) else { continue };
                    if structure::live_quad_sources(&p).is_empty() {
                        continue;
                    }
                    let asks = super::amd::asks_in_rounds(&p);
                    if let Some(check) = check.as_mut().filter(|_| asks) {
                        let made = super::translate(&bytes).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
                        let hash = super::by_hash::hash(&c);
                        if let Err(why) = check.validate(&mut made.dxil.clone()) {
                            println!("REFUSED {hash:016x}: {why}");
                        }
                        if let Some(why) = super::live_quads_fell_back() {
                            println!("ASKS IN ROUNDS STILL {hash:016x}: {why}");
                        }
                    }
                    let mut found = found.lock().unwrap();
                    found.0 += 1;
                    if asks {
                        found.1.insert(super::by_hash::hash(&c));
                    }
                }
            });
        }
    });
    let (kills, found) = found.into_inner().unwrap();
    println!("{kills} pixel programs with lanes that go on past a kill, {} ask in rounds", found.len());
    let lost_in = [0xc4a2_69f4_eeba_3cac, 0x5277_115a_95ef_db8d, 0x1af4_a50c_7fb4_0c97, 0xb375_6505_5f2f_7d3b];
    assert!(lost_in.iter().all(|h| found.contains(h)));
}
