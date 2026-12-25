//! The title's compute programs in which a lane needs what another did before, with nothing in the translation that keeps
//! the two in order: see the README. Reads a player's own `known-shaders.bin`; prints hashes and offsets.
// Adapted from a GPL-3.0-or-later port (docs/credits.md): the idea.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use leonida_shader::gfx10::{self, Fields, Operand};
use leonida_shader::ir::{self, Inst, Program, Reg, Value};
use leonida_shader::native::{HwStage, NativeProgram, StageIo};
use leonida_shader::resource::{self, Resources, Role, Source};
use leonida_shader::{Container, FourCC, native_programs, structure};

/// `s_waitcnt_vscnt null, 0`.
const STORES_DONE: u32 = 0xBBFD_0000;

/// What an instruction does to memory other lanes see.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Does {
    reads: bool,
    writes: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum Memory {
    Group,
    /// The views it may be: their descriptors' places.
    View(Vec<String>),
}

struct Access {
    at: (usize, usize),
    offset: usize,
    name: &'static str,
    does: Does,
    memory: Memory,
    /// The values its address is made of, with what the instruction adds; whether lanes have their own; and the
    /// address where it is a constant.
    address: (Vec<Value>, Vec<u32>),
    own: bool,
    fixed: Option<u32>,
}

/// One place found.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Found {
    kind: &'static str,
    from: usize,
    to: usize,
    names: [&'static str; 2],
}

fn does(inst: &Inst) -> Option<Does> {
    let name = inst.name();
    let atomic = name.contains("atomic");
    match inst.fields {
        Fields::Image { .. } | Fields::Buffer { .. } => {
            let store = name.contains("store");
            let load = name.starts_with("image_load") || name.starts_with("buffer_load") || name.starts_with("tbuffer_load");
            (store || load || atomic).then_some(Does { reads: load || atomic, writes: store || atomic })
        }
        Fields::Ds { gds: false, .. } if !name.contains("permute") && !name.starts_with("ds_swizzle") => {
            Some(Does { reads: !name.starts_with("ds_write"), writes: !name.starts_with("ds_read") })
        }
        _ => None,
    }
}

fn regs(operand: &Operand) -> Vec<Reg> {
    match *operand {
        Operand::Scalar { code, dwords } => (code..code.saturating_add(dwords)).map(Reg::S).collect(),
        Operand::Vector { reg, dwords } => (reg..reg.saturating_add(dwords)).map(Reg::V).collect(),
        _ => Vec::new(),
    }
}

/// Of each value: the instruction or join that makes it.
enum Made<'a> {
    Inst(&'a Inst),
    Join(&'a [Value]),
}

/// What the program's values are.
struct Values<'a> {
    made: HashMap<Value, Made<'a>>,
    /// Those lanes have their own of.
    own: HashSet<Value>,
}

impl<'a> Values<'a> {
    fn of(p: &'a Program) -> Self {
        let mut made = HashMap::new();
        for b in &p.blocks {
            made.extend(b.phis.iter().map(|j| (j.value, Made::Join(&j.args))));
            made.extend(b.insts.iter().flat_map(|i| i.writes.iter().map(move |w| (w.1, Made::Inst(i)))));
        }
        let mut own: HashSet<Value> = p.inputs.iter().filter(|i| matches!(i.0, Reg::V(_))).map(|i| i.1).collect();
        // Vector registers alone hold a lane's own; a value made of none is alike in all.
        let is_own = |own: &HashSet<Value>, m: &Made| match m {
            Made::Inst(i) => i.name().starts_with("v_mbcnt") || i.reads.iter().any(|r| matches!(r.0, Reg::V(_)) && own.contains(&r.1)),
            Made::Join(args) => args.iter().any(|a| own.contains(a)),
        };
        let vectors: HashSet<Value> = p
            .blocks
            .iter()
            .flat_map(|b| {
                let joins = b.phis.iter().filter(|j| matches!(j.reg, Reg::V(_))).map(|j| j.value);
                joins.chain(b.insts.iter().flat_map(|i| &i.writes).filter(|w| matches!(w.0, Reg::V(_))).map(|w| w.1))
            })
            .collect();
        loop {
            let more: Vec<Value> = vectors.iter().copied().filter(|v| !own.contains(v) && is_own(&own, &made[v])).collect();
            if more.is_empty() {
                break;
            }
            own.extend(more);
        }
        Self { made, own }
    }

