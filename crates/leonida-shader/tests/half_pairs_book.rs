//! A book of the title's programs (`known-shaders.bin` and the pipelines of `known-pipelines.bin`
//! and `learned-pipelines.bin`, as a run writes them) translated as the process's
//! `LEONIDA_HALF_PAIRS` says, then with the 16-bit pairs left as they were and packed (through
//! `hpairs::translate_with`): a line per program and setting (its key, then the BLAKE3 of the
//! translation and its instructions, or why it failed), and for each pipeline of a vertex or mesh
//! program and a pixel program whether the translations' host signatures link: each input of the
//! pixel program (no system value) an output of the producer of the same semantic, register,
//! component type and columns. Fails when packing loses anything: a program translated unpacked
//! but not packed, a pipeline linked unpacked but not packed, or (with `LEONIDA_TEST_VALIDATE=1`,
//! through `dxil.dll`) a translation valid unpacked but not packed; when the translations as the
//! process is set are not those of the level its setting gives; and when a vertex or mesh program
//! translated unpacked with the switch on (`emit::translate_unpacked`, for a pipeline whose pixel
//! is a replacement) is not its translation off or says it packs its outputs. Reports how many
//! programs translate otherwise packed and how many pipelines hold one (what a first start after
//! the switch's default changed makes again), and the rectangle-list pipelines (topology 19)
//! whose vertex program packs (the runtime runs both their stages unpacked) and whose pixel
//! interpolates by hand. Every other setting is the process's; the host is taken as no NVIDIA
//! card's (no device here) unless `LEONIDA_TEST_NVIDIA=1`, which the default level follows.
//!
//! The rare translator events seen over the book (`docs/design.md`, 16-bit pairs, "Rare translator
//! events") have two more tests here, sharing the book and the report, each skipped without its
//! variable: [`each_pass_over_the_book_translates_alike`] (`LEONIDA_TEST_PASSES=<n>`: the book `n`
//! times in one process at the level the process sets; with `LEONIDA_HALF_PAIRS=0` it gives the
//! output of the translator before the switch, through this branch's code, not main's) and
//! [`one_program_translates_alike_alone_and_among_its_neighbours`] (`LEONIDA_TEST_KEY=<the
//! program's key in hex>`, optionally `LEONIDA_TEST_SOLO`, `LEONIDA_TEST_ROUNDS`, both 200, and
//! `LEONIDA_TEST_AROUND`, 64: that program at on, alone, then among its neighbours in the book's
//! order on 4 threads). The first control of the docs is this test with `LEONIDA_HALF_PAIRS=0`,
//! `LEONIDA_TEST_NVIDIA=1` and `LEONIDA_TEST_ON_FIRST=1` (as set, on, off, unpacked). None of
//! them has a watchdog: a translation that never ends is not reported, the run only does not end.
//! Run one test at a time: `-- --ignored --exact <name> --nocapture`.
//!
//! Ignored: it needs a book. `LEONIDA_TEST_BOOK=<folder of the book>`, `LEONIDA_TEST_OUT=<file>`
//! (the lines unpacked; `<file>.on` packed, `<file>.set` as the process is set, `<file>.unlinked`
//! the pipelines that do not link), optionally `LEONIDA_TEST_JOBS=<threads>` (4),
//! `LEONIDA_TEST_VALIDATE=1`, `LEONIDA_TEST_NVIDIA=1` and `LEONIDA_TEST_ON_FIRST=1` (the passes at
//! on before off: a control of the pass position). An access violation, stack overflow or heap
//! corruption is reported before the process dies, and a panic as it happens (module and offset or
//! message, pass, program, translating or validating, seconds since the start: `faults`); each pass
//! says when it starts. `LEONIDA_TEST_FAULT_SELF_CHECK=1` makes an access violation at the first
//! program, to see the report work.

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
        let Some(container) = data.get(at + 37..at + 37 + size) else {
            break;
        };
        let key: [u8; 32] = data[at + 1..at + 33].try_into().unwrap();
        out.entry(key).or_insert((data[at], container.to_vec()));
        at += 37 + size;
    }
    out
}

/// A pipeline of the book: its programs, (stage, key) each, and its topology (the console's: 19
/// rectangle lists) if it has a graphics state.
type Pipeline = (Vec<(u8, [u8; 32])>, Option<u32>);

/// The console's rectangle-list topology.
const RECTANGLES: u32 = 19;

