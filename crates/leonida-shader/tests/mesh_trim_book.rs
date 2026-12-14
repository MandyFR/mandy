//! A book of the title's programs (`known-shaders.bin`, and the pipelines of `known-pipelines.bin`,
//! `learned-pipelines.bin` and the shipped recipes list `pipeline-recipes.bin`) translated with
//! `LEONIDA_MESH_TRIM` off and on (through `meshtrim::translate_with`), with the 16-bit pairs left
//! as they are and packed (`hpairs::translate_with`). For each pairing of a vertex or mesh program
//! with a pixel program (or none) the pipelines hold: what the producer keeps for the pixel
//! translated with the switch on (`meshtrim::kept_for`), its variant keeping that
//! (`translate_kept`), and whether the translations' host signatures link: each input of the
//! pixel (no system value) an output of the producer of the same semantic, register, component
//! type and wider columns; the variant declaring no arbitrary output the pixel does not (exact);
//! and the whole producer with the narrowed pixel (a subset, as with a producer that gets no
//! variant). Fails when the switch loses anything: a program translated off but not on, a
//! producer whose translation the switch changes, a pairing linked off but not on (either way), a
//! variant that does not translate, or (with `LEONIDA_TEST_VALIDATE=1`, through `dxil.dll`) a
//! translation or variant valid off but not on. Reports the components each producer stores per
//! vertex (position apart) off, with the pairs packed, and with the pairs packed and the trim, over
//! every mesh pairing and over a list of pairings (`LEONIDA_TEST_TOP`).
//!
//! Ignored: it needs a book. `LEONIDA_TEST_BOOK=<folder of the book>`, `LEONIDA_TEST_OUT=<file>`
//! (a line per program translated with the switch on, `<file>.hp-off` and `<file>.hp-on`; the
//! report in `<file>.report`), optionally `LEONIDA_TEST_RECIPES=<pipeline-recipes.bin>` (the
//! repository's by default), `LEONIDA_TEST_TOP=<file>` (lines "name mesh pixel": the first 16
//! hexadecimal digits of each program's key), `LEONIDA_TEST_JOBS=<threads>` (4) and
//! `LEONIDA_TEST_VALIDATE=1`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use leonida_shader::emit::{hpairs, meshtrim};

const VERTEX: u8 = 0;
const PIXEL: u8 = 1;
const MESH: u8 = 7;

type Key = [u8; 32];

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// `known-shaders.bin`: stage, key, size, the container.
fn shaders(book: &Path) -> HashMap<Key, (u8, Vec<u8>)> {
    let data = std::fs::read(book.join("known-shaders.bin")).expect("known-shaders.bin");
    let mut out = HashMap::new();
    let mut at = 0;
    while at + 37 <= data.len() {
        let size = u32_at(&data, at + 33).unwrap() as usize;
        let Some(container) = data.get(at + 37..at + 37 + size) else { break };
        let key: Key = data[at + 1..at + 33].try_into().unwrap();
        out.entry(key).or_insert((data[at], container.to_vec()));
        at += 37 + size;
    }
    out
}

/// A pipeline record's programs: (stage, key) each.
fn programs_of(e: &[u8]) -> Vec<(u8, Key)> {
    let mut programs = Vec::new();
    let mut p = 17;
    for _ in 0..e.get(16).copied().unwrap_or(0) {
        let Some(head) = e.get(p..p + 33) else { break };
        programs.push((head[0] & 0x7F, head[1..33].try_into().unwrap()));
        p += 33 + if head[0] & 0x80 != 0 { 4 } else { 0 };
    }
    programs
}

/// The book's pipelines (`known-pipelines.bin`, `learned-pipelines.bin`).
fn book_pipelines(book: &Path) -> Vec<Vec<(u8, Key)>> {
    let mut out = Vec::new();
    for name in ["known-pipelines.bin", "learned-pipelines.bin"] {
        let Ok(data) = std::fs::read(book.join(name)) else { continue };
        let mut at = 0;
        while let Some(size) = u32_at(&data, at) {
            let Some(e) = data.get(at + 4..at + 4 + size as usize) else { break };
            out.push(programs_of(e));
            at += 4 + size as usize;
        }
    }
    out
}

