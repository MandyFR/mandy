//! A DXIL module and its LLVM 3.7 bitcode, written with unabbreviated
//! records only (the format DXIL fixes; codes from LLVM's `LLVMBitCodes.h`).
//!
//! Values are symbolic while the module is built ([`V`]) and numbered when
//! it is written: functions, then constants (all at module level), then the
//! instructions of `main` in block order.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

#[cfg(test)]
mod line;
mod groups;
pub mod opt;
mod pairs;

#[cfg(test)]
pub(crate) use line::{Host, Line, MinMaxNan, Round, Step};

/// Fast, deterministic non-cryptographic hasher (FxHash) for internal lookup
/// tables that are never iterated (so output ordering never depends on hashes).
#[derive(Default)]
pub(super) struct FxHasher {
    hash: u64,
}

impl FxHasher {
    const K: u64 = 0x517c_c1b7_2722_0a95;

    #[inline]
    pub(super) fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(Self::K);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            let w = u64::from_ne_bytes(bytes[..8].try_into().expect("8 bytes"));
            self.add(w);
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let w = u32::from_ne_bytes(bytes[..4].try_into().expect("4 bytes"));
            self.add(u64::from(w));
            bytes = &bytes[4..];
        }
        if bytes.len() >= 2 {
            let w = u16::from_ne_bytes(bytes[..2].try_into().expect("2 bytes"));
            self.add(u64::from(w));
            bytes = &bytes[2..];
        }
        if let Some(&b) = bytes.first() {
            self.add(u64::from(b));
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }
    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.add(u64::from(i));
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
    #[inline]
    fn write_i64(&mut self, i: i64) {
        self.add(i as u64);
    }
}

pub(super) type FxHashMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Ty(u32);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum TypeDef {
    Void,
    Int(u32),
    Float,
    Double,
    /// Pointee and address space.
    Ptr(Ty, u32),
    Struct(Option<String>, Vec<Ty>),
    Array(u32, Ty),
    Func(Ty, Vec<Ty>),
}

/// A value: a global variable, a function, a module constant, or an
/// instruction result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum V {
    Global(u32),
    Func(u32),
    Const(u32),
    Inst(u32),
}

/// A global variable declaration (thread-group shared memory).
struct Global {
    name: String,
    ty: Ty,
    /// Its pointer type.
    ptr: Ty,
    space: u32,
    /// An internal constant with this initialiser (a constant table).
    init: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Const {
    Int(i64),
    Float(u32),
    Undef,
    Aggregate(Vec<u32>),
}

/// LLVM binary opcodes (the same codes serve the float forms).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bin {
    Add = 0,
    Sub = 1,
    Mul = 2,
    UDiv = 3,
    SDiv = 4,
    URem = 5,
    Shl = 7,
    LShr = 8,
    AShr = 9,
    And = 10,
    Or = 11,
    Xor = 12,
}

/// `atomicrmw` operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rmw {
    Xchg = 0,
    Add = 1,
    Sub = 2,
    And = 3,
    Or = 5,
    Xor = 6,
    Max = 7,
    Min = 8,
    UMax = 9,
    UMin = 10,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cast {
    Trunc = 0,
    ZExt = 1,
    SExt = 2,
    FpToUi = 3,
    FpToSi = 4,
    UiToFp = 5,
    SiToFp = 6,
    Bitcast = 11,
}

/// Compare predicates: floats 0-15, integers 32-41.
pub(crate) mod pred {
    // FALSE and TRUE are not emitted: WARP removes its device on them (and
    // DXC folds them away), so constant compares lower as constants.
    #[allow(dead_code)]
    pub const FALSE: u8 = 0;
    pub const OEQ: u8 = 1;
    pub const OGT: u8 = 2;
    pub const OGE: u8 = 3;
    pub const OLT: u8 = 4;
    pub const OLE: u8 = 5;
    // Not emitted: the AMD D3D12 driver treats it as UNE, so `v_cmp_lg`
    // lowers as OLT | OGT instead.
    #[allow(dead_code)]
    pub const ONE: u8 = 6;
    pub const ORD: u8 = 7;
    pub const UNO: u8 = 8;
    pub const UEQ: u8 = 9;
    pub const UGT: u8 = 10;
    pub const UGE: u8 = 11;
    pub const ULT: u8 = 12;
    pub const ULE: u8 = 13;
    pub const UNE: u8 = 14;
    #[allow(dead_code)]
    pub const TRUE: u8 = 15;
    pub const EQ: u8 = 32;
    pub const NE: u8 = 33;
    pub const IUGT: u8 = 34;
    pub const IUGE: u8 = 35;
    pub const IULT: u8 = 36;
    pub const IULE: u8 = 37;
    pub const SGT: u8 = 38;
    pub const SGE: u8 = 39;
    pub const SLT: u8 = 40;
    pub const SLE: u8 = 41;
}

#[derive(Debug, Clone)]
enum Op {
    Bin(Bin, V, V),
    Cast(Cast, V),
    Cmp(u8, V, V),
    Select(V, V, V),
    Extract(V, u32),
    Call(u32, Vec<V>),
    /// Filled in later: (value, block).
    Phi(Vec<(V, usize)>),
    /// `getelementptr` over the pointee type, from a pointer.
    Gep(Ty, V, Vec<V>),
    Load(V),
    /// Pointer, value.
    Store(V, V),
    AtomicRmw(Rmw, V, V),
    /// Pointer, expected, new; returns `{i32, i1}`.
    CmpXchg(V, V, V),
}

/// What a float value's instructions prove of it ([`Module::float_sign`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FloatSign {
    /// Never -0 nor a negative denormal (which a host that flushes denormals makes -0).
    pub no_minus_zero: bool,
    /// Always a finite number >= +0 that is not -0 nor a denormal.
    pub finite_plus: bool,
    /// Never ±0 nor a denormal (an infinity or a NaN may be): it never compares equal to 0,
    /// whether the host flushes denormals or not, and its magnitude bits are never all 0.
    pub away: bool,
    /// Never a NaN, and at least the least normal f32 (+∞ included): `away` too.
    pub pos: bool,
    /// Never a NaN, whatever the inputs.
    pub no_nan: bool,
}

impl FloatSign {
    /// The fact, checked in debug builds: `pos` says `away` and `no_nan` too.
    fn checked(self) -> Self {
        debug_assert!(
            !self.pos || (self.away && self.no_nan),
            "pos without away and no_nan: {self:?}"
        );
        self
    }
}

#[derive(Debug, Clone)]
struct Inst {
    ty: Ty,
    op: Op,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Term {
    Br(usize),
    CondBr(V, usize, usize),
    Ret,
}

#[derive(Debug, Clone, Default)]
struct Block {
    phis: Vec<u32>,
    body: Vec<u32>,
    term: Option<Term>,
}

/// Function attributes of a `dx.op` declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Attr {
    ReadNone = 1,
    NoUnwind = 2,
    ReadOnly = 3,
    /// Barriers.
    NoDuplicate = 4,
}

struct Func {
    name: String,
    ty: Ty,
    attr: Option<Attr>,
    body: bool,
}

/// A metadata node operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Md(u32);

enum MdDef {
    Str(String),
    Value(Ty, V),
    Node(Vec<Option<Md>>),
}

#[derive(Default)]
pub(crate) struct Module {
    types: Vec<TypeDef>,
    type_ids: FxHashMap<TypeDef, u32>,
    /// Cached primitive type ids, populated on first insertion so `types` order
    /// is unchanged while hot queries (`i32`, `bool`, `void`, `f32`) avoid hashing.
    ty_void: Option<Ty>,
    ty_i1: Option<Ty>,
    ty_i8: Option<Ty>,
    ty_i32: Option<Ty>,
    ty_f32: Option<Ty>,
    consts: Vec<(Ty, Const)>,
    const_ids: FxHashMap<(Ty, Const), u32>,
    globals: Vec<Global>,
    funcs: Vec<Func>,
    func_ids: FxHashMap<String, u32>,
    insts: Vec<Inst>,
    blocks: Vec<Block>,
    mds: Vec<MdDef>,
    named: Vec<(String, Vec<Md>)>,
}

impl Module {
    fn ty(&mut self, def: TypeDef) -> Ty {
        if let Some(&t) = self.type_ids.get(&def) {
            return Ty(t);
        }
        let t = Ty(self.types.len() as u32);
        match def {
            TypeDef::Void => self.ty_void = Some(t),
            TypeDef::Int(1) => self.ty_i1 = Some(t),
            TypeDef::Int(8) => self.ty_i8 = Some(t),
            TypeDef::Int(32) => self.ty_i32 = Some(t),
            TypeDef::Float => self.ty_f32 = Some(t),
            _ => {}
        }
        self.types.push(def.clone());
        self.type_ids.insert(def, t.0);
        t
    }

    pub fn void(&mut self) -> Ty {
        if let Some(t) = self.ty_void {
            return t;
        }
        self.ty(TypeDef::Void)
    }
    pub fn int(&mut self, bits: u32) -> Ty {
        match bits {
            1 => {
                if let Some(t) = self.ty_i1 {
                    return t;
                }
            }
            8 => {
                if let Some(t) = self.ty_i8 {
                    return t;
                }
            }
            32 => {
                if let Some(t) = self.ty_i32 {
                    return t;
                }
            }
            _ => {}
        }
        self.ty(TypeDef::Int(bits))
    }
    pub fn float(&mut self) -> Ty {
        if let Some(t) = self.ty_f32 {
            return t;
        }
        self.ty(TypeDef::Float)
    }
    pub fn double(&mut self) -> Ty {
        self.ty(TypeDef::Double)
    }
    pub fn ptr(&mut self, to: Ty) -> Ty {
        self.ty(TypeDef::Ptr(to, 0))
    }
    pub fn ptr_in(&mut self, to: Ty, space: u32) -> Ty {
        self.ty(TypeDef::Ptr(to, space))
    }
    pub fn array(&mut self, n: u32, of: Ty) -> Ty {
        self.ty(TypeDef::Array(n, of))
    }
    pub fn named_struct(&mut self, name: &str, fields: Vec<Ty>) -> Ty {
        self.ty(TypeDef::Struct(Some(name.into()), fields))
    }
    pub fn func_ty(&mut self, ret: Ty, params: Vec<Ty>) -> Ty {
        self.ty(TypeDef::Func(ret, params))
    }

    fn is_void(&self, t: Ty) -> bool {
        self.types[t.0 as usize] == TypeDef::Void
    }