    /// The number a value always is.
    fn fixed(&self, v: Value) -> Option<u32> {
        let Some(Made::Inst(i)) = self.made.get(&v) else { return None };
        if !matches!(i.name(), "v_mov_b32" | "s_mov_b32") {
            return None;
        }
        let of = |o: &Operand| match *o {
            Operand::Const(c @ 128..=192) => Some(u32::from(c) - 128),
            Operand::Const(c @ 193..=208) => Some((192 - i32::from(c)) as u32),
            Operand::Literal(l) => Some(l),
            _ => None,
        };
        match &i.fields {
            Fields::Valu(f) => of(f.src.first()?).or_else(|| self.fixed(i.reads.first()?.1)),
            Fields::Sop { src, .. } => of(src.first()?),
            _ => None,
        }
    }
}

/// The views a descriptor may be, each by where the root signature gives it.
fn views(source: &Source, res: &Resources) -> Vec<String> {
    let place = |s: &Source| match s {
        Source::Loaded { load, first } | Source::Fetched { load, first } => {
            let of = res.scalar.iter().find(|s| s.0 == *load).map(|s| s.1);
            of.map_or_else(|| format!("{s:?}"), |a| format!("{}+{}+{:?}", a.param, a.offset + 4 * u32::from(*first), a.dynamic))
        }
        Source::Built { address, .. } => format!("built {}+{}+{:?}", address.param, address.offset, address.dynamic),
        s => format!("{s:?}"),
    };
    source.leaves().into_iter().map(place).collect()
}

fn accesses(p: &Program, res: &Resources) -> Vec<Access> {
    let values = Values::of(p);
    let mut out = Vec::new();
    for (b, block) in p.blocks.iter().enumerate() {
        for (i, inst) in block.insts.iter().enumerate() {
            let Some(does) = does(inst) else { continue };
            let (operands, adds): (Vec<&Operand>, Vec<u32>) = match &inst.fields {
                Fields::Image { addr, .. } => (addr.iter().collect(), Vec::new()),
                Fields::Buffer { addr, soffset, offset, offen, idxen, .. } => {
                    let used = if *offen || *idxen { vec![addr, soffset] } else { vec![soffset] };
                    (used, vec![u32::from(*offset), u32::from(*offen) + 2 * u32::from(*idxen)])
                }
                Fields::Ds { addr, offset0, offset1, .. } => {
                    (addr.iter().collect(), vec![u32::from(*offset0) + 256 * u32::from(*offset1)])
                }
                _ => continue,
            };
            let read: Vec<Value> = operands.iter().flat_map(|o| regs(o)).filter_map(|r| inst.read(r)).collect();
            let memory = match inst.fields {
                Fields::Ds { .. } => Memory::Group,
                _ => {
                    let of = res.descriptors.iter().find(|d| d.site == (b, i) && d.role == Role::Resource);
                    Memory::View(of.map_or_else(|| vec!["?".into()], |d| views(&d.source, res)))
                }
            };
            let one = matches!(memory, Memory::Group) && !inst.name().contains("2");
            out.push(Access {
                at: (b, i),
                offset: inst.machine.offset,
                name: inst.name(),
                does,
                memory,
                // (A register set under a mask keeps the other lanes' value: a constant is one all the same.)
                own: read.iter().any(|&v| values.own.contains(&v) && values.fixed(v).is_none()),
                fixed: if one { read.first().and_then(|&v| values.fixed(v)).map(|v| v + adds[0]) } else { None },
                address: (read, adds),
            });
        }
    }
    out
}

impl Access {
    /// Whether a lane may touch with this what another touches with `other`.
    fn meets(&self, other: &Access) -> bool {
        let one = match (&self.memory, &other.memory) {
            (Memory::Group, Memory::Group) => true,
            (Memory::View(a), Memory::View(b)) => a.iter().any(|v| b.contains(v)),
            _ => false,
        };
        let apart = matches!((self.fixed, other.fixed), (Some(a), Some(b)) if a != b);
        // The very address, one of each lane's own: another lane has another.
        one && !apart && !(self.own && self.address == other.address)
    }
}

/// The waits for stores with no `s_barrier` beside them, which the translation keeps (`LEONIDA_STORE_WAITS`), and the waits
/// for stores and for loads: their offsets.
struct Waits {
    kept: Vec<usize>,
    stores: Vec<usize>,
    loads: Vec<usize>,
}