/// The recipes list's pipelines (`LNPRCP01`, then records: size, origin, two bytes, a record as
/// the book's).
fn recipe_pipelines(path: &Path) -> Vec<Vec<(u8, Key)>> {
    let data = std::fs::read(path).expect("pipeline-recipes.bin");
    assert_eq!(data.get(..8), Some(&b"LNPRCP01"[..]), "a recipes list");
    let mut out = Vec::new();
    let mut at = 8;
    while let Some(size) = u32_at(&data, at) {
        let Some(e) = data.get(at + 4..at + 4 + size as usize) else { break };
        out.push(programs_of(e.get(3..).unwrap_or_default()));
        at += 4 + size as usize;
    }
    out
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
        .filter(|i| !producer.iter().any(|o| o.0 == i.0 && o.1 == i.1 && o.3 == i.3 && o.4 == i.4 && i.5 & !o.5 == 0))
        .count()
}

/// The producer's arbitrary outputs (semantic, index) that the pixel does not declare.
fn extra(producer: &[Row], pixel: &[Row]) -> usize {
    producer.iter().filter(|o| o.2 == 0).filter(|o| !pixel.iter().any(|i| i.2 == 0 && i.0 == o.0 && i.1 == o.1)).count()
}

/// The components a producer stores per vertex: its outputs' columns, the position apart.
fn components(producer: &[u8]) -> u32 {
    signature(producer, leonida_shader::FourCC::OSG1).iter().filter(|o| o.2 != 1).map(|o| o.5.count_ones()).sum()
}

/// A translation, or why there is none; with validation, whether `dxil.dll` takes it.
type Translated = (Result<Vec<u8>, String>, Option<bool>);

/// `translate` of every item of `work` on `jobs` threads, each validated with `validate`.
fn translate_all<K: Clone + Ord + Send + Sync>(
    work: &[(K, &[u8])],
    jobs: usize,
    validate: bool,
    translate: impl Fn(&[u8], &K) -> Result<Vec<u8>, String> + Sync,
) -> BTreeMap<K, Translated> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: std::sync::Mutex<BTreeMap<K, Translated>> = Default::default();
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1) {
            s.spawn(|| {
                let mut validator = validate.then(|| {
                    let path = leonida_shader::emit::validator::Validator::default_path();
                    leonida_shader::emit::validator::Validator::load(path.as_deref()).expect("dxil.dll (LEONIDA_DXIL)")
                });
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((key, container)) = work.get(k) else { break };
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| translate(container, key)))
                        .map_err(|_| "panic".to_owned())
                        .and_then(|r| r);
                    let valid = match (&r, validator.as_mut()) {
                        (Ok(dxil), Some(v)) => Some(v.validate(&mut dxil.clone()).is_ok()),
                        _ => None,
                    };
                    done.lock().unwrap().insert(key.clone(), (r, valid));
                }
            });
        }
    });
    done.into_inner().unwrap()
}

fn hex(k: &[u8]) -> String {
    k.iter().map(|b| format!("{b:02x}")).collect()
}

/// A pairing: the producer, and the pixel program (none for a pipeline without one).
type Pairing = (Key, Option<Key>);

