//! Whether the usual engine's fixes find their places in the game's program once this engine has changed it. `LEONIDA_GAME_DIR=<the game's folder>`: the program is
//! read into memory of the test's, none of its code runs. Without it the test says so and passes.
use std::sync::Mutex;

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

use crate::{engine, render, title};

/// What was said while it was the log.
static SAID: Mutex<Vec<(Level, String)>> = Mutex::new(Vec::new());

struct Log;
struct Words(String);

impl Visit for Words {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}{}", self.0);
        } else {
            self.0 += &format!(" {}={value:?}", field.name());
        }
    }
}

impl Subscriber for Log {
    fn enabled(&self, of: &Metadata<'_>) -> bool {
        *of.level() <= Level::INFO
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut words = Words(String::new());
        event.record(&mut words);
        SAID.lock().unwrap().push((*event.metadata().level(), words.0));
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// The program `file` as Windows would map it, at a place of the test's: where, and how large it is.
fn mapped(file: &[u8]) -> (usize, usize) {
    let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    let half = |at: usize| word(at) & 0xFFFF;
    let pe = word(0x3C);
    let (size, headers) = (word(pe + 0x50), word(pe + 0x54));
    // SAFETY: memory of the test's, which nobody gives back.
    let base = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
    assert_ne!(base, 0);
    // SAFETY: `size` bytes are there from `at` on.
    let put = |at: usize, bytes: &[u8]| unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + at) as *mut u8, bytes.len()) };
    put(0, &file[..headers]);
    let sections = pe + 24 + half(pe + 20);
    for at in (0..half(pe + 6)).map(|n| sections + 40 * n) {
        let (virtual_size, rva, in_file, from) = (word(at + 8), word(at + 12), word(at + 16), word(at + 20));
        put(rva, &file[from..from + in_file.min(virtual_size)]);
    }
    // The addresses it has in it, by its table of them: blocks of a page's place, their length, and a word for each address.
    let (wanted, table, length) = (word(pe + 0x30) | word(pe + 0x34) << 32, word(pe + 0xB0), word(pe + 0xB4));
    assert_ne!(length, 0, "the program goes anywhere");
    // SAFETY: all of it lies in the image that was written above.
    unsafe {
        let there = |rva: usize| ((base + rva) as *const u32).read_unaligned() as usize;
        let mut block = table;
        while block < table + length {
            let (page, long) = (there(block), there(block + 4));
            assert!(long >= 8, "a block of addresses");
            for at in (block + 8..block + long).step_by(2) {
                let entry = there(at) & 0xFFFF;
                // (10: an address of 64 bits. 0 fills the block up.)
                assert!(matches!(entry >> 12, 0 | 10), "a kind of address: {entry:#x}");
                if entry >> 12 == 10 {
                    let address = (base + page + (entry & 0xFFF)) as *mut usize;
                    address.write_unaligned(address.read_unaligned().wrapping_sub(wanted).wrapping_add(base));
                }
            }
            block += long;
        }
    }
    (base, size)
}

#[test]
fn the_usual_engines_fixes_find_their_places_behind_this_engines() {
    let Some(file) = std::env::var_os("LEONIDA_GAME_DIR").and_then(|dir| std::fs::read(std::path::Path::new(&dir).join(title::PROGRAM)).ok()) else {
        println!("SKIP: LEONIDA_GAME_DIR has no {}", title::PROGRAM);
        return;
    };
    assert_eq!(blake3::hash(&file).to_hex().as_str(), title::BUILD);
    // (Each change can be made once in a process, and other tests make some of them.)
    const ALONE: &str = "LEONIDA_NATIVE_TEST_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let name = std::thread::current().name().unwrap().to_owned();
        let ran = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &name, "--nocapture"]).env(ALONE, "1").output().unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ran.stderr));
        return;
    }
    let (base, _) = mapped(&file);
    let _log = tracing::subscriber::set_default(Log);
    let hooks = leonida_native_game::hooks::hooks(title::BUILD).unwrap();
    // SAFETY: the program of the build, mapped, of which nothing runs.
    unsafe {
        engine::threads::recording_threads(base);
        render::reflex::install(base, hooks);
        engine::install(base).unwrap();
        // (With the calls that wake the recording threads late, as with more threads than the engine's five.)
        const LINE: &str = "the longest recording jobs go first, by the usual engine's rules; its recording threads are woken when all are queued";
        assert!(SAID.lock().unwrap().iter().any(|(_, line)| line.contains(LINE)), "{:#?}", SAID.lock().unwrap());
        // (And the small pools of the card's records are looked at, whatever else of this engine's went in before.)
        assert!(!SAID.lock().unwrap().iter().any(|(level, line)| *level <= Level::WARN && line.contains("small records")), "{:#?}", SAID.lock().unwrap());
        // SAFETY: the bytes of a call in the mapped program.
        let call = unsafe { ((base + engine::card_records::ASKS.0) as *const [u8; 5]).read() };
        assert!(call[0] == 0xE8 && call != engine::card_records::ASKS.1, "{call:02x?}: nobody counts there");
        SAID.lock().unwrap().clear();
        let host = leonida_native_usual::Host { end: |_| {}, updates: render::reflex::sees_updates(), weather: leonida_native_usual::Weather::Ours, rays: false, without_rays: || {}, screen_peak: || None, peak_is_chosen: || Some(false) };
        leonida_native_usual::install(base, host);
    }
    let said = SAID.lock().unwrap();
    for (level, line) in said.iter() {
        println!("{level} {line}");
    }
    let refused: Vec<_> = said.iter().filter(|(level, _)| *level <= Level::WARN).collect();
    assert!(refused.is_empty(), "{refused:#?}");
    // (One that has no table for the build says nothing.)
    assert!(said.iter().any(|(_, line)| line.contains("an empty pool of jobs is no wait without end")));
    assert!(render::reflex::sees_updates());
    // And none of them stands where the renderer has its own.
    for (rva, code) in render::places_of_ours() {
        // SAFETY: code of the program mapped above.
        let is = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, code.len()) };
        assert_eq!(is, code, "+{rva:#x}");
    }
}