fn waits(code: &[gfx10::Instruction]) -> Waits {
    let name = |i: usize| code[i].name().unwrap_or("");
    let nothing = |n: &str| n.starts_with("s_waitcnt") || n == "s_nop" || n == "v_nop" || n == "s_inst_prefetch";
    let mut out = Waits { kept: Vec::new(), stores: Vec::new(), loads: Vec::new() };
    for i in 0..code.len() {
        if name(i) == "s_waitcnt_vscnt" {
            out.stores.push(code[i].offset);
            let before = (0..i).rev().map(name).find(|n| !nothing(n));
            let after = (i + 1..code.len()).map(name).find(|n| !nothing(n));
            if code[i].words[..] == [STORES_DONE] && before != Some("s_barrier") && after != Some("s_barrier") {
                out.kept.push(code[i].offset);
            }
        }
        // Vector loads done: bits 0 to 3 and 14 to 15 clear.
        if name(i) == "s_waitcnt" && code[i].words[0] & 0xC00F == 0 {
            out.loads.push(code[i].offset);
        }
    }
    out
}

/// What was passed on a way since an access.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Passed {
    stores_wait: bool,
    loads_wait: bool,
}

/// What a way through a block passes, in order.
#[derive(Clone, Copy)]
enum Event {
    Access(usize),
    /// The whole group waits.
    Meeting,
    StoresWait,
    LoadsWait,
}

/// Each block's events. A block holds what lies from its offset to the next offset a block has.
fn events(p: &Program, all: &[Access], waits: &Waits) -> Vec<Vec<Event>> {
    let mut starts: Vec<usize> = p.blocks.iter().map(|b| b.offset).collect();
    starts.sort_unstable();
    let mut out: Vec<Vec<(usize, Event)>> = Vec::new();
    for block in &p.blocks {
        let end = starts.iter().copied().find(|&at| at > block.offset).unwrap_or(usize::MAX);
        let mut here = Vec::new();
        for (list, event) in [(&waits.kept, Event::Meeting), (&waits.stores, Event::StoresWait), (&waits.loads, Event::LoadsWait)] {
            here.extend(list.iter().filter(|&&at| (block.offset..end).contains(&at)).map(|&at| (at, event)));
        }
        here.extend(block.insts.iter().filter(|i| i.name() == "s_barrier").map(|i| (i.machine.offset, Event::Meeting)));
        out.push(here);
    }
    for (n, a) in all.iter().enumerate() {
        out[a.at.0].push((a.offset, Event::Access(n)));
    }
    let in_order = |mut block: Vec<(usize, Event)>| {
        block.sort_by_key(|e| e.0);
        block.into_iter().map(|e| e.1).collect()
    };
    out.into_iter().map(in_order).collect()
}

/// The accesses a way from access `from` leads to without a meeting of the group between, with what it passed.
fn behind(p: &Program, events: &[Vec<Event>], from: usize, block: usize) -> Vec<(usize, Passed)> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let own = events[block].iter().position(|e| matches!(e, Event::Access(n) if *n == from)).map_or(0, |at| at + 1);
    let mut work = vec![(block, own, Passed { stores_wait: false, loads_wait: false })];
    'ways: while let Some((b, first, mut passed)) = work.pop() {
        for event in &events[b][first..] {
            match *event {
                Event::Access(n) => found.push((n, passed)),
                Event::Meeting => continue 'ways,
                Event::StoresWait => passed.stores_wait = true,
                Event::LoadsWait => passed.loads_wait = true,
            }
        }
        for &next in p.blocks[b].exit.successors().iter() {
            if seen.insert((next, passed)) {
                work.push((next, 0, passed));
            }
        }
    }
    found
}

/// Whether every way to block `to` goes through block `from`.
fn always_ran(p: &Program, from: usize, to: usize) -> bool {
    let (mut seen, mut work) = (HashSet::from([from]), vec![0]);
    while let Some(b) = work.pop() {
        if seen.insert(b) {
            if b == to {
                return false;
            }
            work.extend(p.blocks[b].exit.successors().iter());
        }
    }
    true
}

