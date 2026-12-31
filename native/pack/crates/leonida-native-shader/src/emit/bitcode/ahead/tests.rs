use super::super::{Attr, Bin, Module, Op, Term, V};

/// A program of three blocks: the first branches to the second or on to the third, by a value it loads. `space` and `kind`: of the view that is
/// loaded from.
struct Made {
    m: Module,
    first: usize,
    side: usize,
    last: usize,
    view: V,
    load: V,
    store: V,
}

fn made(space: u32, kind: u32) -> Made {
    let mut m = Module::default();
    let (i1t, i8t, i32t, void) = (m.int(1), m.int(8), m.int(32), m.void());
    let bind_ty = m.named_struct("dx.types.ResBind", vec![i32t, i32t, i32t, i8t]);
    let props_ty = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
    let create_ty = m.func_ty(i32t, vec![i32t, bind_ty, i32t, i1t]);
    let create = m.function("dx.op.createHandleFromBinding", create_ty, Some(Attr::ReadNone), false);
    let annotate_ty = m.func_ty(i32t, vec![i32t, i32t, props_ty]);
    let annotate = m.function("dx.op.annotateHandle", annotate_ty, Some(Attr::ReadNone), false);
    let load_ty = m.func_ty(i32t, vec![i32t, i32t, i32t]);
    let load = m.function("dx.op.rawBufferLoad.i32", load_ty, Some(Attr::ReadOnly), false);
    let store_ty = m.func_ty(void, vec![i32t, i32t]);
    let store = m.function("dx.op.rawBufferStore.i32", store_ty, Some(Attr::NoUnwind), false);
    let main_ty = m.func_ty(void, vec![]);
    m.function("main", main_ty, None, true);
    let (first, side, last) = (m.new_block(), m.new_block(), m.new_block());
    let (zero, read, uniform) = (m.i32(0), m.i8(0), m.bool(false));
    let (space, kind) = (m.i32(space), m.i32(kind));
    let (bind, props) = (m.aggregate(bind_ty, &[zero, zero, space, read]), m.aggregate(props_ty, &[kind, zero]));
    let (make, say) = (m.i32(217), m.i32(216));
    let bound = m.call(first, create, vec![make, bind, zero, uniform]);
    let view = m.call(first, annotate, vec![say, bound, props]);
    Made { m, first, side, last, view, load, store }
}

impl Made {
    fn read(&mut self, block: usize, at: V) -> V {
        let code = self.m.i32(139);
        self.m.call(block, self.load, vec![code, self.view, at])
    }

    fn reads(&self, block: usize) -> usize {
        self.m.blocks[block].body.iter().filter(|&&i| matches!(self.m.insts[i as usize].op, Op::Call(f, _) if V::Func(f) == self.load)).count()
    }

    /// Every operand is made ahead of what reads it, in its own block or in one above.
    fn in_order(&self) {
        let tree = self.m.dominator_tree();
        let mut place = std::collections::HashMap::new();
        for (b, block) in self.m.blocks.iter().enumerate() {
            block.body.iter().enumerate().for_each(|(at, &i)| assert!(place.insert(i, (b, at)).is_none(), "one place each"));
        }
        for (&i, &(b, at)) in &place {
            super::for_each_operand(&self.m.insts[i as usize].op, |v| {
                let V::Inst(v) = v else { return };
                let (mut below, (there, before)) = (b, place[&v]);
                while below != there {
                    assert_ne!(below, tree.idom[below], "{v} is not above {i}");
                    below = tree.idom[below];
                }
                assert!(there != b || before < at, "{v} comes behind {i}");
            });
        }
    }
}

const IN_TABLE: u32 = 2;
const BY_ADDRESS: u32 = 1;
const RAW: u32 = 11;

/// The first reads its condition; the side adds 4 to it, loads from there twice, one from the other, and stores that.
fn behind_a_branch(space: u32, kind: u32) -> Made {
    let mut p = made(space, kind);
    let (one, four) = (p.m.i32(1), p.m.i32(4));
    let x = p.read(p.first, one);
    let zero = p.m.i32(0);
    let is = p.m.cmp(p.first, super::super::pred::NE, x, zero);
    p.m.terminate(p.first, Term::CondBr(is, p.side, p.last));
    let at = p.m.bin(p.side, Bin::Add, x, four);
    let y = p.read(p.side, at);
    let z = p.read(p.side, y);
    p.m.call(p.side, p.store, vec![z, y]);
    p.m.terminate(p.side, Term::Br(p.last));
    p.m.terminate(p.last, Term::Ret);
    p
}

#[test]
fn the_first_load_behind_a_branch_is_asked_for_ahead_with_what_it_needs() {
    let mut p = behind_a_branch(IN_TABLE, RAW);
    assert_eq!(p.m.ask_ahead(4), 1, "the second waits for the first");
    assert_eq!((p.reads(p.first), p.reads(p.side)), (2, 1));
    assert_eq!(p.m.blocks[p.side].body.len(), 2, "with the store");
    p.in_order();
}

/// Behind an address there is no end: a lane that would not have loaded from there must not.
#[test]
fn what_has_no_end_or_is_written_is_not_asked_for_ahead() {
    for (space, kind, what) in [(BY_ADDRESS, RAW, "by its address"), (IN_TABLE, RAW | 1 << 12, "written")] {
        let mut p = behind_a_branch(space, kind);
        assert_eq!(p.m.ask_ahead(4), 0, "{what}");
        assert_eq!((p.reads(p.first), p.reads(p.side)), (1, 2), "{what}");
    }
}

/// Two loads ahead of a branch: one is read on one side alone, one on both.
fn ahead_of_a_branch(round: bool) -> Made {
    let mut p = made(BY_ADDRESS, RAW);
    let (one, four, zero) = (p.m.i32(1), p.m.i32(4), p.m.i32(0));
    let x = p.read(p.first, one);
    let at = p.m.bin(p.first, Bin::Add, x, four);
    let y = p.read(p.first, at);
    let both = p.read(p.first, zero);
    let is = p.m.cmp(p.first, super::super::pred::NE, x, zero);
    p.m.terminate(p.first, Term::CondBr(is, p.side, p.last));
    p.m.call(p.side, p.store, vec![y, both]);
    let again = p.m.cmp(p.side, super::super::pred::NE, both, zero);
    p.m.terminate(p.side, if round { Term::CondBr(again, p.side, p.last) } else { Term::Br(p.last) });
    p.m.call(p.last, p.store, vec![both, both]);
    p.m.terminate(p.last, Term::Ret);
    p
}

#[test]
fn what_one_side_alone_reads_is_loaded_there() {
    let mut p = ahead_of_a_branch(false);
    assert_eq!(p.m.load_where_read(), 2, "the load and what it is loaded from");
    assert_eq!((p.reads(p.first), p.reads(p.side), p.reads(p.last)), (2, 1, 0));
    p.in_order();
}

#[test]
fn nothing_goes_into_a_loop() {
    let mut p = ahead_of_a_branch(true);
    assert_eq!(p.m.load_where_read(), 0);
    assert_eq!((p.reads(p.first), p.reads(p.side)), (3, 0));
}
