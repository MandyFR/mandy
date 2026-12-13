//! A book of the title's programs (`known-shaders.bin` and the pipelines of `known-pipelines.bin`
//! and `learned-pipelines.bin`, as a run writes them) translated with the 16-bit pairs left as
//! they were and packed (`LEONIDA_HALF_PAIRS`, through `hpairs::translate_with`): a line per
//! program and setting (its key, then the BLAKE3 of the translation and its instructions, or why
//! it failed), and for each pipeline of a vertex or mesh program and a pixel program whether the
//! translations' host signatures link: each input of the pixel program (no system value) an output
//! of the producer of the same semantic, register, component type and columns. Fails when packing
//! loses anything: a program translated unpacked but not packed, a pipeline linked unpacked but not
//! packed, or (with `LEONIDA_TEST_VALIDATE=1`, through `dxil.dll`) a translation valid unpacked but
//! not packed. Every other setting is the process's.
//!
//! Ignored: it needs a book. `LEONIDA_TEST_BOOK=<folder of the book>`, `LEONIDA_TEST_OUT=<file>`
//! (the lines unpacked; `<file>.on` packed, `<file>.unlinked` the pipelines that do not link),
//! optionally `LEONIDA_TEST_JOBS=<threads>` (4) and `LEONIDA_TEST_VALIDATE=1`.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

const VERTEX: u8 = 0;
const PIXEL: u8 = 1;
const MESH: u8 = 7;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// `known-shaders.bin`: stage, key, size, the container.
fn shaders(book: &Path) -> HashMap<[u8; 32], (u8, Vec<u8>)> {
    let data = std::fs::read(book.join("known-shaders.bin")).expect("known-shaders.bin");
    let mut out = HashMap::new();
    let mut at = 0;
    while at + 37 <= data.len() {
        let size = u32_at(&data, at + 33).unwrap() as usize;
        let Some(container) = data.get(at + 37..at + 37 + size) else { break };
        let key: [u8; 32] = data[at + 1..at + 33].try_into().unwrap();
        out.entry(key).or_insert((data[at], container.to_vec()));
        at += 37 + size;
    }
    out
}

/// The pipelines' programs: (stage, key) each.
fn pipelines(book: &Path) -> Vec<Vec<(u8, [u8; 32])>> {
    let mut out = Vec::new();
    for name in ["known-pipelines.bin", "learned-pipelines.bin"] {
        let Ok(data) = std::fs::read(book.join(name)) else { continue };
        let mut at = 0;
        while let Some(size) = u32_at(&data, at) {
            let Some(e) = data.get(at + 4..at + 4 + size as usize) else { break };
            let mut programs = Vec::new();
            let mut p = 17;
            for _ in 0..e.get(16).copied().unwrap_or(0) {
                let Some(head) = e.get(p..p + 33) else { break };
                programs.push((head[0] & 0x7F, head[1..33].try_into().unwrap()));
                p += 33 + if head[0] & 0x80 != 0 { 4 } else { 0 };
            }
            out.push(programs);
            at += 4 + size as usize;
        }
    }
    out
}

/// The instructions of a translation's function: the records of its LLVM bitcode's function
/// blocks (id 12) but their block-count records (the emitter writes every record unabbreviated).
fn instructions(dxil: &[u8]) -> usize {
    let Some(start) = dxil.windows(4).position(|w| w == b"BC\xc0\xde") else { return 0 };
    let bc = &dxil[start + 4..];
    let mut pos = 0usize;
    let read = |pos: &mut usize, n: usize| -> u64 {
        let mut v = 0u64;
        for i in 0..n {
            let Some(&byte) = bc.get(*pos / 8) else { return v };
            v |= u64::from(byte >> (*pos % 8) & 1) << i;
            *pos += 1;
        }
        v
    };
    let vbr = |pos: &mut usize, width: usize| -> u64 {
        let (mut v, mut shift) = (0u64, 0);
        loop {
            let chunk = read(pos, width);
            v |= (chunk & ((1 << (width - 1)) - 1)) << shift;
            if chunk >> (width - 1) == 0 || shift > 56 {
                return v;
            }
            shift += width - 1;
        }
    };
    let (mut stack, mut n): (Vec<(u64, usize)>, usize) = (Vec::new(), 0);
    while pos + 2 <= bc.len() * 8 {
        let width = stack.last().map_or(2, |s| s.1);
        match read(&mut pos, width) {
            0 => {
                pos = pos.next_multiple_of(32);
                if stack.pop().is_none() {
                    break;
                }
            }
            1 => {
                let id = vbr(&mut pos, 8);
                let new_width = vbr(&mut pos, 4) as usize;
                pos = pos.next_multiple_of(32) + 32;
                stack.push((id, new_width));
            }
            3 => {
                let code = vbr(&mut pos, 6);
                for _ in 0..vbr(&mut pos, 6) {
                    vbr(&mut pos, 6);
                }
                n += usize::from(stack.last().map(|s| s.0) == Some(12) && code != 1);
            }
            _ => break,
        }
    }
    n
}