    fn constant(&mut self, ty: Ty, c: Const) -> V {
        let key = (ty, c);
        if let Some(&i) = self.const_ids.get(&key) {
            return V::Const(i);
        }
        let i = self.consts.len() as u32;
        self.consts.push(key.clone());
        self.const_ids.insert(key, i);
        V::Const(i)
    }

    pub fn int_const(&mut self, ty: Ty, v: i64) -> V {
        self.constant(ty, Const::Int(v))
    }
    pub fn i32(&mut self, v: u32) -> V {
        let t = self.int(32);
        self.int_const(t, i64::from(v as i32))
    }
    pub fn i8(&mut self, v: u8) -> V {
        let t = self.int(8);
        self.int_const(t, i64::from(v as i8))
    }
    pub fn bool(&mut self, v: bool) -> V {
        let t = self.int(1);
        self.int_const(t, -i64::from(v))
    }
    pub fn f32(&mut self, bits: u32) -> V {
        let t = self.float();
        self.constant(t, Const::Float(bits))
    }
    pub fn undef(&mut self, ty: Ty) -> V {
        self.constant(ty, Const::Undef)
    }
    /// A constant struct or array of constants.
    pub fn aggregate(&mut self, ty: Ty, fields: &[V]) -> V {
        let ids = fields
            .iter()
            .map(|f| match f {
                V::Const(i) => *i,
                _ => panic!("aggregate of a non-constant"),
            })
            .collect();
        self.constant(ty, Const::Aggregate(ids))
    }

    /// The value of an integer constant; `None` for anything else.
    pub fn int_value(&self, v: V) -> Option<i64> {
        match v {
            V::Const(i) => match self.consts[i as usize].1 {
                Const::Int(x) => Some(x),
                _ => None,
            },
            _ => None,
        }
    }

    /// An upper bound on the unsigned value of the `i32` value `v`, from how it
    /// is computed: constants, `and`, `lshr` and `shl` by constants, `add`,
    /// `mul` and `or` of bounded values that cannot wrap, `select`, and the
    /// unsigned minimum and maximum (`dx.op.binary.i32` 40, 39); `u32::MAX` for
    /// anything else.
    pub fn u32_bound(&self, v: V) -> u32 {
        self.bound_at(v, 8)
    }

    /// Whether the handle `h` is a view of the descriptor heap: `annotateHandle`
    /// of `createHandleFromHeap` (not a root view's `createHandleFromBinding`, nor
    /// a handle chosen by `phi` or `select`).
    pub fn from_heap(&self, h: V) -> bool {
        let call = |v: V| match v {
            V::Inst(i) => match &self.insts[i as usize].op {
                Op::Call(f, args) => Some((self.funcs[*f as usize].name.as_str(), args)),
                _ => None,
            },
            _ => None,
        };
        matches!(call(h), Some(("dx.op.annotateHandle", args))
            if args.get(1).and_then(|&made| call(made)).is_some_and(|(name, _)| name == "dx.op.createHandleFromHeap"))
    }

    fn bound_at(&self, v: V, depth: u32) -> u32 {
        const ANY: u32 = u32::MAX;
        if let Some(x) = self.int_value(v) {
            return x as u32;
        }
        let V::Inst(i) = v else { return ANY };
        if depth == 0 {
            return ANY;
        }
        let b = |x: V| self.bound_at(x, depth - 1);
        let shift = |s: V| self.int_value(s).filter(|s| (0..32).contains(s));
        let fit = |x: u64| u32::try_from(x).unwrap_or(ANY);
        match &self.insts[i as usize].op {
            Op::Bin(Bin::And, x, y) => b(*x).min(b(*y)),
            Op::Bin(Bin::LShr, x, s) => shift(*s).map_or(ANY, |s| b(*x) >> s),
            Op::Bin(Bin::Shl, x, s) => shift(*s).map_or(ANY, |s| fit(u64::from(b(*x)) << s)),
            Op::Bin(Bin::Add, x, y) => fit(u64::from(b(*x)) + u64::from(b(*y))),
            Op::Bin(Bin::Mul, x, y) => fit(u64::from(b(*x)) * u64::from(b(*y))),
            Op::Bin(Bin::Or, x, y) => {
                let m = b(*x) | b(*y);
                if m == 0 { 0 } else { ANY >> m.leading_zeros() }
            }
            Op::Select(_, t, f) => b(*t).max(b(*f)),
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.binary.i32"
                    && args.len() == 3
                    && self.int_value(args[0]) == Some(40) =>
            {
                b(args[1]).min(b(args[2]))
            }
            // UMax: one of its operands, as a select of them.
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.binary.i32"
                    && args.len() == 3
                    && self.int_value(args[0]) == Some(39) =>
            {
                b(args[1]).max(b(args[2]))
            }
            _ => ANY,
        }
    }

    /// The value of an f32 constant (unwrapping `bitcast` from `i32`); `None` for anything else.
    pub fn float_k(&self, mut v: V) -> Option<f32> {
        loop {
            match v {
                V::Const(i) => {
                    return match self.consts[i as usize].1 {
                        Const::Float(bits) => Some(f32::from_bits(bits)),
                        Const::Int(bits)
                            if matches!(self.types[self.consts[i as usize].0.0 as usize], TypeDef::Int(32)) =>
                        {
                            Some(f32::from_bits(bits as u32))
                        }
                        _ => None,
                    };
                }
                V::Inst(i) => match self.insts[i as usize].op {
                    Op::Cast(Cast::Bitcast, inner) => v = inner,
                    _ => return None,
                },
                _ => return None,
            }
        }
    }

    /// What the instructions that make the f32 `v` prove of its sign and class, whatever the
    /// program's inputs (looked through bitcasts, and through selects whose two values both
    /// have it, a few deep). For the legacy product's plain form (`Lower::legacy_mul`) and
    /// the order of zeros of a maximum or minimum (`Lower::max_min`).
    pub fn float_sign(&self, v: V) -> FloatSign {
        self.float_sign_at(v, 4)
    }

    /// [`Self::float_sign`], `depth` selects, sums, maxima and minima deep, each fact
    /// checked where it is built ([`FloatSign::checked`]).
    fn float_sign_at(&self, v: V, depth: u32) -> FloatSign {
        self.float_sign_built(v, depth).checked()
    }

    fn float_sign_built(&self, v: V, depth: u32) -> FloatSign {
        const NONE: FloatSign = FloatSign {
            no_minus_zero: false,
            finite_plus: false,
            away: false,
            pos: false,
            no_nan: false,
        };
        if let Some(k) = self.float_k(v) {
            let bits = k.to_bits();
            let negative = bits >> 31 != 0;
            let zero_or_denormal = bits & 0x7F80_0000 == 0;
            return FloatSign {
                // not -0, and not a negative denormal (a host that flushes makes it -0)
                no_minus_zero: !(negative && zero_or_denormal),
                finite_plus: bits == 0 || (!negative && k.is_normal()),
                away: !zero_or_denormal,
                pos: k >= f32::MIN_POSITIVE,
                no_nan: !k.is_nan(),
            };
        }
        let V::Inst(i) = v else { return NONE };
        let op = &self.insts[i as usize].op;
        if let Op::Cast(Cast::Bitcast, inner) = op {
            // (f32 to i32 and back: the same bits)
            return self.float_sign_at(*inner, depth);
        }
        if self.types[self.type_of(v).0 as usize] != TypeDef::Float {
            return NONE;
        }
        match op {
            // Exact for 0 (+0), never a denormal, an infinity or a NaN.
            Op::Cast(Cast::UiToFp, _) => FloatSign {
                no_minus_zero: true,
                finite_plus: true,
                no_nan: true,
                ..NONE
            },
            Op::Cast(Cast::SiToFp, _) => FloatSign {
                no_minus_zero: true,
                no_nan: true,
                ..NONE
            },
            // `x * x` (the same bits twice, whatever bitcasts read them): + but for a NaN; one
            // that flushes rounds to +0.
            Op::Bin(Bin::Mul, a, b) if self.bits_of(*a) == self.bits_of(*b) => FloatSign {
                no_minus_zero: true,
                ..NONE
            },
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.unary.f32"
                    && args.first().and_then(|&k| self.int_value(k)) == Some(6) =>
            {
                // `FAbs`: the sign bit cleared.
                FloatSign {
                    no_minus_zero: true,
                    ..NONE
                }
            }
            Op::Select(_, t, f) if depth > 0 => {
                let (t, f) = (
                    self.float_sign_at(*t, depth - 1),
                    self.float_sign_at(*f, depth - 1),
                );
                FloatSign {
                    no_minus_zero: t.no_minus_zero && f.no_minus_zero,
                    finite_plus: t.finite_plus && f.finite_plus,
                    away: t.away && f.away,
                    pos: t.pos && f.pos,
                    no_nan: t.no_nan && f.no_nan,
                }
            }
            // `a + b` of one at least the least normal (`pos`) and one that is no NaN and at
            // least +0 (`pos`, `finite_plus`): at least the least normal, which every rounding
            // keeps (it is a float) and no flush touches, or +∞; no NaN (no -∞ to add).
            Op::Bin(Bin::Add, a, b) if depth > 0 => {
                let (a, b) = (
                    self.float_sign_at(*a, depth - 1),
                    self.float_sign_at(*b, depth - 1),
                );
                let pos = (a.pos && (b.pos || b.finite_plus)) || (b.pos && a.finite_plus);
                FloatSign {
                    away: pos,
                    pos,
                    no_nan: pos,
                    ..NONE
                }
            }
            // `FMax` and `FMin` of two operands that are never NaNs: the greater or the lesser
            // of them, compared as the host reads denormals; an operand that is no denormal
            // comes back as it is. Not where an operand may be a NaN: hosts differ there (D3D
            // gives the other operand, IEEE-754 2008 maxNum a NaN for a signalling one,
            // Vulkan's GLSL.std.450 FMax and FMin are undefined), so nothing is taken then.
            // The maximum is at least either operand; the minimum of two at least the least
            // normal is too; either of two operands never ±0 nor a denormal is one of them.
            Op::Call(f, args)
                if depth > 0
                    && self.funcs[*f as usize].name == "dx.op.binary.f32"
                    && args.len() == 3
                    && matches!(self.int_value(args[0]), Some(35 | 36)) =>
            {
                let max = self.int_value(args[0]) == Some(35);
                let (a, b) = (
                    self.float_sign_at(args[1], depth - 1),
                    self.float_sign_at(args[2], depth - 1),
                );
                if !(a.no_nan && b.no_nan) {
                    return NONE;
                }
                let pos = if max { a.pos || b.pos } else { a.pos && b.pos };
                FloatSign {
                    away: pos || (a.away && b.away),
                    pos,
                    no_nan: true,
                    ..NONE
                }
            }
            _ => NONE,
        }
    }

