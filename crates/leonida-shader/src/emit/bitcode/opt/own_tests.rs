//! Tests of the clean-up passes over modules made by hand (no program of the title).

use super::*;

// amd-only: begin
/// The index arguments, after [`REUSE`], of heap handles made from one value computed anew
/// for each, marked non-uniform or not by `flags`: the first two in the entry block, each
/// further one in a block of its own below it (both sides of a branch, then what follows).
fn handle_indices(amd: bool, flags: [bool; 5]) -> [V; 5] {
    let mut m = Module::default();
    let (i32t, void, i1) = (m.int(32), m.void(), m.int(1));
    let main_ty = m.func_ty(void, vec![]);
    m.ptr(main_ty);
    m.function("main", main_ty, None, true);
    let tid_ty = m.func_ty(i32t, vec![i32t, i32t]);
    m.ptr(tid_ty);
    let tid = m.function("dx.op.threadIdInGroup.i32", tid_ty, Some(Attr::ReadNone), false);
    let heap_ty = m.func_ty(i32t, vec![i32t, i32t, i1, i1]);
    m.ptr(heap_ty);
    let heap = m.function("dx.op.createHandleFromHeap", heap_ty, Some(Attr::ReadNone), false);
    let sink_ty = m.func_ty(void, vec![i32t, i32t]);
    m.ptr(sink_ty);
    let sink = m.function("dx.op.sink", sink_ty, Some(Attr::NoUnwind), false);
    let (b0, b1, b2, b3) = (m.new_block(), m.new_block(), m.new_block(), m.new_block());
    let (k95, k0, k1, k218, no) = (m.i32(95), m.i32(0), m.i32(1), m.i32(218), m.bool(false));
    let lane = m.call(b0, tid, vec![k95, k0]);
    let mut handles = Vec::new();
    for (flag, b) in flags.into_iter().zip([b0, b0, b1, b2, b3]) {
        let index = m.bin(b, Bin::Add, lane, k1);
        let flag = m.bool(flag);
        let h = m.call(b, heap, vec![k218, index, no, flag]);
        m.call(b, sink, vec![k0, h]);
        handles.push(h);
    }
    let c = m.cmp(b0, pred::EQ, lane, k0);
    m.terminate(b0, Term::CondBr(c, b1, b2));
    m.terminate(b1, Term::Br(b3));
    m.terminate(b2, Term::Br(b3));
    m.terminate(b3, Term::Ret);
    crate::emit::amd::TEST_HOST_AMD.set(Some(amd));
    m.optimise(REUSE);
    crate::emit::amd::TEST_HOST_AMD.set(None);
    let mut sunk = Vec::new();
    for blk in &m.blocks {
        for &i in &blk.body {
            if let Op::Call(f, args) = &m.insts[i as usize].op
                && m.funcs[*f as usize].name == "dx.op.sink"
                && let V::Inst(h) = args[1]
                && let Op::Call(_, args) = &m.insts[h as usize].op
            {
                sunk.push(args[1]);
            }
        }
    }
    sunk.try_into().expect("five handles sunk")
}

/// On an AMD host a size query's index (non-uniform handle) stays apart from the equal one
/// of the loads' handle (uniform), and equal ones of one kind are still one value; on
/// another host all are one, as before.
#[test]
fn heap_indices_of_two_kinds_stay_two_values_on_an_amd_host_only() {
    let [u, n, u1, n2, n3] = handle_indices(true, [false, true, false, true, true]);
    assert_ne!(u, n);
    assert_eq!((u1, n2, n3), (u, n, n));
    let [n, u, n1, u2, u3] = handle_indices(true, [true, false, true, false, false]);
    assert_ne!(u, n);
    assert_eq!((n1, u2, u3), (n, u, u));
    // Kept apart first in a side block: the value there does not serve the other side or
    // what follows.
    let [u, u1, n1, n2, n3] = handle_indices(true, [false, false, true, true, true]);
    assert_eq!(u, u1);
    assert!(n1 != u && n2 != u && n3 != u && n1 != n2 && n2 != n3 && n1 != n3);
    for flags in [[false; 5], [true; 5]] {
        let all = handle_indices(true, flags);
        assert!(all.iter().all(|&v| v == all[0]), "{flags:?}");
    }
    let all = handle_indices(false, [false, true, false, true, true]);
    assert!(all.iter().all(|&v| v == all[0]));
}

