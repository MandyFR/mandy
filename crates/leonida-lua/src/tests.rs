//! The runtime driven without a title: a fake host, mods written to a
//! temporary folder, passes called by hand.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use leonida_menu::model::Value as MenuValue;
use leonida_menu::mods::{Event, ModKind, ModPage};
use leonida_menu::overlay::Cmd;

use crate::input::Pad;
use crate::platform::Platform;
use crate::runtime::{Config, Runtime, Status};
use crate::sandbox::Budget;

/// A host that records what the mods do and holds a buffer of "title" memory.
struct Fake {
    keys: RefCell<HashSet<u8>>,
    pad: Cell<Pad>,
    menu_open: Cell<bool>,
    title_menu: Cell<bool>,
    overlay: RefCell<Vec<Vec<Cmd>>>,
    injected: RefCell<Vec<Vec<u8>>>,
    pages: RefCell<Vec<Vec<ModPage>>>,
    values: RefCell<Vec<(usize, usize, MenuValue)>>,
    events: RefCell<Vec<Event>>,
    logs: RefCell<Vec<String>>,
    /// The buffer standing for the title's image; its last 16 bytes are
    /// read-only.
    memory: RefCell<Image>,
    base: Cell<usize>,
}

const READ_ONLY: usize = 16;

/// The size of the fake image, and of a page.
const IMAGE: usize = 4096;

/// A buffer of `IMAGE` bytes that starts on a page, as a real image does: a
/// scan reads by pages where a stretch is not all readable, and a page only
/// part of which is the buffer would be skipped whole.
struct Image {
    buf: Vec<u8>,
    at: usize,
}

impl Image {
    fn new() -> Image {
        let buf = vec![0u8; 2 * IMAGE];
        let at = buf.as_ptr().align_offset(IMAGE);
        Image { buf, at }
    }
}

impl std::ops::Deref for Image {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.buf[self.at..self.at + IMAGE]
    }
}

impl std::ops::DerefMut for Image {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.buf[self.at..self.at + IMAGE]
    }
}

impl Fake {
    fn new() -> Rc<Fake> {
        let memory = Image::new();
        let base = memory.as_ptr() as usize;
        Rc::new(Fake {
            keys: RefCell::default(),
            pad: Cell::new(Pad::default()),
            menu_open: Cell::new(false),
            title_menu: Cell::new(false),
            overlay: RefCell::default(),
            injected: RefCell::default(),
            pages: RefCell::default(),
            values: RefCell::default(),
            events: RefCell::default(),
            logs: RefCell::default(),
            memory: RefCell::new(memory),
            base: Cell::new(base),
        })
    }

    fn logs(&self) -> Vec<String> {
        self.logs.borrow().clone()
    }

    fn last_log(&self) -> String {
        self.logs.borrow().last().cloned().unwrap_or_default()
    }

    /// The mods' log lines of mod `name` only.
    fn of(&self, name: &str) -> Vec<String> {
        let prefix = format!("[{name}] ");
        self.logs
            .borrow()
            .iter()
            .filter_map(|l| l.strip_prefix(&prefix).map(str::to_owned))
            .collect()
    }
}

impl Platform for Fake {
    fn key_down(&self, vk: u8) -> bool {
        self.keys.borrow().contains(&vk)
    }
    fn pad(&self) -> Pad {
        self.pad.get()
    }
    fn menu_open(&self) -> bool {
        self.menu_open.get()
    }

    fn title_menu(&self) -> bool {
        self.title_menu.get()
    }
    fn publish_overlay(&self, cmds: &[Cmd]) {
        self.overlay.borrow_mut().push(cmds.to_vec());
    }
    fn inject_keys(&self, keys: &[u8]) {
        self.injected.borrow_mut().push(keys.to_vec());
    }
    fn set_menu_pages(&self, pages: Vec<ModPage>) {
        self.pages.borrow_mut().push(pages);
    }
    fn set_menu_value(&self, page: usize, item: usize, value: MenuValue) {
        self.values.borrow_mut().push((page, item, value));
    }
    fn menu_events(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
    fn take_reload(&self) -> bool {
        false
    }
    fn screenshot(&self) -> Result<String, String> {
        Ok("shot.png".into())
    }
    fn log(&self, mod_name: &str, line: &str) {
        self.logs.borrow_mut().push(format!("[{mod_name}] {line}"));
    }
    fn read(&self, address: usize, out: &mut [u8]) -> bool {
        let mem = self.memory.borrow();
        let base = self.base.get();
        if address < base || address + out.len() > base + mem.len() {
            return false;
        }
        // SAFETY: inside the buffer, which the fake owns.
        unsafe {
            std::ptr::copy_nonoverlapping(
                mem.as_ptr().add(address - base),
                out.as_mut_ptr(),
                out.len(),
            )
        };
        true
    }
    fn write(&self, address: usize, data: &[u8]) -> bool {
        let mut mem = self.memory.borrow_mut();
        let base = self.base.get();
        let len = mem.len();
        if address < base || address + data.len() > base + len - READ_ONLY {
            return false;
        }
        // SAFETY: inside the buffer, which the fake owns.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                mem.as_mut_ptr().add(address - base),
                data.len(),
            )
        };
        true
    }
    fn image(&self) -> Option<(usize, usize)> {
        Some((self.base.get(), self.memory.borrow().len()))
    }
}

/// A mods folder with these mods (`(folder, mod.json text, main.lua text)`).
fn folder(mods: &[(&str, &str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, json, code) in mods {
        let at = dir.path().join(name);
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("mod.json"), json).unwrap();
        std::fs::write(at.join("main.lua"), code).unwrap();
    }
    dir
}

const JSON: &str = r#"{"script": "main.lua"}"#;

fn rig(mods: &[(&str, &str)]) -> (tempfile::TempDir, Rc<Fake>, Runtime) {
    rig_with(mods, Config::default())
}

fn rig_with(mods: &[(&str, &str)], config: Config) -> (tempfile::TempDir, Rc<Fake>, Runtime) {
    let all: Vec<(&str, &str, &str)> = mods.iter().map(|(n, c)| (*n, JSON, *c)).collect();
    let dir = folder(&all);
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), config);
    rt.load_dir(dir.path());
    (dir, fake, rt)
}

fn pass(rt: &mut Runtime, frame: u64) {
    rt.pass(frame, Instant::now());
}

fn status(rt: &Runtime, name: &str) -> Status {
    rt.mods()
        .into_iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no mod {name}: {:?}", rt.mods()))
        .1
}

#[test]
fn the_api_version_is_one() {
    assert_eq!(crate::API_VERSION, 1);
    let (_d, fake, _rt) = rig(&[(
        "a",
        "leonida.log('v', leonida.api_version, type(leonida.version))",
    )]);
    assert_eq!(fake.of("a"), ["v 1 string"]);
}