    /// The value whose bits `v` has: `v` without the bitcasts that make it.
    fn bits_of(&self, mut v: V) -> V {
        while let V::Inst(i) = v {
            match self.insts[i as usize].op {
                Op::Cast(Cast::Bitcast, inner) => v = inner,
                _ => break,
            }
        }
        v
    }

    /// For tests: the calls of `dx.op.<name>` with `opcode`.
    #[cfg(test)]
    pub(super) fn dx_calls(&self, name: &str, opcode: i64) -> usize {
        let name = format!("dx.op.{name}");
        self.insts
            .iter()
            .filter(|inst| {
                matches!(&inst.op, Op::Call(f, args)
                    if self.funcs[*f as usize].name == name
                        && args.first().and_then(|&k| self.int_value(k)) == Some(opcode))
            })
            .count()
    }

    /// For tests: the float instructions of the module, by kind: `fmul`, float compares,
    /// float selects and `or` of booleans.
    #[cfg(test)]
    pub(super) fn float_census(&self) -> [usize; 4] {
        let mut n = [0; 4];
        let float = |s: &Self, v: V| s.types[s.type_of(v).0 as usize] == TypeDef::Float;
        for inst in &self.insts {
            let k = match inst.op {
                Op::Bin(Bin::Mul, a, _) if float(self, a) => 0,
                Op::Cmp(p, a, _) if p <= pred::TRUE && float(self, a) => 1,
                Op::Select(_, t, _) if float(self, t) => 2,
                Op::Bin(Bin::Or, a, _)
                    if self.types[self.type_of(a).0 as usize] == TypeDef::Int(1) =>
                {
                    3
                }
                _ => continue,
            };
            n[k] += 1;
        }
        n
    }

    #[cfg(all(test, windows))]
    pub(super) fn typed_buffer_accesses(&self) -> impl Iterator<Item = (&str, [i64; 2], Option<i64>)> {
        self.insts.iter().filter_map(move |inst| {
            let Op::Call(func, args) = &inst.op else { return None };
            let name = self.funcs[*func as usize].name.as_str();
            let store = name.starts_with("dx.op.bufferStore.");
            if !store && !name.starts_with("dx.op.bufferLoad.") {
                return None;
            }
            let V::Inst(handle) = *args.get(1)? else { return None };
            let Op::Call(annotate, props) = &self.insts[handle as usize].op else { return None };
            if self.funcs[*annotate as usize].name != "dx.op.annotateHandle" {
                return None;
            }
            let V::Const(props) = *props.get(2)? else { return None };
            let Const::Aggregate(values) = &self.consts[props as usize].1 else { return None };
            let [kind, format] = values.as_slice() else { return None };
            let props = [self.int_value(V::Const(*kind))?, self.int_value(V::Const(*format))?];
            let mask = if store { self.int_value(*args.last()?) } else { None };
            Some((name, props, mask))
        })
    }

    /// Each `cbufferLoadLegacy` on `handle`, before any clean-up: its constant row, and the
    /// value added to that row if the row is `row + value` (`None` for a constant row).
    #[cfg(test)]
    pub(super) fn cbuffer_rows(&self, handle: V) -> Vec<(i64, Option<V>)> {
        self.insts.iter().filter_map(|inst| {
            let Op::Call(func, args) = &inst.op else { return None };
            if !self.funcs[*func as usize].name.starts_with("dx.op.cbufferLoadLegacy.") || args.get(1) != Some(&handle) {
                return None;
            }
            let row = *args.get(2)?;
            if let Some(r) = self.int_value(row) {
                return Some((r, None));
            }
            let V::Inst(i) = row else { return None };
            let Op::Bin(Bin::Add, a, b) = self.insts[i as usize].op else { return None };
            Some((self.int_value(a)?, Some(b)))
        }).collect()
    }

    /// Gives constant `old` the content of `new` (both stay valid).
    pub fn replace_const(&mut self, old: V, new: V) {
        if let (V::Const(o), V::Const(n)) = (old, new) {
            self.consts[o as usize] = self.consts[n as usize].clone();
        }
    }

    /// Looks up an already-declared `dx.op.<name>` function without allocating
    /// a `String` or parameter `Vec<Ty>` on hit, verifying its stored signature
    /// matches `(ret, [opcode_ty, args...])` so no type-table side effect is
    /// ever bypassed on a mismatch.
    pub(crate) fn existing_dx_op(
        &self,
        name: &str,
        ret: Ty,
        opcode_ty: Ty,
        args: &[V],
    ) -> Option<V> {
        let mut buf = [0u8; 64];
        let id = if 6 + name.len() <= buf.len() {
            buf[..6].copy_from_slice(b"dx.op.");
            buf[6..6 + name.len()].copy_from_slice(name.as_bytes());
            let key = std::str::from_utf8(&buf[..6 + name.len()]).ok()?;
            *self.func_ids.get(key)?
        } else {
            let full = format!("dx.op.{name}");
            *self.func_ids.get(&full)?
        };
        let fty = self.funcs[id as usize].ty;
        let TypeDef::Func(f_ret, ref f_params) = self.types[fty.0 as usize] else {
            return None;
        };
        if f_ret != ret || f_params.len() != 1 + args.len() || f_params[0] != opcode_ty {
            return None;
        }
        for (&p, &a) in f_params[1..].iter().zip(args) {
            if p != self.type_of(a) {
                return None;
            }
        }
        Some(V::Func(id))
    }

    /// A function declaration (or `main` with `body`), found by name.
    pub fn function(&mut self, name: &str, ty: Ty, attr: Option<Attr>, body: bool) -> V {
        if let Some(&i) = self.func_ids.get(name) {
            return V::Func(i);
        }
        let i = self.funcs.len() as u32;
        self.funcs.push(Func {
            name: name.into(),
            ty,
            attr,
            body,
        });
        self.func_ids.insert(name.into(), i);
        V::Func(i)
    }

    /// An external global of type `ty` in address space `space` (DXIL
    /// declares thread-group shared memory this way).
    pub fn global(&mut self, name: &str, ty: Ty, space: u32) -> V {
        let ptr = self.ptr_in(ty, space);
        self.globals.push(Global {
            name: name.into(),
            ty,
            ptr,
            space,
            init: None,
        });
        V::Global(self.globals.len() as u32 - 1)
    }

    /// An internal constant global initialised with the constant `init`.
    pub fn constant_global(&mut self, name: &str, init: V) -> V {
        let V::Const(i) = init else {
            panic!("a global initialised with a non-constant")
        };
        let ty = self.consts[i as usize].0;
        let g = self.global(name, ty, 0);
        if let V::Global(n) = g {
            self.globals[n as usize].init = Some(i);
        }
        g
    }

    pub fn new_block(&mut self) -> usize {
        self.blocks.push(Block::default());
        self.blocks.len() - 1
    }

    pub fn type_of(&self, v: V) -> Ty {
        match v {
            V::Global(i) => self.globals[i as usize].ptr,
            V::Const(i) => self.consts[i as usize].0,
            V::Inst(i) => self.insts[i as usize].ty,
            V::Func(i) => {
                let t = self.funcs[i as usize].ty;
                *self
                    .type_ids
                    .get(&TypeDef::Ptr(t, 0))
                    .map(|t| Ty(*t))
                    .as_ref()
                    .expect("function pointer type")
            }
        }
    }

    fn push(&mut self, block: usize, ty: Ty, op: Op) -> V {
        let i = self.insts.len() as u32;
        self.insts.push(Inst { ty, op });
        // Terminators are kept apart, so a block can still grow at its end.
        self.blocks[block].body.push(i);
        V::Inst(i)
    }

    pub fn bin(&mut self, block: usize, op: Bin, a: V, b: V) -> V {
        let ty = self.type_of(a);
        self.push(block, ty, Op::Bin(op, a, b))
    }
    pub fn cast(&mut self, block: usize, op: Cast, v: V, to: Ty) -> V {
        self.push(block, to, Op::Cast(op, v))
    }
    pub fn cmp(&mut self, block: usize, pred: u8, a: V, b: V) -> V {
        let t = self.int(1);
        self.push(block, t, Op::Cmp(pred, a, b))
    }
    pub fn select(&mut self, block: usize, c: V, t: V, f: V) -> V {
        let ty = self.type_of(t);
        self.push(block, ty, Op::Select(c, t, f))
    }
    pub fn extract(&mut self, block: usize, agg: V, index: u32) -> V {
        let ty = match &self.types[self.type_of(agg).0 as usize] {
            TypeDef::Struct(_, f) => f[index as usize],
            TypeDef::Array(_, t) => *t,
            t => panic!("extractvalue from {t:?}"),
        };
        self.push(block, ty, Op::Extract(agg, index))
    }
    pub fn call(&mut self, block: usize, f: V, args: Vec<V>) -> V {
        let V::Func(i) = f else {
            panic!("call of a non-function")
        };
        let TypeDef::Func(ret, _) = self.types[self.funcs[i as usize].ty.0 as usize] else {
            unreachable!()
        };
        self.push(block, ret, Op::Call(i, args))
    }
    /// A phi at the top of `block`; incoming values come with [`Module::set_phi`].
    pub fn phi(&mut self, block: usize, ty: Ty) -> V {
        let i = self.insts.len() as u32;
        self.insts.push(Inst {
            ty,
            op: Op::Phi(Vec::new()),
        });
        self.blocks[block].phis.push(i);
        V::Inst(i)
    }
    /// The address of element `index` of the array `ptr` points to.
    pub fn element(&mut self, block: usize, ptr: V, index: V) -> V {
        let TypeDef::Ptr(arr, space) = self.types[self.type_of(ptr).0 as usize] else {
            panic!("element of a non-pointer")
        };
        let TypeDef::Array(_, elem) = self.types[arr.0 as usize] else {
            panic!("element of a non-array")
        };
        let ty = self.ptr_in(elem, space);
        let zero = self.i32(0);
        self.push(block, ty, Op::Gep(arr, ptr, vec![zero, index]))
    }
    pub fn load(&mut self, block: usize, ptr: V) -> V {
        let TypeDef::Ptr(ty, _) = self.types[self.type_of(ptr).0 as usize] else {
            panic!("load from a non-pointer")
        };
        self.push(block, ty, Op::Load(ptr))
    }
    pub fn store(&mut self, block: usize, ptr: V, value: V) {
        let void = self.void();
        self.push(block, void, Op::Store(ptr, value));
    }
    pub fn atomic(&mut self, block: usize, op: Rmw, ptr: V, value: V) -> V {
        let ty = self.type_of(value);
        self.push(block, ty, Op::AtomicRmw(op, ptr, value))
    }
    /// The old value of a compare-exchange.
    pub fn cmpxchg(&mut self, block: usize, ptr: V, expected: V, new: V) -> V {
        let (i32t, i1) = (self.type_of(new), self.int(1));
        let pair = self.ty(TypeDef::Struct(None, vec![i32t, i1]));
        let r = self.push(block, pair, Op::CmpXchg(ptr, expected, new));
        self.extract(block, r, 0)
    }