/// Where the topology sits in a pipeline's graphics state, after its first byte (whether it has
/// one): the depth bounds byte, two floats, then 32-bit numbers, the topology the 108th
/// (`leonida-gpu` `pipeline/known.rs`, `GraphicsState::put` and `numbers!`).
const TOPOLOGY_AT: usize = 1 + 1 + 8 + 4 * 107;

/// The pipelines of the book.
fn pipelines(book: &Path) -> Vec<Pipeline> {
    let mut out = Vec::new();
    for name in ["known-pipelines.bin", "learned-pipelines.bin"] {
        let Ok(data) = std::fs::read(book.join(name)) else {
            continue;
        };
        let mut at = 0;
        while let Some(size) = u32_at(&data, at) {
            let Some(e) = data.get(at + 4..at + 4 + size as usize) else {
                break;
            };
            let mut programs = Vec::new();
            let mut p = 17;
            for _ in 0..e.get(16).copied().unwrap_or(0) {
                let Some(head) = e.get(p..p + 33) else { break };
                programs.push((head[0] & 0x7F, head[1..33].try_into().unwrap()));
                p += 33 + if head[0] & 0x80 != 0 { 4 } else { 0 };
            }
            let topology = (e.get(p) == Some(&1))
                .then(|| u32_at(e, p + TOPOLOGY_AT))
                .flatten();
            out.push((programs, topology));
            at += 4 + size as usize;
        }
    }
    out
}