#[test]
fn what_is_forbidden_is_gone_and_what_is_safe_is_there() {
    let code = r#"
        local gone = {}
        local function chk(name, v) if v ~= nil then gone[#gone + 1] = name end end
        chk("io", io); chk("debug", debug); chk("package", package)
        chk("dofile", dofile); chk("loadfile", loadfile); chk("string.dump", string.dump)
        chk("string.dump through a string", ("x").dump)
        chk("os.execute", os.execute); chk("os.remove", os.remove); chk("os.rename", os.rename)
        chk("os.exit", os.exit); chk("os.getenv", os.getenv); chk("os.tmpname", os.tmpname)
        chk("os.setlocale", os.setlocale); chk("socket", socket); chk("require_c", package and package.loadlib)
        chk("loadlib", loadlib); chk("newproxy", newproxy); chk("getfenv", getfenv)
        leonida.log("gone:" .. table.concat(gone, ","))
        local there = {}
        for _, f in ipairs({ string.rep, math.floor, os.time, os.clock, os.date, os.difftime, table.insert,
                             utf8.char, coroutine.create, pcall, xpcall, select, setmetatable, tostring,
                             load, require, print, collectgarbage }) do
            there[#there + 1] = type(f)
        end
        leonida.log("there:" .. table.concat(there, ","))
        -- A precompiled chunk is refused; a text one runs, in this mod's environment.
        local f, e = load("\27Lua\84\0")
        leonida.log("binary:", f == nil, e ~= nil)
        leonida.log("text:", load("return 1 + 1")())
        Z = 5
        leonida.log("env:", load("return Z")(), _G.Z, rawget(_G, "leonida") ~= nil)
        -- No way to a C module, and no file outside the folder through require.
        leonida.log("req1:", pcall(require, "socket"))
        leonida.log("req2:", pcall(require, "../x"))
        leonida.log("gc:", pcall(collectgarbage, "stop"))
        leonida.log("gc2:", type(collectgarbage("count")))
    "#;
    let (_d, fake, _rt) = rig(&[("a", code)]);
    let log = fake.of("a");
    assert_eq!(log[0], "gone:", "{log:?}");
    assert_eq!(log[1], format!("there:{}", ["function"; 18].join(",")));
    assert_eq!(log[2], "binary: true true");
    assert_eq!(log[3], "text: 2");
    assert_eq!(log[4], "env: 5 5 true");
    assert!(
        log[5].starts_with("req1: false ") && log[5].contains("not found"),
        "{}",
        log[5]
    );
    assert!(
        log[6].starts_with("req2: false ") && log[6].contains("bad module name"),
        "{}",
        log[6]
    );
    assert!(log[7].starts_with("gc: false "), "{}", log[7]);
    assert_eq!(log[8], "gc2: number");
}

#[test]
fn a_mod_cannot_change_what_another_mod_sees() {
    let a = r#"
        string.rep = nil
        math.floor = function() return "mine" end
        getmetatable("").__index.shout = function() return "A" end
        Shared = 1
    "#;
    let b = r#"
        leonida.log(type(string.rep), math.floor(1.5), ("x").shout, Shared, type(getmetatable("").__index.rep))
    "#;
    let (_d, fake, _rt) = rig(&[("a", a), ("b", b)]);
    assert_eq!(fake.of("b"), ["function 1 nil nil function"]);
}

#[test]
fn a_mod_that_holds_memory_does_not_starve_another() {
    // A holds nearly the whole limit; B's ordinary allocation still succeeds,
    // and B's count is its own memory, not A's.
    let a = "Held = {} for i = 1, 120 do Held[i] = string.rep('a', 1 << 20) end";
    let b = r#"
        local ok, s = pcall(string.rep, "b", 40 << 20)
        leonida.log(ok, ok and #s, collectgarbage("count") < 64 * 1024)
    "#;
    let (_d, fake, rt) = rig(&[("a", a), ("b", b)]);
    assert_eq!(fake.of("b"), ["true 41943040 true"]);
    assert_eq!(status(&rt, "a"), Status::Running);
}

#[test]
fn frame_key_and_menu_events_reach_the_handlers_in_order() {
    let a = r#"
        local frames = 0
        leonida.on("frame", function(dt) frames = frames + 1
            leonida.log("A frame", frames, leonida.frame(), type(dt), dt >= 0) end)
        leonida.on("key", function(key, down) leonida.log("A key", key, down) end)
        leonida.on("menu_open", function() leonida.log("A menu") end)
    "#;
    let b = r#"leonida.on("frame", function() leonida.log("B frame") end)"#;
    let (_d, fake, mut rt) = rig(&[("a", a), ("b", b)]);
    // No presents yet: no frame handlers.
    pass(&mut rt, 0);
    assert!(fake.logs().is_empty());
    pass(&mut rt, 1);
    assert_eq!(fake.logs(), ["[a] A frame 1 1 number true", "[b] B frame"]);
    // The same frame again: the frame handlers wait for a present.
    pass(&mut rt, 1);
    assert_eq!(fake.logs().len(), 2);
    pass(&mut rt, 5);
    assert_eq!(fake.last_log(), "[b] B frame");
    assert_eq!(fake.of("a").last().unwrap(), "A frame 2 5 number true");
    // Keys: one event for the press and one for the release, named.
    fake.logs.borrow_mut().clear();
    fake.keys.borrow_mut().extend([b'W', 0x73, 0x10]);
    pass(&mut rt, 5);
    let mut keys = fake.of("a");
    keys.sort();
    assert_eq!(keys, ["A key F4 true", "A key Shift true", "A key W true"]);
    pass(&mut rt, 5);
    assert_eq!(fake.of("a").len(), 3, "a held key is one event");
    fake.keys.borrow_mut().remove(&b'W');
    pass(&mut rt, 5);
    assert_eq!(fake.of("a").last().unwrap(), "A key W false");
    // The menu opening is one event, when it opens.
    fake.menu_open.set(true);
    pass(&mut rt, 5);
    pass(&mut rt, 5);
    assert_eq!(fake.of("a").iter().filter(|l| *l == "A menu").count(), 1);
    fake.menu_open.set(false);
    pass(&mut rt, 5);
    fake.menu_open.set(true);
    pass(&mut rt, 5);
    assert_eq!(fake.of("a").iter().filter(|l| *l == "A menu").count(), 2);
}

#[test]
fn input_is_read_by_name() {
    let code = r#"
        leonida.log("keys", leonida.key_down("w"), leonida.key_down("F5"), leonida.key_down("Space"))
        local p = leonida.pad()
        leonida.log("pad", p.connected, p.a, p.b, p.rb, p.lt, p.lx, p.ly)
        leonida.log("bad", pcall(leonida.key_down, "NotAKey"))
        leonida.log("badev", pcall(leonida.on, "tick", print))
    "#;
    let dir = folder(&[("a", JSON, code)]);
    let fake = Fake::new();
    fake.keys.borrow_mut().insert(b'W');
    fake.pad.set(Pad {
        connected: true,
        buttons: 0x1000 | 0x0200,
        lt: 0.5,
        lx: -1.0,
        ..Pad::default()
    });
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    let log = fake.of("a");
    assert_eq!(log[0], "keys true false false");
    assert_eq!(log[1], "pad true true false true 0.5 -1.0 0.0");
    assert!(log[2].starts_with("bad false ") && log[2].contains("unknown key"));
    assert!(log[3].starts_with("badev false ") && log[3].contains("unknown event"));
}

#[test]
fn a_mod_that_fails_is_switched_off_and_the_others_go_on() {
    let bad = r#"
        local n = 0
        leonida.on("frame", function() n = n + 1; if n == 2 then error("boom") end end)
        local page = leonida.menu.page("Bad page")
        page:action("Go", function() end)
        leonida.hold_keys({"W"})
    "#;
    let good = r#"
        local n = 0
        leonida.on("frame", function() n = n + 1; leonida.log("good", n) end)
        leonida.menu.page("Good page"):toggle("On", true, function() end)
        leonida.hold_keys({"A"})
    "#;
    let (_d, fake, mut rt) = rig(&[("a_bad", bad), ("b_good", good)]);
    assert_eq!(status(&rt, "a_bad"), Status::Running);
    // Both loaded: two pages, both keys held.
    assert_eq!(fake.pages.borrow().last().unwrap().len(), 2);
    assert_eq!(fake.injected.borrow().last().unwrap(), b"AW");
    for frame in 1..=3 {
        pass(&mut rt, frame);
    }
    match status(&rt, "a_bad") {
        Status::Failed(why) => assert!(why.contains("boom"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(status(&rt, "b_good"), Status::Running);
    assert_eq!(fake.of("b_good"), ["good 1", "good 2", "good 3"]);
    // Its page and its held key went with it; the other's stay.
    let pages = fake.pages.borrow().last().unwrap().clone();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].title, "Good page");
    assert_eq!(fake.injected.borrow().last().unwrap(), b"A");
    assert!(
        fake.of("a_bad")
            .iter()
            .any(|l| l.contains("disabled") && l.contains("boom"))
    );
    // It does not run again.
    pass(&mut rt, 4);
    assert_eq!(
        fake.of("a_bad")
            .iter()
            .filter(|l| l.contains("boom"))
            .count(),
        1
    );
}

#[test]
fn errors_at_load_and_odd_errors_disable_only_their_mod() {
    let (_d, fake, mut rt) = rig(&[
        ("a_syntax", "this is not lua"),
        ("b_runtime", "local x = nil; x.y = 1"),
        ("c_table", "error({code = 7})"),
        ("d_event", "leonida.on('nope', function() end)"),
        (
            "e_ok",
            "leonida.on('frame', function() leonida.log('ok') end)",
        ),
        ("f_bad_arg", "leonida.rect('x')"),
        (
            "g_memory",
            "local t = {} for i = 1, 1e9 do t[i] = ('x'):rep(1000) .. i end",
        ),
    ]);
    for name in [
        "a_syntax",
        "b_runtime",
        "c_table",
        "d_event",
        "f_bad_arg",
        "g_memory",
    ] {
        assert!(
            matches!(status(&rt, name), Status::Failed(_)),
            "{name}: {:?}",
            status(&rt, name)
        );
    }
    assert_eq!(status(&rt, "e_ok"), Status::Running);
    pass(&mut rt, 1);
    assert_eq!(fake.of("e_ok"), ["ok"]);
}

#[test]
fn a_loop_that_never_ends_runs_out_of_time_even_inside_pcall() {
    let config = Config {
        budget: Budget {
            call: Duration::from_millis(60),
            load: Duration::from_millis(60),
        },
    };
    let (_d, fake, mut rt) = rig_with(
        &[
            ("a_load", "while true do end"),
            (
                "b_frame",
                "leonida.on('frame', function() while true do end end)",
            ),
            (
                "c_pcall",
                "leonida.on('frame', function() while true do pcall(function() while true do end end) end end)",
            ),
            (
                "d_coroutine",
                "leonida.on('frame', function() while true do coroutine.resume(coroutine.create(function() while true do end end)) end end)",
            ),
            (
                "e_ok",
                "leonida.on('frame', function() leonida.log('ok') end)",
            ),
        ],
        config,
    );
    assert!(matches!(status(&rt, "a_load"), Status::Failed(w) if w.contains("time budget")));
    let began = Instant::now();
    pass(&mut rt, 1);
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    for name in ["b_frame", "c_pcall", "d_coroutine"] {
        assert!(
            matches!(status(&rt, name), Status::Failed(w) if w.contains("time budget")),
            "{name}"
        );
    }
    assert_eq!(fake.of("e_ok"), ["ok"]);
    pass(&mut rt, 2);
    assert_eq!(fake.of("e_ok").len(), 2);
}

#[test]
fn a_loop_of_native_calls_runs_out_of_time_too() {
    // `string.rep` runs no VM instructions, and each loop runs fewer than the
    // hook's 4000 (about 6 an iteration): only a look at the clock when a
    // function is called sees the deadline. Unchecked, each loop takes many
    // times the budget (about 70 times on a fast desktop, in a debug build).
    let config = Config {
        budget: Budget {
            call: Duration::from_millis(20),
            load: Duration::from_secs(2),
        },
    };
    let native = "for i = 1, 200 do local s = string.rep('x', 4 << 20) end";
    let plain = format!("leonida.on('frame', function() {native} leonida.log('done') end)");
    let in_pcall = format!(
        "leonida.on('frame', function() pcall(function() {native} end) leonida.log('done') end)"
    );
    let in_coroutine = format!(
        "leonida.on('frame', function()
             coroutine.resume(coroutine.create(function() {native} end))
             leonida.log('done')
         end)"
    );
    let (_d, fake, mut rt) = rig_with(
        &[
            ("a_native", &plain),
            ("b_pcall", &in_pcall),
            ("c_coroutine", &in_coroutine),
            (
                "d_ok",
                "leonida.on('frame', function() leonida.log('ok') end)",
            ),
        ],
        config,
    );
    pass(&mut rt, 1);
    for name in ["a_native", "b_pcall", "c_coroutine"] {
        assert!(
            matches!(status(&rt, name), Status::Failed(w) if w.contains("time budget")),
            "{name}: {:?}",
            status(&rt, name)
        );
        assert!(
            !fake.of(name).iter().any(|l| l == "done"),
            "{name}: {:?}",
            fake.of(name)
        );
    }
    assert_eq!(fake.of("d_ok"), ["ok"]);
}

#[test]
fn a_call_that_panics_leaves_no_deadline_behind() {
    // Between calls nothing is timed: a call that ended by unwinding must not
    // leave its deadline for what the host runs next (setting a mod up).
    let guard = crate::sandbox::Guard::default();
    let lua = crate::sandbox::new_lua(&guard).unwrap();
    let setup: mlua::Function = lua.load("return function() end").eval().unwrap();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        guard.run(Duration::ZERO, || panic!("the host's own fault"))
    }));
    assert!(unwound.is_err());
    std::thread::sleep(Duration::from_millis(2));
    setup.call::<()>(()).unwrap();
    assert!(!guard.tripped());
}

#[test]
fn a_yield_still_goes_through_pcall() {
    let code = r#"
        local co = coroutine.create(function() local ok, v = pcall(coroutine.yield, 1); return v end)
        local _, first = coroutine.resume(co)
        local _, last = coroutine.resume(co, "back")
        leonida.log("co", first, last)
    "#;
    let (_d, fake, _rt) = rig(&[("a", code)]);
    assert_eq!(fake.of("a"), ["co 1 back"]);
}

