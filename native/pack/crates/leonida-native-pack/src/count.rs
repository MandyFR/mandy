//! `make-pack --count <a pack> [<another>]`: what the translated programs of a pack are made of, by their stage; and with another pack beside it how that
//! one differs. It reads the bitcode as the converter writes it, every record spelled out; a program of ours comes out of Microsoft's compiler, which
//! shortens its records, and is counted as one of ours alone.
//!
//! It counts what is written down, not what a driver makes of it, and every line once however often it runs.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

const HEAD: usize = 16;
const ENTRY: usize = 56;

/// What is counted, in the order of [`Counts`].
pub const KINDS: [&str; 12] = [
    "instructions", "compares", "selects", "joins", "branches", "lanes asked", "constant rows", "buffer reads", "words of them", "texture reads", "views opened",
    "stores",
];
const COMPARES: usize = 1;
const SELECTS: usize = 2;
const JOINS: usize = 3;
const BRANCHES: usize = 4;
const LANES: usize = 5;
const ROWS: usize = 6;
const BUFFERS: usize = 7;
const WORDS: usize = 8;
const TEXTURES: usize = 9;
const VIEWS: usize = 10;
const STORES: usize = 11;

/// How often each of [`KINDS`] stands in a program, or in many.
pub type Counts = [u64; KINDS.len()];

/// The bits of a block of bitcode, from the first on.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// The next `n` bits, 32 at the most.
    fn take(&mut self, n: u32) -> Option<u64> {
        let end = self.at + n as usize;
        if end > 8 * self.data.len() {
            return None;
        }
        let from = self.at / 8;
        let mut word = [0; 8];
        let len = (self.data.len() - from).min(8);
        word[..len].copy_from_slice(&self.data[from..from + len]);
        let x = u64::from_le_bytes(word) >> (self.at % 8);
        self.at = end;
        Some(x & ((1 << n) - 1))
    }

    /// A number of `width` bits at a time, of which the highest says that more follow.
    fn number(&mut self, width: u32) -> Option<u64> {
        let (mut x, mut by, more) = (0, 0, 1 << (width - 1));
        loop {
            let part = self.take(width)?;
            x |= (part & (more - 1)).checked_shl(by)?;
            if part & more == 0 {
                return Some(x);
            }
            by += width - 1;
        }
    }

    fn whole_word(&mut self) {
        self.at = self.at.next_multiple_of(32);
    }
}

/// Of a module, what a call is told by.
#[derive(Default)]
struct Module {
    /// Per type: whether it is `void`, and of a function's type what it returns.
    void: Vec<bool>,
    returns: Vec<Option<usize>>,
    /// The values before the first instruction: globals, functions and constants.
    values: u64,
    /// Integer constants, by the value's number.
    numbers: BTreeMap<u64, u64>,
    names: BTreeMap<u64, String>,
    /// Where the body of the program begins, and the length of an entry's first number there.
    body: Option<(usize, u32)>,
}

const MODULE: u64 = 8;
const CONSTANTS: u64 = 11;
const FUNCTION: u64 = 12;
const SYMBOLS: u64 = 14;
const TYPES: u64 = 17;

/// What stands in a program's container. `None` where it is none of the converter's.
pub fn of_program(container: &[u8]) -> Option<Counts> {
    let word = |at: usize| Some(u32::from_le_bytes(*container.get(at..)?.first_chunk()?) as usize);
    let parts = word(28)?;
    let dxil = (0..parts).filter_map(|n| word(32 + 4 * n)).find(|&at| container.get(at..at + 4) == Some(b"DXIL"))? + 8;
    let (from, size) = (dxil + 8 + word(dxil + 16)?, word(dxil + 20)?);
    let code = container.get(from..from.checked_add(size)?)?.strip_prefix(b"BC\xC0\xDE")?;
    let mut bits = Bits { data: code, at: 0 };
    let mut module = Module::default();
    (bits.take(2)? == 1).then_some(())?;
    module.block(&mut bits, None)?;
    let (at, width) = module.body?;
    bits.at = at;
    module.count(&mut bits, width)
}