/// A search skipped when `count == 0` (or entered when `count != 0`, `inverted`), its
/// record joined with -1, and on the found side a second branch on the same test (`same`)
/// or on another, whose sides store 3 and 2; with `bypass`, the skip may also jump past the
/// test of the record. The stores reached after [`ALL`], on an AMD host or not, of the
/// program `hash`.
fn stored_after_search(amd: bool, hash: u64, inverted: bool, same: bool, bypass: bool) -> Vec<u64> {
    let mut m = Module::default();
    let (i32t, void) = (m.int(32), m.void());
    let main_ty = m.func_ty(void, vec![]);
    m.ptr(main_ty);
    m.function("main", main_ty, None, true);
    let read_ty = m.func_ty(i32t, vec![i32t, i32t]);
    m.ptr(read_ty);
    let read = m.function("dx.op.threadId.i32", read_ty, Some(Attr::ReadNone), false);
    let sink_ty = m.func_ty(void, vec![i32t, i32t]);
    m.ptr(sink_ty);
    let sink = m.function("dx.op.sink", sink_ty, Some(Attr::NoUnwind), false);
    let [entry, skip, search, join, body, wrong, work, exit] = std::array::from_fn(|_| m.new_block());
    let [k93, zero, one, two, three, none] = [93, 0, 1, 2, 3, u32::MAX].map(|k| m.i32(k));
    let count = m.call(entry, read, vec![k93, zero]);
    let p = if inverted { pred::NE } else { pred::EQ };
    let branch = |c, holds, not| if inverted { Term::CondBr(c, not, holds) } else { Term::CondBr(c, holds, not) };
    let empty = m.cmp(entry, p, count, zero);
    m.terminate(entry, branch(empty, skip, search));
    if bypass {
        let x = m.call(skip, read, vec![k93, one]);
        let past = m.cmp(skip, pred::EQ, x, zero);
        m.terminate(skip, Term::CondBr(past, body, join));
    } else {
        m.terminate(skip, Term::Br(join));
    }
    let found = m.call(search, read, vec![k93, two]);
    m.terminate(search, Term::Br(join));
    let record = m.phi(join, i32t);
    m.set_phi(record, vec![(none, skip), (found, search)]);
    let missing = m.cmp(join, p, none, record);
    m.terminate(join, branch(missing, exit, body));
    let again = if same { empty } else { m.cmp(body, p, count, three) };
    m.terminate(body, branch(again, wrong, work));
    m.call(wrong, sink, vec![zero, three]);
    m.terminate(wrong, Term::Br(exit));
    m.call(work, sink, vec![zero, two]);
    m.terminate(work, Term::Br(exit));
    m.terminate(exit, Term::Ret);
    crate::emit::amd::TEST_HOST_AMD.set(Some(amd));
    let entered = crate::emit::by_hash::enter_hash(hash);
    m.optimise(ALL);
    drop(entered);
    crate::emit::amd::TEST_HOST_AMD.set(None);
    let reached = m.reached();
    let mut stored = Vec::new();
    for (_, blk) in m.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
        for &i in &blk.body {
            if let Op::Call(f, args) = &m.insts[i as usize].op
                && m.funcs[*f as usize].name == "dx.op.sink"
            {
                stored.push(m.int_k(args[1]).expect("a constant").1);
            }
        }
    }
    stored.sort_unstable();
    let _ = m.write();
    stored
}

#[test]
fn a_test_repeated_after_a_search_goes_one_way_in_its_program_on_an_amd_host_only() {
    let program = crate::emit::amd::REPEATED_TEST_PROGRAM;
    for inverted in [false, true] {
        assert_eq!(stored_after_search(true, program, inverted, true, false), [2]);
        assert_eq!(stored_after_search(false, program, inverted, true, false), [2, 3], "another host");
        assert_eq!(stored_after_search(true, program + 1, inverted, true, false), [2, 3], "another program");
        assert_eq!(stored_after_search(true, program, inverted, false, false), [2, 3], "another test");
        assert_eq!(stored_after_search(true, program, inverted, true, true), [2, 3], "a way past the search");
    }
}