#[test]
fn memory_is_read_and_written_through_the_checked_path() {
    let (_d, fake, mut rt) = rig(&[(
        "a",
        r#"
        local base, size = leonida.memory.base()
        local m = leonida.memory
        leonida.log("base", base ~= nil, size)
        leonida.log("w", m.write_u32(base + 8, 0xDEADBEEF), m.write_f32(base + 16, 1.5),
                    m.write_bytes(base + 32, "\1\2\3\4\5"), m.write_u8(base + 40, 255), m.write_u64(base + 48, 1 << 40))
        leonida.log("r", m.read_u32(base + 8), m.read_f32(base + 16), m.read_u8(base + 40), m.read_u64(base + 48), m.read_u16(base + 8), m.read_i32(base + 8))
        leonida.log("bytes", #m.read_bytes(base + 32, 5), m.read_bytes(base + 32, 5):byte(1, -1))
        -- Not there: nil, and false for a write. Nothing faults.
        leonida.log("bad", m.read_u32(0), m.read_u32(16), m.read_u32(-5), m.read_u32(base + size - 2),
                    m.read_u32(base - 4), m.write_u32(0, 1), m.write_u32(base + size, 1), m.read_bytes(base, 0),
                    m.read_bytes(base, 1 << 30), m.read_u32(math.maxinteger))
        -- Read-only tail: readable, not writable.
        leonida.log("ro", m.read_u32(base + size - 4), m.write_u32(base + size - 4, 7), m.write_u8(base + 1, 256), m.write_u8(base + 1, -1))
        leonida.log("neg", m.write_u32(base + 64, -1), m.read_u32(base + 64), m.read_i32(base + 64))
        -- A scan, with a wildcard.
        m.write_bytes(base + 100, "\x48\x8B\x05\x11\x22\x33\x44")
        m.write_bytes(base + 900, "\x48\x8B\x0D\x99\x22\x33\x44")
        local hits = m.scan("48 8B ?? ?? 22 33 44")
        leonida.log("scan", #hits, hits[1] - base, hits[2] - base)
        leonida.log("scan2", #m.scan("48 8B ?? ?? 22 33 44", {max = 1}), #m.scan("48 8B", {start = base + 200, size = 1000}))
        leonida.log("scan3", m.scan("zz"))
        leonida.log("scan4", m.scan("?? ??"))
    "#,
    )]);
    let log = fake.of("a");
    assert_eq!(log[0], "base true 4096");
    assert_eq!(log[1], "w true true true true true");
    assert_eq!(
        log[2],
        format!(
            "r {} 1.5 255 {} {} {}",
            0xDEADBEEFu32,
            1u64 << 40,
            0xBEEFu16,
            0xDEADBEEFu32 as i32
        )
    );
    assert_eq!(log[3], "bytes 5 1 2 3 4 5");
    assert_eq!(log[4], "bad nil nil nil nil nil false false nil nil nil");
    assert_eq!(log[5], "ro 0 false false false");
    assert_eq!(log[6], format!("neg true {} -1", u32::MAX));
    assert_eq!(log[7], "scan 2 100 900");
    assert_eq!(log[8], "scan2 1 1");
    assert!(log[9].starts_with("scan3 nil bad pattern"), "{}", log[9]);
    assert!(log[10].starts_with("scan4 nil bad pattern"), "{}", log[10]);
    // The write really landed in the buffer.
    let mem = fake.memory.borrow();
    assert_eq!(&mem[8..12], &0xDEADBEEFu32.to_le_bytes());
    assert_eq!(&mem[16..20], &1.5f32.to_le_bytes());
    assert_eq!(mem[40], 255);
    drop(mem);
    // And a mod that has no memory to touch (no title) just gets nil and false.
    let _ = &mut rt;
}

#[test]
fn a_scan_covers_a_bounded_range_and_its_options_are_checked() {
    let (_d, fake, _rt) = rig(&[(
        "a",
        r#"
        local m = leonida.memory
        local base = m.base()
        m.write_bytes(base + 100, "\x48\x8B")
        -- A scan may not cover the whole address space: it is refused.
        local far, why = m.scan("48 8B", {start = base, size = 0x20000000, max = 1})
        leonida.log("far", far, why)
        -- A bad option is refused, not turned into something else.
        leonida.log("neg", m.scan("48 8B", {start = -1}))
        leonida.log("typ", m.scan("48 8B", {size = "x"}))
        leonida.log("small", m.scan("48 8B", {size = -16}))
        leonida.log("many", m.scan("48 8B", {max = -1}))
    "#,
    )]);
    assert_eq!(
        fake.of("a"),
        [
            "far nil a scan covers at most 268435456 bytes",
            "neg nil `start` is negative",
            "typ nil `size` is not a whole number",
            "small nil `size` is negative",
            "many nil `max` is negative",
        ]
    );
}

#[test]
fn a_scan_without_a_size_reaches_the_end_of_the_image() {
    let (_d, fake, _rt) = rig(&[(
        "a",
        r#"
        local m = leonida.memory
        local base, size = m.base()
        -- A marker near the top of the image.
        m.write_bytes(base + size - 100, "\xDE\xAD\xBE\xEF")
        leonida.log("tail", #m.scan("DE AD BE EF"), #m.scan("DE AD BE EF", {start = base - 100}))
    "#,
    )]);
    assert_eq!(fake.of("a"), ["tail 1 1"]);
}

#[test]
fn the_fake_image_starts_on_a_page_like_a_real_one() {
    // A scan reads by pages when a stretch is not all readable, and a page that
    // is only partly the fake's buffer is not readable at all: on a real image,
    // which is pages, that never happens. A buffer starting anywhere in a page
    // made `a_scan_without_a_size_reaches_the_end_of_the_image` fail about one run in twenty.
    let fake = Fake::new();
    let (base, size) = fake.image().unwrap();
    assert_eq!(base % 4096, 0, "the image starts at {base:#x}");
    assert_eq!(size % 4096, 0);
}

#[test]
fn drawing_is_a_list_cleared_every_frame_and_free_when_nothing_is_drawn() {
    let (_d, fake, mut rt) = rig(&[(
        "a",
        r##"
        local on = true
        leonida.on("frame", function()
            if on then
                leonida.text(10, 20, "hello", {size = 30, color = "#FF8000"})
                leonida.text(1, 2, "plain")
                leonida.rect(5, 6, 70, 8, {1, 2, 3, 4})
                leonida.rect(0, 0, 3, 3, 0xFF000080)
                leonida.rect(0, 0, 3, 3, {r = 9, g = 8, b = 7})
            end
        end)
        leonida.on("key", function(k, down) if down and k == "Q" then on = false end end)
    "##,
    )]);
    // Loading drew nothing and published nothing.
    assert!(fake.overlay.borrow().is_empty());
    pass(&mut rt, 1);
    let first = fake.overlay.borrow().last().unwrap().clone();
    assert_eq!(first.len(), 5);
    assert_eq!(
        first[0],
        Cmd::Text {
            x: 10.0,
            y: 20.0,
            text: "hello".into(),
            size: 30.0,
            colour: [255, 128, 0, 255]
        }
    );
    assert!(
        matches!(&first[1], Cmd::Text { size, colour: [255, 255, 255, 255], .. } if *size == 20.0)
    );
    assert_eq!(
        first[2],
        Cmd::Rect {
            x: 5.0,
            y: 6.0,
            w: 70.0,
            h: 8.0,
            colour: [1, 2, 3, 4]
        }
    );
    assert!(matches!(
        &first[3],
        Cmd::Rect {
            colour: [255, 0, 0, 128],
            ..
        }
    ));
    assert!(matches!(
        &first[4],
        Cmd::Rect {
            colour: [9, 8, 7, 255],
            ..
        }
    ));
    // Cleared each frame: the same five again, not ten.
    pass(&mut rt, 2);
    assert_eq!(fake.overlay.borrow().last().unwrap().len(), 5);
    // Stops drawing: one empty list to clear the picture, then nothing at all.
    fake.keys.borrow_mut().insert(b'Q');
    pass(&mut rt, 3);
    assert!(fake.overlay.borrow().last().unwrap().is_empty());
    let published = fake.overlay.borrow().len();
    pass(&mut rt, 4);
    pass(&mut rt, 5);
    assert_eq!(fake.overlay.borrow().len(), published);
}

#[test]
fn a_mod_draws_smooth_shapes_and_sets_its_texts() {
    use leonida_menu::font::Face;
    use leonida_menu::overlay::{Align, Base, Label};
    use leonida_menu::vector::{Ink, Pen};
    let code = r##"
        leonida.on("frame", function()
            leonida.line(1, 2, 3, 4)
            leonida.arc(50, 60, 10, 0, math.pi, 5, "#FF0000", {cap = "round"})
            leonida.disc(5, 6, 7, {radial = {5, 6, 0, 7}, stops = {{0, 0xFFFFFF}, {1, {1, 2, 3, 0}}}}, {blur = 3})
            leonida.path("M0 0H10V10Z", {x = 100, y = 200, scale = 2, fill = "#00FF00", stroke = {linear = {0, 0, 10, 0},
                stops = {{0, "#000000"}, {1, "#FFFFFF"}}}, width = 1.5, blur = 1})
            leonida.path("M0 0L1 1", {stroke = 0x0000FF})
            leonida.path("M0 0H1V1Z", {})
            leonida.text(1, 2, "12", {font = "light", align = "center", base = "line", even = true, size = 30})
            leonida.text(1, 2, "12", {size = 30})
        end)
    "##;
    let (_d, fake, mut rt) = rig(&[("a", code)]);
    pass(&mut rt, 1);
    assert_eq!(status(&rt, "a"), Status::Running, "{:?}", fake.logs());
    let cmds = fake.overlay.borrow().last().unwrap().clone();
    let shapes: Vec<_> = cmds.iter().filter_map(|c| if let Cmd::Shape(s) = c { Some(s) } else { None }).collect();
    assert_eq!((cmds.len(), shapes.len()), (9, 7));
    assert_eq!(shapes[0].lines[0].points, [(1.0, 2.0), (3.0, 4.0)]);
    assert_eq!((shapes[0].pen, &shapes[0].ink), (Some(Pen { width: 1.0, round: false }), &Ink::Flat([255; 4])));
    assert_eq!((shapes[1].pen, &shapes[1].ink), (Some(Pen { width: 5.0, round: true }), &Ink::Flat([255, 0, 0, 255])));
    let end = *shapes[1].lines[0].points.last().unwrap();
    assert!((end.0 - 40.0).abs() < 1e-3 && (end.1 - 60.0).abs() < 1e-3, "{end:?}");
    let stops = vec![(0.0, [255; 4]), (1.0, [1, 2, 3, 0])];
    assert_eq!(shapes[2].ink, Ink::Radial { centre: (5.0, 6.0), inner: 0.0, outer: 7.0, stops });
    assert_eq!((shapes[2].pen, shapes[2].blur), (None, 3.0));
    // The path moved and enlarged, its gradient, its stroke and its blur too: what is filled, then the stroke.
    assert_eq!(shapes[3].lines[0].points, [(100.0, 200.0), (120.0, 200.0), (120.0, 220.0)]);
    assert_eq!((shapes[3].pen, &shapes[3].ink, shapes[3].blur), (None, &Ink::Flat([0, 255, 0, 255]), 2.0));
    assert_eq!(shapes[4].pen, Some(Pen { width: 3.0, round: false }));
    assert!(matches!(shapes[4].ink, Ink::Linear { from: (100.0, 200.0), to: (120.0, 200.0), .. }), "{:?}", shapes[4].ink);
    // Only stroked; filled with white when nothing is said.
    assert_eq!((shapes[5].pen.is_some(), &shapes[5].ink), (true, &Ink::Flat([0, 0, 255, 255])));
    assert_eq!((shapes[6].pen, &shapes[6].ink), (None, &Ink::Flat([255; 4])));
    let label = Label {
        x: 1.0,
        y: 2.0,
        text: "12".into(),
        size: 30.0,
        colour: [255; 4],
        face: Face::Light,
        align: Align::Centre,
        base: Base::Line,
        even: true,
    };
    assert_eq!(cmds[7], Cmd::Label(label));
    assert!(matches!(cmds[8], Cmd::Text { .. }));
}

#[test]
fn a_rect_drawn_first_does_not_make_the_shapes_of_later_pictures_count_together() {
    // 4000 points a picture: 20 pictures are past what one of them may hold (65 536).
    let code = r##"
        leonida.on("frame", function()
            leonida.rect(0, 0, 1, 1)
            leonida.path("M0 0" .. ("h1"):rep(3999), {stroke = 0x0000FF})
        end)
    "##;
    let (_d, fake, mut rt) = rig(&[("a", code)]);
    for frame in 1..=20 {
        pass(&mut rt, frame);
    }
    assert_eq!(status(&rt, "a"), Status::Running, "{:?}", fake.logs());
    let cmds = fake.overlay.borrow().last().unwrap().clone();
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Shape(_))), "{cmds:?}");
}

#[test]
fn a_shape_that_cannot_be_read_is_a_mod_error() {
    for bad in [
        "leonida.path('M0 0X', {})",
        "leonida.path('M0 0' .. ('h1'):rep(5000), {})",
        "leonida.path('M0 0h1', {stroke = {linear = {0, 0, 1}, stops = {{0, 0}}}})",
        "leonida.path('M0 0h1', {stroke = {conic = {0, 0, 1}}})",
        "leonida.line(0, 0, 1, 1, 1, 0, {cap = 'pointed'})",
        "leonida.line(0, 0)",
    ] {
        let (_d, _fake, rt) = rig(&[("a", bad)]);
        assert!(matches!(status(&rt, "a"), Status::Failed(_)), "{bad}");
    }
}

#[test]
fn a_mod_written_before_a_text_had_a_font_draws_what_it_drew() {
    let code = r##"
        leonida.on("frame", function()
            leonida.text(1, 2, "a", {size = 30, color = "#FF8000", font = 4})
            leonida.text(1, 2, "a", {size = 30, color = "#FF8000", align = true, base = "up"})
            leonida.text(1, 2, "a", {size = 30, color = "#FF8000", shadow = 1})
        end)
    "##;
    let (_d, fake, mut rt) = rig(&[("a", code)]);
    pass(&mut rt, 1);
    pass(&mut rt, 2);
    assert_eq!(status(&rt, "a"), Status::Running, "{:?}", fake.logs());
    let plain = Cmd::Text { x: 1.0, y: 2.0, text: "a".into(), size: 30.0, colour: [255, 128, 0, 255] };
    assert_eq!(fake.overlay.borrow().last().unwrap(), &vec![plain; 3]);
    // Why is said, once.
    let told = fake.of("a");
    assert!(told.len() == 1 && told[0].contains("no font `4`"), "{told:?}");
}

#[test]
fn a_bad_colour_is_a_mod_error() {
    let (_d, _fake, rt) = rig(&[
        ("a", "leonida.rect(0, 0, 1, 1, 'red')"),
        ("b", "leonida.rect(0, 0, 1, 1, {1, 2})"),
        ("c", "leonida.rect(0, 0, 1, 1, '#12345')"),
        ("d", "leonida.rect(0, 0, 1, 1, '#123456')"),
    ]);
    for name in ["a", "b", "c"] {
        assert!(matches!(status(&rt, name), Status::Failed(_)), "{name}");
    }
    assert_eq!(status(&rt, "d"), Status::Running);
}

#[test]
fn a_mods_menu_page_shows_its_items_and_calls_back_with_what_the_player_did() {
    let (_d, fake, mut rt) = rig(&[(
        "a",
        r#"
        local page = leonida.menu.page("Example")
        local t = page:toggle("Show it", true, function(on) leonida.log("toggle", on) end, "helps")
        local n = page:number("Amount", 2.5, {min = 0, max = 10, step = 0.5, suffix = "x"}, function(v) leonida.log("number", v) end)
        page:action("Do it", function() leonida.log("action") end)
        leonida.log("get", t:get(), n:get())
        leonida.log("set", t:set(false), n:set(99), t:get(), n:get())
        leonida.log("badset", t:set(3), n:set("x"))
    "#,
    )]);
    let pages = fake.pages.borrow().last().unwrap().clone();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].title, "Example");
    let kinds: Vec<_> = pages[0]
        .items
        .iter()
        .map(|i| (i.label.as_str(), i.kind.clone()))
        .collect();
    assert_eq!(kinds[0], ("Show it", ModKind::Toggle(false)));
    assert_eq!(pages[0].items[0].help, "helps");
    assert_eq!(
        kinds[1],
        (
            "Amount",
            ModKind::Number {
                value: 10.0,
                min: 0.0,
                max: 10.0,
                step: 0.5,
                decimals: 1,
                suffix: "x".into()
            }
        )
    );
    assert_eq!(kinds[2], ("Do it", ModKind::Action));
    assert_eq!(
        fake.of("a"),
        [
            "get true 2.5",
            "set true true false 10.0",
            "badset false false"
        ]
    );
    // The player flips, moves and runs.
    fake.logs.borrow_mut().clear();
    *fake.events.borrow_mut() = vec![
        Event {
            page: 0,
            item: 0,
            value: MenuValue::Bool(true),
        },
        Event {
            page: 0,
            item: 1,
            value: MenuValue::Number(3.5),
        },
        Event {
            page: 0,
            item: 2,
            value: MenuValue::None,
        },
        Event {
            page: 7,
            item: 0,
            value: MenuValue::None,
        },
    ];
    pass(&mut rt, 1);
    assert_eq!(fake.of("a"), ["toggle true", "number 3.5", "action"]);
    // The mod's own copy of the values follows.
    let shared = rt.shared().borrow();
    assert_eq!(shared.pages[0].items[0].kind, ModKind::Toggle(true));
    drop(shared);
    // The value a mod sets is told to the menu.
    assert!(
        fake.values
            .borrow()
            .contains(&(0, 0, MenuValue::Bool(false)))
    );
}