    pub fn set_phi(&mut self, phi: V, incoming: Vec<(V, usize)>) {
        let V::Inst(i) = phi else { panic!() };
        self.insts[i as usize].op = Op::Phi(incoming);
    }
    pub fn terminate(&mut self, block: usize, t: Term) {
        self.blocks[block].term = Some(t);
    }

    /// How `block` ends, once it does.
    pub fn term(&self, block: usize) -> Option<Term> {
        self.blocks[block].term
    }

    pub fn md_str(&mut self, s: &str) -> Md {
        self.mds.push(MdDef::Str(s.into()));
        Md(self.mds.len() as u32 - 1)
    }
    pub fn md_value(&mut self, v: V) -> Md {
        let ty = self.type_of(v);
        self.mds.push(MdDef::Value(ty, v));
        Md(self.mds.len() as u32 - 1)
    }
    pub fn md_node(&mut self, ops: Vec<Option<Md>>) -> Md {
        self.mds.push(MdDef::Node(ops));
        Md(self.mds.len() as u32 - 1)
    }
    pub fn named_md(&mut self, name: &str, nodes: Vec<Md>) {
        self.named.push((name.into(), nodes));
    }

    /// The module as bitcode.
    /// Which instructions are written: every body instruction, the branch
    /// conditions, and whatever they read, transitively (a phi nothing reads
    /// is dropped). A worklist visits each instruction once, so a long chain
    /// of merges costs one pass, not one pass per merge.
    fn live(&self) -> Vec<bool> {
        let mut live = vec![false; self.insts.len()];
        let mut work: Vec<u32> = Vec::new();
        let mark = |live: &mut [bool], work: &mut Vec<u32>, v: V| {
            if let V::Inst(i) = v
                && !live[i as usize]
            {
                live[i as usize] = true;
                work.push(i);
            }
        };
        for b in &self.blocks {
            for &i in &b.body {
                mark(&mut live, &mut work, V::Inst(i));
            }
            if let Some(Term::CondBr(c, ..)) = b.term {
                mark(&mut live, &mut work, c);
            }
        }
        while let Some(i) = work.pop() {
            for_each_operand(&self.insts[i as usize].op, |v| {
                mark(&mut live, &mut work, v)
            });
        }
        live
    }

    // amd-only: begin
    /// [`super::amd::JOIN_EDGES`]: leaves out the blocks with no instruction that only branch
    /// on (the lowering gives every forward edge into a join a block of its own, for what it
    /// computes on that edge; most compute nothing). The block before goes straight on, and
    /// the joins after name it. No instruction moves, so every lane computes what it did. A
    /// block stays where the one before reaches the target already (one block cannot give a
    /// join two values), and so does the entry. A block left out has no way in, and
    /// [`Self::write`] leaves such blocks out.
    // Adapted: see docs/credits.md.
    pub fn skip_empty_edges(&mut self) {
        let n = self.blocks.len();
        let mut reached = vec![false; n];
        let mut work = if n > 0 { vec![0usize] } else { Vec::new() };
        while let Some(b) = work.pop() {
            if !std::mem::replace(&mut reached[b], true) {
                work.extend(successors(self.blocks[b].term).iter().copied());
            }
        }
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
        for b in (0..n).filter(|&b| reached[b]) {
            for &s in successors(self.blocks[b].term).iter() {
                preds[s].push(b);
            }
        }
        for empty in 1..n {
            let blk = &self.blocks[empty];
            let (true, Some(Term::Br(target))) = (reached[empty] && blk.phis.is_empty() && blk.body.is_empty(), blk.term)
            else {
                continue;
            };
            let [before] = preds[empty][..] else { continue };
            if target == empty || before == empty || successors(self.blocks[before].term).contains(&target) {
                continue;
            }
            let on = |b: usize| if b == empty { target } else { b };
            self.blocks[before].term = match self.blocks[before].term {
                Some(Term::Br(t)) => Some(Term::Br(on(t))),
                Some(Term::CondBr(c, t, f)) => Some(Term::CondBr(c, on(t), on(f))),
                other => other,
            };
            for &phi in &self.blocks[target].phis {
                if let Op::Phi(incoming) = &mut self.insts[phi as usize].op {
                    for (_, from) in incoming.iter_mut().filter(|(_, from)| *from == empty) {
                        *from = before;
                    }
                }
            }
            preds[empty].clear();
            for from in preds[target].iter_mut().filter(|from| **from == empty) {
                *from = before;
            }
            self.blocks[empty].term = Some(Term::Ret);
        }
    }

    // amd-only: end
    /// Gives every loop one latch ([`Self::split_shared_latches`],
    /// [`Self::unify_latches`]) and changes nothing else: no value is
    /// rerouted or left undefined. dxil-spirv's structurizer (vkd3d-proton
    /// v3.1-83 and later) converts programs with several returns and loops
    /// of several exits as they are, but never finishes on a header with two
    /// back edges. Its legacy structurizer, in older vkd3d-proton builds, got
    /// loops leaving both to a return and to the code after them wrong, and
    /// the NVIDIA Linux driver crashed compiling what it made of them; the
    /// module is not reshaped for those builds.
    pub fn single_latches(&mut self) {
        let analysis = self.analyze();
        let split = self.split_shared_latches(&analysis.0, &analysis.2);
        if split {
            let analysis = self.analyze();
            self.unify_latches(&analysis.0, &analysis.1, &analysis.2);
        } else {
            self.unify_latches(&analysis.0, &analysis.1, &analysis.2);
        }
    }

    /// A block that branches back to two loop headers (the inner loop's,
    /// and the outer's: "continue the outer loop" from inside the inner one)
    /// gets a latch block of its own for the outer loop, so each loop has
    /// one. dxil-spirv's structurizer never finished on a compute program
    /// with such a block. Returns whether any latch was split.
    fn split_shared_latches(&mut self, rpo: &[usize], idom: &[usize]) -> bool {
        let mut changed = false;
        let dominates = |a: usize, mut b: usize| loop {
            if a == b {
                return true;
            }
            if b == 0 || idom[b] == usize::MAX {
                return false;
            }
            b = idom[b];
        };
        for &u in rpo {
            let Some(Term::CondBr(c, t, f)) = self.blocks[u].term else { continue };
            if t == f || !dominates(t, u) || !dominates(f, u) {
                continue;
            }
            // The outer header dominates the inner one.
            let outer_is_t = dominates(t, f);
            let outer = if outer_is_t { t } else { f };
            let latch = self.new_block();
            self.terminate(latch, Term::Br(outer));
            for p in self.blocks[outer].phis.clone() {
                if let Op::Phi(inc) = &mut self.insts[p as usize].op {
                    for x in inc.iter_mut().filter(|x| x.1 == u) {
                        x.1 = latch;
                    }
                }
            }
            self.blocks[u].term = Some(if outer_is_t {
                Term::CondBr(c, latch, f)
            } else {
                Term::CondBr(c, t, latch)
            });
            changed = true;
        }
        changed
    }

    /// A loop header reached by two or more back edges ("continue" from
    /// two places) gets one latch block they all go through, as DXC's loops
    /// have (LLVM's loop-simplify). dxil-spirv's structurizer never finished
    /// on compute programs with such a header (the title's
    /// irradiance cache shading).
    fn unify_latches(&mut self, rpo: &[usize], preds: &[Vec<usize>], idom: &[usize]) {
        let dominates = |a: usize, mut b: usize| loop {
            if a == b {
                return true;
            }
            if b == 0 || idom[b] == usize::MAX {
                return false;
            }
            b = idom[b];
        };
        for &h in rpo {
            let mut back: Vec<usize> = preds[h].iter().copied().filter(|&u| dominates(h, u)).collect();
            back.sort_unstable();
            back.dedup();
            if back.len() < 2 {
                continue;
            }
            let latch = self.new_block();
            self.terminate(latch, Term::Br(h));
            for p in self.blocks[h].phis.clone() {
                let ty = self.insts[p as usize].ty;
                let Op::Phi(incoming) = self.insts[p as usize].op.clone() else { continue };
                let (round, mut kept): (Vec<_>, Vec<_>) = incoming.into_iter().partition(|x| back.contains(&x.1));
                let Some(&(first, _)) = round.first() else { continue };
                let v = if round.iter().all(|x| x.0 == first) {
                    first
                } else {
                    let q = self.phi(latch, ty);
                    self.set_phi(q, round);
                    q
                };
                kept.push((v, latch));
                self.set_phi(V::Inst(p), kept);
            }
            let to = |b: usize| if b == h { latch } else { b };
            for &u in &back {
                self.blocks[u].term = match self.blocks[u].term {
                    Some(Term::Br(t)) => Some(Term::Br(to(t))),
                    Some(Term::CondBr(c, t, f)) => Some(Term::CondBr(c, to(t), to(f))),
                    other => other,
                };
            }
        }
    }

    /// Reverse postorder from the entry, predecessors, immediate dominators
    /// (Cooper, Harvey and Kennedy; `usize::MAX` for unreachable blocks).
    fn analyze(&self) -> (Vec<usize>, Vec<Vec<usize>>, Vec<usize>) {
        let n = self.blocks.len();
        let succs = |b: usize| successors(self.blocks[b].term);
        let mut seen = vec![false; n];
        let mut post = Vec::new();
        let mut stack = vec![(0usize, 0usize)];
        seen[0] = true;
        while let Some(top) = stack.last_mut() {
            let (b, k) = *top;
            top.1 += 1;
            match succs(b).get(k) {
                Some(&s) if !seen[s] => {
                    seen[s] = true;
                    stack.push((s, 0));
                }
                Some(_) => {}
                None => {
                    post.push(b);
                    stack.pop();
                }
            }
        }
        post.reverse();
        let rpo = post;
        let mut order = vec![usize::MAX; n];
        for (i, &b) in rpo.iter().enumerate() {
            order[b] = i;
        }
        let mut preds = vec![Vec::new(); n];
        for &b in &rpo {
            for &s in succs(b).iter() {
                preds[s].push(b);
            }
        }
        let mut idom = vec![usize::MAX; n];
        idom[0] = 0;
        let mut changed = true;
        while changed {
            changed = false;
            for &b in rpo.iter().skip(1) {
                let mut new = usize::MAX;
                for &p in &preds[b] {
                    if idom[p] == usize::MAX {
                        continue;
                    }
                    new = if new == usize::MAX {
                        p
                    } else {
                        let (mut x, mut y) = (p, new);
                        while x != y {
                            while order[x] > order[y] {
                                x = idom[x];
                            }
                            while order[y] > order[x] {
                                y = idom[y];
                            }
                        }
                        x
                    };
                }
                if new != idom[b] {
                    idom[b] = new;
                    changed = true;
                }
            }
        }
        (rpo, preds, idom)
    }