impl Module {
    /// Goes through the block that begins here, and those in it; `in_it` says which one is around.
    fn block(&mut self, bits: &mut Bits<'_>, in_it: Option<u64>) -> Option<()> {
        let id = bits.number(8)?;
        let width = bits.number(4)? as u32;
        bits.whole_word();
        let words = bits.take(32)? as usize;
        let end = bits.at + 32 * words;
        if in_it == Some(MODULE) && id == FUNCTION {
            self.body = Some((bits.at, width));
        }
        // (Constants stand behind the globals and functions, which the module names before them.)
        if !matches!(id, MODULE | CONSTANTS | SYMBOLS | TYPES) {
            bits.at = end;
            return Some(());
        }
        let mut integers = false;
        loop {
            match bits.take(width)? {
                0 => {
                    bits.whole_word();
                    return Some(());
                }
                1 => self.block(bits, Some(id))?,
                3 => {
                    let (code, count) = (bits.number(6)?, bits.number(6)?);
                    let ops = (0..count).map(|_| bits.number(6)).collect::<Option<Vec<_>>>()?;
                    match (id, code) {
                        // (A global, a function.)
                        (MODULE, 7 | 8) => self.values += 1,
                        // (How many types there are, the name of the next.)
                        (TYPES, 1 | 19) => {}
                        (TYPES, _) => {
                            self.void.push(code == 2);
                            self.returns.push((code == 21).then(|| ops[1] as usize));
                        }
                        // (The type of those that follow.)
                        (CONSTANTS, 1) => integers = true,
                        (CONSTANTS, _) => {
                            if let (4, true, Some(&x)) = (code, integers, ops.first()) {
                                let x = if x & 1 == 0 { x >> 1 } else { (x >> 1).wrapping_neg() };
                                self.numbers.insert(self.values, x);
                            }
                            self.values += 1;
                        }
                        (SYMBOLS, 1) => {
                            let (value, name) = ops.split_first()?;
                            self.names.insert(*value, name.iter().map(|&b| b as u8 as char).collect());
                        }
                        _ => {}
                    }
                }
                _ => return None,
            }
        }
    }

    /// The instructions of the program's body, from `bits` on.
    fn count(&self, bits: &mut Bits<'_>, width: u32) -> Option<Counts> {
        let mut all = Counts::default();
        let mut now = self.values;
        loop {
            match bits.take(width)? {
                0 => return Some(all),
                3 => {}
                _ => return None,
            }
            let (code, count) = (bits.number(6)?, bits.number(6)?);
            let ops = (0..count).map(|_| bits.number(6)).collect::<Option<Vec<_>>>()?;
            // (How many blocks there are.)
            if code == 1 {
                continue;
            }
            all[0] += 1;
            let mut silent = matches!(code, 10 | 11 | 44);
            match code {
                11 => all[BRANCHES] += u64::from(count == 3),
                16 => all[JOINS] += 1,
                28 => all[COMPARES] += 1,
                29 => all[SELECTS] += 1,
                34 => {
                    silent = self.returns.get(*ops.get(2)? as usize)?.is_some_and(|ty| self.void.get(ty) == Some(&true));
                    let name = self.names.get(&now.checked_sub(*ops.get(3)?)?)?.strip_prefix("dx.op.")?;
                    let is = |these: &[&str]| these.iter().any(|this| name.starts_with(this));
                    if is(&["wave", "quad"]) {
                        all[LANES] += 1;
                    } else if is(&["cbufferLoad"]) {
                        all[ROWS] += 1;
                    } else if is(&["rawBufferLoad", "bufferLoad"]) {
                        all[BUFFERS] += 1;
                        // (The words it asks for: of a raw read alone they are named.)
                        let mask = ops.get(8).filter(|_| name.starts_with("raw")).and_then(|&back| self.numbers.get(&now.checked_sub(back)?));
                        all[WORDS] += mask.map_or(4, |mask| u64::from((mask & 15).count_ones()));
                    } else if is(&["sample", "textureLoad", "textureGather"]) && !is(&["sampleIndex"]) {
                        all[TEXTURES] += 1;
                    } else if is(&["createHandle"]) {
                        all[VIEWS] += 1;
                    } else if is(&["rawBufferStore", "bufferStore", "textureStore", "atomic"]) {
                        all[STORES] += 1;
                    }
                }
                _ => {}
            }
            now += u64::from(!silent);
        }
    }
}

/// Where a program of a pack stands: its code's length and place.
type Places = BTreeMap<(u64, u8, u8), (usize, u64)>;

fn places(file: &mut std::fs::File) -> std::io::Result<Places> {
    let mut head = [0; HEAD];
    file.read_exact(&mut head)?;
    if head[..8] != crate::TAG[..] {
        return Err(std::io::Error::other("no pack"));
    }
    let mut list = vec![0; ENTRY * u32::from_le_bytes(*head[8..].first_chunk().expect("four")) as usize];
    file.read_exact(&mut list)?;
    // (Its bindings stand in front of it.)
    let of = |e: &[u8]| {
        let hash = u64::from_le_bytes(*e.first_chunk().expect("eight"));
        let [len, bindings] = [12, 48].map(|at| u32::from_le_bytes(*e[at..].first_chunk().expect("four")));
        let at = u64::from_le_bytes(*e[16..].first_chunk().expect("eight"));
        ((hash, e[8], e[9]), (len as usize, at + u64::from(bindings)))
    };
    Ok(list.chunks_exact(ENTRY).map(of).collect())
}