#[test]
fn menu_pages_have_limits() {
    let (_d, _fake, rt) = rig(&[
        (
            "a",
            "local p = leonida.menu.page('x') for i = 1, 100 do p:action('i' .. i) end",
        ),
        ("b", "for i = 1, 100 do leonida.menu.page('p' .. i) end"),
        (
            "c",
            "leonida.menu.page('x'):number('n', 1, {min = 5, max = 1})",
        ),
        ("d", "leonida.menu.page('x'):number('n', 1)"),
    ]);
    for name in ["a", "b", "c"] {
        assert!(matches!(status(&rt, name), Status::Failed(_)), "{name}");
    }
    assert_eq!(status(&rt, "d"), Status::Running);
}

#[test]
fn settings_are_read_and_set_by_name_and_others_are_refused() {
    let _one = crate::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (_d, fake, _rt) = rig(&[(
        "a",
        r#"
        leonida.log("names", table.concat(leonida.settings, ","))
        leonida.log("set", leonida.set("menu_scale", 1.25))
        leonida.log("get", leonida.get("menu_scale"))
        leonida.log("bogus", leonida.set("LEONIDA_FPS_CAP", 30))
        leonida.log("nil", leonida.get("bogus"))
        leonida.log("type", leonida.set("menu_scale", {}))
        leonida.log("str", leonida.set("menu_scale", "big"))
        leonida.log("nocap", leonida.get("fps_cap"), leonida.set("fps_cap", 60))
        leonida.set("menu_scale", 1)
    "#,
    )]);
    let log = fake.of("a");
    assert_eq!(
        log[0],
        "names fps_cap,dlss_sharpness,panel,menu_scale,game_speed"
    );
    assert_eq!(log[1], "set true");
    assert_eq!(log[2], "get 1.25");
    assert!(
        log[3].starts_with("bogus false `LEONIDA_FPS_CAP` is not a setting"),
        "{}",
        log[3]
    );
    assert_eq!(log[4], "nil nil");
    assert!(log[5].starts_with("type false "));
    assert!(log[6].starts_with("str false "));
    // The cap has no owner in a test: nil, and a refusal.
    assert!(log[7].starts_with("nocap nil false "), "{}", log[7]);
}

#[test]
fn keys_are_held_for_the_title_until_released_or_the_mod_fails() {
    let a = r#"
        leonida.hold_keys({"W", "shift", "W"})
        leonida.on("frame", function()
            leonida.log("held")
            if leonida.frame() == 2 then leonida.release_keys() end
            if leonida.frame() == 3 then leonida.hold_keys({"A"}) end
            if leonida.frame() == 4 then error("stop") end
        end)
    "#;
    let b = r#"leonida.hold_keys({"A"})"#;
    let (_d, fake, mut rt) = rig(&[("a", a), ("b", b)]);
    let held = |fake: &Fake| fake.injected.borrow().last().cloned().unwrap();
    assert_eq!(held(&fake), [0x10, b'A', b'W']);
    pass(&mut rt, 1);
    assert_eq!(held(&fake), [0x10, b'A', b'W']);
    pass(&mut rt, 2);
    assert_eq!(held(&fake), [b'A']);
    pass(&mut rt, 3);
    assert_eq!(held(&fake), [b'A']);
    let before = fake.injected.borrow().len();
    pass(&mut rt, 4);
    // a fails: its A goes, b's stays (and it is not told again if nothing changed).
    assert_eq!(held(&fake), [b'A']);
    assert!(fake.injected.borrow().len() <= before + 1);
    let (_d, fake, _rt) = rig(&[("a", r#"leonida.hold_keys({"NotAKey"})"#)]);
    assert!(fake.injected.borrow().last().is_none_or(Vec::is_empty));
}

#[test]
fn files_are_the_mods_own() {
    let code = r#"
        local l = leonida.log
        l("w1", leonida.write_file("data.txt", "hello"))
        l("w2", leonida.write_file("sub/deep/data.bin", "\0\1\2"))
        l("r1", leonida.read_file("data.txt"))
        l("r2", #leonida.read_file("sub/deep/data.bin"))
        l("r3", leonida.read_file("missing.txt"))
        l("up", leonida.read_file("../other/main.lua"))
        l("abs", leonida.read_file("C:/Windows/win.ini"))
        l("abs2", leonida.write_file("/x.txt", "x"))
        l("stream", leonida.write_file("a.txt:evil", "x"))
        l("json", leonida.write_file("mod.json", "{}"))
        l("exe", leonida.write_file("x.exe", "x"))
        l("big", leonida.write_file("big.txt", string.rep("x", 2000000)))
        l("own", (leonida.read_file("main.lua")):sub(1, 5))
    "#;
    let (dir, fake, _rt) = rig(&[("a", code), ("other", "-- the other mod")]);
    let log = fake.of("a");
    assert_eq!(log[0], "w1 true");
    assert_eq!(log[1], "w2 true");
    assert_eq!(log[2], "r1 hello");
    assert_eq!(log[3], "r2 3");
    assert!(log[4].starts_with("r3 nil "), "{}", log[4]);
    for (i, key) in [
        (5, "up"),
        (6, "abs"),
        (7, "abs2"),
        (8, "stream"),
        (9, "json"),
        (10, "exe"),
        (11, "big"),
    ] {
        assert!(
            log[i].starts_with(&format!("{key} nil "))
                || log[i].starts_with(&format!("{key} false ")),
            "{}",
            log[i]
        );
    }
    assert_eq!(log[12], "own \n    ");
    assert_eq!(
        std::fs::read(dir.path().join("a/data.txt")).unwrap(),
        b"hello"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a/mod.json")).unwrap(),
        JSON
    );
    assert!(!dir.path().join("x.txt").exists());
}

#[test]
fn write_file_replaces_hard_link_without_changing_outside_file() {
    let dir = folder(&[(
        "a",
        JSON,
        r#"
        local l = leonida.log
        l("w1", leonida.write_file("h.txt", "MOD"))
        l("w2", leonida.write_file("h.txt", "MOD2"))
        l("w3", leonida.write_file("sub/h2.txt", "NESTED"))
        l("dir", leonida.write_file("occupied", "nope"))
    "#,
    )]);
    let outside = dir.path().join("outside.txt");
    std::fs::write(&outside, "KEEP").unwrap();
    let at = dir.path().join("a");
    std::fs::hard_link(&outside, at.join("h.txt")).unwrap();
    std::fs::create_dir_all(at.join("sub")).unwrap();
    std::fs::hard_link(&outside, at.join("sub/h2.txt")).unwrap();
    std::fs::create_dir_all(at.join("occupied")).unwrap();

    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());

    let log = fake.of("a");
    assert_eq!(log[0], "w1 true", "{log:?}");
    assert_eq!(log[1], "w2 true", "{log:?}");
    assert_eq!(log[2], "w3 true", "{log:?}");
    assert!(log[3].starts_with("dir false "), "{log:?}");

    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "KEEP");
    assert_eq!(std::fs::read_to_string(at.join("h.txt")).unwrap(), "MOD2");
    assert_eq!(
        std::fs::read_to_string(at.join("sub/h2.txt")).unwrap(),
        "NESTED"
    );

    for folder in [&at, &at.join("sub")] {
        for entry in std::fs::read_dir(folder).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with(".leonida-write-"),
                "leftover temp file in {}: {name}",
                folder.display()
            );
        }
    }
}

/// PowerShell 5's `-Encoding UTF8` and some editors start a file with U+FEFF, which is no Lua.
#[test]
fn a_script_and_a_module_saved_with_a_byte_order_mark_run() {
    let code = "\u{feff}leonida.log(require('part'))";
    let dir = folder(&[("marked", JSON, code)]);
    let part = dir.path().join("marked/part.lua");
    std::fs::write(part, "\u{feff}return 'read'").unwrap();
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    pass(&mut rt, 1);
    let logs = fake.logs();
    assert_eq!(status(&rt, "marked"), Status::Running, "{logs:?}");
    assert!(logs.iter().any(|l| l.contains("read")), "{logs:?}");
}

#[test]
fn require_loads_the_mods_own_modules_once() {
    let dir = folder(&[(
        "a",
        JSON,
        r#"
        local m = require("helper")
        local again = require("helper")
        leonida.log("m", m.answer(), m == again, (require("pkg.sub")))
        leonida.log("loop", pcall(require, "loop"))
        leonida.log("missing", pcall(require, "nothing"))
    "#,
    )]);
    let at = dir.path().join("a");
    std::fs::write(
        at.join("helper.lua"),
        "COUNT = (COUNT or 0) + 1\nreturn {answer = function() return 42 + COUNT end}",
    )
    .unwrap();
    std::fs::create_dir_all(at.join("pkg")).unwrap();
    std::fs::write(at.join("pkg/sub.lua"), "return 'sub:' .. (...)").unwrap();
    std::fs::write(at.join("loop.lua"), "require('loop')").unwrap();
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    let log = fake.of("a");
    assert_eq!(log[0], "m 43 true sub:pkg.sub", "{log:?}");
    assert!(
        log[1].starts_with("loop false ") && log[1].contains("loop"),
        "{}",
        log[1]
    );
    assert!(
        log[2].starts_with("missing false ") && log[2].contains("not found"),
        "{}",
        log[2]
    );
}