#[test]
#[ignore = "needs a book: LEONIDA_TEST_BOOK, LEONIDA_TEST_OUT"]
fn the_book_translates_and_links_as_well_trimmed() {
    let book = std::env::var_os("LEONIDA_TEST_BOOK").expect("LEONIDA_TEST_BOOK");
    let out = std::path::PathBuf::from(std::env::var_os("LEONIDA_TEST_OUT").expect("LEONIDA_TEST_OUT"));
    let recipes = std::env::var_os("LEONIDA_TEST_RECIPES")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../pipeline-recipes.bin"));
    let jobs: usize = std::env::var("LEONIDA_TEST_JOBS").ok().and_then(|j| j.parse().ok()).unwrap_or(4);
    let validate = std::env::var("LEONIDA_TEST_VALIDATE").is_ok_and(|v| v == "1");
    let book = Path::new(&book);
    let all = shaders(book);
    let mut work: Vec<(Key, &[u8])> =
        all.iter().filter(|(_, s)| matches!(s.0, VERTEX | PIXEL | MESH)).map(|(k, s)| (*k, &s.1[..])).collect();
    work.sort_by_key(|w| w.0);
    let stage = |k: &Key| all.get(k).map(|s| s.0);
    // Every pipeline's pairing, from the book and the recipes list.
    let mut report = String::new();
    let mut say = |line: String| {
        eprintln!("{line}");
        report.push_str(&line);
        report.push('\n');
    };
    let mut pairings: BTreeMap<Pairing, [usize; 2]> = BTreeMap::new();
    for (list, pipelines) in [(0, book_pipelines(book)), (1, recipe_pipelines(&recipes))] {
        let mut graphics = 0;
        for programs in pipelines {
            let Some(producer) = programs.iter().rev().find(|p| matches!(p.0, VERTEX | MESH)) else { continue };
            let pixel = programs.iter().find(|p| p.0 == PIXEL).map(|p| p.1);
            pairings.entry((producer.1, pixel)).or_default()[list] += 1;
            graphics += 1;
        }
        say(format!("{}: {graphics} pipelines of a vertex or mesh program", ["book", "recipes"][list]));
    }
    let kind = |p: &Pairing| match (stage(&p.0), p.1.is_some()) {
        (Some(MESH), true) => "mesh + pixel",
        (Some(MESH), false) => "mesh alone",
        (_, true) => "vertex + pixel",
        (_, false) => "vertex alone",
    };
    let mut in_recipes: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (p, n) in &pairings {
        let e = in_recipes.entry(kind(p)).or_default();
        e.0 += 1;
        e.1 += usize::from(n[1] > 0);
    }
    say(format!("pairings (distinct producer and pixel), all lists / in the recipes list: {in_recipes:?}"));
    let top: Vec<(String, String, String)> = std::env::var_os("LEONIDA_TEST_TOP")
        .map(|f| std::fs::read_to_string(f).expect("LEONIDA_TEST_TOP"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.to_owned(), w.next()?.to_owned(), w.next()?.to_owned()))
        })
        .collect();
    let by_prefix = |h: &str| all.keys().find(|k| hex(&k[..8]) == h).copied();
    // (components per top pairing, per setting: off, pairs, trim, pairs + trim)
    let mut top_components: Vec<[Option<u32>; 4]> = vec![[None; 4]; top.len()];
    let mut mesh_components = [0u64; 4];
    let mut mesh_pairings = [0u64; 4];
    let mut lost = Vec::new();
    for pairs in [hpairs::Level::Off, hpairs::Level::On] {
        hpairs::translate_with(pairs);
        let start = std::time::Instant::now();
        meshtrim::translate_with(meshtrim::Level::Off);
        let off = translate_all(&work, jobs, validate, |c, _| leonida_shader::emit::translate(c).map(|h| h.dxil).map_err(|e| e.to_string()));
        meshtrim::translate_with(meshtrim::Level::On);
        let on = translate_all(&work, jobs, validate, |c, _| leonida_shader::emit::translate(c).map(|h| h.dxil).map_err(|e| e.to_string()));
        let name = format!("pairs {pairs:?}");
        let mut lines = String::new();
        for (key, (r, _)) in &on {
            let what = match r {
                Ok(dxil) => format!("{}", blake3::hash(dxil).to_hex()),
                Err(e) => format!("error: {e}"),
            };
            lines.push_str(&format!("{}\t{what}\n", hex(key)));
        }
        let suffix = if pairs == hpairs::Level::On { "hp-on" } else { "hp-off" };
        std::fs::write(format!("{}.{suffix}", out.display()), lines).expect("the output file");
        let failed = |m: &BTreeMap<Key, Translated>| m.iter().filter(|(_, r)| r.0.is_err()).map(|(k, _)| *k).collect::<BTreeSet<Key>>();
        let invalid = |m: &BTreeMap<Key, Translated>| m.iter().filter(|(_, r)| r.1 == Some(false)).map(|(k, _)| *k).collect::<BTreeSet<Key>>();
        for k in failed(&on).difference(&failed(&off)) {
            lost.push(format!("{name}: {} translated off, not on", hex(k)));
        }
        for k in invalid(&on).difference(&invalid(&off)) {
            lost.push(format!("{name}: {} valid off, not on", hex(k)));
        }
        let mut narrowed = [0usize; 2];
        for (k, (r, _)) in &on {
            let (Ok(a), Some((Ok(b), _))) = (r, off.get(k)) else { continue };
            match stage(k) {
                Some(PIXEL) => narrowed[usize::from(a != b)] += 1,
                _ if a != b => lost.push(format!("{name}: producer {} translates otherwise with the switch on", hex(k))),
                _ => {}
            }
        }
        say(format!(
            "{name}: {} programs, {} not translated off, {} on{}; pixel programs the same on {}, narrowed {}; in {:.0} s",
            on.len(),
            failed(&off).len(),
            failed(&on).len(),
            if validate { format!(", {} not valid off, {} on", invalid(&off).len(), invalid(&on).len()) } else { String::new() },
            narrowed[0],
            narrowed[1],
            start.elapsed().as_secs_f64()
        ));
        // What each pairing's producer keeps, and the variants that takes.
        let dxil = |m: &BTreeMap<Key, Translated>, k: &Key| m.get(k).and_then(|r| r.0.as_ref().ok()).cloned();
        let mut keeps: BTreeMap<Pairing, Option<meshtrim::Kept>> = BTreeMap::new();
        let mut unread = 0usize;
        for p in pairings.keys() {
            let (Some(producer), pixel) = (dxil(&off, &p.0), p.1.map(|k| dxil(&on, &k))) else { continue };
            if pixel.as_ref().is_some_and(Option::is_none) {
                continue;
            }
            match meshtrim::kept_for(&producer, pixel.flatten().as_deref()) {
                Ok(kept) => {
                    keeps.insert(*p, kept);
                }
                Err(_) => unread += 1,
            }
        }
        let mut wanted: Vec<((Key, meshtrim::Kept), &[u8])> = keeps
            .iter()
            .filter_map(|(p, k)| k.clone().map(|k| ((p.0, k), &all[&p.0].1[..])))
            .collect();
        wanted.sort_by(|a, b| a.0.cmp(&b.0));
        wanted.dedup_by(|a, b| a.0 == b.0);
        let start = std::time::Instant::now();
        let variants = translate_all(&wanted, jobs, validate, |c, k: &(Key, meshtrim::Kept)| {
            leonida_shader::emit::translate_kept(c, &k.1).map(|h| h.dxil).map_err(|e| e.to_string())
        });
        let variant_failed = variants.values().filter(|r| r.0.is_err()).count();
        // Variants not valid: of a program whose own translation is valid (new), or not.
        let mut variant_invalid = [0usize; 2];
        for ((k, kept), r) in &variants {
            if let Err(e) = &r.0 {
                lost.push(format!("{name}: the variant of {} keeping {:?} does not translate: {e}", hex(k), kept.elements()));
            }
            if r.1 == Some(false) {
                let new = off.get(k).is_some_and(|b| b.1 == Some(true));
                variant_invalid[usize::from(new)] += 1;
                if new {
                    lost.push(format!("{name}: the variant of {} keeping {:?} is not valid, its program is", hex(k), kept.elements()));
                }
            }
        }
        let producers_with_variants = wanted.iter().map(|w| w.0.0).collect::<BTreeSet<Key>>().len();
        say(format!(
            "{name}: {} pairings read, {unread} with a signature that does not read; {} keep every output, {} need a variant: {} variants of {producers_with_variants} producers, {variant_failed} not translated{}, in {:.0} s",
            keeps.len(),
            keeps.values().filter(|k| k.is_none()).count(),
            keeps.values().filter(|k| k.is_some()).count(),
            variants.len(),
            if validate {
                format!(", not valid: {} of programs not valid themselves, {} of valid ones", variant_invalid[0], variant_invalid[1])
            } else {
                String::new()
            },
            start.elapsed().as_secs_f64()
        ));
        // Linkage, by kind of pairing: [off, on (exact), whole producer with the narrowed pixel].
        let mut links: BTreeMap<&str, [usize; 4]> = BTreeMap::new();
        let osg = |d: &[u8]| signature(d, leonida_shader::FourCC::OSG1);
        let isg = |d: &[u8]| signature(d, leonida_shader::FourCC::ISG1);
        for (p, kept) in &keeps {
            let Some(pixel_key) = p.1 else { continue };
            let (Some(producer), Some(whole_pixel), Some(pixel)) = (dxil(&off, &p.0), dxil(&off, &pixel_key), dxil(&on, &pixel_key)) else {
                continue;
            };
            let first = match kept {
                Some(k) => match variants.get(&(p.0, k.clone())).and_then(|r| r.0.as_ref().ok()) {
                    Some(v) => v.clone(),
                    None => continue,
                },
                None => producer.clone(),
            };
            let e = links.entry(kind(p)).or_default();
            e[0] += 1;
            let linked_off = unlinked(&osg(&producer), &isg(&whole_pixel)) == 0;
            let linked_on = unlinked(&osg(&first), &isg(&pixel)) == 0 && (kept.is_none() || extra(&osg(&first), &isg(&pixel)) == 0);
            let linked_subset = unlinked(&osg(&producer), &isg(&pixel)) == 0;
            e[1] += usize::from(linked_off);
            e[2] += usize::from(linked_on);
            e[3] += usize::from(linked_subset);
            if linked_off && !(linked_on && linked_subset) {
                lost.push(format!("{name}: {} with {} links off, not on (exact {linked_on}, subset {linked_subset})", hex(&p.0), hex(&pixel_key)));
            }
        }
        say(format!("{name}: pairings [read, link off, link on exactly, whole producer with the narrowed pixel]: {links:?}"));
        // Components stored per vertex: off, pairs, trim, pairs + trim.
        let column = |trim: bool| usize::from(pairs == hpairs::Level::On) + 2 * usize::from(trim);
        for (p, kept) in &keeps {
            if stage(&p.0) != Some(MESH) {
                continue;
            }
            let Some(producer) = dxil(&off, &p.0) else { continue };
            let trimmed = match kept {
                Some(k) => variants.get(&(p.0, k.clone())).and_then(|r| r.0.as_ref().ok()).cloned(),
                None => Some(producer.clone()),
            };
            mesh_components[column(false)] += u64::from(components(&producer));
            mesh_pairings[column(false)] += 1;
            if let Some(t) = trimmed {
                mesh_components[column(true)] += u64::from(components(&t));
                mesh_pairings[column(true)] += 1;
            }
        }
        for (n, (_, mesh, pixel)) in top.iter().enumerate() {
            let (Some(m), Some(ps)) = (by_prefix(mesh), by_prefix(pixel)) else { continue };
            let Some(producer) = dxil(&off, &m) else { continue };
            top_components[n][column(false)] = Some(components(&producer));
            let trimmed = match keeps.get(&(m, Some(ps))) {
                Some(Some(k)) => variants.get(&(m, k.clone())).and_then(|r| r.0.as_ref().ok()).map(|d| components(d)),
                Some(None) => Some(components(&producer)),
                None => None,
            };
            top_components[n][column(true)] = trimmed;
        }
    }
    let average = |c: usize| if mesh_pairings[c] == 0 { 0.0 } else { mesh_components[c] as f64 / mesh_pairings[c] as f64 };
    say(format!(
        "mesh pairings, components a vertex (position apart), average: off {:.2}, pairs {:.2}, trim {:.2}, pairs + trim {:.2} ({:?} pairings)",
        average(0),
        average(1),
        average(2),
        average(3),
        mesh_pairings
    ));
    let cell = |v: Option<u32>| v.map_or("-".to_owned(), |v| v.to_string());
    for (n, (label, _, _)) in top.iter().enumerate() {
        let c = top_components[n];
        say(format!("{label}: components off {}, pairs {}, trim {}, pairs + trim {}", cell(c[0]), cell(c[1]), cell(c[2]), cell(c[3])));
    }
    for line in &lost {
        say(format!("LOST {line}"));
    }
    std::fs::write(format!("{}.report", out.display()), &report).expect("the report");
    assert!(lost.is_empty(), "{} things lost with the switch on (see the report)", lost.len());
}