    /// Double-buffered exchange dwords (`LEONIDA_PINGPONG_EXCHANGE`, `lower.rs`): each
    /// instruction of `bank_adds` is `pair + 0`, the first exchange dword of a console wave in
    /// one exchange of its two host waves. It becomes `pair + bank`, where `bank` alternates
    /// between 0 and `stride` at every such instruction along every path (a join at a block
    /// with several predecessors, loop headers included), and the barriers of `trailing_syncs`
    /// (the one after each exchange's loads) are left out.
    ///
    /// Exact: two exchanges that write the same bank have an exchange of the other bank
    /// between them on every path, and the group barrier between that one's stores and its
    /// loads is passed by every thread only after each has read the earlier exchange. That
    /// barrier orders the earlier reads before the later stores, as the barrier left out did.
    /// Every writer of the exchange dwords must be in `bank_adds`, and every exchange's
    /// trailing barrier in `trailing_syncs` only if its base is.
    ///
    /// How many barriers it left out (none where it changed nothing).
    ///
    /// Adapted from skuza-oss/vodka v0.7.2, GPL-3.0-or-later.
    pub(crate) fn ping_pong_exchanges(
        &mut self,
        stride: u32,
        bank_adds: &std::collections::HashSet<u32>,
        trailing_syncs: &std::collections::HashSet<u32>,
    ) -> usize {
        if stride == 0 || bank_adds.is_empty() || self.blocks.is_empty() {
            return 0;
        }
        let (rpo, preds, _) = self.analyze();
        // (an entry block that is also a loop's has no bank to start from)
        if rpo.is_empty() || !preds[0].is_empty() {
            return 0;
        }
        let mut dropped = 0;
        let n = self.blocks.len();
        let i32t = self.int(32);
        let zero = self.i32(0);
        let k_stride = self.i32(stride);
        // The blocks from which an exchange can still be reached (their own included): past
        // the others no bank is read, and their joins get no phi.
        let mut ahead = vec![false; n];
        let mut work: Vec<usize> = (0..n)
            .filter(|&b| self.blocks[b].body.iter().any(|i| bank_adds.contains(i)))
            .collect();
        for &b in &work {
            ahead[b] = true;
        }
        while let Some(b) = work.pop() {
            for &p in &preds[b] {
                if !ahead[p] {
                    ahead[p] = true;
                    work.push(p);
                }
            }
        }
        // The bank at a block's start: 0 at the entry, a join where several edges meet (or a
        // block that is its own predecessor) ahead of an exchange, else its one predecessor's
        // at its end (any value past the last exchange: nothing reads it).
        let mut bank_in: Vec<Option<V>> = vec![None; n];
        let mut bank_out: Vec<Option<V>> = vec![None; n];
        let mut joins = Vec::new();
        for &b in &rpo {
            if b == 0 {
                bank_in[b] = Some(zero);
            } else if preds[b].len() > 1 || preds[b] == [b] {
                bank_in[b] = Some(if ahead[b] {
                    joins.push(b);
                    self.phi(b, i32t)
                } else {
                    zero
                });
            }
        }
        for &b in &rpo {
            let mut bank = match bank_in[b] {
                Some(v) => v,
                None => bank_out[preds[b][0]].expect("a single predecessor comes first in reverse postorder"),
            };
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut kept = Vec::with_capacity(body.len() + 2);
            for id in body {
                if trailing_syncs.contains(&id) {
                    dropped += 1;
                    continue;
                }
                kept.push(id);
                if bank_adds.contains(&id)
                    && let Op::Bin(Bin::Add, pair, _) = self.insts[id as usize].op
                {
                    self.insts[id as usize].op = Op::Bin(Bin::Add, pair, bank);
                    let next = self.insts.len() as u32;
                    self.insts.push(Inst {
                        ty: i32t,
                        op: Op::Bin(Bin::Xor, bank, k_stride),
                    });
                    kept.push(next);
                    bank = V::Inst(next);
                }
            }
            self.blocks[b].body = kept;
            bank_out[b] = Some(bank);
        }
        for b in joins {
            let phi = bank_in[b].expect("a join");
            let incoming = preds[b]
                .iter()
                .map(|&p| (bank_out[p].expect("a reachable predecessor"), p))
                .collect();
            self.set_phi(phi, incoming);
        }
        dropped
    }