/// A signature row: (semantic in capitals, index, system value, component type, register, mask).
type Row = (String, u32, u32, u32, u32, u8);

fn signature(dxil: &[u8], fourcc: leonida_shader::FourCC) -> Vec<Row> {
    let Ok(c) = leonida_shader::Container::parse(dxil) else { return Vec::new() };
    let Some(part) = c.part(fourcc) else { return Vec::new() };
    let d = part.data;
    let (count, base) = (u32_at(d, 0).unwrap_or(0) as usize, u32_at(d, 4).unwrap_or(0) as usize);
    (0..count)
        .filter_map(|i| {
            let at = base + 32 * i;
            let name_at = u32_at(d, at + 4)? as usize;
            let name = d.get(name_at..)?.split(|&b| b == 0).next()?;
            Some((
                String::from_utf8_lossy(name).to_uppercase(),
                u32_at(d, at + 8)?,
                u32_at(d, at + 12)?,
                u32_at(d, at + 16)?,
                u32_at(d, at + 20)?,
                *d.get(at + 24)?,
            ))
        })
        .collect()
}

/// The pixel inputs (no system value) that no producer output of the same semantic, register,
/// component type and wider columns gives.
fn unlinked(producer: &[Row], pixel: &[Row]) -> usize {
    pixel
        .iter()
        .filter(|i| i.2 == 0)
        .filter(|i| {
            !producer
                .iter()
                .any(|o| o.0 == i.0 && o.1 == i.1 && o.3 == i.3 && o.4 == i.4 && i.5 & !o.5 == 0)
        })
        .count()
}

/// A translation, or why there is none; with validation, whether `dxil.dll` takes it.
type Translated = (Result<Vec<u8>, String>, Option<bool>);

/// Every vertex, pixel and mesh program of `work` translated as the process is set, on `jobs`
/// threads, each validated with `validate`.
fn translate_all(work: &[(&[u8; 32], &(u8, Vec<u8>))], jobs: usize, validate: bool) -> BTreeMap<[u8; 32], Translated> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: std::sync::Mutex<BTreeMap<[u8; 32], Translated>> = Default::default();
    let start = std::time::Instant::now();
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1) {
            s.spawn(|| {
                let mut validator = validate.then(|| {
                    let path = leonida_shader::emit::validator::Validator::default_path();
                    leonida_shader::emit::validator::Validator::load(path.as_deref()).expect("dxil.dll (LEONIDA_DXIL)")
                });
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&(key, (_, container))) = work.get(k) else { break };
                    if k.is_multiple_of(2000) {
                        eprintln!("{k} of {} programs after {:.0} s", work.len(), start.elapsed().as_secs_f64());
                    }
                    let r = std::panic::catch_unwind(|| leonida_shader::emit::translate(container))
                        .map_err(|_| "panic".to_owned())
                        .and_then(|r| r.map(|h| h.dxil).map_err(|e| e.to_string()));
                    let valid = match (&r, validator.as_mut()) {
                        (Ok(dxil), Some(v)) => Some(v.validate(&mut dxil.clone()).is_ok()),
                        _ => None,
                    };
                    done.lock().unwrap().insert(*key, (r, valid));
                }
            });
        }
    });
    done.into_inner().unwrap()
}