/// The instructions of a translation's function: the records of its LLVM bitcode's function
/// blocks (id 12) but their block-count records (the emitter writes every record unabbreviated).
fn instructions(dxil: &[u8]) -> usize {
    let Some(start) = dxil.windows(4).position(|w| w == b"BC\xc0\xde") else {
        return 0;
    };
    let bc = &dxil[start + 4..];
    let mut pos = 0usize;
    let read = |pos: &mut usize, n: usize| -> u64 {
        let mut v = 0u64;
        for i in 0..n {
            let Some(&byte) = bc.get(*pos / 8) else {
                return v;
            };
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
    let Ok(c) = leonida_shader::Container::parse(dxil) else {
        return Vec::new();
    };
    let Some(part) = c.part(fourcc) else {
        return Vec::new();
    };
    let d = part.data;
    let (count, base) = (
        u32_at(d, 0).unwrap_or(0) as usize,
        u32_at(d, 4).unwrap_or(0) as usize,
    );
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

/// Test only: a report of an access violation (or a stack overflow, or heap corruption) in this
/// process, written before it dies: the code, the faulting instruction's module and offset, the
/// address read or written, the book's pass, and the program the faulting thread was at and
/// whether it was translating or validating it. A vectored handler (first chance: an exception a
/// library handles itself is reported too, and the process then goes on). It writes with
/// `WriteFile` from a buffer on the stack, so it takes no lock and allocates nothing.
mod faults {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::fmt::Write;
    use std::sync::atomic::{AtomicU8, Ordering};

    thread_local! {
        /// The program this thread is at, and what it does with it: 0 nothing, 1 translating,
        /// 2 validating.
        static AT: Cell<([u8; 32], u8)> = const { Cell::new(([0; 32], 0)) };
    }

    /// The book's pass: 0 as set, 1 off, 2 on, 3 unpacked.
    static PASS: AtomicU8 = AtomicU8::new(0);

    /// When [`watch`] was called (the start of the test, as near the process's as it gets).
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

    /// Seconds since [`watch`].
    pub(super) fn since_start() -> f64 {
        START.get().map_or(0.0, |s| s.elapsed().as_secs_f64())
    }

    /// The passes' names, by number: the book test's unless a test says others ([`names`]).
    static NAMES: std::sync::OnceLock<&'static [&'static str]> = std::sync::OnceLock::new();

    /// The passes of this process are named `names`, by number (before [`watch`]).
    pub(super) fn names(names: &'static [&'static str]) {
        let _ = NAMES.set(names);
    }

    /// The pass, and the program this thread is at and what it does with it, as the reports say
    /// them.
    fn where_now() -> (&'static str, &'static str, [u8; 32]) {
        let names = NAMES
            .get()
            .copied()
            .unwrap_or(&["as set", "off", "on", "unpacked"]);
        let pass = names
            .get(PASS.load(Ordering::SeqCst) as usize)
            .copied()
            .unwrap_or("?");
        let (key, doing) = AT.get();
        let doing = match doing {
            TRANSLATING => "translating",
            VALIDATING => "validating",
            _ => "between programs",
        };
        (pass, doing, key)
    }

    pub(super) const TRANSLATING: u8 = 1;
    pub(super) const VALIDATING: u8 = 2;

    /// This thread is at `key`, doing `what`.
    pub(super) fn at(key: &[u8; 32], what: u8) {
        AT.set((*key, what));
    }

    /// The book is in pass `pass`.
    pub(super) fn pass(pass: u8) {
        PASS.store(pass, Ordering::SeqCst);
    }

    #[repr(C)]
    struct Record {
        code: u32,
        flags: u32,
        next: *mut Record,
        address: *mut c_void,
        params: u32,
        info: [usize; 15],
    }

    #[repr(C)]
    struct Pointers {
        record: *mut Record,
        context: *mut c_void,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AddVectoredExceptionHandler(
            first: u32,
            handler: unsafe extern "system" fn(*mut Pointers) -> i32,
        ) -> *mut c_void;
        fn GetModuleHandleExW(flags: u32, address: *const u16, module: *mut *mut c_void) -> i32;
        fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn WriteFile(
            file: *mut c_void,
            buffer: *const u8,
            length: u32,
            written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn FlushFileBuffers(file: *mut c_void) -> i32;
    }

    /// A line built on the stack.
    struct Line {
        bytes: [u8; 1024],
        len: usize,
    }

    impl Write for Line {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            let n = s.len().min(self.bytes.len() - self.len);
            self.bytes[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
            self.len += n;
            Ok(())
        }
    }

    unsafe extern "system" fn on_exception(pointers: *mut Pointers) -> i32 {
        const CONTINUE_SEARCH: i32 = 0;
        // SAFETY: the system passes a live record for the exception being dispatched.
        let record = unsafe { &*(*pointers).record };
        let what = match record.code {
            0xC000_0005 => "access violation",
            0xC000_00FD => "stack overflow",
            0xC000_0374 => "heap corruption",
            _ => return CONTINUE_SEARCH,
        };
        let mut line = Line {
            bytes: [0; 1024],
            len: 0,
        };
        let mut module: *mut c_void = std::ptr::null_mut();
        let mut name = [0u16; 260];
        // FROM_ADDRESS | UNCHANGED_REFCOUNT
        // SAFETY: plain calls with valid out pointers; the address is only looked up.
        let found =
            unsafe { GetModuleHandleExW(4 | 2, record.address as *const u16, &mut module) } != 0;
        let n = if found {
            (unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) }) as usize
        } else {
            0
        };
        let _ = write!(
            line,
            "\nFAULT: {what} ({:#010x}) at {:#x} in ",
            record.code, record.address as usize
        );
        if n > 0 {
            for c in char::decode_utf16(name[..n].iter().copied()) {
                let _ = line.write_char(c.unwrap_or('?'));
            }
            let _ = write!(line, " +{:#x}", record.address as usize - module as usize);
        } else {
            let _ = write!(line, "no module");
        }
        if record.code == 0xC000_0005 && record.params >= 2 {
            let access = match record.info[0] {
                0 => "reading",
                1 => "writing",
                8 => "executing",
                _ => "touching",
            };
            let _ = write!(line, "; {access} {:#x}", record.info[1]);
        }
        let (pass, doing, key) = where_now();
        let _ = write!(line, "; pass {pass}; the thread was {doing} ");
        for b in key {
            let _ = write!(line, "{b:02x}");
        }
        let _ = write!(line, "; {:.1} s after the start", since_start());
        let _ = line.write_str("\n");
        // STD_ERROR_HANDLE
        // SAFETY: a write of the line's bytes to this process's error handle.
        unsafe {
            let err = GetStdHandle(-12i32 as u32);
            let mut written = 0;
            WriteFile(
                err,
                line.bytes.as_ptr(),
                line.len as u32,
                &mut written,
                std::ptr::null_mut(),
            );
            FlushFileBuffers(err);
        }
        CONTINUE_SEARCH
    }

    /// Reports every access violation, stack overflow and heap corruption from now on, and every
    /// panic (`PANIC:`, before the usual message: the pass, the program, the time).
    pub(super) fn watch() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(install);
    }

    fn install() {
        let _ = START.set(std::time::Instant::now());
        // SAFETY: the handler is a plain function that lives as long as the process.
        unsafe { AddVectoredExceptionHandler(1, on_exception) };
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let (pass, doing, key) = where_now();
            let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
            eprintln!(
                "\nPANIC: {info}; pass {pass}; the thread was {doing} {key}; {:.1} s after the start",
                since_start()
            );
            before(info);
        }));
    }

    /// Says that pass `name` (in position `position` of the process) starts.
    pub(super) fn starts(position: usize, name: &str) {
        eprintln!(
            "pass {position} ({name}) starts {:.1} s after the start",
            since_start()
        );
    }
}