    pub fn write(&self) -> Vec<u8> {
        let est_words = self
            .insts
            .len()
            .saturating_mul(4)
            .saturating_add(self.consts.len().saturating_mul(2))
            .saturating_add(self.mds.len().saturating_mul(4))
            .saturating_add(256);
        let mut w = Writer::with_capacity(est_words);
        // Reusable scratch buffer for variable-length records across all blocks.
        let mut r: Vec<u64> = Vec::with_capacity(16);
        w.bytes(b"BC\xC0\xDE");
        w.enter(MODULE_BLOCK, 3);
        w.record(1, &[1]); // VERSION: relative value ids

        // Attribute groups 1-4 and one list per group.
        w.enter(PARAMATTR_GROUP_BLOCK, 3);
        for (id, kinds) in [
            (1, &[18u64, 20][..]),
            (2, &[18]),
            (3, &[18, 21]),
            (4, &[12, 18]),
        ] {
            r.clear();
            r.extend([id, 0xFFFF_FFFF]);
            for &k in kinds {
                r.extend([0, k]);
            }
            w.record(3, &r);
        }
        w.exit();
        w.enter(PARAMATTR_BLOCK, 3);
        for id in 1..=4 {
            w.record(2, &[id]);
        }
        w.exit();

        w.enter(TYPE_BLOCK, 4);
        w.record(1, &[self.types.len() as u64]);
        for t in &self.types {
            match t {
                TypeDef::Void => w.record(2, &[]),
                TypeDef::Float => w.record(3, &[]),
                TypeDef::Double => w.record(4, &[]),
                TypeDef::Int(b) => w.record(7, &[u64::from(*b)]),
                TypeDef::Ptr(p, space) => w.record(8, &[u64::from(p.0), u64::from(*space)]),
                TypeDef::Array(n, e) => w.record(11, &[u64::from(*n), u64::from(e.0)]),
                TypeDef::Struct(name, fields) => {
                    r.clear();
                    r.push(0);
                    r.extend(fields.iter().map(|f| u64::from(f.0)));
                    match name {
                        Some(n) => {
                            w.record_bytes(19, &[], n.as_bytes());
                            w.record(20, &r);
                        }
                        None => w.record(18, &r),
                    }
                }
                TypeDef::Func(ret, params) => {
                    r.clear();
                    r.extend([0, u64::from(ret.0)]);
                    r.extend(params.iter().map(|p| u64::from(p.0)));
                    w.record(21, &r);
                }
            }
        }
        w.exit();

        w.record_bytes(2, &[], b"dxil-ms-dx");
        w.record_bytes(
            3,
            &[],
            b"e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64",
        );
        let first_const = (self.globals.len() + self.funcs.len()) as u64;
        for g in &self.globals {
            // [type, address space << 2 | explicit type | constant, init id
            // + 1, linkage (external 0, internal 3), log2 alignment + 1,
            // section]
            let (constant, init, linkage) = match g.init {
                Some(i) => (1, first_const + u64::from(i) + 1, 3),
                None => (0, 0, 0),
            };
            w.record(
                7,
                &[
                    u64::from(g.ty.0),
                    u64::from(g.space) << 2 | 2 | constant,
                    init,
                    linkage,
                    3,
                    0,
                ],
            );
        }
        for f in &self.funcs {
            // [type, cc, isproto, linkage, paramattr, align, section,
            // visibility, gc, unnamed_addr, prologue, dllstorage, comdat, prefix]
            let attr = f.attr.map_or(0, |a| a as u64);
            w.record(
                8,
                &[
                    u64::from(f.ty.0),
                    0,
                    u64::from(!f.body),
                    0,
                    attr,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
        }

        // Value ids: globals, functions, constants, instructions.
        let globals = self.globals.len() as u32;
        let funcs = globals + self.funcs.len() as u32;
        let const_id = |i: u32| u64::from(funcs + i);
        w.enter(CONSTANTS_BLOCK, 4);
        let mut current = None;
        for (ty, c) in &self.consts {
            if current != Some(*ty) {
                w.record(1, &[u64::from(ty.0)]);
                current = Some(*ty);
            }
            match c {
                Const::Undef => w.record(3, &[]),
                Const::Int(v) => w.record(4, &[signed(*v)]),
                Const::Float(bits) => w.record(6, &[u64::from(*bits)]),
                Const::Aggregate(ids) => {
                    r.clear();
                    r.extend(ids.iter().map(|&i| const_id(i)));
                    w.record(7, &r);
                }
            }
        }
        w.exit();

        // Phis nothing reads are left out (one register per phi makes many).
        let live = self.live();

        // Blocks are laid out in reverse postorder, so every block follows
        // its forward predecessors (drivers take a branch to an earlier
        // block for a loop's back edge).
        let succs = |b: usize| successors(self.blocks[b].term);
        let mut seen = vec![false; self.blocks.len()];
        let mut post = Vec::new();
        let mut stack = vec![(0usize, 0usize)];
        seen[0] = true;
        while let Some(top) = stack.last_mut() {
            let (b, k) = *top;
            top.1 += 1;
            match succs(b).get(k) {
                Some(&s) if !seen[s] => {
                    seen[s] = true;
                    stack.push((s, 0));
                }
                Some(_) => {}
                None => {
                    post.push(b);
                    stack.pop();
                }
            }
        }
        post.reverse();
        let mut pos = vec![u64::MAX; self.blocks.len()];
        for (n, &b) in post.iter().enumerate() {
            pos[b] = n as u64;
        }
        // An empty latch (only a branch back to its loop header) is folded
        // into its one predecessor, so the exiting block is the latch as in
        // DXC's loops; the AMD driver hangs on divergent loops otherwise.
        let mut preds = vec![Vec::new(); self.blocks.len()];
        for &b in &post {
            for &s in succs(b).iter() {
                preds[s].push(b);
            }
        }
        let mut fold = vec![None; self.blocks.len()];
        for &b in &post {
            let blk = &self.blocks[b];
            if let (Some(Term::Br(h)), true, [p]) = (
                blk.term,
                blk.phis.is_empty() && blk.body.is_empty(),
                &preds[b][..],
            ) && pos[h] < pos[b]
                && !succs(*p).contains(&h)
                // Not into the latch of another loop: one block would close
                // two loops (see `split_shared_latches`).
                && !succs(*p).iter().any(|&s| s != b && pos[s] <= pos[*p])
            {
                fold[b] = Some((*p, h));
            }
        }
        let layout: Vec<usize> = post.into_iter().filter(|&b| fold[b].is_none()).collect();
        let mut pos = vec![u64::MAX; self.blocks.len()];
        for (n, &b) in layout.iter().enumerate() {
            pos[b] = n as u64;
        }
        // Branch targets and phi blocks through folded latches.
        let target = |t: usize| fold[t].map_or(pos[t], |(_, h)| pos[h]);
        let from = |b: usize| fold[b].map_or(pos[b], |(p, _)| pos[p]);

        // Instruction value ids, in layout order.
        let base = funcs + self.consts.len() as u32;
        let mut ids = vec![u32::MAX; self.insts.len()];
        let mut next = base;
        for b in layout.iter().map(|&b| &self.blocks[b]) {
            for &i in b.phis.iter().filter(|&&i| live[i as usize]).chain(&b.body) {
                if !self.is_void(self.insts[i as usize].ty) {
                    ids[i as usize] = next;
                    next += 1;
                }
            }
        }
        let abs = |v: V| -> u32 {
            match v {
                V::Global(i) => i,
                V::Func(i) => globals + i,
                V::Const(i) => funcs + i,
                V::Inst(i) => {
                    let id = ids[i as usize];
                    assert_ne!(id, u32::MAX, "use of a void value");
                    id
                }
            }
        };

        w.enter(METADATA_BLOCK, 3);
        for m in &self.mds {
            match m {
                MdDef::Str(s) => w.record_bytes(1, &[], s.as_bytes()),
                MdDef::Value(ty, v) => w.record(2, &[u64::from(ty.0), u64::from(abs(*v))]),
                MdDef::Node(ops) => {
                    r.clear();
                    r.extend(ops.iter().map(|o| o.map_or(0, |m| u64::from(m.0) + 1)));
                    w.record(3, &r);
                }
            }
        }
        for (name, nodes) in &self.named {
            w.record_bytes(4, &[], name.as_bytes());
            r.clear();
            r.extend(nodes.iter().map(|m| u64::from(m.0)));
            w.record(10, &r);
        }
        w.exit();
        // The metadata kinds an LLVM 3.7 module declares, as DXC writes them.
        w.enter(METADATA_BLOCK, 3);
        for (id, kind) in [
            "dbg",
            "tbaa",
            "prof",
            "fpmath",
            "range",
            "tbaa.struct",
            "invariant.load",
            "alias.scope",
            "noalias",
            "nontemporal",
            "llvm.mem.parallel_loop_access",
            "nonnull",
            "dereferenceable",
            "dereferenceable_or_null",
        ]
        .into_iter()
        .enumerate()
        {
            w.record_bytes(6, &[id as u64], kind.as_bytes());
        }
        w.exit();

        w.enter(VALUE_SYMTAB_BLOCK, 4);
        let names = self.globals.iter().map(|g| &g.name);
        for (i, name) in names.chain(self.funcs.iter().map(|f| &f.name)).enumerate() {
            w.record_bytes(1, &[i as u64], name.as_bytes());
        }
        w.exit();

        w.enter(FUNCTION_BLOCK, 4);
        w.record(1, &[layout.len() as u64]);
        let mut inst_id = base;
        for b in layout.iter().map(|&b| &self.blocks[b]) {
            for &i in b.phis.iter().filter(|&&i| live[i as usize]).chain(&b.body) {
                let inst = &self.insts[i as usize];
                let rel = |v: V| {
                    let a = abs(v);
                    assert!(a < inst_id, "forward reference outside a phi");
                    u64::from(inst_id - a)
                };
                match &inst.op {
                    Op::Bin(op, a, b) => w.record(2, &[rel(*a), rel(*b), *op as u64]),
                    Op::Cast(op, v) => w.record(3, &[rel(*v), u64::from(inst.ty.0), *op as u64]),
                    Op::Cmp(p, a, b) => w.record(28, &[rel(*a), rel(*b), u64::from(*p)]),
                    Op::Select(c, t, f) => w.record(29, &[rel(*t), rel(*f), rel(*c)]),
                    Op::Extract(a, idx) => w.record(26, &[rel(*a), u64::from(*idx)]),
                    Op::Call(f, args) => {
                        r.clear();
                        r.extend([0, 1 << 15, u64::from(self.funcs[*f as usize].ty.0)]);
                        r.push(rel(V::Func(*f)));
                        r.extend(args.iter().map(|&a| rel(a)));
                        w.record(34, &r);
                    }
                    Op::Phi(incoming) => {
                        r.clear();
                        r.push(u64::from(inst.ty.0));
                        for &(v, b) in incoming {
                            r.push(signed(i64::from(inst_id) - i64::from(abs(v))));
                            r.push(from(b));
                        }
                        w.record(16, &r);
                    }
                    Op::Gep(ty, p, idx) => {
                        r.clear();
                        r.extend([0, u64::from(ty.0), rel(*p)]);
                        r.extend(idx.iter().map(|&i| rel(i)));
                        w.record(43, &r);
                    }
                    // Alignment 4 (log2 + 1), not volatile.
                    Op::Load(p) => w.record(20, &[rel(*p), u64::from(inst.ty.0), 3, 0]),
                    Op::Store(p, v) => w.record(44, &[rel(*p), rel(*v), 3, 0]),
                    // Sequentially consistent, across threads.
                    Op::AtomicRmw(op, p, v) => {
                        w.record(38, &[rel(*p), rel(*v), *op as u64, 0, 6, 1])
                    }
                    Op::CmpXchg(p, c, n) => {
                        w.record(46, &[rel(*p), rel(*c), rel(*n), 0, 6, 1, 6, 0]);
                    }
                }
                if !self.is_void(inst.ty) {
                    inst_id += 1;
                }
            }
            match b.term.expect("unterminated block") {
                Term::Ret => w.record(10, &[]),
                Term::Br(t) => w.record(11, &[target(t)]),
                Term::CondBr(c, t, f) => {
                    let a = abs(c);
                    assert!(a < inst_id);
                    w.record(11, &[target(t), target(f), u64::from(inst_id - a)]);
                }
            }
        }
        w.exit();
        w.exit();
        w.finish()
    }
}

const MODULE_BLOCK: u64 = 8;
const PARAMATTR_BLOCK: u64 = 9;
const PARAMATTR_GROUP_BLOCK: u64 = 10;
const CONSTANTS_BLOCK: u64 = 11;
const FUNCTION_BLOCK: u64 = 12;
const VALUE_SYMTAB_BLOCK: u64 = 14;
const METADATA_BLOCK: u64 = 15;
const TYPE_BLOCK: u64 = 17;

/// Calls `f` with every value `op` reads, in operand order.
fn for_each_operand(op: &Op, mut f: impl FnMut(V)) {
    match op {
        Op::Bin(_, a, b) | Op::Cmp(_, a, b) | Op::Store(a, b) | Op::AtomicRmw(_, a, b) => {
            f(*a);
            f(*b);
        }
        Op::Cast(_, v) | Op::Extract(v, _) | Op::Load(v) => f(*v),
        Op::Select(a, b, c) | Op::CmpXchg(a, b, c) => {
            f(*a);
            f(*b);
            f(*c);
        }
        Op::Call(_, args) => args.iter().copied().for_each(f),
        Op::Phi(inc) => inc.iter().for_each(|x| f(x.0)),
        Op::Gep(_, p, idx) => {
            f(*p);
            idx.iter().copied().for_each(f);
        }
    }
}

fn map_operands(op: &mut Op, mut f: impl FnMut(&mut V)) {
    match op {
        Op::Bin(_, a, b) | Op::Cmp(_, a, b) | Op::Store(a, b) | Op::AtomicRmw(_, a, b) => {
            f(a);
            f(b);
        }
        Op::Cast(_, v) | Op::Extract(v, _) | Op::Load(v) => f(v),
        Op::Select(a, b, c) | Op::CmpXchg(a, b, c) => {
            f(a);
            f(b);
            f(c);
        }
        Op::Call(_, args) => args.iter_mut().for_each(f),
        Op::Phi(inc) => inc.iter_mut().for_each(|x| f(&mut x.0)),
        Op::Gep(_, p, idx) => {
            f(p);
            idx.iter_mut().for_each(f);
        }
    }
}

/// A block's successors (at most two), without allocating.
struct Succs {
    to: [usize; 2],
    len: usize,
}

impl std::ops::Deref for Succs {
    type Target = [usize];
    fn deref(&self) -> &[usize] {
        &self.to[..self.len]
    }
}

fn successors(term: Option<Term>) -> Succs {
    match term {
        Some(Term::Br(t)) => Succs { to: [t, 0], len: 1 },
        Some(Term::CondBr(_, t, f)) => Succs { to: [t, f], len: 2 },
        _ => Succs { to: [0, 0], len: 0 },
    }
}

/// LLVM's signed VBR operand: magnitude shifted left, sign in bit 0.
fn signed(v: i64) -> u64 {
    if v >= 0 {
        (v as u64) << 1
    } else {
        (v.unsigned_abs() << 1) | 1
    }
}

/// The bitstream: little-endian 32-bit words filled from bit 0.
#[derive(Default)]
struct Writer {
    words: Vec<u32>,
    cur: u64,
    bits: u32,
    /// Per open block: abbreviation width, index of its length word.
    stack: Vec<(u32, usize)>,
}

impl Writer {
    fn with_capacity(words: usize) -> Self {
        Self {
            words: Vec::with_capacity(words),
            cur: 0,
            bits: 0,
            stack: Vec::with_capacity(4),
        }
    }

    #[inline]
    fn width(&self) -> u32 {
        self.stack.last().map_or(2, |b| b.0)
    }

    #[inline]
    fn emit(&mut self, v: u64, width: u32) {
        debug_assert!(width <= 32 && (width == 64 || v >> width == 0));
        self.cur |= v << self.bits;
        self.bits += width;
        if self.bits >= 32 {
            self.words.push(self.cur as u32);
            self.cur >>= 32;
            self.bits -= 32;
        }
    }

    #[inline]
    fn vbr(&mut self, mut v: u64, width: u32) {
        let hi = 1u64 << (width - 1);
        if v < hi {
            self.emit(v, width);
            return;
        }
        while v >= hi {
            self.emit((v & (hi - 1)) | hi, width);
            v >>= width - 1;
        }
        self.emit(v, width);
    }

    fn align(&mut self) {
        if self.bits > 0 {
            self.words.push(self.cur as u32);
            self.cur = 0;
            self.bits = 0;
        }
    }

    fn bytes(&mut self, b: &[u8]) {
        for &x in b {
            self.emit(u64::from(x), 8);
        }
    }

    fn enter(&mut self, id: u64, width: u32) {
        self.emit(1, self.width()); // ENTER_SUBBLOCK
        self.vbr(id, 8);
        self.vbr(u64::from(width), 4);
        self.align();
        self.words.push(0);
        self.stack.push((width, self.words.len()));
    }

    fn exit(&mut self) {
        self.emit(0, self.width()); // END_BLOCK
        self.align();
        let (_, start) = self.stack.pop().expect("open block");
        self.words[start - 1] = (self.words.len() - start) as u32;
    }

    /// An unabbreviated record.
    fn record(&mut self, code: u64, ops: &[u64]) {
        self.emit(3, self.width());
        self.vbr(code, 6);
        self.vbr(ops.len() as u64, 6);
        for &o in ops {
            self.vbr(o, 6);
        }
    }

    /// An unabbreviated record with `prefix` operands followed by raw bytes
    /// encoded as VBR6 operands (bit-exact with `chars()` without allocating).
    fn record_bytes(&mut self, code: u64, prefix: &[u64], bytes: &[u8]) {
        self.emit(3, self.width());
        self.vbr(code, 6);
        self.vbr((prefix.len() + bytes.len()) as u64, 6);
        for &o in prefix {
            self.vbr(o, 6);
        }
        for &b in bytes {
            self.vbr(u64::from(b), 6);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        self.align();
        let mut out = Vec::with_capacity(self.words.len() * 4);
        for &w in &self.words {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // amd-only: begin

    /// Empty blocks that only branch on go, and the joins after name the block before; one
    /// beside an edge straight into its target stays, as that block cannot give the join two
    /// values.
    #[test]
    fn empty_edges_into_a_join_are_left_out() {
        let mut m = Module::default();
        let (i32t, void) = (m.int(32), m.void());
        let f_ty = m.func_ty(i32t, vec![i32t, i32t]);
        let f = m.function("dx.op.synthetic", f_ty, Some(Attr::ReadNone), false);
        let main_ty = m.func_ty(void, vec![]);
        m.function("main", main_ty, None, true);
        let [entry, empty, full, after, join, beside, end] = std::array::from_fn(|_| m.new_block());
        let (zero, one) = (m.i32(0), m.i32(1));
        let c = m.cmp(entry, pred::EQ, zero, one);
        m.terminate(entry, Term::CondBr(c, empty, full));
        m.terminate(empty, Term::Br(join));
        let x = m.call(full, f, vec![zero, one]);
        m.terminate(full, Term::Br(after));
        m.terminate(after, Term::Br(join));
        let first = m.phi(join, i32t);
        m.set_phi(first, vec![(zero, empty), (x, after)]);
        m.terminate(join, Term::CondBr(c, beside, end));
        m.terminate(beside, Term::Br(end));
        let second = m.phi(end, i32t);
        m.set_phi(second, vec![(first, beside), (one, join)]);
        m.call(end, f, vec![second, first]);
        m.terminate(end, Term::Ret);
        m.skip_empty_edges();
        let to = |m: &Module, b: usize| successors(m.blocks[b].term).to_vec();
        assert_eq!([to(&m, entry), to(&m, full)], [vec![join, full], vec![join]]);
        assert_eq!([to(&m, join), to(&m, beside)], [vec![beside, end], vec![end]]);
        let from = |m: &Module, phi: V| -> Vec<usize> {
            let V::Inst(i) = phi else { panic!("a join is an instruction") };
            let Op::Phi(incoming) = &m.insts[i as usize].op else { panic!("a join") };
            incoming.iter().map(|&(_, b)| b).collect()
        };
        assert_eq!([from(&m, first), from(&m, second)], [vec![entry, full], vec![beside, join]]);
        let _ = m.write();
    }
    // amd-only: end

    #[test]
    fn writer_record_bytes_and_finish_match_reference() {
        let payloads: &[(&[u64], &[u8])] = &[
            (&[], b""),
            (&[], b"dxil-ms-dx"),
            (&[0], b"dbg"),
            (&[42, 999], b"dx.op.rawBufferLoad.i32"),
            (
                &[],
                b"e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64",
            ),
        ];
        for &(prefix, bytes) in payloads {
            let mut w_new = Writer::with_capacity(16);
            w_new.enter(MODULE_BLOCK, 3);
            w_new.record_bytes(6, prefix, bytes);
            w_new.exit();
            let got = w_new.finish();

            let mut w_ref = Writer::default();
            w_ref.enter(MODULE_BLOCK, 3);
            let mut ops = prefix.to_vec();
            ops.extend(bytes.iter().map(|&b| u64::from(b)));
            w_ref.record(6, &ops);
            w_ref.exit();
            w_ref.align();
            let expected: Vec<u8> = w_ref.words.iter().flat_map(|w| w.to_le_bytes()).collect();
            assert_eq!(got, expected);
        }
    }

    #[test]
    fn primitive_type_cache_preserves_insertion_order_and_single_latches() {
        let mut m = Module::default();
        let f = m.float();
        let i32t = m.int(32);
        let i1t = m.int(1);
        let i8t = m.int(8);
        let void = m.void();
        assert_eq!(m.types, vec![TypeDef::Float, TypeDef::Int(32), TypeDef::Int(1), TypeDef::Int(8), TypeDef::Void]);
        assert_eq!(m.float(), f);
        assert_eq!(m.int(32), i32t);
        assert_eq!(m.int(1), i1t);
        assert_eq!(m.int(8), i8t);
        assert_eq!(m.void(), void);

        // Nested loop with shared latch (triggers split_shared_latches + unify_latches).
        let fty = m.func_ty(void, vec![]);
        m.ptr(fty);
        let _main = m.function("main", fty, None, true);
        let entry = m.new_block();
        let outer = m.new_block();
        let inner = m.new_block();
        let latch = m.new_block();
        let exit = m.new_block();
        let zero = m.i32(0);
        let one = m.i32(1);
        let p_outer = m.phi(outer, i32t);
        let p_inner = m.phi(inner, i32t);
        let next = m.bin(latch, Bin::Add, p_inner, one);
        let c1 = m.cmp(latch, pred::IULT, next, one);
        let c2 = m.cmp(outer, pred::EQ, p_outer, zero);
        m.terminate(entry, Term::Br(outer));
        m.terminate(outer, Term::CondBr(c2, inner, exit));
        m.terminate(inner, Term::Br(latch));
        m.terminate(latch, Term::CondBr(c1, inner, outer));
        m.terminate(exit, Term::Ret);
        m.set_phi(p_outer, vec![(zero, entry), (next, latch)]);
        m.set_phi(p_inner, vec![(p_outer, outer), (next, latch)]);

        m.single_latches();
        let bytes = m.write();
        assert!(bytes.starts_with(b"BC\xC0\xDE"));
    }
    /// A hand-made module for `ping_pong_exchanges` (`LEONIDA_PINGPONG_EXCHANGE`): exchanges
    /// as the lowering makes them (`pair + 0`, a store, a barrier, a load, a trailing barrier).
    struct Exchanges {
        m: Module,
        adds: std::collections::HashSet<u32>,
        trailing: std::collections::HashSet<u32>,
        kept: std::collections::HashSet<u32>,
        pair: V,
        zero: V,
        touch: V,
        barrier: V,
    }

    const PAIR: u32 = 8;
    const STRIDE: u32 = 4;

    impl Exchanges {
        fn new() -> Self {
            let mut m = Module::default();
            let i32t = m.int(32);
            let void = m.void();
            let fty = m.func_ty(void, vec![]);
            m.ptr(fty);
            let _main = m.function("main", fty, None, true);
            let touch_ty = m.func_ty(void, vec![i32t]);
            m.ptr(touch_ty);
            let touch = m.function("touch", touch_ty, Some(Attr::NoUnwind), false);
            let barrier = m.function("barrier", fty, Some(Attr::NoDuplicate), false);
            let (pair, zero) = (m.i32(PAIR), m.i32(0));
            let none = std::collections::HashSet::new();
            Exchanges { m, adds: none.clone(), trailing: none.clone(), kept: none, pair, zero, touch, barrier }
        }

        fn blocks<const N: usize>(&mut self) -> [usize; N] {
            std::array::from_fn(|_| self.m.new_block())
        }

        /// An exchange whose base and stores are in `at` and whose barriers and loads are in
        /// `tail` (the lane read's guarded store puts them in two blocks).
        fn exchange_across(&mut self, at: usize, tail: usize) -> u32 {
            let V::Inst(base) = self.m.bin(at, Bin::Add, self.pair, self.zero) else { unreachable!() };
            self.adds.insert(base);
            self.m.call(at, self.touch, vec![V::Inst(base)]);
            let V::Inst(raw) = self.m.call(tail, self.barrier, vec![]) else { unreachable!() };
            self.kept.insert(raw);
            self.m.call(tail, self.touch, vec![V::Inst(base)]);
            let V::Inst(war) = self.m.call(tail, self.barrier, vec![]) else { unreachable!() };
            self.trailing.insert(war);
            base
        }

        fn exchange(&mut self, at: usize) -> u32 {
            self.exchange_across(at, at)
        }

        fn cond(&mut self, at: usize) -> V {
            self.m.cmp(at, pred::EQ, self.pair, self.zero)
        }

        fn ping_pong(&mut self) -> usize {
            let (adds, trailing) = (self.adds.clone(), self.trailing.clone());
            self.m.ping_pong_exchanges(STRIDE, &adds, &trailing)
        }

        /// The bank each exchange takes along `path` (phis by the edge taken).
        fn run(&self, path: &[usize]) -> Vec<(u32, u32)> {
            let m = &self.m;
            let mut vals: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
            let value = |vals: &std::collections::HashMap<u32, u32>, v: V| match v {
                V::Const(i) => match m.consts[i as usize].1 {
                    Const::Int(x) => x as u32,
                    ref c => panic!("{c:?}"),
                },
                V::Inst(i) => *vals.get(&i).unwrap_or_else(|| panic!("%{i} read before it is made")),
                v => panic!("{v:?}"),
            };
            let mut taken = Vec::new();
            let mut prev: Option<usize> = None;
            for (k, &b) in path.iter().enumerate() {
                if let Some(p) = prev {
                    let to = successors(m.blocks[p].term);
                    assert!(to.contains(&b), "no edge {p} -> {b} (step {k})");
                }
                let phis: Vec<(u32, u32)> = m.blocks[b]
                    .phis
                    .iter()
                    .map(|&i| {
                        let Op::Phi(ref inc) = m.insts[i as usize].op else { unreachable!() };
                        let &(v, _) = inc.iter().find(|e| Some(e.1) == prev).expect("an edge taken");
                        (i, value(&vals, v))
                    })
                    .collect();
                vals.extend(phis);
                for &i in &m.blocks[b].body {
                    if let Op::Bin(op, x, y) = m.insts[i as usize].op {
                        let (x, y) = (value(&vals, x), value(&vals, y));
                        let r = match op {
                            Bin::Add => x.wrapping_add(y),
                            Bin::Xor => x ^ y,
                            op => panic!("{op:?}"),
                        };
                        vals.insert(i, r);
                        if self.adds.contains(&i) {
                            taken.push((i, r.wrapping_sub(PAIR)));
                        }
                    }
                }
                prev = Some(b);
            }
            taken
        }

        /// Every trailing barrier gone and every other kept; along `path` the exchanges come in
        /// `order` and take banks 0, `STRIDE`, 0, ... in turn.
        fn check(&self, path: &[usize], order: &[u32]) {
            let left: std::collections::HashSet<u32> =
                self.m.blocks.iter().flat_map(|b| b.body.iter().copied()).collect();
            assert!(self.trailing.iter().all(|t| !left.contains(t)), "a trailing barrier stayed");
            assert!(self.kept.iter().all(|k| left.contains(k)), "a barrier before the loads went");
            let taken = self.run(path);
            assert_eq!(taken.iter().map(|t| t.0).collect::<Vec<_>>(), order, "{path:?}");
            let want: Vec<u32> = (0..taken.len()).map(|k| if k % 2 == 0 { 0 } else { STRIDE }).collect();
            assert_eq!(taken.iter().map(|t| t.1).collect::<Vec<_>>(), want, "{path:?}: {taken:?}");
        }
    }

    /// An exchange in the entry block, two in a loop's body and one after the loop.
    #[test]
    fn ping_pong_exchanges_alternate_banks_on_every_path_and_drop_trailing_barriers() {
        let mut x = Exchanges::new();
        let [entry, header, body, exit] = x.blocks();
        let e0 = x.exchange(entry);
        let e1 = x.exchange(body);
        let e2 = x.exchange(body);
        let e3 = x.exchange(exit);
        let c = x.cond(header);
        x.m.terminate(entry, Term::Br(header));
        x.m.terminate(header, Term::CondBr(c, body, exit));
        x.m.terminate(body, Term::Br(header));
        x.m.terminate(exit, Term::Ret);
        assert_eq!(x.ping_pong(), 4);
        x.check(&[entry, header, exit], &[e0, e3]);
        x.check(&[entry, header, body, header, exit], &[e0, e1, e2, e3]);
        x.check(&[entry, header, body, header, body, header, body, header, exit], &[e0, e1, e2, e1, e2, e1, e2, e3]);
    }

    /// One exchange in a loop's body: the header's bank changes every iteration.
    #[test]
    fn ping_pong_exchanges_alternate_through_a_loop_of_one_exchange() {
        let mut x = Exchanges::new();
        let [entry, header, body, exit] = x.blocks();
        let e0 = x.exchange(entry);
        let e1 = x.exchange(body);
        let e2 = x.exchange(exit);
        let c = x.cond(header);
        x.m.terminate(entry, Term::Br(header));
        x.m.terminate(header, Term::CondBr(c, body, exit));
        x.m.terminate(body, Term::Br(header));
        x.m.terminate(exit, Term::Ret);
        assert_eq!(x.ping_pong(), 3);
        assert_eq!(x.m.blocks[header].phis.len(), 1);
        for n in 0..5 {
            let mut path = vec![entry, header];
            let mut order = vec![e0];
            for _ in 0..n {
                path.extend([body, header]);
                order.push(e1);
            }
            path.push(exit);
            order.push(e2);
            x.check(&path, &order);
        }
    }

    /// An exchange on one side of a diamond: the join takes either bank. A second diamond after
    /// the last exchange gets no phi.
    #[test]
    fn ping_pong_exchanges_join_a_diamond_with_an_exchange_on_one_side() {
        let mut x = Exchanges::new();
        let [entry, left, right, join, a, b, end] = x.blocks();
        let e0 = x.exchange(entry);
        let e1 = x.exchange(left);
        let e2 = x.exchange(join);
        let c = x.cond(entry);
        let c2 = x.cond(join);
        x.m.terminate(entry, Term::CondBr(c, left, right));
        x.m.terminate(left, Term::Br(join));
        x.m.terminate(right, Term::Br(join));
        x.m.terminate(join, Term::CondBr(c2, a, b));
        x.m.terminate(a, Term::Br(end));
        x.m.terminate(b, Term::Br(end));
        x.m.terminate(end, Term::Ret);
        assert_eq!(x.ping_pong(), 3);
        assert_eq!(x.m.blocks[join].phis.len(), 1);
        assert!(x.m.blocks[end].phis.is_empty(), "a phi past the last exchange");
        x.check(&[entry, left, join, a, end], &[e0, e1, e2]);
        x.check(&[entry, right, join, b, end], &[e0, e2]);
    }

    /// Nested loops, with an exchange in the inner body and one in the outer latch.
    #[test]
    fn ping_pong_exchanges_alternate_through_nested_loops() {
        let mut x = Exchanges::new();
        let [entry, outer, inner, body, latch, exit] = x.blocks();
        let e0 = x.exchange(entry);
        let e1 = x.exchange(body);
        let e2 = x.exchange(latch);
        let e3 = x.exchange(exit);
        let (co, ci) = (x.cond(outer), x.cond(inner));
        x.m.terminate(entry, Term::Br(outer));
        x.m.terminate(outer, Term::CondBr(co, inner, exit));
        x.m.terminate(inner, Term::CondBr(ci, body, latch));
        x.m.terminate(body, Term::Br(inner));
        x.m.terminate(latch, Term::Br(outer));
        x.m.terminate(exit, Term::Ret);
        assert_eq!(x.ping_pong(), 4);
        for counts in [vec![], vec![0], vec![1], vec![2, 1], vec![1, 0, 3], vec![3, 3]] {
            let mut path = vec![entry, outer];
            let mut order = vec![e0];
            for &n in &counts {
                path.push(inner);
                for _ in 0..n {
                    path.extend([body, inner]);
                    order.push(e1);
                }
                path.extend([latch, outer]);
                order.push(e2);
            }
            path.push(exit);
            order.push(e3);
            x.check(&path, &order);
        }
    }

    /// An exchange whose base is in one block and whose barriers are in another, behind a
    /// guarded block (the lane read's form), in a loop.
    #[test]
    fn ping_pong_exchanges_follow_an_exchange_split_across_blocks() {
        let mut x = Exchanges::new();
        let [entry, header, at, guarded, tail, exit] = x.blocks();
        let e0 = x.exchange(entry);
        let e1 = x.exchange_across(at, tail);
        let e2 = x.exchange(exit);
        let (c, g) = (x.cond(header), x.cond(at));
        x.m.terminate(entry, Term::Br(header));
        x.m.terminate(header, Term::CondBr(c, at, exit));
        x.m.terminate(at, Term::CondBr(g, guarded, tail));
        x.m.terminate(guarded, Term::Br(tail));
        x.m.terminate(tail, Term::Br(header));
        x.m.terminate(exit, Term::Ret);
        assert_eq!(x.ping_pong(), 3);
        x.check(&[entry, header, at, guarded, tail, header, at, tail, header, exit], &[e0, e1, e1, e2]);
        x.check(&[entry, header, at, tail, header, exit], &[e0, e1, e2]);
    }

    /// An entry block that is also a loop's: nothing changes, every barrier stays.
    #[test]
    fn ping_pong_exchanges_leave_a_module_whose_entry_is_in_a_loop() {
        let mut x = Exchanges::new();
        let [entry, exit] = x.blocks();
        x.exchange(entry);
        x.exchange(exit);
        let c = x.cond(entry);
        x.m.terminate(entry, Term::CondBr(c, entry, exit));
        x.m.terminate(exit, Term::Ret);
        let before: Vec<(Vec<u32>, Vec<u32>)> =
            x.m.blocks.iter().map(|b| (b.phis.clone(), b.body.clone())).collect();
        let ops: Vec<String> = x.m.insts.iter().map(|i| format!("{:?}", i.op)).collect();
        assert_eq!(x.ping_pong(), 0);
        let after: Vec<(Vec<u32>, Vec<u32>)> =
            x.m.blocks.iter().map(|b| (b.phis.clone(), b.body.clone())).collect();
        assert_eq!(before, after);
        let ops_after: Vec<String> = x.m.insts.iter().take(ops.len()).map(|i| format!("{:?}", i.op)).collect();
        assert_eq!(ops, ops_after);
    }

    /// `pos` (at least the least normal, never a NaN) says `away` and `no_nan` too: a fact
    /// built with `pos` but not those is refused where facts are built, in debug builds.
    #[test]
    #[cfg(debug_assertions)]
    fn a_fact_pos_without_away_or_no_nan_is_refused() {
        let pos = FloatSign {
            no_minus_zero: false,
            finite_plus: false,
            away: true,
            pos: true,
            no_nan: true,
        };
        assert_eq!(pos.checked(), pos);
        for wrong in [
            FloatSign { away: false, ..pos },
            FloatSign {
                no_nan: false,
                ..pos
            },
        ] {
            let refused = std::panic::catch_unwind(|| wrong.checked());
            assert!(refused.is_err(), "{wrong:?} taken");
        }
    }
}