#[test]
#[ignore = "needs a book: LEONIDA_TEST_BOOK, LEONIDA_TEST_OUT"]
fn the_book_translates_and_links_as_well_packed() {
    let book = std::env::var_os("LEONIDA_TEST_BOOK").expect("LEONIDA_TEST_BOOK");
    let out = std::path::PathBuf::from(std::env::var_os("LEONIDA_TEST_OUT").expect("LEONIDA_TEST_OUT"));
    let jobs: usize = std::env::var("LEONIDA_TEST_JOBS").ok().and_then(|j| j.parse().ok()).unwrap_or(4);
    let validate = std::env::var("LEONIDA_TEST_VALIDATE").is_ok_and(|v| v == "1");
    let book = Path::new(&book);
    let all = shaders(book);
    let mut work: Vec<(&[u8; 32], &(u8, Vec<u8>))> = all.iter().filter(|(_, s)| matches!(s.0, VERTEX | PIXEL | MESH)).collect();
    work.sort_by_key(|w| *w.0);
    let pipelines = pipelines(book);
    let hex = |k: &[u8]| k.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut unlinked_lines = String::new();
    let mut results = Vec::new();
    for (name, level) in [("off", leonida_shader::emit::hpairs::Level::Off), ("on", leonida_shader::emit::hpairs::Level::On)] {
        leonida_shader::emit::hpairs::translate_with(level);
        let start = std::time::Instant::now();
        let done = translate_all(&work, jobs, validate);
        let mut lines = String::new();
        for (key, (r, _)) in &done {
            let what = match r {
                Ok(dxil) => format!("{}\t{}", blake3::hash(dxil).to_hex(), instructions(dxil)),
                Err(e) => format!("error: {e}"),
            };
            lines.push_str(&format!("{}\t{what}\n", hex(key)));
        }
        let mut broken = std::collections::BTreeSet::new();
        let mut untranslated = 0usize;
        for (n, programs) in pipelines.iter().enumerate() {
            let producer = programs.iter().rev().find(|p| matches!(p.0, VERTEX | MESH));
            let pixel = programs.iter().find(|p| p.0 == PIXEL);
            let (Some(producer), Some(pixel)) = (producer, pixel) else { continue };
            let (Some((Ok(a), _)), Some((Ok(b), _))) = (done.get(&producer.1), done.get(&pixel.1)) else {
                untranslated += 1;
                continue;
            };
            let missing = unlinked(&signature(a, leonida_shader::FourCC::OSG1), &signature(b, leonida_shader::FourCC::ISG1));
            if missing != 0 {
                broken.insert(n);
                unlinked_lines.push_str(&format!("{name}\t{}\t{}\t{missing}\n", hex(&producer.1), hex(&pixel.1)));
            }
        }
        let path = if name == "off" { out.clone() } else { std::path::PathBuf::from(format!("{}.on", out.display())) };
        std::fs::write(&path, lines).expect("the output file");
        let failed: std::collections::BTreeSet<[u8; 32]> = done.iter().filter(|(_, r)| r.0.is_err()).map(|(k, _)| *k).collect();
        let invalid: std::collections::BTreeSet<[u8; 32]> = done.iter().filter(|(_, r)| r.1 == Some(false)).map(|(k, _)| *k).collect();
        let pairs = pipelines.iter().filter(|p| p.iter().any(|s| s.0 == PIXEL) && p.iter().any(|s| matches!(s.0, VERTEX | MESH))).count();
        eprintln!(
            "{name}: {} programs, {} not translated{}, in {:.0} s; {pairs} pipelines of a producer and a pixel: {} link, {} do not, {untranslated} with a program not translated",
            done.len(),
            failed.len(),
            if validate { format!(", {} not valid", invalid.len()) } else { String::new() },
            start.elapsed().as_secs_f64(),
            pairs - broken.len() - untranslated,
            broken.len(),
        );
        results.push((done, failed, invalid, broken));
    }
    std::fs::write(format!("{}.unlinked", out.display()), unlinked_lines).expect("the unlinked file");
    let ((off, off_failed, off_invalid, off_unlinked), (on, on_failed, on_invalid, on_unlinked)) = (&results[0], &results[1]);
    let changed = off.iter().filter(|(k, r)| match (&r.0, on.get(*k).map(|o| &o.0)) {
        (Ok(a), Some(Ok(b))) => a != b,
        _ => false,
    }).count();
    eprintln!("packed: {changed} programs translate otherwise");
    let lost: Vec<String> = on_failed.difference(off_failed).map(|k| hex(k)).collect();
    assert!(lost.is_empty(), "translated unpacked, not packed: {lost:?}");
    let lost: Vec<String> = on_invalid.difference(off_invalid).map(|k| hex(k)).collect();
    assert!(lost.is_empty(), "valid unpacked, not packed: {lost:?}");
    let lost: Vec<&usize> = on_unlinked.difference(off_unlinked).collect();
    assert!(lost.is_empty(), "{} pipelines link unpacked, not packed", lost.len());
}