fn look(native: &NativeProgram) -> Option<Vec<Found>> {
    let StageIo::Cs(cs) = &native.io else { return None };
    let threads = cs.threads.iter().product::<u32>();
    let code = native.patched_code();
    let p = ir::build(&code, native.wave64, native.vgprs).ok()?;
    let st = structure::structure(&p).ok()?;
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).ok()?;
    let waits = waits(&gfx10::decode(&code).ok()?);
    let all = accesses(&p, &res);
    let halves = native.wave64 && threads > 32;
    let mut out = Vec::new();
    let events = events(&p, &all, &waits);
    for (n, from) in all.iter().enumerate() {
        let group = from.memory == Memory::Group;
        // (Between halves, each access to the group's memory has a meeting ahead of it.)
        if threads == 1 || group && (halves || threads > 32) || !group && !halves {
            continue;
        }
        let guarded = st.guards[from.at.0][from.at.1].is_some();
        for (to, passed) in behind(&p, &events, n, from.at.0) {
            let to = &all[to];
            if !from.meets(to) {
                continue;
            }
            let kind = if group {
                let some = guarded || !always_ran(&p, from.at.0, to.at.0);
                let writes = some && from.does.writes && to.does.reads && !from.does.reads;
                writes.then_some(if from.own && to.own { "apart" } else { "branch" })
            } else if from.does.reads && !from.does.writes && to.does.writes && passed.loads_wait {
                Some(if from.own { "beside" } else { "replaced" })
            } else if from.does.writes && to.does.reads && passed.stores_wait {
                Some("stored")
            } else {
                None
            };
            out.extend(kind.map(|kind| Found { kind, from: from.offset, to: to.offset, names: [from.name, to.name] }));
        }
    }
    out.sort();
    out.dedup();
    Some(out)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(folder) = args.first() else {
        eprintln!("lane-order <folder of known-shaders.bin> [names] [all]");
        std::process::exit(2);
    };
    let [names, all] = ["names", "all"].map(|word| args.iter().any(|a| a == word));
    let book = std::fs::read(std::path::Path::new(folder).join("known-shaders.bin")).expect("known-shaders.bin");
    // One after the other: a byte of stage, 32 of key, the size, the container.
    let (mut at, mut programs, mut seen) = (0, Vec::new(), HashSet::new());
    while let Some(head) = book.get(at..at + 37) {
        let size = u32::from_le_bytes(head[33..37].try_into().unwrap()) as usize;
        let hash = u64::from_be_bytes(head[1..9].try_into().unwrap());
        let Some(bytes) = book.get(at + 37..at + 37 + size) else { break };
        at += 37 + size;
        if seen.insert(hash) {
            programs.push((hash, bytes));
        }
    }
    let (next, found, looked, refused) = (AtomicUsize::new(0), Mutex::new(BTreeMap::new()), AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, usize::from).div_ceil(2) {
            let work = || {
                while let Some((hash, bytes)) = programs.get(next.fetch_add(1, Relaxed)) {
                    let part = Container::parse(bytes).ok().and_then(|c| c.part(FourCC::DXIL).map(|p| p.data));
                    let native = part.and_then(|d| native_programs(d).ok()).unwrap_or_default();
                    let Some(native) = native.iter().find(|n| n.stage == HwStage::Cs) else { continue };
                    let Some(places) = look(native) else {
                        refused.fetch_add(1, Relaxed);
                        continue;
                    };
                    looked.fetch_add(1, Relaxed);
                    if !places.is_empty() {
                        found.lock().unwrap().insert(*hash, places);
                    }
                }
            };
            // (Some programs' ways are deep.)
            std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).expect("a thread");
        }
    });
    let found: BTreeMap<u64, Vec<Found>> = found.into_inner().unwrap();
    let (looked, refused) = (looked.into_inner(), refused.into_inner());
    let say = |hash: u64, f: &Found, more: usize| {
        let named = if names { format!("  {} -> {}", f.names[0], f.names[1]) } else { String::new() };
        let more = if more != 0 { format!("  and {more} more") } else { String::new() };
        println!("{hash:016x} {:8} {:#06x} -> {:#06x}{named}{more}", f.kind, f.from, f.to);
    };
    for (&hash, places) in &found {
        for of_kind in places.chunk_by(|a, b| a.kind == b.kind) {
            if all {
                of_kind.iter().for_each(|f| say(hash, f, 0));
            } else {
                say(hash, &of_kind[0], of_kind.len() - 1);
            }
        }
    }
    let of = |kind: &str| found.values().filter(|p| p.iter().any(|f| f.kind == kind)).count();
    println!(
        "{looked} compute programs looked at, {refused} not; {} with a place to read: {} replaced, {} beside, {} stored, {} branch, {} apart",
        found.len(),
        of("replaced"),
        of("beside"),
        of("stored"),
        of("branch"),
        of("apart")
    );
}
