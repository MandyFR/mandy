//! The title's programs (`known-shaders.bin`, as a run writes it) translated in each float mode
//! (`leonida_shader::emit::FastMath`): how many come out otherwise than in `0`, the zero tests of
//! legacy products left, the operations left to the host's compiler, the bytes of DXIL, what does
//! not translate and, with `LEONIDA_TEST_VALIDATE=1`, what `dxil.dll` refuses, by stage (a compute
//! program with ray queries counts as one that traces rays). Numbers and program hashes only.
//! Fails when a mode loses a translation or a valid one.
//!
//! Ignored: it needs a book. `LEONIDA_TEST_BOOK=<folder of the book>`, optionally
//! `LEONIDA_TEST_JOBS=<threads>` (4), `LEONIDA_TEST_VALIDATE=1`, `LEONIDA_TEST_NVIDIA=1` (the host
//! taken as an NVIDIA card with waves of 32 and 16-bit operations of its own) and
//! `LEONIDA_TEST_OUT=<file>` (a line per program: its hash, its stage, its legacy products, and for
//! each mode the zero tests, the sums and products, those left to the host's compiler, the multiply
//! adds, the bytes and the start of the BLAKE3 of its DXIL).
//!
//! What a player makes again: the pipelines of the book (`known-pipelines.bin`,
//! `learned-pipelines.bin`) with a program that comes out otherwise, but for the programs that have
//! a replacement in the folder `LEONIDA_TEST_REPLACED` names. And that a mode is what a run had:
//! `LEONIDA_TEST_KEPT=<folders>` (separated by `;`, each `cache/shaders/translator-...` of a run)
//! counts the translations of each mode found there byte for byte; the run's own limits go with it,
//! `LEONIDA_TEST_VIEW_LIMITS=<null slot>,<end of the title's slots>`, and the replacements in use
//! with `LEONIDA_TEST_REPLACED`.
//! `cargo test -p leonida-shader --release --test fast_math_book -- --ignored --nocapture`.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use leonida_shader::Container;
use leonida_shader::emit::validator::Validator;
use leonida_shader::emit::{self, FastMath, float_counts};

const MODES: [(&str, FastMath); 3] = [("0", FastMath::Exact), ("flm3", FastMath::Flm3), ("full", FastMath::Full)];

/// The containers of `known-shaders.bin` with their stage and key: stage, key, size, the container.
fn shaders(book: &Path) -> Vec<(u8, [u8; 32], Vec<u8>)> {
    let data = std::fs::read(book.join("known-shaders.bin")).expect("known-shaders.bin");
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut at = 0;
    while at + 37 <= data.len() {
        let size = u32::from_le_bytes(data[at + 33..at + 37].try_into().unwrap()) as usize;
        let Some(container) = data.get(at + 37..at + 37 + size) else { break };
        if seen.insert(blake3::hash(container)) {
            out.push((data[at], data[at + 1..at + 33].try_into().unwrap(), container.to_vec()));
        }
        at += 37 + size;
    }
    out
}

/// The programs' keys of each pipeline of the book.
fn pipelines(book: &Path) -> Vec<Vec<[u8; 32]>> {
    let mut out = Vec::new();
    for name in ["known-pipelines.bin", "learned-pipelines.bin"] {
        let Ok(data) = std::fs::read(book.join(name)) else { continue };
        let mut at = 0;
        while let Some(size) = data.get(at..at + 4) {
            let size = u32::from_le_bytes(size.try_into().unwrap()) as usize;
            let Some(e) = data.get(at + 4..at + 4 + size) else { break };
            let mut programs = Vec::new();
            let mut p = 17;
            for _ in 0..e.get(16).copied().unwrap_or(0) {
                let Some(head) = e.get(p..p + 33) else { break };
                programs.push(head[1..33].try_into().unwrap());
                p += 33 + if head[0] & 0x80 != 0 { 4 } else { 0 };
            }
            out.push(programs);
            at += 4 + size;
        }
    }
    out
}

/// The BLAKE3 of the DXIL of every translation a run kept in the folder of its translator.
fn kept(folder: &Path) -> HashSet<blake3::Hash> {
    let mut out = HashSet::new();
    for inner in std::fs::read_dir(folder).expect("a translator's folder").flatten() {
        let Ok(files) = std::fs::read_dir(inner.path()) else { continue };
        for file in files.flatten() {
            // `VSH1`, the stage, the length, the DXIL.
            let Ok(entry) = std::fs::read(file.path()) else { continue };
            if entry.get(..4) != Some(b"VSH1") {
                continue;
            }
            let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            out.extend(entry.get(12..12 + size).map(blake3::hash));
        }
    }
    out
}

/// One program in one mode.
struct Made {
    dxil: Vec<u8>,
    stage: String,
    counts: float_counts::FloatCounts,
}