#[test]
fn a_link_out_of_the_mods_folder_is_not_a_module_and_not_a_script() {
    // A link that leads out of the mod's folder: the file it names is read
    // and run by the old code.
    let dir = folder(&[(
        "a",
        JSON,
        r#"
        leonida.log("req", pcall(require, "helper"))
    "#,
    )]);
    let at = dir.path().join("a");
    let outside = dir.path().join("outside.lua");
    std::fs::write(&outside, "return {answer = function() return 42 end}").unwrap();
    if !link(&outside, &at.join("helper.lua")) {
        // No rights to make a link here: nothing to check.
        return;
    }
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    let log = fake.of("a");
    assert!(
        log[0].starts_with("req false ") && log[0].contains("leads out of the mod's folder"),
        "{log:?}"
    );

    // The same for the script the manifest names. The mod is made by hand: the script the manifest
    // names is the link, so there is no file of that name to write first.
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("b");
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join("mod.json"), JSON).unwrap();
    let script = dir.path().join("script.lua");
    std::fs::write(&script, "leonida.log('ran')").unwrap();
    if !link(&script, &at.join("main.lua")) {
        return;
    }
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    let log = fake.of("b");
    assert!(
        log.len() == 1 && log[0].contains("`main.lua` leads out of the mod's folder"),
        "{log:?}"
    );
    assert_eq!(
        status(&rt, "b"),
        crate::runtime::Status::Failed("`main.lua` leads out of the mod's folder".to_owned())
    );
}

#[test]
fn a_directory_link_out_of_the_mods_folder_is_not_a_module_and_not_a_script() {
    // A directory link that leads out of the mod's folder (a symlink to a folder on Unix, a junction on
    // Windows): the module under it is read and run by the old code. A junction needs no rights on
    // Windows, where a file symlink does, so this case runs there too.
    let dir = folder(&[(
        "a",
        JSON,
        r#"
        leonida.log("req", pcall(require, "lib.helper"))
    "#,
    )]);
    let at = dir.path().join("a");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(
        outside.join("helper.lua"),
        "return {answer = function() return 42 end}",
    )
    .unwrap();
    if !dir_link(&outside, &at.join("lib")) {
        // No rights to make a link here: nothing to check.
        return;
    }
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    let log = fake.of("a");
    assert!(
        log[0].starts_with("req false ") && log[0].contains("leads out of the mod's folder"),
        "{log:?}"
    );

    // The same for the script the manifest names.
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("b");
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join("mod.json"), r#"{"script": "lib/main.lua"}"#).unwrap();
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("main.lua"), "leonida.log('ran')").unwrap();
    if !dir_link(&outside, &at.join("lib")) {
        return;
    }
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    let log = fake.of("b");
    assert!(
        log.len() == 1 && log[0].contains("`lib/main.lua` leads out of the mod's folder"),
        "{log:?}"
    );
    assert_eq!(
        status(&rt, "b"),
        crate::runtime::Status::Failed("`lib/main.lua` leads out of the mod's folder".to_owned())
    );
}

#[test]
fn a_link_to_nothing_is_not_written_through() {
    // A link inside the mod's folder whose target is missing: the old check walked past it to the
    // folder that holds it, and `write_file` then made the target, out of the mod's folder. The
    // file link is the case that escaped; it needs rights on Windows, so it runs only where links
    // can be made. The junction (to a missing folder, no rights needed) never escaped (the write
    // failed later, in `create_dir_all`): it pins that `inside()` itself refuses it.
    let dir = folder(&[(
        "a",
        JSON,
        r#"
        leonida.log("file", leonida.write_file("out.txt", "x"))
        leonida.log("dir", leonida.write_file("lib/x.txt", "x"))
    "#,
    )]);
    let at = dir.path().join("a");
    let outside = dir.path().join("outside.txt");
    let made_file = link(&outside, &at.join("out.txt"));
    let gone = dir.path().join("gone");
    let made_dir = dir_link(&gone, &at.join("lib"));
    if !made_file && !made_dir {
        // No rights to make a link here: nothing to check.
        return;
    }
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    let log = fake.of("a");
    for (i, (made, key, name)) in [
        (made_file, "file", "out.txt"),
        (made_dir, "dir", "lib/x.txt"),
    ]
    .into_iter()
    .enumerate()
    {
        if made {
            assert!(
                log[i].starts_with(&format!(
                    "{key} false `{name}` cannot be resolved inside the mod's folder"
                )),
                "{log:?}"
            );
        }
    }
    assert!(!outside.exists() && !gone.exists());
}

/// A link from `link` to `target`, when this machine allows one.
fn link(target: &std::path::Path, link: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        false
    }
}

/// A link from `link` to the folder `target`, when this machine allows one. On Windows a junction
/// (`mklink /J`), which needs no rights; on Unix a symlink to the folder.
fn dir_link(target: &std::path::Path, link: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        false
    }
}

#[test]
fn only_enabled_lua_mods_are_loaded() {
    let dir = folder(&[
        ("on", JSON, "leonida.log('on')"),
        (
            "off",
            r#"{"script": "main.lua", "enabled": false}"#,
            "leonida.log('off')",
        ),
        (
            "assets",
            r#"{"name": "Swaps", "archetype_swaps": []}"#,
            "leonida.log('assets')",
        ),
        (
            "broken",
            r#"{"script": "../main.lua"}"#,
            "leonida.log('broken')",
        ),
        ("noscript", r#"{"script": "gone.lua"}"#, ""),
        (
            "named",
            r#"{"name": "A Nice Name", "script": "main.lua"}"#,
            "leonida.log('named')",
        ),
    ]);
    std::fs::create_dir_all(dir.path().join("nojson")).unwrap();
    std::fs::write(dir.path().join("nojson/main.lua"), "").unwrap();
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    let report = rt.load_dir(dir.path());
    let get = |n: &str| {
        report
            .iter()
            .find(|(name, _)| name == n)
            .map(|(_, s)| s.clone())
    };
    assert_eq!(get("on"), Some(Status::Running));
    assert_eq!(get("off"), Some(Status::Off));
    assert_eq!(get("assets"), None);
    assert!(matches!(get("broken"), Some(Status::Failed(_))));
    assert!(matches!(get("noscript"), Some(Status::Failed(_))));
    assert_eq!(get("A Nice Name"), Some(Status::Running));
    assert_eq!(get("nojson"), None);
    let logged: Vec<_> = fake
        .logs()
        .into_iter()
        .filter(|l| !l.contains("not loaded") && !l.contains("disabled"))
        .collect();
    assert_eq!(logged, ["[A Nice Name] named", "[on] on"]);
}

#[test]
fn log_misc_and_time_work() {
    let (_d, fake, _rt) = rig(&[(
        "a",
        r#"
        leonida.log("a", 1, 2.5, nil, true, {}, print)
        print("via print", 3)
        local t0 = leonida.time()
        leonida.log("time", type(t0), t0 >= 0, leonida.frame())
        leonida.log("shot", leonida.screenshot())
    "#,
    )]);
    let log = fake.of("a");
    assert_eq!(log[0], "a 1 2.5 nil true <table> <function>");
    assert_eq!(log[1], "via print\t3");
    assert_eq!(log[2], "time number true 0");
    assert_eq!(log[3], "shot shot.png");
}

#[test]
fn the_example_mod_ships_disabled_and_runs_when_enabled() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/example_lua");
    let manifest = std::fs::read_to_string(source.join("mod.json")).unwrap();
    assert!(
        !crate::manifest::parse("example_lua", &manifest)
            .unwrap()
            .enabled
    );
    // Enabled, in a folder of its own.
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("example_lua");
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join("mod.json"), manifest.replace("false", "true")).unwrap();
    std::fs::copy(source.join("main.lua"), at.join("main.lua")).unwrap();
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    let report = rt.load_dir(dir.path());
    assert_eq!(report, [("Example Lua mod".to_owned(), Status::Running)]);
    // Its page: a toggle, a number and two actions.
    let pages = fake.pages.borrow().last().unwrap().clone();
    assert_eq!(pages.len(), 1);
    let labels: Vec<_> = pages[0].items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Show the line",
            "Line size",
            "Take a screenshot",
            "Log the image base"
        ]
    );
    // A frame draws the line; F9 turns it off; the actions and events run.
    pass(&mut rt, 1);
    let drawn = fake.overlay.borrow().last().unwrap().clone();
    assert!(
        matches!(&drawn[1], Cmd::Text { text, .. } if text.starts_with("Lua example")),
        "{drawn:?}"
    );
    fake.keys.borrow_mut().insert(0x78);
    pass(&mut rt, 2);
    fake.keys.borrow_mut().clear();
    pass(&mut rt, 3);
    assert!(fake.overlay.borrow().last().unwrap().is_empty());
    *fake.events.borrow_mut() = vec![
        Event {
            page: 0,
            item: 2,
            value: MenuValue::None,
        },
        Event {
            page: 0,
            item: 3,
            value: MenuValue::None,
        },
    ];
    fake.menu_open.set(true);
    pass(&mut rt, 4);
    let log = fake.of("Example Lua mod");
    assert!(log.iter().any(|l| l == "screenshot: shot.png"), "{log:?}");
    assert!(
        log.iter()
            .any(|l| l.contains("the title's image:") && l.contains("4096 bytes")),
        "{log:?}"
    );
    assert!(log.iter().any(|l| l == "the F4 menu was opened"), "{log:?}");
    assert_eq!(status(&rt, "Example Lua mod"), Status::Running);
}

/// Runs `mods/gate_driver`'s logic (driver.lua) on a stub: a simulated clock of 0.1 s steps and 3 frames a
/// step, a player whose position is known from `ready_at` and who walks only while W is held.
const GATE_HARNESS: &str = r#"
local driver = require("driver")
function run(config, seconds, ready_at, moves, jump_until)
  local t, f, held, pos = 0, 0, {}, { 0, 0, 0 }
  local d = driver.new({
    time = function() return t end,
    frame = function() return f end,
    position = function()
      if t >= ready_at then return pos[1], pos[2], pos[3] end
      return nil, "not yet"
    end,
    hold = function(list) held = {} for _, k in ipairs(list) do held[k] = true end end,
    release = function() held = {} end,
    shot = function() return "shot.png" end,
    log = function(...) leonida.log(...) end,
  }, config)
  while t < seconds and d.state ~= "done" do
    t = t + 0.1
    f = f + 3
    if moves and held.W and t >= ready_at then pos[1] = pos[1] + 0.5 end
    -- Until then the title moves the player itself, far, as a load or a cutscene does.
    if jump_until and t < jump_until and t >= ready_at then pos[2] = pos[2] + 100 end
    d:step()
  end
  leonida.log("END", d.state)
end
"#;

fn gate_driver_logs(scenario: &str) -> Vec<String> {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/gate_driver");
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("gate_test");
    std::fs::create_dir_all(&at).unwrap();
    std::fs::copy(source.join("driver.lua"), at.join("driver.lua")).unwrap();
    std::fs::write(
        at.join("mod.json"),
        r#"{"name": "Gate test", "script": "main.lua"}"#,
    )
    .unwrap();
    std::fs::write(at.join("main.lua"), format!("{GATE_HARNESS}\n{scenario}\n")).unwrap();
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    let report = rt.load_dir(dir.path());
    assert_eq!(
        report,
        [("Gate test".to_owned(), Status::Running)],
        "{:?}",
        fake.logs()
    );
    fake.of("Gate test")
}