// amd-only: end
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum RefKey {
    Bin(u8, V, V),
    Cast(u8, Ty, V),
    Cmp(u8, V, V),
    Select(V, V, V),
    Extract(V, u32),
    Call(u32, Vec<V>),
    Gep(Ty, V, Vec<V>),
    Load(V),
}

fn build_random_module(seed: u64) -> Module {
    let mut rng = seed ^ 0x517c_c1b7_2722_0a95;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };

    let mut m = Module::default();
    let void = m.void();
    let i1t = m.int(1);
    let i8t = m.int(8);
    let i32t = m.int(32);
    let f32t = m.float();
    let bind_ty = m.named_struct("dx.types.ResBind", vec![i32t, i32t, i32t, i8t]);
    let props_ty = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
    let ptr_i8 = m.ptr(i8t);
    let handle_ty = m.named_struct("dx.types.Handle", vec![ptr_i8]);
    let res_ret = m.named_struct("dx.types.ResRet.i32", vec![i32t, i32t, i32t, i32t, i32t]);

    let main_ty = m.func_ty(void, vec![]);
    m.ptr(main_ty);
    let _main = m.function("main", main_ty, None, true);

    let f_bind_ty = m.func_ty(handle_ty, vec![i32t, bind_ty, i32t, i1t]);
    m.ptr(f_bind_ty);
    let f_bind = m.function("dx.op.createHandleFromBinding", f_bind_ty, Some(Attr::ReadNone), false);

    let f_ann_ty = m.func_ty(handle_ty, vec![i32t, handle_ty, props_ty]);
    m.ptr(f_ann_ty);
    let f_ann = m.function("dx.op.annotateHandle", f_ann_ty, Some(Attr::ReadNone), false);

    let f_load_ty = m.func_ty(res_ret, vec![i32t, handle_ty, i32t, i32t, i8t, i32t]);
    m.ptr(f_load_ty);
    let f_load = m.function("dx.op.rawBufferLoad.i32", f_load_ty, Some(Attr::ReadOnly), false);

    let f_store_ty = m.func_ty(void, vec![i32t, handle_ty, i32t, i32t, i32t, i32t, i32t, i32t, i8t, i32t]);
    m.ptr(f_store_ty);
    let f_store = m.function("dx.op.rawBufferStore.i32", f_store_ty, Some(Attr::NoUnwind), false);

    let f_bin_ty = m.func_ty(i32t, vec![i32t, i32t, i32t]);
    m.ptr(f_bin_ty);
    let f_bin = m.function("dx.op.binary.i32", f_bin_ty, Some(Attr::ReadNone), false);

    let f_wave_ty = m.func_ty(i32t, vec![i32t, i32t]);
    m.ptr(f_wave_ty);
    let f_wave = m.function("dx.op.waveReadLaneFirst.i32", f_wave_ty, Some(Attr::ReadOnly), false);

    // Unused function + unused constant table to exercise DEAD cleanup.
    let f_dead_ty = m.func_ty(i32t, vec![i32t]);
    m.ptr(f_dead_ty);
    let _f_dead = m.function("dx.op.unusedHelper", f_dead_ty, Some(Attr::ReadNone), false);
    let arr_ty = m.array(4, i32t);
    let c0 = m.i32(0);
    let c1 = m.i32(1);
    let c2 = m.i32(2);
    let c3 = m.i32(3);
    let tbl_init = m.aggregate(arr_ty, &[c0, c1, c2, c3]);
    let live_tbl = m.constant_global("live_tbl", tbl_init);
    let _dead_tbl = m.constant_global("dead_tbl", tbl_init);
    let lds = m.global("lds", arr_ty, 3);

    let b_entry = m.new_block();
    let b_then = m.new_block();
    let b_else = m.new_block();
    let b_join = m.new_block();
    let b_loop = m.new_block();
    let b_exit = m.new_block();

    let slot = m.i32(u32::from(SLOT_TABLES));
    let space = m.i32(ROOT_CBV_SPACE);
    let srv_cls = m.i8(0);
    let uav_cls = m.i8(1);
    let bind_srv = m.aggregate(bind_ty, &[slot, slot, space, srv_cls]);
    let bind_uav = m.aggregate(bind_ty, &[c1, c1, space, uav_cls]);
    let c11 = m.i32(11);
    let c16 = m.i32(16);
    let op_bind = m.i32(217);
    let op_ann = m.i32(216);
    let op_load = m.i32(139);
    let op_store = m.i32(140);
    let op_bin = m.i32(40);
    let op_wave = m.i32(118);
    let b_false = m.bool(false);
    let props = m.aggregate(props_ty, &[c11, c0]);
    let h_raw = m.call(b_entry, f_bind, vec![op_bind, bind_srv, slot, b_false]);
    let h_srv = m.call(b_entry, f_ann, vec![op_ann, h_raw, props]);
    let h_uav_raw = m.call(b_entry, f_bind, vec![op_bind, bind_uav, c1, b_false]);
    let h_uav = m.call(b_entry, f_ann, vec![op_ann, h_uav_raw, props]);

    let undef = m.undef(i32t);
    let mask15 = m.i8(15);
    let four = m.i32(4);
    let mut pool: Vec<V> = vec![c0, c1, c2, c3];

    // Entry: fixed loads, ALU, branch facts (And / Cmp).
    for k in 0..8 {
        let off = m.i32(((next() % 4) as u32) * 4);
        let r = m.call(b_entry, f_load, vec![op_load, h_srv, off, undef, mask15, four]);
        let v = m.extract(b_entry, r, (k % 4) as u32);
        pool.push(v);
    }
    let cmp_a = m.cmp(b_entry, pred::IULT, pool[4], pool[5]);
    let cmp_b = m.cmp(b_entry, pred::NE, pool[6], c0);
    let cond = m.bin(b_entry, Bin::And, cmp_a, cmp_b);
    m.terminate(b_entry, Term::CondBr(cond, b_then, b_else));

    // Both branches emit redundant ALU, opposite compares, selects, casts, GEPs, loads, waves.
    let mut branch_out = [c0; 2];
    for (bi, &blk) in [b_then, b_else].iter().enumerate() {
        let mut local = pool.clone();
        for _ in 0..24 {
            let a = local[next() as usize % local.len()];
            let b = local[next() as usize % local.len()];
            let v = match next() % 8 {
                0 => m.bin(blk, Bin::Add, a, b),
                1 => m.bin(blk, Bin::Xor, a, b),
                2 => m.bin(blk, Bin::And, a, b),
                3 => {
                    let f = m.cast(blk, Cast::Bitcast, a, f32t);
                    m.cast(blk, Cast::Bitcast, f, i32t)
                }
                4 => {
                    let c = m.cmp(blk, pred::IUGE, pool[4], pool[5]);
                    m.select(blk, c, a, b)
                }
                5 => {
                    let off = m.i32(((next() % 4) as u32) * 4);
                    let r = m.call(blk, f_load, vec![op_load, h_srv, off, undef, mask15, four]);
                    m.extract(blk, r, 0)
                }
                6 => m.call(blk, f_bin, vec![op_bin, a, b]),
                _ => {
                    let p = m.element(blk, live_tbl, c1);
                    m.load(blk, p)
                }
            };
            local.push(v);
        }
        let last_v = *local.last().unwrap();
        let w1 = m.call(blk, f_wave, vec![op_wave, last_v]);
        let w2 = m.call(blk, f_wave, vec![op_wave, last_v]);
        let sum = m.bin(blk, Bin::Add, w1, w2);
        if bi == 0 && seed.is_multiple_of(2) {
            let p = m.element(blk, lds, c0);
            m.store(blk, p, sum);
        }
        branch_out[bi] = sum;
        m.terminate(blk, Term::Br(b_join));
    }

    // Duplicate phis in join block -> REUSE deduplicates them.
    let p1 = m.phi(b_join, i32t);
    let p2 = m.phi(b_join, i32t);
    m.set_phi(p1, vec![(branch_out[0], b_then), (branch_out[1], b_else)]);
    m.set_phi(p2, vec![(branch_out[1], b_else), (branch_out[0], b_then)]);
    let joined = m.bin(b_join, Bin::Add, p1, p2);
    // Constant branch on some seeds to exercise prune().
    if seed.is_multiple_of(3) {
        let always = m.bool(true);
        m.terminate(b_join, Term::CondBr(always, b_loop, b_exit));
    } else {
        m.terminate(b_join, Term::Br(b_loop));
    }

    // Loop with induction phi + invariant table read.
    let l_phi = m.phi(b_loop, i32t);
    let inv_r = m.call(b_loop, f_load, vec![op_load, h_srv, c0, undef, mask15, four]);
    let inv_v = m.extract(b_loop, inv_r, 0);
    let l_next = m.bin(b_loop, Bin::Add, l_phi, inv_v);
    let l_cmp = m.cmp(b_loop, pred::IULT, l_next, c16);
    m.set_phi(l_phi, vec![(joined, b_join), (l_next, b_loop)]);
    m.terminate(b_loop, Term::CondBr(l_cmp, b_loop, b_exit));

    let exit_phi = m.phi(b_exit, i32t);
    if seed.is_multiple_of(3) {
        m.set_phi(exit_phi, vec![(joined, b_join), (l_next, b_loop)]);
    } else {
        m.set_phi(exit_phi, vec![(l_next, b_loop)]);
    }
    m.call(
        b_exit,
        f_store,
        vec![op_store, h_uav, c0, undef, exit_phi, exit_phi, exit_phi, exit_phi, mask15, four],
    );
    m.terminate(b_exit, Term::Ret);
    m
}