/// A translation (its code, and whether it exports 16-bit pairs packed), or why there is none;
/// with validation, whether `dxil.dll` takes it.
type Translated = (Result<(Vec<u8>, bool), String>, Option<bool>);

/// A translation's code, if it translated.
fn code(r: &Translated) -> Option<&[u8]> {
    r.0.as_ref().ok().map(|t| t.0.as_slice())
}

/// A translation entry point (`emit::translate`, `emit::translate_unpacked`).
type Translate = fn(&[u8]) -> Result<leonida_shader::emit::HostShader, leonida_shader::ShaderError>;

/// Every program of `work` translated by `translate` as the process is set, on `jobs` threads,
/// each validated with `validate`.
fn translate_all(
    work: &[(&[u8; 32], &(u8, Vec<u8>))],
    jobs: usize,
    validate: bool,
    translate: Translate,
) -> BTreeMap<[u8; 32], Translated> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: std::sync::Mutex<BTreeMap<[u8; 32], Translated>> = Default::default();
    let start = std::time::Instant::now();
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1) {
            s.spawn(|| {
                let mut validator = validate.then(|| {
                    let path = leonida_shader::emit::validator::Validator::default_path();
                    leonida_shader::emit::validator::Validator::load(path.as_deref())
                        .expect("dxil.dll (LEONIDA_DXIL)")
                });
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&(key, (_, container))) = work.get(k) else {
                        break;
                    };
                    if k.is_multiple_of(2000) {
                        eprintln!(
                            "{k} of {} programs after {:.0} s",
                            work.len(),
                            start.elapsed().as_secs_f64()
                        );
                    }
                    faults::at(key, faults::TRANSLATING);
                    if k == 0
                        && std::env::var("LEONIDA_TEST_FAULT_SELF_CHECK").is_ok_and(|v| v == "1")
                    {
                        // The report's own check: an access violation here, as a program is translated.
                        // SAFETY: none; it is meant to fault (address 0x10 is never mapped).
                        unsafe { std::ptr::without_provenance_mut::<u32>(0x10).write_volatile(1) };
                    }
                    let r = std::panic::catch_unwind(|| translate(container))
                        .map_err(|_| "panic".to_owned())
                        .and_then(|r| {
                            r.map(|h| (h.dxil, h.packed_outputs))
                                .map_err(|e| e.to_string())
                        });
                    faults::at(key, faults::VALIDATING);
                    let valid = match (&r, validator.as_mut()) {
                        (Ok((dxil, _)), Some(v)) => Some(v.validate(&mut dxil.clone()).is_ok()),
                        _ => None,
                    };
                    faults::at(key, 0);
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
    let out =
        std::path::PathBuf::from(std::env::var_os("LEONIDA_TEST_OUT").expect("LEONIDA_TEST_OUT"));
    let jobs: usize = std::env::var("LEONIDA_TEST_JOBS")
        .ok()
        .and_then(|j| j.parse().ok())
        .unwrap_or(4);
    let validate = std::env::var("LEONIDA_TEST_VALIDATE").is_ok_and(|v| v == "1");
    let book = Path::new(&book);
    faults::watch();
    if std::env::var("LEONIDA_TEST_NVIDIA").is_ok_and(|v| v == "1") {
        leonida_shader::emit::set_host_nvidia(true);
    }
    let all = shaders(book);
    let mut work: Vec<(&[u8; 32], &(u8, Vec<u8>))> = all
        .iter()
        .filter(|(_, s)| matches!(s.0, VERTEX | PIXEL | MESH))
        .collect();
    work.sort_by_key(|w| *w.0);
    let pipelines = pipelines(book);
    let hex = |k: &[u8]| k.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let lines_of = |done: &BTreeMap<[u8; 32], Translated>| {
        let mut lines = String::new();
        for (key, (r, _)) in done {
            let what = match r {
                Ok((dxil, _)) => format!("{}\t{}", blake3::hash(dxil).to_hex(), instructions(dxil)),
                Err(e) => format!("error: {e}"),
            };
            lines.push_str(&format!("{}\t{what}\n", hex(key)));
        }
        lines
    };
    use leonida_shader::emit::hpairs::{self, Level};
    // As the process is set (no level forced yet): `LEONIDA_HALF_PAIRS` read as a run reads it.
    let set = hpairs::level();
    let start = std::time::Instant::now();
    // The passes, in this order: as set (never validated), off, on (each validated with
    // `LEONIDA_TEST_VALIDATE=1`; on, off with `LEONIDA_TEST_ON_FIRST=1`), unpacked (never validated).
    faults::pass(0);
    faults::starts(1, "as set");
    let as_set = translate_all(&work, jobs, false, leonida_shader::emit::translate);
    std::fs::write(format!("{}.set", out.display()), lines_of(&as_set)).expect("the output file");
    eprintln!(
        "as set (LEONIDA_HALF_PAIRS {:?}: {set:?}): {} programs, {} not translated, in {:.0} s",
        std::env::var("LEONIDA_HALF_PAIRS").ok(),
        as_set.len(),
        as_set.values().filter(|r| r.0.is_err()).count(),
        start.elapsed().as_secs_f64()
    );
    let mut unlinked_lines = String::new();
    let mut results = Vec::new();
    // `LEONIDA_TEST_ON_FIRST=1`: on before off (a control: which level runs third in the process).
    let on_first = std::env::var("LEONIDA_TEST_ON_FIRST").is_ok_and(|v| v == "1");
    let order = if on_first {
        [("on", Level::On), ("off", Level::Off)]
    } else {
        [("off", Level::Off), ("on", Level::On)]
    };
    for (position, (name, level)) in (2..).zip(order) {
        hpairs::translate_with(level);
        faults::pass(if level == Level::Off { 1 } else { 2 });
        faults::starts(position, name);
        let start = std::time::Instant::now();
        let done = translate_all(&work, jobs, validate, leonida_shader::emit::translate);
        let lines = lines_of(&done);
        let mut broken = std::collections::BTreeSet::new();
        let mut untranslated = 0usize;
        for (n, (programs, _)) in pipelines.iter().enumerate() {
            let producer = programs.iter().rev().find(|p| matches!(p.0, VERTEX | MESH));
            let pixel = programs.iter().find(|p| p.0 == PIXEL);
            let (Some(producer), Some(pixel)) = (producer, pixel) else {
                continue;
            };
            let (Some((Ok((a, _)), _)), Some((Ok((b, _)), _))) =
                (done.get(&producer.1), done.get(&pixel.1))
            else {
                untranslated += 1;
                continue;
            };
            let missing = unlinked(
                &signature(a, leonida_shader::FourCC::OSG1),
                &signature(b, leonida_shader::FourCC::ISG1),
            );
            if missing != 0 {
                broken.insert(n);
                unlinked_lines.push_str(&format!(
                    "{name}\t{}\t{}\t{missing}\n",
                    hex(&producer.1),
                    hex(&pixel.1)
                ));
            }
        }
        let path = if name == "off" {
            out.clone()
        } else {
            std::path::PathBuf::from(format!("{}.on", out.display()))
        };
        std::fs::write(&path, lines).expect("the output file");
        let failed: std::collections::BTreeSet<[u8; 32]> = done
            .iter()
            .filter(|(_, r)| r.0.is_err())
            .map(|(k, _)| *k)
            .collect();
        let invalid: std::collections::BTreeSet<[u8; 32]> = done
            .iter()
            .filter(|(_, r)| r.1 == Some(false))
            .map(|(k, _)| *k)
            .collect();
        let pairs = pipelines
            .iter()
            .filter(|p| {
                p.0.iter().any(|s| s.0 == PIXEL) && p.0.iter().any(|s| matches!(s.0, VERTEX | MESH))
            })
            .count();
        eprintln!(
            "{name}: {} programs, {} not translated{}, in {:.0} s; {pairs} pipelines of a producer and a pixel: {} link, {} do not, {untranslated} with a program not translated",
            done.len(),
            failed.len(),
            if validate {
                format!(", {} not valid", invalid.len())
            } else {
                String::new()
            },
            start.elapsed().as_secs_f64(),
            pairs - broken.len() - untranslated,
            broken.len(),
        );
        results.push((done, failed, invalid, broken));
    }
    if on_first {
        results.swap(0, 1);
    }
    std::fs::write(format!("{}.unlinked", out.display()), unlinked_lines)
        .expect("the unlinked file");
    let ((off, off_failed, off_invalid, off_unlinked), (on, on_failed, on_invalid, on_unlinked)) =
        (&results[0], &results[1]);
    let changed: std::collections::BTreeSet<[u8; 32]> = off
        .iter()
        .filter(|(k, r)| {
            code(r).is_some()
                && on
                    .get(*k)
                    .and_then(code)
                    .is_some_and(|b| Some(b) != code(r))
        })
        .map(|(k, _)| *k)
        .collect();
    let holding = pipelines
        .iter()
        .filter(|p| p.0.iter().any(|s| changed.contains(&s.1)))
        .count();
    let by_stage = |stage: u8| {
        changed
            .iter()
            .filter(|k| all.get(*k).is_some_and(|s| s.0 == stage))
            .count()
    };
    eprintln!(
        "packed: {} programs translate otherwise ({} vertex, {} mesh, {} pixel); {holding} of {} pipelines hold one",
        changed.len(),
        by_stage(VERTEX),
        by_stage(MESH),
        by_stage(PIXEL),
        pipelines.len()
    );
    // Rectangle lists: their vertex program packs; their pixel interpolates by hand (its translation
    // packed differs and declares the barycentrics, which unpacked it does not).
    let interpolates = |k: &[u8; 32]| {
        let barycentrics = |r: Option<&Translated>| {
            r.and_then(code).is_some_and(|d| {
                signature(d, leonida_shader::FourCC::ISG1)
                    .iter()
                    .any(|e| e.0 == "SV_BARYCENTRICS")
            })
        };
        changed.contains(k) && barycentrics(on.get(k)) && !barycentrics(off.get(k))
    };
    let rects: Vec<&Pipeline> = pipelines
        .iter()
        .filter(|p| p.1 == Some(RECTANGLES))
        .collect();
    let drawn: Vec<&Pipeline> = rects
        .iter()
        .copied()
        .filter(|p| p.0.iter().any(|s| s.0 == VERTEX) && p.0.iter().any(|s| s.0 == PIXEL))
        .collect();
    let packing: Vec<&Pipeline> = drawn
        .iter()
        .copied()
        .filter(|p| p.0.iter().any(|s| s.0 == VERTEX && changed.contains(&s.1)))
        .collect();
    let by_hand = packing
        .iter()
        .filter(|p| p.0.iter().any(|s| s.0 == PIXEL && interpolates(&s.1)))
        .count();
    eprintln!(
        "rectangle lists: {} pipelines, {} of a vertex and a pixel program; the vertex program packs in {}, and the pixel interpolates a packed value by hand in {by_hand}",
        rects.len(),
        drawn.len(),
        packing.len()
    );
    // Lines and points (D3D12 topology types 2 and 1): a value interpolated there reads
    // `attributeAtVertex(2)`, which D3D12 leaves undefined (docs/design.md, "Limits").
    for (name, topology) in [("lines (every line topology)", 2), ("points", 1)] {
        let these: Vec<&Pipeline> = pipelines.iter().filter(|p| p.1 == Some(topology)).collect();
        let packing = these
            .iter()
            .filter(|p| {
                p.0.iter()
                    .any(|s| matches!(s.0, VERTEX | MESH) && changed.contains(&s.1))
            })
            .count();
        let by_hand = these
            .iter()
            .filter(|p| {
                p.0.iter()
                    .any(|s| matches!(s.0, VERTEX | MESH) && changed.contains(&s.1))
                    && p.0.iter().any(|s| s.0 == PIXEL && interpolates(&s.1))
            })
            .count();
        eprintln!(
            "{name}: {} pipelines; the producer packs in {packing}, and with it the pixel interpolates a packed value by hand in {by_hand}",
            these.len()
        );
    }
    // As set: the translations of the level the process's setting gives.
    let same = if set == Level::On { on } else { off };
    let apart: Vec<String> = as_set
        .iter()
        .filter(|(k, r)| same.get(*k).map(code) != Some(code(r)))
        .map(|(k, _)| hex(k))
        .collect();
    eprintln!(
        "as set: {} of {} programs as {set:?} translates them",
        as_set.len() - apart.len(),
        as_set.len()
    );
    assert!(
        apart.is_empty(),
        "as set ({set:?}), translated otherwise than {set:?}: {} programs, {:?}",
        apart.len(),
        &apart[..apart.len().min(8)]
    );
    // Unpacked with the switch on (still forced on): each producer's translation off, packing nothing.
    let producers: Vec<(&[u8; 32], &(u8, Vec<u8>))> = work
        .iter()
        .copied()
        .filter(|w| matches!(w.1.0, VERTEX | MESH))
        .collect();
    let start = std::time::Instant::now();
    faults::pass(3);
    faults::starts(4, "unpacked");
    let unpacked = translate_all(
        &producers,
        jobs,
        false,
        leonida_shader::emit::translate_unpacked,
    );
    let packing = producers
        .iter()
        .filter(|w| on.get(w.0).is_some_and(|r| r.0.as_ref().is_ok_and(|t| t.1)))
        .count();
    let not_off: Vec<String> = unpacked
        .iter()
        .filter(|(k, r)| off.get(*k).map(code) != Some(code(r)))
        .map(|(k, _)| hex(k))
        .collect();
    let still: Vec<String> = unpacked
        .iter()
        .filter(|(_, r)| r.0.as_ref().is_ok_and(|t| t.1))
        .map(|(k, _)| hex(k))
        .collect();
    eprintln!(
        "unpacked: {} producers ({packing} pack their outputs on), {} not their translation off, {} still packed, in {:.0} s",
        producers.len(),
        not_off.len(),
        still.len(),
        start.elapsed().as_secs_f64()
    );
    assert!(
        packing > 0,
        "no producer packs: the unpacked check checks nothing"
    );
    assert!(
        not_off.is_empty(),
        "translated unpacked, not as off: {not_off:?}"
    );
    assert!(
        still.is_empty(),
        "translated unpacked, its outputs packed: {still:?}"
    );
    let lost: Vec<String> = on_failed.difference(off_failed).map(|k| hex(k)).collect();
    assert!(lost.is_empty(), "translated unpacked, not packed: {lost:?}");
    let lost: Vec<String> = on_invalid.difference(off_invalid).map(|k| hex(k)).collect();
    assert!(lost.is_empty(), "valid unpacked, not packed: {lost:?}");
    let lost: Vec<&usize> = on_unlinked.difference(off_unlinked).collect();
    assert!(
        lost.is_empty(),
        "{} pipelines link unpacked, not packed",
        lost.len()
    );
}

/// Control of the rare translator events: the whole book translated `LEONIDA_TEST_PASSES` times in
/// one process, each pass on `LEONIDA_TEST_JOBS` new threads (4), at the level the process sets
/// (`LEONIDA_HALF_PAIRS`; `0` gives the translations of the translator before the switch). Every
/// pass translates every program, into the first pass's code. With the fault report; each pass
/// says when it starts. Skipped without `LEONIDA_TEST_PASSES`.
#[test]
#[ignore = "needs a book: LEONIDA_TEST_BOOK, LEONIDA_TEST_PASSES"]
fn each_pass_over_the_book_translates_alike() {
    let Some(passes) = std::env::var("LEONIDA_TEST_PASSES")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
    else {
        eprintln!("LEONIDA_TEST_PASSES unset: skipped");
        return;
    };
    let book = std::env::var_os("LEONIDA_TEST_BOOK").expect("LEONIDA_TEST_BOOK");
    let jobs: usize = std::env::var("LEONIDA_TEST_JOBS")
        .ok()
        .and_then(|j| j.parse().ok())
        .unwrap_or(4);
    faults::names(&[
        "pass 1", "pass 2", "pass 3", "pass 4", "pass 5", "pass 6", "pass 7", "pass 8",
    ]);
    faults::watch();
    if std::env::var("LEONIDA_TEST_NVIDIA").is_ok_and(|v| v == "1") {
        leonida_shader::emit::set_host_nvidia(true);
    }
    let all = shaders(Path::new(&book));
    let mut work: Vec<(&[u8; 32], &(u8, Vec<u8>))> = all
        .iter()
        .filter(|(_, s)| matches!(s.0, VERTEX | PIXEL | MESH))
        .collect();
    work.sort_by_key(|w| *w.0);
    let level = leonida_shader::emit::hpairs::level();
    let mut first: Option<BTreeMap<[u8; 32], Option<blake3::Hash>>> = None;
    let (mut failed, mut differ) = (0, 0);
    for n in 0..passes {
        faults::pass(n.min(7) as u8);
        faults::starts(n + 1, &format!("{level:?}"));
        let done = translate_all(&work, jobs, false, leonida_shader::emit::translate);
        let codes: BTreeMap<[u8; 32], Option<blake3::Hash>> = done
            .iter()
            .map(|(k, r)| (*k, code(r).map(blake3::hash)))
            .collect();
        let pass_failed = codes.values().filter(|c| c.is_none()).count();
        let pass_differ = first.as_ref().map_or(0, |f| {
            f.iter().filter(|(k, c)| codes.get(*k) != Some(c)).count()
        });
        eprintln!(
            "pass {}: {} programs, {pass_failed} not translated, {pass_differ} otherwise than pass 1, {:.1} s after the start",
            n + 1,
            codes.len(),
            faults::since_start()
        );
        failed += pass_failed;
        differ += pass_differ;
        first.get_or_insert(codes);
    }
    assert_eq!(
        (failed, differ),
        (0, 0),
        "translations that failed, translations otherwise than the first pass's"
    );
}

/// Repro of the rare translator events on one program: the program `LEONIDA_TEST_KEY` (its key in
/// hex) translated at on, alone on this thread `LEONIDA_TEST_SOLO` times (200), then
/// `LEONIDA_TEST_ROUNDS` times (200) among its `LEONIDA_TEST_AROUND` neighbours each side (64) in
/// the book's order, on 4 threads that live through all rounds. Every program gives one
/// translation every time, and none fails. With the fault report. Skipped without
/// `LEONIDA_TEST_KEY`.
#[test]
#[ignore = "needs a book: LEONIDA_TEST_BOOK, LEONIDA_TEST_KEY"]
fn one_program_translates_alike_alone_and_among_its_neighbours() {
    let Ok(want) = std::env::var("LEONIDA_TEST_KEY") else {
        eprintln!("LEONIDA_TEST_KEY unset: skipped");
        return;
    };
    let book = std::env::var_os("LEONIDA_TEST_BOOK").expect("LEONIDA_TEST_BOOK");
    let num = |name: &str, default: usize| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let (solo, rounds, around) = (
        num("LEONIDA_TEST_SOLO", 200),
        num("LEONIDA_TEST_ROUNDS", 200),
        num("LEONIDA_TEST_AROUND", 64),
    );
    faults::names(&["alone", "among its neighbours"]);
    faults::watch();
    if std::env::var("LEONIDA_TEST_NVIDIA").is_ok_and(|v| v == "1") {
        leonida_shader::emit::set_host_nvidia(true);
    }
    leonida_shader::emit::hpairs::translate_with(leonida_shader::emit::hpairs::Level::On);
    let all = shaders(Path::new(&book));
    let mut work: Vec<(&[u8; 32], &(u8, Vec<u8>))> = all
        .iter()
        .filter(|(_, s)| matches!(s.0, VERTEX | PIXEL | MESH))
        .collect();
    work.sort_by_key(|w| *w.0);
    let hex = |k: &[u8]| k.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let k = work
        .iter()
        .position(|w| hex(w.0) == want.trim())
        .expect("the key in the book");
    let outcome = |key: &[u8; 32], container: &[u8]| -> Result<blake3::Hash, String> {
        faults::at(key, faults::TRANSLATING);
        let r = match std::panic::catch_unwind(|| leonida_shader::emit::translate(container)) {
            Ok(Ok(h)) => Ok(blake3::hash(&h.dxil)),
            Ok(Err(e)) => Err(format!("error: {e}")),
            Err(_) => Err("panic".to_owned()),
        };
        faults::at(key, 0);
        r
    };
    faults::pass(0);
    let mut alone: BTreeMap<String, usize> = BTreeMap::new();
    for _ in 0..solo {
        let o = outcome(work[k].0, &work[k].1.1);
        *alone
            .entry(o.map_or_else(|e| e, |h| h.to_hex().to_string()))
            .or_default() += 1;
    }
    eprintln!("alone: {solo} translations: {alone:?}");
    faults::pass(1);
    let window: Vec<usize> = (k.saturating_sub(around)..(k + around + 1).min(work.len())).collect();
    let queue: Vec<usize> = (0..rounds).flat_map(|_| window.iter().copied()).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let got: std::sync::Mutex<BTreeMap<usize, BTreeMap<String, usize>>> = Default::default();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                loop {
                    let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&i) = queue.get(at) else { break };
                    let o = outcome(work[i].0, &work[i].1.1);
                    *got.lock()
                        .unwrap()
                        .entry(i)
                        .or_default()
                        .entry(o.map_or_else(|e| e, |h| h.to_hex().to_string()))
                        .or_default() += 1;
                }
            });
        }
    });
    let got = got.into_inner().unwrap();
    let varied: Vec<String> = got
        .iter()
        .filter(|(_, m)| m.len() > 1)
        .map(|(i, m)| format!("{}: {m:?}", hex(work[*i].0)))
        .collect();
    let failed: usize = got
        .values()
        .flat_map(|m| m.iter())
        .filter(|(o, _)| o.len() != 64)
        .map(|(_, n)| n)
        .sum();
    eprintln!(
        "among its neighbours: {rounds} rounds of {} programs, {} translations; the program: {:?}; programs with more than one outcome: {}; failed: {failed}",
        window.len(),
        queue.len(),
        got[&k],
        varied.len()
    );
    assert!(
        alone.len() == 1 && alone.keys().all(|o| o.len() == 64),
        "alone: {alone:?}"
    );
    assert!(varied.is_empty() && failed == 0, "{varied:?}");
}