fn seconds_of(line: &str) -> f64 {
    line.split_whitespace()
        .find_map(|w| w.strip_prefix("t="))
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn the_gate_driver_presses_through_the_menus_then_stands_still() {
    let log = gate_driver_logs(r#"run({ mode = "idle" }, 400, 120, true)"#);
    let presses: Vec<&String> = log.iter().filter(|l| l.starts_with("GATE PRESS")).collect();
    let control = log
        .iter()
        .position(|l| l.starts_with("GATE CONTROL"))
        .expect("no control");
    assert!((3..=6).contains(&presses.len()), "{log:?}");
    // Not before frames come (600 frames and 20 s), then one every 25 s, none once in control.
    assert!(seconds_of(presses[0]) >= 20.0, "{log:?}");
    assert!(
        log[control..].iter().all(|l| !l.starts_with("GATE PRESS")),
        "{log:?}"
    );
    assert!(log[control].ends_with("mode=idle"), "{log:?}");
    assert!(
        log.iter().filter(|l| l.starts_with("GATE MARK")).count() >= 20,
        "{log:?}"
    );
    assert_eq!(
        log.iter().filter(|l| l.starts_with("GATE SHOT")).count(),
        2,
        "{log:?}"
    );
    // Still: the marks stay at the place control was shown.
    assert!(
        log.iter()
            .filter(|l| l.starts_with("GATE MARK"))
            .all(|l| l.ends_with("from_control_m=0.0")),
        "{log:?}"
    );
    assert_eq!(log.last().unwrap(), "END idle");
}

#[test]
fn the_gate_driver_roams_once_in_control() {
    let log = gate_driver_logs(r#"run({ mode = "roam" }, 200, 50, true)"#);
    assert!(
        log.iter()
            .any(|l| l.starts_with("GATE CONTROL") && l.ends_with("mode=roam")),
        "{log:?}"
    );
    let last_mark = log
        .iter()
        .rev()
        .find(|l| l.starts_with("GATE MARK"))
        .unwrap();
    let away: f64 = last_mark
        .rsplit("from_control_m=")
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(away > 10.0, "{log:?}");
}

#[test]
fn the_gate_driver_fails_without_a_position_or_without_control() {
    let log = gate_driver_logs(r#"run({ give_up = 200 }, 400, 1e9, true)"#);
    assert!(
        log.iter().any(|l| l.starts_with("GATE FAIL no position")),
        "{log:?}"
    );
    assert_eq!(log.last().unwrap(), "END done");
    // The position comes but the player never moves: it keeps pressing, then gives up.
    let log = gate_driver_logs(r#"run({ give_up = 200 }, 400, 50, false)"#);
    assert!(
        !log.iter().any(|l| l.starts_with("GATE CONTROL")),
        "{log:?}"
    );
    assert!(
        log.iter().any(|l| l.starts_with("GATE FAIL no control")),
        "{log:?}"
    );
    // A probe that shows no move asks for a press at the menus' pace, not right away: one every 25 s.
    let presses: Vec<f64> = log
        .iter()
        .filter(|l| l.starts_with("GATE PRESS"))
        .map(|l| seconds_of(l))
        .collect();
    assert!(presses.len() <= 9, "{log:?}");
    assert!(presses.windows(2).all(|w| w[1] - w[0] >= 24.9), "{log:?}");
}

#[test]
fn a_jump_of_the_player_is_not_control() {
    // The title moves the player 1,000 m a second until t = 150 (a cutscene): no control before it stops.
    let log = gate_driver_logs(r#"run({ mode = "idle" }, 300, 60, true, 150)"#);
    let control = log
        .iter()
        .find(|l| l.starts_with("GATE CONTROL"))
        .expect("no control");
    assert!(seconds_of(control) >= 150.0, "{log:?}");
    assert!(
        log.iter()
            .any(|l| l.starts_with("GATE PROBE") && l.ends_with("placed")),
        "{log:?}"
    );
    // A jump is no screen waiting for Enter: no press once the position is known.
    assert!(
        log.iter()
            .filter(|l| l.starts_with("GATE PRESS"))
            .all(|l| seconds_of(l) < 60.0),
        "{log:?}"
    );
}

#[test]
fn the_gate_driver_ships_disabled_and_loads_when_enabled() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/gate_driver");
    let manifest = std::fs::read_to_string(source.join("mod.json")).unwrap();
    assert!(
        !crate::manifest::parse("gate_driver", &manifest)
            .unwrap()
            .enabled
    );
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("gate_driver");
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join("mod.json"), manifest.replace("false", "true")).unwrap();
    for file in ["main.lua", "driver.lua"] {
        std::fs::copy(source.join(file), at.join(file)).unwrap();
    }
    std::fs::write(
        at.join("gate.txt"),
        "mode = roam\ngive_up = 600\nnot_a_setting = 3\n",
    )
    .unwrap();
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    assert_eq!(
        rt.load_dir(dir.path()),
        [("Gate driver".to_owned(), Status::Running)]
    );
    assert_eq!(fake.of("Gate driver"), ["GATE loaded mode=roam"]);
    // Frames before any position: it waits, no failure.
    pass(&mut rt, 1);
    pass(&mut rt, 2);
    assert_eq!(status(&rt, "Gate driver"), Status::Running);
}

/// The 8.3 short name Windows keeps for the file at `path`, when it has one
/// apart from its own (`None` on a volume that makes none).
#[cfg(windows)]
fn short_name(path: &std::path::Path) -> Option<String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut buf = vec![0u16; 1024];
    let len = u32::try_from(buf.len()).unwrap();
    let n = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), len) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let short = std::path::PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]));
    let leaf = short.file_name()?.to_str()?.to_owned();
    (leaf != path.file_name()?.to_str()?).then_some(leaf)
}

/// Runs a mod whose `main.lua` writes `x` through the short name of each of
/// `files` (made in its folder first) and logs the result; `None` when the
/// volume makes no 8.3 names.
#[cfg(windows)]
fn write_by_short_names(files: &[&str]) -> Option<(tempfile::TempDir, Vec<String>)> {
    let dir = folder(&[("a", JSON, "")]);
    let at = dir.path().join("a");
    let mut code = String::new();
    for file in files {
        if !at.join(file).exists() {
            std::fs::write(at.join(file), "orig").unwrap();
        }
        let Some(alias) = short_name(&at.join(file)) else {
            eprintln!("skipped: no 8.3 short names on this volume");
            return None;
        };
        code += &format!("leonida.log(\"{file}\", leonida.write_file(\"{alias}\", \"x\"))\n");
    }
    std::fs::write(at.join("main.lua"), code).unwrap();
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    let log = fake.of("a");
    Some((dir, log))
}

/// On a volume that keeps 8.3 short names, `mod.json` is also `MOD~1.JSO`:
/// a plain name that is neither `mod.json` nor of a blocked extension, which
/// Windows opens as the manifest.
#[cfg(windows)]
#[test]
fn the_manifest_is_not_written_by_its_short_name() {
    let Some((dir, log)) = write_by_short_names(&["mod.json", "long-notes.txt"]) else {
        return;
    };
    assert!(
        log[0].starts_with("mod.json nil ") || log[0].starts_with("mod.json false "),
        "{log:?}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a/mod.json")).unwrap(),
        JSON
    );
    // The short name of an ordinary file is still written.
    assert_eq!(log[1], "long-notes.txt true", "{log:?}");
}

/// The short name of a file of a blocked extension keeps the extension's
/// first three letters, so it is refused too.
#[cfg(windows)]
#[test]
fn a_blocked_file_is_not_written_by_its_short_name() {
    let Some((dir, log)) = write_by_short_names(&["helper-tool.exe"]) else {
        return;
    };
    assert!(
        log[0].starts_with("helper-tool.exe nil ") || log[0].starts_with("helper-tool.exe false "),
        "{log:?}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a/helper-tool.exe")).unwrap(),
        "orig"
    );
}