/// `dx.op.binary.i32` UMax (39) and UMin (40): of two constants, the constant (compared
/// unsigned); UMax with 0, UMin with all ones, or either of a value and itself, the value;
/// anything else, and the signed IMax (37) and IMin (38), left as they are.
#[test]
fn unsigned_maxima_and_minima_fold_with_constants_and_identities() {
    use crate::emit::shader::Shader;
    let mut s = Shader::new(false);
    let (c, i32t) = (s.entry, s.t.i32);
    let (k0, k1) = (s.m.i32(0), s.m.i32(1));
    let x = s.op(c, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
    let y = s.op(c, "threadId.i32", Attr::ReadNone, i32t, 93, &[k1]);
    let (k3, big, ones, k5) = (
        s.m.i32(3),
        s.m.i32(0xFFFF_FFF0),
        s.m.i32(u32::MAX),
        s.m.i32(5),
    );
    // (opcode, a, b, the value it folds to: an operand, a constant's bits, or nothing)
    enum To {
        Is(V),
        K(u32),
        Kept,
    }
    let cases = [
        (39, x, k0, To::Is(x)),
        (39, k0, x, To::Is(x)),
        (39, x, x, To::Is(x)),
        (39, k3, big, To::K(0xFFFF_FFF0)),
        (39, big, k3, To::K(0xFFFF_FFF0)),
        (40, k3, big, To::K(3)),
        (40, x, ones, To::Is(x)),
        (40, ones, x, To::Is(x)),
        (40, x, x, To::Is(x)),
        (39, x, y, To::Kept),
        (39, x, k5, To::Kept),
        (40, x, k0, To::K(0)),
        (40, x, k5, To::Kept),
        (37, x, k0, To::Kept),
        (38, x, ones, To::Kept),
        (38, k3, big, To::K(0xFFFF_FFF0)),
    ];
    for (n, (opcode, a, b, to)) in cases.into_iter().enumerate() {
        let r = s.op(c, "binary.i32", Attr::ReadNone, i32t, opcode, &[a, b]);
        let V::Inst(i) = r else {
            panic!("case {n}: not an instruction")
        };
        let got = s.m.simplify(i, &mut false);
        match to {
            To::Is(v) => assert_eq!(got, Some(v), "case {n}"),
            To::K(k) => {
                let got = got.unwrap_or_else(|| panic!("case {n}: not folded"));
                assert_eq!(s.m.int_k(got), Some((32, u64::from(k))), "case {n}");
            }
            To::Kept => assert_eq!(got, None, "case {n}"),
        }
    }
}

/// The bound `Shader::heap_handle` puts on a sampler's index, `UMin(index, 2047)` (a view's
/// index takes the same instruction with the host heap's null slot), is the UMin of two
/// constants at a constant index: it folds to the value the instruction gives unfolded,
/// run on the CPU, the index itself up to the bound and the bound past it.
#[test]
fn the_bound_of_a_heap_handle_at_a_constant_index_folds_to_the_value_it_gives() {
    use crate::emit::bitcode::Host;
    use crate::emit::shader::Shader;
    for index in [0, 5, 2046, 2047, 2048, 3000, 0x8000_0000, u32::MAX] {
        let mut s = Shader::new(false);
        let (c, i32t) = (s.entry, s.t.i32);
        let k0 = s.m.i32(0);
        // (an input the bound does not read: its operands are constants)
        let unread = s.op(c, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
        let k = s.m.i32(index);
        s.heap_handle(c, k, true, false, (14, 0));
        let bounds: Vec<u32> = (0..s.m.insts.len() as u32)
            .filter(|&i| {
                matches!(&s.m.insts[i as usize].op, Op::Call(f, args)
                    if s.m.funcs[*f as usize].name == "dx.op.binary.i32"
                        && s.m.int_value(args[0]) == Some(40)
                        && args[1] == k)
            })
            .collect();
        assert_eq!(bounds.len(), 1, "index {index:#x}");
        let unfolded =
            s.m.straight_line(unread, V::Inst(bounds[0]))
                .run(0, Host::IEEE, &mut Vec::new());
        assert_eq!(unfolded, index.min(2047), "index {index:#x}");
        let got =
            s.m.simplify(bounds[0], &mut false)
                .unwrap_or_else(|| panic!("index {index:#x}: not folded"));
        assert_eq!(
            s.m.int_k(got),
            Some((32, u64::from(unfolded))),
            "index {index:#x}"
        );
    }
}

/// A block's conditional branch: `(condition, way if true, way if false)`.
fn cond_br(m: &Module, block: usize) -> Option<(V, usize, usize)> {
    match m.term(block) {
        Some(Term::CondBr(c, t, f)) => Some((c, t, f)),
        _ => None,
    }
}

/// A shader whose entry block ends on a condition `c` read from an input, with two
/// blocks `a` and `b` that return: `(shader, c, a, b)`. The entry is not terminated.
fn two_ways() -> (crate::emit::shader::Shader, V, usize, usize) {
    let mut s = crate::emit::shader::Shader::new(false);
    let (e, i32t) = (s.entry, s.t.i32);
    let k0 = s.m.i32(0);
    let x = s.op(e, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
    let c = s.m.cmp(e, pred::NE, x, k0);
    let (a, b) = (s.m.new_block(), s.m.new_block());
    s.m.terminate(a, Term::Ret);
    s.m.terminate(b, Term::Ret);
    (s, c, a, b)
}

/// `br (xor c, true), a, b` is `br c, b, a`, with the constant on either side; the
/// negation nothing else reads leaves with the clean-up.
#[test]
fn a_branch_on_a_negation_branches_on_the_condition_its_ways_exchanged() {
    for constant_first in [false, true] {
        let (mut s, c, a, b) = two_ways();
        let e = s.entry;
        let yes = s.m.bool(true);
        let not_c = if constant_first {
            s.m.bin(e, Bin::Xor, yes, c)
        } else {
            s.m.bin(e, Bin::Xor, c, yes)
        };
        s.m.terminate(e, Term::CondBr(not_c, a, b));
        s.m.optimise(ALL);
        assert_eq!(cond_br(&s.m, e), Some((c, b, a)), "constant first: {constant_first}");
        let V::Inst(n) = not_c else { panic!("not an instruction") };
        assert!(!s.m.blocks[e].body.contains(&n), "constant first: {constant_first}");
    }
}

/// Two negations cancel: the branch goes on the condition, its ways as they were.
#[test]
fn two_negations_of_a_branch_condition_cancel() {
    let (mut s, c, a, b) = two_ways();
    let e = s.entry;
    let yes = s.m.bool(true);
    let not_c = s.m.bin(e, Bin::Xor, c, yes);
    let not_not_c = s.m.bin(e, Bin::Xor, yes, not_c);
    s.m.terminate(e, Term::CondBr(not_not_c, a, b));
    assert!(s.m.branch_on_plain_conditions());
    assert_eq!(cond_br(&s.m, e), Some((c, a, b)));
    // Nothing left to change.
    assert!(!s.m.branch_on_plain_conditions());
}

/// A negation another instruction reads stays for it: only the branch changes.
#[test]
fn a_negation_read_elsewhere_stays_for_its_reader() {
    let (mut s, c, a, b) = two_ways();
    let e = s.entry;
    let yes = s.m.bool(true);
    let not_c = s.m.bin(e, Bin::Xor, c, yes);
    let (k1, k2) = (s.m.i32(1), s.m.i32(2));
    let picked = s.m.select(e, not_c, k1, k2);
    let h_uav = s.root_uav_handle(1);
    let (undef, mask, four, k0) = (s.m.undef(s.t.i32), s.m.i8(15), s.m.i32(4), s.m.i32(0));
    let void = s.t.void;
    s.op(e, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[h_uav, k0, undef, picked, picked, picked, picked, mask, four]);
    s.m.terminate(e, Term::CondBr(not_c, a, b));
    assert!(s.m.branch_on_plain_conditions());
    s.m.drop_dead();
    assert_eq!(cond_br(&s.m, e), Some((c, b, a)));
    let (V::Inst(n), V::Inst(p)) = (not_c, picked) else { panic!("not instructions") };
    assert!(s.m.blocks[e].body.contains(&n));
    assert!(s.m.blocks[e].body.contains(&p));
    assert!(matches!(s.m.insts[n as usize].op, Op::Bin(Bin::Xor, x, k, _) if x == c && k == yes));
    assert!(matches!(s.m.insts[p as usize].op, Op::Select(sel, ..) if sel == not_c));
}

/// A branch whose two ways are one block, and a branch on a value that is not a
/// negation (an `xor` with false, an i32 `xor` with 1), are left as they are.
#[test]
fn a_branch_with_one_way_or_no_negation_is_left_as_it_is() {
    let (mut s, c, a, _) = two_ways();
    let e = s.entry;
    let yes = s.m.bool(true);
    let not_c = s.m.bin(e, Bin::Xor, c, yes);
    s.m.terminate(e, Term::CondBr(not_c, a, a));
    assert!(!s.m.branch_on_plain_conditions());
    assert_eq!(cond_br(&s.m, e), Some((not_c, a, a)));

    let (mut s, c, a, b) = two_ways();
    let e = s.entry;
    let no = s.m.bool(false);
    let same_c = s.m.bin(e, Bin::Xor, c, no);
    s.m.terminate(e, Term::CondBr(same_c, a, b));
    assert!(!s.m.branch_on_plain_conditions());
    assert_eq!(cond_br(&s.m, e), Some((same_c, a, b)));

    let (mut s, _, a, b) = two_ways();
    let e = s.entry;
    let (k0, k1) = (s.m.i32(0), s.m.i32(1));
    let y = s.op(e, "threadId.i32", Attr::ReadNone, s.t.i32, 93, &[k1]);
    let flipped = s.m.bin(e, Bin::Xor, y, k1);
    let c = s.m.cmp(e, pred::NE, flipped, k0);
    s.m.terminate(e, Term::CondBr(c, a, b));
    assert!(!s.m.branch_on_plain_conditions());
    assert_eq!(cond_br(&s.m, e), Some((c, a, b)));
}

#[test]
fn optimise_usage_and_write_are_deterministic_across_random_modules() {
    for seed in 0..50u64 {
        let mut m1 = build_random_module(seed);
        let mut m2 = build_random_module(seed);
        m1.optimise(ALL);
        m2.optimise(ALL);
        assert_eq!(m1.usage(), m2.usage());
        m1.single_latches();
        m2.single_latches();
        let b1 = m1.write();
        let b2 = m2.write();
        assert_eq!(b1, b2, "non-deterministic output on seed {seed}");
        assert!(b1.starts_with(b"BC\xC0\xDE"));
        // Unused helper function & unused constant table must be dropped.
        assert!(!m1.funcs.iter().any(|f| f.name == "dx.op.unusedHelper"));
        assert!(!m1.globals.iter().any(|g| g.name == "dead_tbl"));
    }
}