fn code(file: &mut std::fs::File, (len, at): (usize, u64)) -> std::io::Result<Vec<u8>> {
    let mut code = vec![0; len];
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(&mut code)?;
    Ok(code)
}

/// What is said of the programs of one stage.
#[derive(Clone, Copy, Default)]
struct Stage {
    /// Those counted, and those that are ours.
    programs: u64,
    ours: u64,
    /// Of both, those that are others in the second pack.
    others: u64,
    counts: [Counts; 2],
}

const STAGES: [&str; 5] = ["quad", "vertex", "pixel", "compute", "mesh"];

/// What `--count` says of the usual forms of a pack, or of two.
pub fn report(packs: &[&Path], threads: usize) -> std::io::Result<String> {
    let open = |path: &Path| std::fs::File::open(path).map_err(|e| std::io::Error::other(format!("{}: {e}", path.display())));
    let lists = packs.iter().map(|path| places(&mut open(path)?)).collect::<Result<Vec<_>, _>>()?;
    let wanted: Vec<_> = lists[0].keys().copied().filter(|k| k.2 == crate::USUAL && lists.iter().all(|l| l.contains_key(k))).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || -> std::io::Result<([Stage; 5], Vec<((u64, u8, u8), [u64; 2])>)> {
        let mut files = packs.iter().map(|path| open(path)).collect::<Result<Vec<_>, _>>()?;
        let (mut stages, mut changed) = ([Stage::default(); 5], Vec::new());
        while let Some(key) = wanted.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let codes = files.iter_mut().zip(&lists).map(|(file, list)| code(file, list[key])).collect::<Result<Vec<_>, _>>()?;
            let stage = &mut stages[usize::from(key.1).min(4)];
            let other = codes.iter().any(|c| *c != codes[0]);
            stage.others += u64::from(other);
            let counts: Option<Vec<Counts>> = codes.iter().map(|c| of_program(c)).collect();
            let Some(counts) = counts else {
                stage.ours += 1;
                continue;
            };
            stage.programs += 1;
            for (all, one) in stage.counts.iter_mut().zip(&counts) {
                all.iter_mut().zip(one).for_each(|(all, one)| *all += one);
            }
            if other {
                changed.push((*key, [counts[0][0], counts[1][0]]));
            }
        }
        Ok((stages, changed))
    };
    let parts = std::thread::scope(|scope| {
        let all: Vec<_> = (0..threads.max(1)).map(|_| scope.spawn(work)).collect();
        all.into_iter().map(|one| one.join().unwrap_or_else(|_| Err(std::io::Error::other("a thread gave up")))).collect::<Result<Vec<_>, _>>()
    })?;
    let (mut stages, mut changed) = ([Stage::default(); 6], Vec::new());
    for (part, others) in parts {
        changed.extend(others);
        for (n, one) in part.iter().enumerate() {
            for all in [n, 5] {
                let all = &mut stages[all];
                all.programs += one.programs;
                all.ours += one.ours;
                all.others += one.others;
                for (all, one) in all.counts.iter_mut().zip(&one.counts) {
                    all.iter_mut().zip(one).for_each(|(all, one)| *all += one);
                }
            }
        }
    }
    let mut said = String::new();
    for (stage, name) in stages.iter().zip(STAGES.iter().chain(&["all"])).filter(|s| s.0.programs > 0) {
        let _ = write!(said, "{name}: {} programs counted, {} of ours not", stage.programs, stage.ours);
        if packs.len() > 1 {
            let _ = write!(said, "; {} others in the second", stage.others);
        }
        let _ = writeln!(said);
        for (kind, name) in KINDS.iter().enumerate() {
            let [was, is] = stage.counts.map(|c| c[kind]);
            let _ = if packs.len() > 1 {
                writeln!(said, "  {name:14} {was:>10} {is:>10} {:+7.2} %", 100.0 * (is as f64 - was as f64) / was.max(1) as f64)
            } else {
                writeln!(said, "  {name:14} {was:>10}")
            };
        }
    }
    if packs.len() > 1 {
        changed.sort_unstable_by_key(|&(key, [was, is])| (is as i64 - was as i64, key));
        let line = |said: &mut String, &((hash, stage, _), [was, is]): &((u64, u8, u8), [u64; 2])| {
            let _ = writeln!(said, "  {hash:016x} {} {was} -> {is}", STAGES[usize::from(stage).min(4)]);
        };
        let longer = changed.iter().filter(|c| c.1[1] > c.1[0]).count();
        let _ = writeln!(said, "{longer} programs are longer, {} shorter", changed.iter().filter(|c| c.1[1] < c.1[0]).count());
        changed.iter().take(12).for_each(|c| line(&mut said, c));
        let _ = writeln!(said, "  ...");
        changed.iter().skip(changed.len().saturating_sub(12).max(12)).for_each(|c| line(&mut said, c));
    }
    Ok(said)
}