#[test]
fn slots_for_natives_are_made_and_read_and_nothing_is_asked_without_the_game_actions() {
    let code = r#"
        local a, b = leonida.vector_slots(1.5, -2, 0.25)
        leonida.log(leonida.f32_bits(1.0), leonida.bits_f32(a), leonida.bits_f32(a, true), leonida.bits_f32(b))
        leonida.log(leonida.natives({ { 0x6471F11FF69D8A77 } }), #leonida.native_results())
        leonida.log(leonida.game("god 1"), leonida.look(0.5, 0), leonida.exit())
        leonida.log(leonida.spawned_vehicle())
    "#;
    let (_d, fake, rt) = rig(&[("a", code)]);
    let logs = fake.of("a");
    assert_eq!(logs[0], "1065353216 1.5 -2.0 0.25");
    assert_eq!(logs[1], "nil 0");
    assert!(
        logs[2].starts_with("nil nil nil Not available"),
        "{}",
        logs[2]
    );
    assert!(logs[3].starts_with("nil Not available"), "{}", logs[3]);
    assert_eq!(status(&rt, "a"), Status::Running);
}

#[test]
fn the_benchmark_mod_ships_disabled_loads_and_waits_for_the_world() {
    let source =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/leonida_benchmark");
    let manifest = std::fs::read_to_string(source.join("mod.json")).unwrap();
    assert!(
        !crate::manifest::parse("leonida_benchmark", &manifest)
            .unwrap()
            .enabled
    );
    let code = include_str!("../../../mods/leonida_benchmark/main.lua");
    let (_d, fake, mut rt) = rig(&[("leonida_benchmark", code)]);
    for frame in 1..=5 {
        pass(&mut rt, frame);
    }
    // No route in the test's folder: it says so and does nothing more.
    assert!(
        fake.of("leonida_benchmark")
            .iter()
            .any(|l| l.contains("no route")),
        "{:?}",
        fake.logs()
    );
    assert_eq!(status(&rt, "leonida_benchmark"), Status::Running);
}

/// The texts a mod's last frame drew, and how many commands in all.
fn drawn(fake: &Fake) -> (bool, usize) {
    let all = fake.overlay.borrow().last().cloned().unwrap_or_default();
    (all.iter().any(|c| matches!(c, Cmd::Text { .. })), all.len())
}

#[test]
fn the_autopilot_mod_loads_with_its_page_and_shows_its_indicator_only_when_asked() {
    let code = include_str!("../../../mods/autopilot/main.lua");
    let (_d, fake, mut rt) = rig(&[("autopilot", code)]);
    pass(&mut rt, 1);
    assert!(
        fake.of("autopilot").iter().any(|l| l.contains("loaded")),
        "{:?}",
        fake.logs()
    );
    assert_eq!(status(&rt, "autopilot"), Status::Running);
    // On or off, where to, how and how fast.
    let pages = fake.pages.borrow().last().unwrap().clone();
    let items = &pages[0].items;
    let labels: Vec<_> = items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Autopilot", "Destination", "Driving style", "Max speed"]);
    assert_eq!(items[0].kind, ModKind::Toggle(false));
    let ModKind::Choice { options, index } = &items[1].kind else {
        panic!("{:?}", items[1].kind)
    };
    assert_eq!((options[0].as_str(), options[1].as_str(), *index), ("Free roam", "Map waypoint", 0));
    let ModKind::Choice { options, index } = &items[2].kind else {
        panic!("{:?}", items[2].kind)
    };
    assert_eq!((options.len(), *index), (3, 1));
    assert!(matches!(items[3].kind, ModKind::Number { min: 20.0, max: 250.0, .. }));
    // Its indicator is off as shipped.
    assert_eq!(drawn(&fake), (false, 0));

    // Asked for in config.txt it is drawn, its texts included, well within what the overlay takes in a frame: a
    // command over that is dropped, and the smooth corners and the light are made of many small ones.
    let dir = folder(&[("autopilot", JSON, code)]);
    std::fs::write(dir.path().join("autopilot").join("config.txt"), "show_hud = true\n").unwrap();
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    pass(&mut rt, 1);
    let (text, commands) = drawn(&fake);
    assert!(text, "{commands}");
    let most = leonida_menu::overlay::MAX_COMMANDS / 2;
    assert!(commands < most, "{commands} commands drawn, {most} allowed");
}

/// F7 is the runtime's first-person view: the built-in autopilot takes no key as shipped and names none, or one press
/// did both. A player's own copy of its folder takes the one its config.txt names.
#[test]
fn the_autopilot_takes_no_key_but_the_one_its_config_names() {
    // VK_F1 to VK_F12, one after the other, up again in between.
    let press_all = |fake: &Fake, rt: &mut Runtime| {
        for vk in 0x70..=0x7Bu8 {
            fake.keys.borrow_mut().insert(vk);
            pass(rt, u64::from(vk) * 2);
            fake.keys.borrow_mut().remove(&vk);
            pass(rt, u64::from(vk) * 2 + 1);
        }
    };
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_built_in(None);
    pass(&mut rt, 1);
    press_all(&fake, &mut rt);
    assert!(fake.values.borrow().is_empty(), "a function key turned on: {:?}", fake.values.borrow());
    for page in fake.pages.borrow().last().unwrap() {
        for item in &page.items {
            assert!(!item.help.contains("F7"), "{}: {}", item.label, item.help);
        }
    }
    assert!(!fake.logs().iter().any(|l| l.contains("F7")), "{:?}", fake.logs());

    let code = include_str!("../../../mods/autopilot/main.lua");
    let dir = folder(&[("autopilot_with_a_key", JSON, code)]);
    std::fs::write(dir.path().join("autopilot_with_a_key").join("config.txt"), "key = F9   # mine\n").unwrap();
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_dir(dir.path());
    pass(&mut rt, 1);
    press_all(&fake, &mut rt);
    let values: Vec<_> = fake.values.borrow().iter().map(|(_, item, value)| (*item, value.clone())).collect();
    assert_eq!(values, [(0, MenuValue::Bool(true))], "{:?}", fake.logs());
}

#[test]
fn the_speedometer_mod_loads_with_its_page_and_draws_nothing_on_foot() {
    let code = include_str!("../../../mods/speedometer/main.lua");
    let (_d, fake, mut rt) = rig(&[("speedometer", code)]);
    pass(&mut rt, 1);
    pass(&mut rt, 2);
    assert_eq!(status(&rt, "speedometer"), Status::Running, "{:?}", fake.logs());
    let pages = fake.pages.borrow().last().unwrap().clone();
    let labels: Vec<_> = pages[0].items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Speedometer", "Style", "Unit", "Position", "Size"]);
    // Off until the player asks for it.
    assert_eq!(pages[0].items[0].kind, ModKind::Toggle(false));
    assert_eq!(drawn(&fake), (false, 0));
}

#[test]
fn the_speedometer_is_gone_while_the_title_shows_a_menu_of_its_own() {
    // In a vehicle, on, and with no time taken to fade.
    let mut code = include_str!("../../../mods/speedometer/main.lua").to_owned();
    for (from, to) in [
        (r#"settings.on = kept("on") == "true""#, "settings.on = true"),
        ("local FADE = 6", "local FADE = 1e12"),
        ("local function say(", "vehicle = { 1, 0 }\nlocal function say("),
    ] {
        assert_eq!(code.matches(from).count(), 1, "{from}");
        code = code.replacen(from, to, 1);
    }
    let (_d, fake, mut rt) = rig(&[("dash_in_menus", &code)]);
    let mut frame = 0;
    let mut shown = |menu: bool| {
        fake.title_menu.set(menu);
        for _ in 0..3 {
            frame += 1;
            pass(&mut rt, frame);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(status(&rt, "dash_in_menus"), Status::Running, "{:?}", fake.logs());
        fake.overlay.borrow().last().is_some_and(|cmds| !cmds.is_empty())
    };
    assert_eq!([false, true, false].map(&mut shown), [true, false, true]);
}

#[test]
fn a_mirrored_path_keeps_its_width_and_a_picture_takes_so_many_points() {
    let long = "h1".repeat(4000);
    let (_d, fake, mut rt) = rig(&[(
        "shapes",
        &format!(
            r#"leonida.on("frame", function()
                leonida.path("M0 0H10", {{x = 50, y = 50, scale = -2, width = 3, stroke = "red", blur = 4}})
                for i = 1, 20 do leonida.path("M0 0{long}", {{stroke = "red"}}) end
                leonida.text(1, 1, "after")
            end)"#
        ).replace("\"red\"", "0xFF0000"),
    )]);
    pass(&mut rt, 1);
    pass(&mut rt, 2);
    assert_eq!(status(&rt, "shapes"), Status::Running, "{:?}", fake.logs());
    let cmds = fake.overlay.borrow().last().cloned().unwrap();
    let Cmd::Shape(first) = &cmds[0] else { panic!("{:?}", cmds[0]) };
    assert_eq!((first.pen.unwrap().width, first.blur), (6.0, 8.0));
    // Of the twenty long ones what 65,536 points allow, and the text after them.
    assert_eq!(cmds.len(), 1 + 16 + 1);
    assert!(matches!(cmds.last(), Some(Cmd::Text { .. })));
}

/// What the speedometer draws of `state` (the fields of its DEMO) in style `style` (from 1).
fn dash(style: usize, state: &str) -> Vec<Cmd> {
    let demo = format!("local DEMO = {{ on = true, style = {style}, {state} }}");
    let code = include_str!("../../../mods/speedometer/main.lua");
    assert!(code.contains("local DEMO = nil"));
    let mut code = code.replacen("local DEMO = nil", &demo, 1);
    // A truck's engine: red from 2,500 on.
    if state.contains("truck") {
        assert!(code.contains("REDLINE, TOP_RPM = 850, 6800, 8000"));
        code = code.replacen("850, 6800, 8000", "850, 2500, 8000", 1);
    }
    let (_d, fake, mut rt) = rig(&[("dash", &code)]);
    pass(&mut rt, 1);
    assert_eq!(status(&rt, "dash"), Status::Running, "{style} {state}: {:?}", fake.logs());
    fake.overlay.borrow().last().cloned().unwrap_or_default()
}

const LAMPS: &str = "headlights = true, high = true, auto = true, left = true, right = true";

#[test]
fn every_style_of_the_speedometer_shows_all_there_is_inside_the_picture() {
    let states = [
        // Stopped, its engine off; at full speed past the redline; backwards.
        "kmh = 0, gear = -1, rpm = 0, engine = false".to_owned(),
        format!("kmh = 311.6, gear = 6, rpm = 8000, engine = true, {LAMPS}"),
        format!("kmh = 14, gear = 0, rpm = 2140, engine = true, mph = true, {LAMPS}"),
        format!("kmh = 60, gear = 4, rpm = 2600, engine = true, truck = true, {LAMPS}"),
    ];
    for style in 1..=10 {
        for (state, speed, gear) in [(&states[0], "0", "N"), (&states[1], "312", "6"), (&states[2], "9", "R"), (&states[3], "60", "4")] {
            for (scale, place) in [(0.6, 1), (1.0, 2), (1.6, 3)] {
                let cmds = dash(style, &format!("{state}, scale = {scale}, place = {place}"));
                assert!(cmds.len() < 512, "{style}: {}", cmds.len());
                let mut texts = Vec::new();
                let inside = |x: f32, y: f32| (0.0..=1920.0).contains(&x) && (0.0..=1080.0).contains(&y);
                for cmd in &cmds {
                    match cmd {
                        Cmd::Label(l) => {
                            assert!(inside(l.x, l.y), "{style} {scale}: {l:?}");
                            texts.push(l.text.as_str());
                        }
                        Cmd::Shape(s) => {
                            let points = s.lines.iter().flat_map(|l| &l.points);
                            assert!(points.clone().count() > 1, "{style}: an empty shape");
                            for &(x, y) in points {
                                assert!(inside(x, y), "{style} {scale}: {x} {y}");
                            }
                        }
                        other => panic!("{style}: {other:?}"),
                    }
                }
                assert!(texts.contains(&speed) && texts.contains(&gear), "{style} {state}: {texts:?}");
                assert!(texts.contains(&if state.contains("mph") { "mph" } else { "km/h" }), "{style}: {texts:?}");
            }
        }
    }
    // The lamps: each lit one adds its light and is drawn in its colour.
    for style in 1..=10 {
        let dark = "kmh = 50, gear = 2, rpm = 3000, engine = true, headlights = false";
        let count = |state: &str| dash(style, state).len();
        for lamp in ["headlights = true", "high = true", "auto = true", "left = true", "right = true"] {
            assert!(count(&format!("{dark}, {lamp}")) > count(dark), "{style}: {lamp}");
        }
        assert!(count(&dark.replace("engine = true", "engine = false")) > count(dark), "{style}: the engine's");
    }
}

/// Paints each style to a PNG in the folder `LEONIDA_DASH_PNG` names, with the system's fonts, in the language of
/// `LEONIDA_LANGUAGE` (French without):
/// `cargo test -p leonida-lua previews_of_the_speedometer -- --ignored`.
#[test]
#[ignore = "writes pictures"]
fn previews_of_the_speedometer() {
    let Some(folder) = std::env::var_os("LEONIDA_DASH_PNG").map(std::path::PathBuf::from) else { return };
    leonida_menu::i18n::set_host_language(|| {
        static TAG: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        TAG.get_or_init(|| std::env::var("LEONIDA_LANGUAGE").unwrap_or_else(|_| "fr".into()))
    });
    let lamps = "headlights = true, auto = true, left = true";
    let states = [
        ("arret", "kmh = 0, gear = -1, rpm = 800, engine = true, headlights = true".to_owned()),
        ("route", format!("kmh = 118, gear = 3, rpm = 4700, engine = true, {lamps}")),
        ("camion", "kmh = 60, gear = 4, rpm = 2600, engine = true, headlights = true, truck = true".to_owned()),
        ("rouge", "kmh = 228, gear = 5, rpm = 7300, engine = true, headlights = true, high = true, right = true".to_owned()),
    ];
    for style in 1..=10 {
        for (name, state) in &states {
            let cmds = dash(style, state);
            let mut painter = leonida_menu::overlay::Painter::new(leonida_menu::system_fonts());
            let _ = painter.paint(&cmds, 2.0);
            // The second picture, one figure later, is what a frame costs.
            let next = dash(style, &state.replace("rpm = ", "rpm = 1 + "));
            let _ = painter.paint(&next, 2.0);
            let (start, count) = (Instant::now(), 20);
            for i in 0..count {
                let _ = painter.paint(if i % 2 == 0 { &cmds } else { &next }, 2.0);
            }
            let ms = start.elapsed().as_secs_f64() * 1e3 / f64::from(count);
            // Two alike are never painted twice in the game (`publish`), and nothing is kept between them here.
            let alike = if cmds == next { " (alike: the whole of it)" } else { "" };
            println!("{style} {name}: {} commands, {ms:.2} ms{alike}", cmds.len());
            // Straight colours with their opacity, to lay over any picture.
            let p = painter.paint(&cmds, 2.0).unwrap();
            let png = leonida_menu::png::encode(p.width, p.height, 4, p.width as usize * 4, p.pixels.as_flattened());
            std::fs::write(folder.join(format!("{style:02}-{name}.png")), png).unwrap();
        }
    }
}

/// The speedometer's page of the F4 menu in each language, at the cursor's place given, to PNGs in the folder
/// `LEONIDA_DASH_PNG` names: `cargo test -p leonida-lua previews_of_its_page -- --ignored`.
#[test]
#[ignore = "writes pictures"]
fn previews_of_its_page() {
    use leonida_menu::model::Input;
    use std::sync::atomic::{AtomicUsize, Ordering};
    const TAGS: [&str; 11] = ["fr", "en", "es", "pt-BR", "de", "it", "pl", "tr", "ru", "zh-CN", "zh-TW"];
    static TAG: AtomicUsize = AtomicUsize::new(0);
    let Some(folder) = std::env::var_os("LEONIDA_DASH_PNG").map(std::path::PathBuf::from) else { return };
    let _one = crate::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    leonida_menu::i18n::set_host_language(|| TAGS[TAG.load(Ordering::Relaxed)]);
    leonida_menu::knobs::provide_game(leonida_menu::knobs::GameHook {
        available: |_| Some(Ok(())),
        value: |_| None,
        apply: |_, _| Some(Ok(None)),
    });
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    rt.load_built_in(None);
    leonida_menu::mods::enable();
    leonida_menu::mods::set_pages(fake.pages.borrow().last().unwrap().clone());
    leonida_menu::mods::set_value(1, 0, MenuValue::Bool(true));
    let all = leonida_menu::tree::pages_with_mods();
    let vehicles = all[0].items.iter().position(|i| i.id == "go.vehicle").unwrap();
    let page = all.iter().find(|p| p.title == "Vehicles").unwrap();
    let dash = page.items.iter().position(|i| i.label == "Speedometer").unwrap();
    for (n, tag) in TAGS.iter().enumerate() {
        TAG.store(n, Ordering::Relaxed);
        for (row, style) in [(1, 0), (1, 9), (4, 9)] {
            leonida_menu::mods::set_value(1, 1, MenuValue::Index(style));
            let mut inputs = vec![Input::Down; vehicles];
            inputs.push(Input::Select);
            inputs.extend(vec![Input::Down; dash]);
            inputs.push(Input::Select);
            inputs.extend(vec![Input::Down; row]);
            let l = leonida_menu::preview(&inputs, 2.0);
            let png = leonida_menu::png::encode(l.width, l.height, 4, l.width as usize * 4, &l.over([24, 26, 32, 255]));
            std::fs::write(folder.join(format!("page-{tag}-{row}-{style}.png")), png).unwrap();
        }
    }
    leonida_menu::mods::set_pages(Vec::new());
}

/// Plays the player's changes (item, value) on the mod's page.
fn change(fake: &Fake, rt: &mut Runtime, changes: &[(usize, MenuValue)]) {
    *fake.events.borrow_mut() = changes.iter().map(|&(item, value)| Event { page: 0, item, value }).collect();
    pass(rt, 1);
}

#[test]
fn the_speedometer_and_the_autopilot_find_the_players_settings_again() {
    let kinds = |fake: &Fake| fake.pages.borrow().last().unwrap()[0].items.iter().map(|i| i.kind.clone()).collect::<Vec<_>>();
    // Their folders' names are this test's own: what is kept is the process's.
    let dash = [("dash_kept", include_str!("../../../mods/speedometer/main.lua"))];
    let (_d, fake, mut rt) = rig(&dash);
    pass(&mut rt, 1);
    let changes = [MenuValue::Bool(true), MenuValue::Index(9), MenuValue::Index(1), MenuValue::Index(2), MenuValue::Number(130.0)];
    change(&fake, &mut rt, &changes.into_iter().enumerate().collect::<Vec<_>>());
    let (_d, fake, mut rt) = rig(&dash);
    pass(&mut rt, 1);
    let found = kinds(&fake);
    assert_eq!(found[0], ModKind::Toggle(true));
    for (item, chosen) in [(1, 9), (2, 1), (3, 2)] {
        assert!(matches!(found[item], ModKind::Choice { index, .. } if index == chosen), "{found:?}");
    }
    assert!(matches!(found[4], ModKind::Number { value, .. } if (value - 130.0).abs() < 1e-3), "{found:?}");

    let pilot = [("pilot_kept", include_str!("../../../mods/autopilot/main.lua"))];
    let (_d, fake, mut rt) = rig(&pilot);
    pass(&mut rt, 1);
    change(&fake, &mut rt, &[(0, MenuValue::Bool(true)), (1, MenuValue::Index(1)), (2, MenuValue::Index(2)), (3, MenuValue::Number(150.0))]);
    let (_d, fake, mut rt) = rig(&pilot);
    pass(&mut rt, 1);
    let found = kinds(&fake);
    assert_eq!(found[0], ModKind::Toggle(false), "a vehicle does not set off alone in the next run");
    assert!(matches!(found[1], ModKind::Choice { index: 1, .. }), "{found:?}");
    assert!(matches!(found[2], ModKind::Choice { index: 2, .. }), "{found:?}");
    assert!(matches!(found[3], ModKind::Number { value, .. } if (value - 150.0).abs() < 0.5), "{found:?}");
    // Another style: its own speed again.
    change(&fake, &mut rt, &[(2, MenuValue::Index(0))]);
    let (_d, fake, mut rt) = rig(&pilot);
    pass(&mut rt, 1);
    assert!(matches!(kinds(&fake)[3], ModKind::Number { value, .. } if (value - 47.0).abs() < 0.5), "{:?}", kinds(&fake));
}

#[test]
fn a_mod_keeps_short_values_and_is_told_why_not() {
    let code = r#"
        leonida.log("none", leonida.kept("unit"))
        leonida.log("kept", leonida.keep("unit", "mph"), leonida.keep("n", 3), leonida.keep("on", false))
        leonida.log("back", leonida.kept("unit"), leonida.kept("n"), leonida.kept("on"))
        leonida.log("spaces", leonida.keep("unit", "miles an hour"))
        leonida.log("table", leonida.keep("unit", {}))
    "#;
    let (_d, fake, _rt) = rig(&[("keeps", code)]);
    let logs = fake.of("keeps");
    assert_eq!(logs[..3], ["none nil", "kept true true true", "back mph 3 false"]);
    assert!(logs[3].starts_with("spaces false a name and a value"), "{logs:?}");
    assert!(logs[4].starts_with("table false keep(name, value)"), "{logs:?}");
}

#[test]
fn the_executables_own_mods_run_with_no_folder_and_their_texts_are_translated() {
    let fake = Fake::new();
    let mut rt = Runtime::new(fake.clone(), Config::default());
    let report = rt.load_built_in(None);
    let running = |name: &str| (name.to_owned(), Status::Running);
    assert_eq!(report, [running("Autopilot"), running("Speedometer")], "{:?}", fake.logs());
    pass(&mut rt, 1);
    let pages = fake.pages.borrow().last().unwrap().clone();
    assert_eq!(pages.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Autopilot", "Speedometer"]);
    let mut texts = Vec::new();
    for page in pages {
        texts.push(page.title);
        for item in page.items {
            texts.extend([item.label, item.help]);
            if let ModKind::Choice { options, .. } = item.kind {
                texts.extend(options);
            }
        }
    }
    // The words the dash draws.
    let dash = include_str!("../../../mods/speedometer/main.lua");
    for word in ["gear", "rpm", "(0.0)"] {
        assert!(dash.contains(&format!("tr(\"{word}\")")), "{word}");
        texts.push(word.to_owned());
    }
    texts.retain(|t| !t.is_empty() && t != "km/h" && t != "mph" && !leonida_menu::i18n_trainer::has(t));
    assert!(texts.is_empty(), "not translated: {texts:#?}");
}

#[test]
fn a_mod_of_the_players_stands_in_the_place_of_the_executables_own() {
    let off = r#"{ "name": "Mine", "enabled": false, "script": "main.lua" }"#;
    let named = r#"{ "name": "SPEEDOMETER", "script": "main.lua" }"#;
    // By its folder's name, even off; by the name it gives.
    let dir = folder(&[("Autopilot", off, ""), ("my_dash", named, "")]);
    let mut rt = Runtime::new(Fake::new(), Config::default());
    assert_eq!(rt.load_built_in(Some(dir.path())), []);
    let dir = folder(&[("other", JSON, "")]);
    assert_eq!(rt.load_built_in(Some(dir.path())).len(), 2);
}

#[test]
fn a_mod_of_the_executables_own_reads_its_files_and_writes_none() {
    let files = crate::files::Files::BuiltIn(&crate::files::BUILT_IN[0]);
    assert!(files.script("main.lua").is_ok_and(|code| !code.is_empty()));
    assert!(files.built_in("mod.json").is_some());
    assert!(files.script("../speedometer/main.lua").is_err());
    assert!(files.module("driver").is_err());
    assert_eq!((files.built_in("config.txt"), files.folder()), (None, None));
}

#[test]
fn a_text_is_given_in_the_menus_language_or_as_it_is() {
    let (_d, fake, mut rt) = rig(&[("a", r#"leonida.log(leonida.tr("no such text of the menu"))"#)]);
    pass(&mut rt, 1);
    assert!(fake.of("a").iter().any(|l| l.contains("no such text of the menu")), "{:?}", fake.logs());
}

#[test]
fn a_pass_with_no_new_present_leaves_the_drawing_on_the_screen() {
    let code = r#"leonida.on("frame", function() leonida.text(1, 2, "kept") end)"#;
    let (_d, fake, mut rt) = rig(&[("a", code)]);
    pass(&mut rt, 1);
    let published = fake.overlay.borrow().len();
    assert_eq!(fake.overlay.borrow().last().unwrap().len(), 1);
    // The Lua thread passes again before the next present: nothing is handed to the host, least of all an
    // empty list.
    pass(&mut rt, 1);
    pass(&mut rt, 1);
    assert_eq!(fake.overlay.borrow().len(), published);
    pass(&mut rt, 2);
    assert_eq!(fake.overlay.borrow().last().unwrap().len(), 1);
}

#[test]
fn the_scratch_of_natives_is_refused_without_the_game_actions_and_out_of_its_slots() {
    let code = r#"
        leonida.log(leonida.native_scratch())
        leonida.log(leonida.native_scratch(32))
    "#;
    let (_d, fake, _rt) = rig(&[("a", code)]);
    let logs = fake.of("a");
    assert!(logs[0].starts_with("nil Not available"), "{}", logs[0]);
    assert_eq!(logs[1], "nil native_scratch(i): i is 0 to 31");
}

#[test]
fn a_mods_choice_steps_through_its_names_and_calls_back_with_the_one_picked() {
    let (_d, fake, mut rt) = rig(&[(
        "a",
        r#"
        local page = leonida.menu.page("Example")
        local c = page:choice("Style", {"Cautious", "Normal", "Aggressive"}, 2, function(i) leonida.log("picked", i) end)
        leonida.log("get", c:get())
        leonida.log("set", c:set(3), c:get(), c:set(4), c:set(0), c:get())
        leonida.log("empty", pcall(page.choice, page, "None", {}, 1))
        local many = {}
        for i = 1, 65 do many[i] = "n" .. i end
        leonida.log("many", pcall(page.choice, page, "Many", many, 1))
        leonida.log("float", c:set(1.0), c:get(), c:set(1.5), c:get())
        local d = page:choice("Odd start", {"x", "y"}, -3)
        leonida.log("odd", d:get())
        c:set(3)
    "#,
    )]);
    let pages = fake.pages.borrow().last().unwrap().clone();
    assert_eq!(
        pages[0].items[0].kind,
        ModKind::Choice {
            options: vec!["Cautious".into(), "Normal".into(), "Aggressive".into()],
            index: 2
        }
    );
    let logs = fake.of("a");
    assert_eq!(logs[0], "get 2");
    assert_eq!(logs[1], "set true 3 false false 3");
    assert!(logs[2].starts_with("empty false"), "{logs:?}");
    assert!(logs[3].starts_with("many false"), "{logs:?}");
    assert_eq!(logs[4], "float true 1 false 1");
    assert_eq!(logs[5], "odd 1");
    fake.logs.borrow_mut().clear();
    *fake.events.borrow_mut() = vec![Event {
        page: 0,
        item: 0,
        value: MenuValue::Index(0),
    }];
    pass(&mut rt, 1);
    assert_eq!(fake.of("a"), ["picked 1"]);
    // A name the choice does not have: no callback.
    fake.logs.borrow_mut().clear();
    *fake.events.borrow_mut() = vec![Event {
        page: 0,
        item: 0,
        value: MenuValue::Index(7),
    }];
    pass(&mut rt, 1);
    assert!(fake.of("a").is_empty(), "{:?}", fake.of("a"));
}