fn made(mode: FastMath, container: &[u8]) -> Result<Made, String> {
    let translate = || std::panic::catch_unwind(|| float_counts::with(|| emit::translate(container)));
    match emit::with_fast_math(mode, translate) {
        Ok((Ok(shader), counts)) => {
            let stage = if counts.ray_queries { "Ray".to_owned() } else { format!("{:?}", shader.stage) };
            Ok(Made { dxil: shader.dxil, stage, counts })
        }
        Ok((Err(e), _)) => Err(e.to_string()),
        Err(_) => Err("a panic".to_owned()),
    }
}

/// The sums of a stage in one mode.
#[derive(Default, Clone, Copy)]
struct Sum {
    programs: usize,
    changed: usize,
    failed: usize,
    refused: usize,
    legacy: u64,
    zero_tests: u64,
    operations: u64,
    fast: u64,
    multiply_adds: u64,
    bytes: u64,
}

#[test]
#[ignore = "needs a book: LEONIDA_TEST_BOOK"]
fn each_float_mode_translates_the_book() {
    let book = std::env::var_os("LEONIDA_TEST_BOOK").expect("LEONIDA_TEST_BOOK");
    let set = |name: &str| std::env::var(name).is_ok_and(|v| v == "1");
    let jobs: usize = std::env::var("LEONIDA_TEST_JOBS").ok().and_then(|j| j.parse().ok()).unwrap_or(4);
    if set("LEONIDA_TEST_NVIDIA") {
        emit::set_host_nvidia(true);
        emit::set_host_max_wave(32);
        emit::set_host_native_16bit(true);
    }
    if let Ok(limits) = std::env::var("LEONIDA_TEST_VIEW_LIMITS") {
        let mut limits = limits.split(',').map(|n| n.trim().parse().expect("a view slot"));
        emit::set_view_heap_limit(limits.next().expect("the null slot"));
        emit::set_view_title_limit(limits.next().expect("the end of the title's slots"));
    }
    let replaced: HashSet<u64> = std::env::var_os("LEONIDA_TEST_REPLACED").map_or_else(HashSet::new, |folder| {
        emit::set_replacements_used();
        let names = std::fs::read_dir(folder).expect("the replacements' folder").flatten();
        names.filter_map(|f| u64::from_str_radix(f.file_name().to_str()?.get(..16)?, 16).ok()).collect()
    });
    let runs: Vec<(String, HashSet<blake3::Hash>)> = std::env::var("LEONIDA_TEST_KEPT").map_or_else(
        |_| Vec::new(),
        |folders| folders.split(';').map(|f| (f.rsplit(['/', '\\']).next().unwrap().to_owned(), kept(Path::new(f)))).collect(),
    );
    let dll = set("LEONIDA_TEST_VALIDATE").then(Validator::default_path).flatten();
    let validate = set("LEONIDA_TEST_VALIDATE");
    let all = shaders(Path::new(&book));
    let next = AtomicUsize::new(0);
    // By stage and mode; and what differs or goes wrong, a line each.
    let sums: Mutex<BTreeMap<String, [Sum; 3]>> = Mutex::default();
    let lines: Mutex<Vec<String>> = Mutex::default();
    // The keys of the programs each mode changes, and each run's translations a mode gives.
    let changed: [Mutex<HashSet<[u8; 32]>>; 3] = Default::default();
    let found: Mutex<Vec<[usize; 3]>> = Mutex::new(vec![[0; 3]; runs.len()]);
    let wrong: Mutex<Vec<String>> = Mutex::default();
    let started = std::time::Instant::now();
    std::thread::scope(|s| {
        for _ in 0..jobs {
            // (a deep program recurses further than a test thread's stack)
            let work = || {
                let mut validator = validate.then(|| Validator::load(dll.as_deref()).expect("dxil.dll"));
                while let Some((stage, key, container)) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    // (the hash the translator and the log name a program by)
                    let hash = Container::parse(container).map_or(0, |c| u64::from_be_bytes(blake3::hash(c.raw).as_bytes()[..8].try_into().unwrap()));
                    let forms = MODES.map(|(_, mode)| made(mode, container));
                    let name = forms.iter().find_map(|f| f.as_ref().ok()).map_or_else(|| format!("stage {stage}"), |m| m.stage.clone());
                    let valid = forms.each_ref().map(|f| match (f, &mut validator) {
                        (Ok(m), Some(v)) => v.validate(&mut m.dxil.clone()).err(),
                        _ => None,
                    });
                    for (k, form) in forms.iter().enumerate() {
                        let Ok(m) = form else { continue };
                        let digest = blake3::hash(&m.dxil);
                        for (n, run) in runs.iter().enumerate() {
                            found.lock().unwrap()[n][k] += usize::from(run.1.contains(&digest));
                        }
                        let otherwise = forms[0].as_ref().map_or(true, |e| e.dxil != m.dxil);
                        if otherwise && !replaced.contains(&hash) {
                            changed[k].lock().unwrap().insert(*key);
                        }
                    }
                    let legacy = forms.iter().find_map(|f| f.as_ref().ok()).map_or(0, |m| m.counts.legacy_products);
                    let mut line = format!("{hash:016x}\t{name}\t{legacy}");
                    {
                        let mut sums = sums.lock().unwrap();
                        let row = sums.entry(name.clone()).or_default();
                        let exact = forms[0].as_ref().ok().map(|m| &m.dxil);
                        for ((sum, form), refused) in row.iter_mut().zip(&forms).zip(&valid) {
                            sum.programs += 1;
                            sum.refused += usize::from(refused.is_some());
                            match form {
                                Ok(m) => {
                                    sum.changed += usize::from(exact != Some(&m.dxil));
                                    sum.legacy += u64::from(m.counts.legacy_products);
                                    sum.zero_tests += u64::from(m.counts.zero_tests);
                                    sum.operations += u64::from(m.counts.sums_and_products);
                                    sum.fast += u64::from(m.counts.fast);
                                    sum.multiply_adds += u64::from(m.counts.multiply_adds);
                                    sum.bytes += m.dxil.len() as u64;
                                    let digest = &blake3::hash(&m.dxil).to_hex()[..16];
                                    let c = &m.counts;
                                    let counts = [c.zero_tests, c.sums_and_products, c.fast, c.multiply_adds];
                                    let counts = counts.map(|n| n.to_string()).join(" ");
                                    line.push_str(&format!("\t{counts} {} {digest}", m.dxil.len()));
                                }
                                Err(_) => {
                                    sum.failed += 1;
                                    line.push_str("\t-");
                                }
                            }
                        }
                    }
                    for k in 1..MODES.len() {
                        let mode = MODES[k].0;
                        if let (Ok(_), Err(e)) = (&forms[0], &forms[k]) {
                            wrong.lock().unwrap().push(format!("{hash:016x} {name}: not translated in {mode}: {e}"));
                        }
                        if let (None, Some(e)) = (&valid[0], &valid[k]) {
                            let e = e.lines().next().unwrap_or_default();
                            wrong.lock().unwrap().push(format!("{hash:016x} {name}: refused in {mode}: {e}"));
                        }
                    }
                    lines.lock().unwrap().push(line);
                }
            };
            std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).expect("a thread");
        }
    });
    let sums = sums.into_inner().unwrap();
    println!("{} programs in {:.0} s, three translations each", all.len(), started.elapsed().as_secs_f64());
    println!("stage mode programs changed failed refused legacy zero_tests operations fast multiply_adds dxil_bytes");
    let mut total = [Sum::default(); 3];
    let show = |stage: &str, sums: &[Sum; 3]| {
        for ((mode, _), s) in MODES.iter().zip(sums) {
            println!(
                "{stage} {mode} {} {} {} {} {} {} {} {} {} {}",
                s.programs, s.changed, s.failed, s.refused, s.legacy, s.zero_tests, s.operations, s.fast, s.multiply_adds, s.bytes
            );
        }
    };
    for (stage, row) in &sums {
        show(stage, row);
        for (t, s) in total.iter_mut().zip(row) {
            t.programs += s.programs;
            t.changed += s.changed;
            t.failed += s.failed;
            t.refused += s.refused;
            t.legacy += s.legacy;
            t.zero_tests += s.zero_tests;
            t.operations += s.operations;
            t.fast += s.fast;
            t.multiply_adds += s.multiply_adds;
            t.bytes += s.bytes;
        }
    }
    show("all", &total);
    let pipelines = pipelines(Path::new(&book));
    for ((mode, _), changed) in MODES.iter().zip(&changed) {
        let changed = changed.lock().unwrap();
        let again = pipelines.iter().filter(|p| p.iter().any(|k| changed.contains(k))).count();
        println!("pipelines {mode}: {again} of {} hold one of {} programs that come out otherwise than in 0", pipelines.len(), changed.len());
    }
    for ((name, kept), n) in runs.iter().zip(found.lock().unwrap().iter()) {
        println!("kept {name}: {} translations; of this book's, in 0 {}, flm3 {}, full {}", kept.len(), n[0], n[1], n[2]);
    }
    if let Some(out) = std::env::var_os("LEONIDA_TEST_OUT") {
        let mut lines = lines.into_inner().unwrap();
        lines.sort();
        std::fs::write(out, lines.join("\n") + "\n").expect("the output file");
    }
    let wrong = wrong.into_inner().unwrap();
    for line in &wrong {
        println!("WRONG {line}");
    }
    assert!(wrong.is_empty(), "{} programs lost by a mode", wrong.len());
}
