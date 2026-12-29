use std::io::{Cursor, Write};

use tempfile::TempDir;
use zip::{ZipWriter, write::SimpleFileOptions};

use super::{
    super::{
        Asset, Kind, Report, State, Texts, install,
        profiles::{self, Action},
        remove, report_for,
    },
    *,
};

/// A folder of Mandy, its mods folder (not there yet), and a place where the player keeps what they downloaded.
struct World {
    temp: TempDir,
    exe_dir: PathBuf,
    dir: PathBuf,
    given: PathBuf,
    catalogue: Vec<Mod>,
}

impl World {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        // Without a link on the way, as the player's own folders.
        let root = temp.path().to_owned();
        let (exe_dir, given) = (root.join("Mandy"), root.join("Downloads"));
        fs::create_dir_all(exe_dir.join("streamline")).unwrap();
        fs::create_dir_all(&given).unwrap();
        fs::write(exe_dir.join("leonida.exe"), b"exe").unwrap();
        fs::write(exe_dir.join("dxcompiler.dll"), b"ours").unwrap();
        fs::write(exe_dir.join("streamline").join("sl.common.dll"), b"ours").unwrap();
        Self { dir: exe_dir.join("mods"), exe_dir, given, catalogue: Vec::new(), temp }
    }

    fn around(&self) -> Around<'_> {
        Around {
            dir: &self.dir,
            exe_dir: &self.exe_dir,
            loaded: vec![self.dir.clone()],
            system: |name| Some(name == "kernel32.dll"),
            catalogue: &self.catalogue,
        }
    }

    /// A file the player downloaded.
    fn file(&self, name: &str, body: &[u8]) -> PathBuf {
        let path = self.given.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
        path
    }

    fn zip(&self, name: &str, members: &[(&str, &[u8])]) -> PathBuf {
        self.file(name, &zipped(members))
    }

    fn see(&self, path: &Path) -> Look {
        see(&[path.to_owned()], &self.around()).unwrap()
    }

    fn refused(&self, path: &Path) -> Refusal {
        self.refused_all(&[path.to_owned()])
    }

    fn refused_all(&self, paths: &[PathBuf]) -> Refusal {
        let before = tree(self.temp.path());
        let error = see(paths, &self.around()).map(|look| look.name).unwrap_err();
        assert_eq!(tree(self.temp.path()), before, "a refusal writes nothing");
        error.downcast::<Refusal>().unwrap_or_else(|other| panic!("not a refusal: {other:#}"))
    }

    fn why(&self, path: &Path) -> Why {
        self.refused(path).why
    }

    fn import(&self, path: &Path) -> Vec<String> {
        let paths = [path.to_owned()];
        put(&paths, &self.see(path).digest, &self.around(), &mut |_| Ok(())).unwrap()
    }

    fn report(&self) -> Report {
        report_for(&self.catalogue, &self.dir).unwrap()
    }

    /// The mods folder, the launcher's record left out.
    fn mods(&self) -> Vec<String> {
        tree(&self.dir).into_keys().filter(|name| name != MANIFEST).collect()
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.dir.join(name)).unwrap()
    }
}

/// Every file (its bytes) and folder of `dir`.
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(at).into_iter().flatten().flatten() {
            let path = entry.path();
            let rel = slashed(path.strip_prefix(root).unwrap());
            if entry.metadata().unwrap().is_dir() {
                out.insert(format!("{rel}/"), Vec::new());
                walk(root, &path, out);
            } else {
                out.insert(rel, fs::read(&path).unwrap_or_default());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn zipped(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in members {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A mod the game can load, which runs on `needs`; `tag` makes two of them different.
fn library_for(needs: &[&str], tag: &str) -> Vec<u8> {
    let imports: Vec<&str> = ["KERNEL32.dll"].iter().chain(needs).copied().collect();
    let mut bytes = pe::sample(pe::X64, 0x2002, &imports);
    bytes.extend(tag.bytes());
    bytes
}

fn library(tag: &str) -> Vec<u8> {
    library_for(&[], tag)
}

/// [`library`], with a version Windows would show.
fn library_of_version(numbers: [u32; 4]) -> Vec<u8> {
    let mut bytes = library("version");
    bytes.extend("VS_VERSION_INFO\0".encode_utf16().flat_map(u16::to_le_bytes));
    let [major, minor, patch, build] = numbers;
    for word in [0xfeef_04bd, 0x0001_0000, major << 16 | minor, patch << 16 | build] {
        bytes.extend(word.to_le_bytes());
    }
    bytes
}

const LUA: &[u8] = br#"{"name": "Night lights", "script": "main.lua", "version": "1.4"}"#;

/// A mod of the catalogue that puts `file` in the mods folder.
fn offered(id: &str, file: &str, body: &[u8]) -> Mod {
    let text = || "Sample".to_owned();
    let texts = Texts { en: text(), fr: text(), de: text(), es: text(), pt: text(), ru: text() };
    let sha256 = format!("{:x}", Sha256::digest(body));
    Mod {
        id: id.to_owned(),
        name: id.to_uppercase(),
        author: "someone".to_owned(),
        kind: Kind::Menu,
        version: "v1".to_owned(),
        repo: "https://github.com/someone/sample".to_owned(),
        licence: "MIT".to_owned(),
        pitch: texts.clone(),
        description: texts,
        key: None,
        keys: Vec::new(),
        latest: None,
        tried: None,
        waits: None,
        withdrawn: false,
        caution: None,
        needs: Vec::new(),
        settings: Vec::new(),
        assets: vec![Asset {
            name: file.to_owned(),
            url: String::new(),
            size: body.len() as u64,
            sha256,
            to: Some(file.to_owned()),
            files: Vec::new(),
        }],
    }
}

fn install_offered(world: &World, entry: &Mod, body: &[u8]) -> Result<Vec<String>> {
    install(entry, &world.dir, &mut |_| {
        let mut file = tempfile::tempfile()?;
        file.write_all(body)?;
        file.rewind()?;
        Ok(file)
    })
}

// ----------------------------------------------------------------------------------------------- what is taken

#[test]
fn a_library_is_shown_then_imported_then_removed() {
    let world = World::new();
    let file = world.file("SampleTool.dll", &library_of_version([1, 2, 0, 0]));
    let before = tree(world.temp.path());
    let Answer::Ready { look } = look(&[file.clone()], &world.around()).unwrap() else { panic!("refused") };
    assert_eq!(tree(world.temp.path()), before, "a look writes nothing");
    assert_eq!((look.name.as_str(), look.version.as_str(), look.from.as_str()), ("SampleTool", "1.2.0", "SampleTool.dll"));
    assert_eq!(look.folder, world.dir);
    assert_eq!((look.files.len(), look.files[0].to.as_str(), look.files[0].change), (1, "SampleTool.dll", Change::New));
    assert_eq!(look.files[0].size, fs::metadata(&file).unwrap().len());

    // The yes is for what was shown, once.
    assert!(format!("{:#}", import("another", &world.around()).unwrap_err()).starts_with("[mod-changed]"));
    let Answer::Ready { look: again } = look_again(&world, &file) else { panic!("refused") };
    assert_eq!(again.digest, look.digest);
    assert!(import(&look.digest, &world.around()).unwrap().is_empty());
    assert!(import(&look.digest, &world.around()).is_err(), "a yes is for one import");
    assert_eq!(world.mods(), ["SampleTool.dll"]);

    let report = world.report();
    assert!(report.others.is_empty());
    let [status] = &report.imported[..] else { panic!("{:?}", report.imported) };
    assert_eq!((status.name.as_str(), status.version.as_str(), status.off), ("SampleTool", "1.2.0", false));
    assert_eq!((status.files.as_slice(), status.changed.len()), (&["SampleTool.dll".to_owned()][..], 0));
    assert!(remove(&status.id, &world.dir).unwrap().is_empty());
    assert!(tree(&world.dir).is_empty());
}

fn look_again(world: &World, file: &Path) -> Answer {
    look(&[file.to_owned()], &world.around()).unwrap()
}

#[test]
fn a_zip_brings_what_is_beside_its_library_and_nothing_that_runs() {
    let world = World::new();
    let zip = world.zip(
        "Sample_Tool-1.0.zip",
        &[
            ("Sample Tool 1.0/README.md", b"read me"),
            ("Sample Tool 1.0/mods/SampleTool.asi", &library("a")),
            ("Sample Tool 1.0/mods/SampleTool.ini", b"key=1"),
            ("Sample Tool 1.0/mods/SampleTool/skins/red.dds", b"red"),
            ("Sample Tool 1.0/mods/SampleTool/config.exe", b"MZ"),
            ("Sample Tool 1.0/mods/LICENSE-MIT.txt", b"MIT"),
            ("Sample Tool 1.0/mods/AAA.asi", &library("b")),
            ("__MACOSX/Sample Tool 1.0/mods/._SampleTool.asi", b"litter"),
        ],
    );
    let look = world.see(&zip);
    assert_eq!(look.name, "SampleTool", "the one the zip is named after");
    assert_eq!(look.left.len(), 3, "{:?}", look.left);
    world.import(&zip);
    assert_eq!(
        world.mods(),
        ["AAA.asi", "SampleTool.asi", "SampleTool.ini", "SampleTool/", "SampleTool/skins/", "SampleTool/skins/red.dds"]
    );
    let id = world.report().imported[0].id.clone();
    assert!(remove(&id, &world.dir).unwrap().is_empty());
    assert!(tree(&world.dir).is_empty(), "with the folders it made");
}

#[test]
fn a_lua_mod_comes_as_a_folder_or_a_zip_and_is_on() {
    let world = World::new();
    world.file("night_lights/mod.json", LUA);
    world.file("night_lights/main.lua", b"-- lights");
    world.file("night_lights/data/colours.json", b"{}");
    let look = world.see(&world.given.join("night_lights"));
    assert_eq!((look.name.as_str(), look.version.as_str()), ("Night lights", "1.4"));
    world.import(&world.given.join("night_lights"));
    let all = ["night_lights/", "night_lights/data/", "night_lights/data/colours.json", "night_lights/main.lua", "night_lights/mod.json"];
    assert_eq!(world.mods(), all);
    assert_eq!(world.report().imported[0].files, ["night_lights/mod.json"]);

    // Its files at the top of the zip: the zip names the folder. Off as it comes, it is turned on.
    let off = br#"{"script": "main.lua", "enabled": false}"#;
    let zip = world.zip("fog.zip", &[("mod.json", off), ("main.lua", b"-- fog"), ("lib/x.lua", b"")]);
    world.import(&zip);
    let json: Value = serde_json::from_slice(&world.read("fog/mod.json")).unwrap();
    assert_eq!((&json["enabled"], &json["script"]), (&Value::Bool(true), &Value::from("main.lua")));
    assert!(world.dir.join("fog/lib/x.lua").is_file());
    let fog = world.report().imported.iter().find(|status| status.name == "fog").unwrap().clone();
    assert!(fog.changed.is_empty(), "{:?}", fog.changed);
}

/// A manifest beside a library is that library's, whatever wrote it: only one with a script is a Lua mod.
#[test]
fn a_manifest_without_a_script_does_not_hide_the_library() {
    let world = World::new();
    let zip = world.zip("Pack.zip", &[("Pack/mod.json", b"{\"name\": \"x\"}"), ("Pack/Tool.dll", &library("a"))]);
    assert_eq!(world.see(&zip).files.iter().map(|file| file.to.as_str()).collect::<Vec<_>>(), ["Tool.dll", "mod.json"]);
}

#[test]
fn files_given_together_are_one_mod() {
    let world = World::new();
    let paths = [world.file("Tool.asi", &library("a")), world.file("Tool.ini", b"a=1")];
    let look = see(&paths, &world.around()).unwrap();
    assert_eq!(look.files.len(), 2);
    put(&paths, &look.digest, &world.around(), &mut |_| Ok(())).unwrap();
    assert_eq!(world.mods(), ["Tool.asi", "Tool.ini"]);
    let more = [paths[0].clone(), world.zip("other.zip", &[("b.dll", &library("b"))])];
    assert_eq!(world.refused_all(&more).why, Why::Several);
}

// ----------------------------------------------------------------------------------------------- what is refused

#[test]
fn what_is_no_mod_is_refused_and_says_what_it_is() {
    let world = World::new();
    let lib = library("a");
    let cases: Vec<(&str, Vec<u8>, Why)> = vec![
        ("tool.exe", b"MZ".to_vec(), Why::Program),
        ("run.bat", b"echo".to_vec(), Why::Program),
        ("ToolSetup.exe", b"MZ".to_vec(), Why::Installer),
        ("tool.msi", b"x".to_vec(), Why::Installer),
        ("tool.rar", b"Rar!".to_vec(), Why::Archive),
        ("tool.7z", b"7z".to_vec(), Why::Archive),
        ("renamed.zip", b"Rar!\x1a\x07".to_vec(), Why::Archive),
        ("damaged.zip", b"PK nothing more".to_vec(), Why::Damaged),
        ("notes.txt", b"x".to_vec(), Why::Nothing),
        ("empty.zip", zipped(&[]), Why::Nothing),
        ("pictures.zip", zipped(&[("a.png", b"x")]), Why::Nothing),
        ("program.zip", zipped(&[("tool/tool.exe", b"MZ")]), Why::Program),
        ("setup.zip", zipped(&[("setup.exe", b"MZ"), ("data.dll", &lib)]), Why::Installer),
        ("nested.zip", zipped(&[("tool.7z", b"x")]), Why::Nested),
        ("two.zip", zipped(&[("one/a.dll", &lib), ("two/b.dll", &lib)]), Why::Several),
        ("lua2.zip", zipped(&[("a/mod.json", LUA), ("a/main.lua", b""), ("b/mod.json", LUA), ("b/main.lua", b"")]), Why::Several),
        ("mandy.zip", zipped(&[("bin/leonida.exe", b"MZ"), ("Mandy.exe", b"MZ")]), Why::Mandy),
        ("asset.zip", zipped(&[("a/mod.json", b"{}")]), Why::LuaManifest),
        ("noscript.zip", zipped(&[("a/mod.json", LUA)]), Why::LuaManifest),
        ("out.zip", zipped(&[("a/mod.json", br#"{"script": "../../x.lua"}"#), ("x.lua", b"")]), Why::LuaManifest),
        ("on.zip", zipped(&[("a/mod.json", br#"{"script": "m.lua", "enabled": 1}"#), ("a/m.lua", b"")]), Why::LuaManifest),
        ("text.dll", b"not a library".to_vec(), Why::NotLoadable),
        ("small.dll", pe::sample(0x14c, 0x2002, &[]), Why::NotLoadable),
        ("program.dll", pe::sample(pe::X64, 0x0002, &[]), Why::Program),
        ("twice.zip", zipped(&[("Tool.dll", &lib), ("tool.DLL", &lib)]), Why::Twice),
        ("under.zip", zipped(&[("Tool.dll", &lib), ("data", b"x"), ("data/a.txt", b"x")]), Why::Twice),
    ];
    for (name, body, why) in cases {
        let path = world.file(name, &body);
        assert_eq!(world.why(&path), why, "{name}");
    }
    assert!(!world.dir.exists());
}

#[test]
fn a_zip_with_a_name_that_leads_out_is_refused_whole() {
    let lib = library("a");
    for bad in [
        "../evil.dll",
        "a/../../evil.dll",
        "..\\evil.dll",
        "/evil.dll",
        "\\evil.dll",
        "C:/evil.dll",
        "C:evil.dll",
        "\\\\server\\share\\evil.dll",
        "tool.dll:stream",
        "nul.txt",
        "a/com1.ini",
        "evil.dll.",
        "a /evil.dll",
        "bad\nname.txt",
        "Tool\u{202e}lld.exe.dll",
    ] {
        let world = World::new();
        let zip = world.zip("bad.zip", &[("Tool.dll", &lib), (bad, b"evil")]);
        let refusal = world.refused(&zip);
        assert_eq!(refusal.why, Why::Path, "{bad:?}");
    }
    let world = World::new();
    let long = format!("{}/a.txt", "n".repeat(LONGEST_PATH));
    assert_eq!(world.why(&world.zip("long.zip", &[("Tool.dll", &lib), (&long, b"")])), Why::Path);
    // As some archivers write the folder they were run in.
    world.import(&world.zip("dot.zip", &[("./Tool.dll", &lib)]));
    assert_eq!(world.mods(), ["Tool.dll"]);
}

#[test]
fn a_link_in_a_zip_is_refused() {
    let world = World::new();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("Tool.dll", SimpleFileOptions::default()).unwrap();
    zip.write_all(&library("a")).unwrap();
    zip.add_symlink("Tool", "../../elsewhere", SimpleFileOptions::default()).unwrap();
    let path = world.file("link.zip", &zip.finish().unwrap().into_inner());
    assert_eq!(world.why(&path), Why::Link);
}

/// A folder that leads elsewhere is not read through: neither in what is given, nor in the mods folder.
#[test]
fn a_link_in_a_folder_is_refused() {
    let world = World::new();
    world.file("Tool/Tool.dll", &library("a"));
    world.file("private/letter.txt", b"mine");
    if !link(&world.given.join("private"), &world.given.join("Tool/data")) {
        return;
    }
    assert_eq!(world.why(&world.given.join("Tool")), Why::Link);

    fs::create_dir_all(&world.dir).unwrap();
    assert!(link(&world.given.join("private"), &world.dir.join("Other")));
    let zip = world.zip("Other.zip", &[("Other.dll", &library("a")), ("Other/a.txt", b"x")]);
    assert_eq!(world.why(&zip), Why::InTheWay);
    assert_eq!(tree(&world.given.join("private")).len(), 1);
}

#[cfg(windows)]
fn link(from: &Path, to: &Path) -> bool {
    let shown = |path: &Path| path.to_string_lossy().replace('/', "\\");
    let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J", &shown(to), &shown(from)]).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    true
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) -> bool {
    std::os::unix::fs::symlink(from, to).is_ok()
}

#[test]
fn a_zip_made_to_fill_the_disk_is_refused() {
    let world = World::new();
    let zeros = vec![0_u8; BOMB_BYTES as usize + 1];
    let bomb = zipped(&[("Tool.dll", &library("a")), ("Tool/a.bin", &zeros)]);
    assert!((bomb.len() as u64) < BOMB_BYTES / BOMB_RATIO);
    assert_eq!(world.why(&world.file("bomb.zip", &bomb)), Why::Bomb);

    // One that says it is small: what counts is what comes out of it.
    let mut lies = bomb.clone();
    let size = (zeros.len() as u32).to_le_bytes();
    let mut hidden = 0;
    for at in 0..lies.len() - 4 {
        if lies[at..at + 4] == size {
            lies[at..at + 4].copy_from_slice(&100_u32.to_le_bytes());
            hidden += 1;
        }
    }
    assert!(hidden > 0);
    let why = world.why(&world.file("lies.zip", &lies));
    assert!(matches!(why, Why::Bomb | Why::Damaged), "{why:?}");
}

#[test]
fn a_zip_with_a_password_is_refused() {
    let world = World::new();
    let mut zip = zipped(&[("Tool.dll", &library("a"))]);
    // The flag of an encrypted file, in both of its headers.
    for (mark, flag) in [(b"PK\x03\x04", 6), (b"PK\x01\x02", 8)] {
        let at = zip.windows(4).position(|part| part == mark).unwrap();
        zip[at + flag] |= 1;
    }
    assert_eq!(world.why(&world.file("locked.zip", &zip)), Why::Password);
}

#[test]
fn nothing_of_mandy_or_windows_is_stood_in_for() {
    let world = World::new();
    for name in ["dxcompiler.dll", "DXCOMPILER.DLL", "sl.common.dll"] {
        assert_eq!(world.why(&world.file(name, &library("a"))), Why::MandyFile, "{name}");
    }
    assert_eq!(world.why(&world.file("dxgi.dll", &library("a"))), Why::WindowsFile);
    let record = world.zip("record.zip", &[("Tool.dll", &library("a")), ("Launcher-Mods.json", b"{}")]);
    assert_eq!(world.why(&record), Why::MandyFile);
    let own = world.zip("speedometer.zip", &[("Speedometer/mod.json", LUA), ("Speedometer/main.lua", b"")]);
    assert_eq!(world.why(&own), Why::MandyFile);
    let built_in = include_str!("../../../../crates/leonida-lua/src/files.rs");
    let named = built_in.lines().filter(|line| line.contains("built_in!(\"")).flat_map(|line| line.split("built_in!(\"").skip(1));
    let named: Vec<&str> = named.map(|rest| rest.split('"').next().unwrap()).collect();
    assert_eq!(named, BUILT_IN_LUA);
}

/// What the launcher keeps of a mod that is off would be put there as if it were.
#[test]
fn a_file_named_as_one_that_is_off_is_left_out() {
    let world = World::new();
    let zip = world.zip("Tool.zip", &[("Tool.dll", &library("a")), ("Tool.dll.disabled", b"x"), ("b.asi.off", b"x")]);
    assert_eq!(world.see(&zip).left, ["Tool.dll.disabled", "b.asi.off"]);
}

#[test]
fn a_file_that_is_there_is_never_replaced() {
    let mut world = World::new();
    world.catalogue = vec![offered("hook", "SampleHook.dll", b"hook")];
    install_offered(&world, &world.catalogue[0], b"hook").unwrap();
    let refusal = world.refused(&world.file("samplehook.dll", &library("a")));
    assert_eq!((refusal.why, refusal.owner.as_deref()), (Why::OtherMod, Some("HOOK")));

    // Put there by hand, on or off.
    fs::write(world.dir.join("Mine.dll"), b"mine").unwrap();
    fs::write(world.dir.join("Asleep.asi.disabled"), b"mine").unwrap();
    fs::write(world.dir.join("shared.cfg"), b"mine").unwrap();
    assert_eq!(world.why(&world.file("mine.DLL", &library("a"))), Why::ByHand);
    assert_eq!(world.why(&world.file("Asleep.asi", &library("a"))), Why::ByHand);
    let shared = world.zip("Tool.zip", &[("Tool.dll", &library("a")), ("shared.cfg", b"theirs")]);
    let refusal = world.refused(&shared);
    assert_eq!((refusal.why, refusal.file.as_str()), (Why::InTheWay, "shared.cfg"));

    // Another imported mod's.
    world.import(&world.zip("One.zip", &[("One.dll", &library("a")), ("Data/common.bin", b"1")]));
    let refusal = world.refused(&world.zip("Two.zip", &[("Two.dll", &library("a")), ("data/COMMON.bin", b"2")]));
    assert_eq!((refusal.why, refusal.owner.as_deref()), (Why::OtherMod, Some("One")));
    // And the mods folder itself.
    assert_eq!(world.why(&world.dir.join("One.dll")), Why::AlreadyThere);
}

#[test]
fn a_mod_whose_host_is_missing_or_off_is_refused_and_names_it() {
    let mut world = World::new();
    let plugin = world.file("Plugin.asi", &library_for(&["SampleHook.dll", "api-ms-win-crt-heap-l1-1-0.dll"], "a"));
    let refusal = world.refused(&plugin);
    assert_eq!((refusal.why, refusal.file.as_str(), refusal.listed), (Why::Host, "SampleHook.dll", None));

    let body = library("hook");
    world.catalogue = vec![offered("hook", "SampleHook.dll", &body)];
    let hook = Listed { id: "hook".to_owned(), name: "HOOK".to_owned() };
    assert_eq!(world.refused(&plugin).listed, Some(hook));
    // One that cannot be installed is not named.
    world.catalogue[0].withdrawn = true;
    assert_eq!(world.refused(&plugin).listed, None);
    world.catalogue[0].withdrawn = false;

    install_offered(&world, &world.catalogue[0], &body).unwrap();
    let off = |on| switch::set(&world.dir, &["SampleHook.dll".to_owned()], on).unwrap();
    off(false);
    assert_eq!(world.why(&plugin), Why::HostOff);
    off(true);
    world.import(&plugin);
    let status = || world.report().imported[0].clone();
    assert_eq!((status().needs, status().missing_needs.len()), (vec!["SampleHook.dll".to_owned()], 0));
    off(false);
    assert_eq!(status().missing_needs, ["SampleHook.dll"]);

    // The host in the same zip.
    let world = World::new();
    world.import(&world.zip("Both.zip", &[("Plugin.asi", &library_for(&["Host.dll"], "a")), ("Host.dll", &body)]));
}

/// Plugins and scripts of VISE's go in its folder, whatever they come in; without it they are refused, and it is named.
#[test]
fn mods_of_vise_go_in_its_folder() {
    let mut world = World::new();
    let plugin = library_for(&["vise_core.dll"], "vise_plugin_init\0");
    let pack = world.zip(
        "Boats.zip",
        &[
            ("Boats-1.0/README.md", b"read me"),
            ("Boats-1.0/plugins/boats.asi", &plugin),
            ("Boats-1.0/plugins/boats.ini", b"fast=1\n"),
            ("Boats-1.0/scripts/boats.luau", b"vise.log('boats')"),
            ("Boats-1.0/mods/textures/hull.dgtex", b"hull"),
        ],
    );
    let core = library("core");
    world.catalogue = vec![offered("vise", "vise/vise_core.dll", &core)];
    let refusal = world.refused(&pack);
    let vise = Listed { id: "vise".to_owned(), name: "VISE".to_owned() };
    assert_eq!((refusal.why, refusal.file.as_str(), refusal.listed), (Why::Host, "vise_core.dll", Some(vise)));

    install_offered(&world, &world.catalogue[0], &core).unwrap();
    assert_eq!(world.report().mods[0].files, ["vise/vise_core.dll"]);
    world.import(&pack);
    assert!(world.mods().contains(&"vise/plugins/boats.asi".to_owned()) && world.mods().contains(&"vise/mods/textures/hull.dgtex".to_owned()));
    let status = |at: usize| world.report().imported[at].clone();
    assert_eq!((status(0).name, status(0).files), ("boats".to_owned(), vec!["vise/plugins/boats.asi".to_owned(), "vise/scripts/boats.luau".to_owned()]));
    assert_eq!((status(0).needs, status(0).missing_needs.len()), (vec!["vise/vise_core.dll".to_owned()], 0));

    // A newer one takes its place, and the player's settings stay.
    fs::write(world.dir.join("vise/plugins/boats.ini"), b"fast=2\n").unwrap();
    let newer = library_for(&["vise_core.dll"], "newer vise_plugin_init\0");
    world.import(&world.zip("Boats 2.zip", &[("plugins/boats.asi", &newer), ("plugins/boats.ini", b"fast=1\n")]));
    assert_eq!((world.read("vise/plugins/boats.asi"), world.read("vise/plugins/boats.ini").as_slice()), (newer, &b"fast=2\n"[..]));

    // Off, it lies beside where it was; and so does VISE, which is then said to be missing.
    let off = |file: &str, on| switch::set(&world.dir, &[file.to_owned()], on).unwrap();
    off("vise/plugins/boats.asi", false);
    assert!(status(0).off && world.dir.join("vise/plugins/boats.asi.disabled").is_file());
    off("vise/plugins/boats.asi", true);
    off("vise/vise_core.dll", false);
    assert!(world.report().mods[0].off);
    assert_eq!((status(0).missing_needs, world.why(&pack)), (vec!["vise/vise_core.dll".to_owned()], Why::HostOff));
    off("vise/vise_core.dll", true);

    // Alone: a plugin is known by what it exports, a script by its kind.
    world.import(&world.file("alone.asi", &library_for(&[], "vise_plugin_init\0")));
    world.import(&world.file("hello.luau", b"vise.log('hello')"));
    for file in ["vise/plugins/alone.asi", "vise/scripts/hello.luau"] {
        assert!(world.dir.join(file).is_file(), "{file}");
    }
}

/// VISE as its authors pack it: without the stand-in for Windows' library, and without the plugin that doubles the keys.
#[test]
fn vise_itself_can_be_imported_as_it_comes() {
    let world = World::new();
    let plugin = library_for(&[], "vise_plugin_init\0");
    let members: Vec<(&str, &[u8])> = vec![
        ("VISE/xinput1_4.dll", b"stand-in"),
        ("VISE/vise_core.dll", &plugin),
        ("VISE/vise.ini", b"[vise]\n"),
        ("VISE/plugins/vise-luau.asi", &plugin),
        ("VISE/plugins/vise-mnk.asi", &plugin),
        ("VISE/scripts/lib/ui.luau", b"return {}"),
        ("VISE/tools/manage.ps1", b"run"),
    ];
    let pack = world.zip("VISE-Runner.zip", &members);
    let look = world.see(&pack);
    assert_eq!((look.name.as_str(), look.left.len()), ("VISE", 3));
    world.import(&pack);
    let files: Vec<String> = world.mods().into_iter().filter(|name| !name.ends_with('/')).collect();
    assert_eq!(files, ["vise/plugins/vise-luau.asi", "vise/scripts/lib/ui.luau", "vise/vise.ini", "vise/vise_core.dll"]);
}

/// Without VISE a script goes to the other loader's script plugin, where that is there.
#[test]
fn a_script_goes_to_the_loader_that_is_there() {
    let world = World::new();
    world.import(&world.file("ViceLuau.asi", &library("luau")));
    world.import(&world.file("hello.luau", b"print('hello')"));
    assert!(world.dir.join("hello.luau").is_file());
}

/// Where Windows' own libraries cannot be known (Linux), only what a mod of the catalogue brings is surely missing.
#[test]
fn without_windows_only_a_known_host_is_missing() {
    let mut world = World::new();
    world.catalogue = vec![offered("hook", "SampleHook.dll", b"hook")];
    let around = Around { system: |_| None, ..world.around() };
    let unknown = world.file("One.asi", &library_for(&["MSVCP140.dll"], "a"));
    assert!(see(&[unknown], &around).is_ok());
    let known = world.file("Two.asi", &library_for(&["SampleHook.dll"], "a"));
    assert!(see(&[known], &around).is_err());
}

/// Windows' own libraries are read as Windows does: x64, and every library they ask for is found on this PC.
#[cfg(windows)]
#[test]
fn a_real_library_is_read_and_finds_what_it_asks_for() {
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    let world = World::new();
    let around = Around { system: on_this_pc, ..world.around() };
    for name in ["winmm.dll", "shell32.dll", "d3d12.dll"] {
        let image = pe::read(&fs::read(system.join(name)).unwrap()).unwrap();
        assert_eq!((image.machine, image.library, image.managed), (pe::X64, true, false), "{name}");
        assert!(image.imports.iter().any(|import| import.to_lowercase().ends_with(".dll")), "{name}");
        assert!(needs_of(&image.imports, &BTreeSet::new(), &BTreeSet::new(), &around).unwrap().is_empty(), "{name}");
    }
    assert_eq!(on_this_pc("samplehook-that-is-nowhere.dll"), Some(false));
}

/// The maintainers' check with release files of real mods, which are not in the repository: what the page would say of
/// each file of `MANDY_MOD_FILES=<folder>`. They are read, nothing of them is run or written.
/// `cargo test what_the_page_says_of_real_files -- --ignored --nocapture`
#[test]
#[ignore = "needs the mods' release files"]
fn what_the_page_says_of_real_files() {
    fn files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            if entry.path().is_dir() { files(&entry.path(), out) } else { out.push(entry.path()) }
        }
    }
    let mut all = Vec::new();
    files(&PathBuf::from(std::env::var_os("MANDY_MOD_FILES").expect("MANDY_MOD_FILES")), &mut all);
    let world = World::new();
    let around = Around { system: on_this_pc, catalogue: super::super::catalogue().unwrap(), ..world.around() };
    for path in all {
        match see(&[path.clone()], &around) {
            Ok(look) => {
                let files: Vec<&str> = look.files.iter().map(|file| file.to.as_str()).collect();
                println!("{}: {} {} {files:?}, left {:?}", look.from, look.name, look.version, look.left);
            }
            Err(error) => println!("{}: {error:#}", file_name(&path)),
        }
    }
}

// ------------------------------------------------------------------------------------------- all of it or nothing

#[test]
fn a_newer_version_replaces_the_mod_and_keeps_its_settings() {
    let world = World::new();
    let one = world.zip(
        "Tool-1.zip",
        &[
            ("Tool.asi", &library("one")),
            ("Tool.ini", b"key=1"),
            ("Tool/skin.dds", b"skin 1"),
            ("Tool/old.dds", b"old"),
            ("Tool/mine.dds", b"theirs"),
        ],
    );
    world.import(&one);
    fs::write(world.dir.join("Tool.ini"), b"key=7").unwrap();
    fs::write(world.dir.join("Tool/mine.dds"), b"painted").unwrap();
    fs::write(world.dir.join("Tool/window.ini"), b"x=3").unwrap();
    assert!(world.report().imported[0].changed.is_empty(), "settings are the player's to change");

    let two = world.zip(
        "Tool-2.zip",
        &[
            ("Tool.asi", &library("two")),
            ("Tool.ini", b"key=1\nnew=1"),
            ("Tool/skin.dds", b"skin 2"),
            ("Tool/window.ini", b"x=0"),
        ],
    );
    let look = world.see(&two);
    assert_eq!(look.replaces.unwrap().name, "Tool");
    let changes: Vec<Change> = look.files.iter().map(|file| file.change).collect();
    assert_eq!(changes, [Change::Replaced, Change::Kept, Change::Replaced, Change::Kept]);
    assert_eq!(world.import(&two), ["Tool/mine.dds"], "no longer the mod's, and changed: it stays");
    assert_eq!(world.read("Tool.asi"), library("two"));
    assert_eq!((world.read("Tool.ini"), world.read("Tool/window.ini")), (b"key=7".to_vec(), b"x=3".to_vec()));
    assert_eq!(world.mods(), ["Tool.asi", "Tool.ini", "Tool/", "Tool/mine.dds", "Tool/skin.dds", "Tool/window.ini"]);

    // Changed since the import: the settings stay when the mod goes, and are found again when it comes back.
    let id = world.report().imported[0].id.clone();
    assert_eq!(remove(&id, &world.dir).unwrap(), ["Tool.ini"]);
    assert_eq!(world.mods(), ["Tool.ini", "Tool/", "Tool/mine.dds", "Tool/window.ini"]);
    world.import(&two);
    assert_eq!(world.read("Tool.ini"), b"key=7");
}

/// Whatever step fails, the mods folder is as it was, to the byte: for a first import and for a newer version.
#[test]
fn a_step_that_fails_leaves_nothing_half_done() {
    let one = [("Tool.asi", library("one")), ("Tool.ini", b"key=1".to_vec()), ("Tool/deep/old.dds", b"old".to_vec())];
    let two = [("Tool.asi", library("two")), ("Tool.ini", b"key=2".to_vec()), ("Tool/new/skin.dds", b"new".to_vec())];
    let members = |files: &[(&'static str, Vec<u8>)]| zipped(&files.iter().map(|(name, body)| (*name, &body[..])).collect::<Vec<_>>());
    for (earlier, off) in [(false, false), (true, false), (true, true)] {
        let mut failed = 0;
        loop {
            let world = World::new();
            if earlier {
                world.import(&world.file("one.zip", &members(&one)));
                fs::write(world.dir.join("other.dll"), b"another mod").unwrap();
                if off {
                    switch::set(&world.dir, &["Tool.asi".to_owned()], false).unwrap();
                }
            }
            let paths = [world.file("two.zip", &members(&two))];
            let digest = world.see(&paths[0]).digest;
            let before = tree(world.temp.path());
            let mut left = failed;
            let result = put(&paths, &digest, &world.around(), &mut |path| {
                ensure!(left > 0, "no room for {}", path.display());
                left -= 1;
                Ok(())
            });
            if result.is_ok() {
                let tool = if off { "Tool.asi.disabled" } else { "Tool.asi" };
                assert_eq!(world.read(tool), library("two"));
                assert_eq!(world.report().imported[0].off, off, "off, it stays off");
                assert!(!world.dir.join("Tool/deep").exists());
                assert!(!world.mods().iter().any(|name| name.ends_with(".old")), "{:?}", world.mods());
                break;
            }
            assert_eq!(tree(world.temp.path()), before, "failed at step {failed}");
            failed += 1;
        }
        assert!(failed >= if earlier { 9 } else { 6 }, "only {failed} steps failed");
    }
}

/// The PC goes off in the middle: the record already names every file of the mod, so the same import goes through and a
/// removal takes everything away.
#[test]
fn an_import_cut_short_can_be_done_again_or_removed() {
    let old = [("Tool.asi", &library("one")[..]), ("Tool/a.dds", b"a")];
    let new = [("Tool.asi", &library("two")[..]), ("Tool/b.dds", b"b"), ("Tool.ini", b"key=1")];
    let mut cut = 0;
    loop {
        let world = World::new();
        world.import(&world.zip("Tool-1.zip", &old));
        let paths = [world.zip("Tool-2.zip", &new)];
        let digest = world.see(&paths[0]).digest;
        let mut left = cut;
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            put(&paths, &digest, &world.around(), &mut |_| {
                assert!(left > 0, "the PC goes off");
                left -= 1;
                Ok(())
            })
        }));
        world.import(&paths[0]);
        assert_eq!(world.read("Tool.asi"), library("two"));
        let id = world.report().imported[0].id.clone();
        assert_eq!(world.report().imported.len(), 1);
        assert!(world.report().imported[0].changed.is_empty() && world.report().others.is_empty());
        remove(&id, &world.dir).unwrap();
        // What was set aside at that moment has a name nothing loads.
        assert!(world.mods().iter().all(|name| name.ends_with(".old") || name.ends_with('/')), "{:?}", world.mods());
        if run.is_ok() {
            break;
        }
        cut += 1;
    }
    assert!(cut >= 7, "only {cut} cuts");
}

/// The game, or another program, holds the file that has to go.
#[cfg(windows)]
#[test]
fn a_file_in_use_stops_the_import_and_the_removal() {
    use std::os::windows::fs::OpenOptionsExt;
    let world = World::new();
    world.import(&world.zip("Tool.zip", &[("Tool.dll", &library("one")), ("Tool/a.bin", b"a")]));
    let before = tree(&world.dir);
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(world.dir.join("Tool.dll")).unwrap();
    let paths = [world.zip("Tool.zip", &[("Tool.dll", &library("two")), ("Tool/b.bin", b"b")])];
    let digest = world.see(&paths[0]).digest;
    assert!(put(&paths, &digest, &world.around(), &mut |_| Ok(())).is_err());
    let id = world.report().imported[0].id.clone();
    assert!(remove(&id, &world.dir).is_err());
    drop(held);
    assert_eq!(tree(&world.dir), before);
    assert!(remove(&id, &world.dir).unwrap().is_empty());
    assert!(tree(&world.dir).is_empty());
}

#[test]
fn what_changed_since_it_was_shown_is_not_imported() {
    let world = World::new();
    let paths = [world.zip("Tool.zip", &[("Tool.dll", &library("one"))])];
    let digest = world.see(&paths[0]).digest;
    let stopped = |world: &World| {
        let error = put(&paths, &digest, &world.around(), &mut |_| Ok(())).unwrap_err();
        assert!(format!("{error:#}").starts_with("[mod-changed]"), "{error:#}");
    };
    // The zip, the mods folder, then a zip that is swapped between the check and the copy.
    world.zip("Tool.zip", &[("Tool.dll", &library("two"))]);
    stopped(&world);
    world.zip("Tool.zip", &[("Tool.dll", &library("one"))]);
    fs::create_dir_all(&world.dir).unwrap();
    fs::write(world.dir.join("Tool.dll"), b"by hand").unwrap();
    stopped(&world);
    fs::remove_file(world.dir.join("Tool.dll")).unwrap();
    let file = [world.file("Late.dll", &library("one"))];
    let digest = world.see(&file[0]).digest;
    let late = put(&file, &digest, &world.around(), &mut |_| Ok(fs::write(&file[0], library("two"))?));
    assert!(format!("{:#}", late.unwrap_err()).starts_with("[mod-changed]"));
    assert!(tree(&world.dir).is_empty());
}

// --------------------------------------------------------------------------------------------- once it is there

#[test]
fn an_imported_mod_is_switched_and_kept_in_the_profiles() {
    let world = World::new();
    world.import(&world.file("Tool.dll", &library("a")));
    world.import(&world.zip("fog.zip", &[("fog/mod.json", LUA), ("fog/main.lua", b"")]));
    // A Lua mod the player keeps there without the launcher is not its to switch.
    fs::create_dir_all(world.dir.join("own")).unwrap();
    fs::write(world.dir.join("own/mod.json"), LUA).unwrap();
    let base = world.temp.path();
    let act = |action| profiles::edit(base, &world.dir, action, &profiles::summary(base).unwrap().active).unwrap();
    let off = || -> Vec<(String, bool)> { world.report().imported.into_iter().map(|s| (s.name, s.off)).collect() };
    let both = |off| [("Night lights".to_owned(), off), ("Tool".to_owned(), off)];

    switch::set(&world.dir, &["fog/mod.json".to_owned()], false).unwrap();
    assert!(world.dir.join("fog/mod.json.disabled").is_file() && !world.dir.join("fog/mod.json").exists());
    switch::set(&world.dir, &["fog/mod.json".to_owned()], true).unwrap();
    assert_eq!(off(), both(false));
    act(Action::Create("Quiet".to_owned()));
    assert_eq!(off(), both(true));
    assert!(world.dir.join("own/mod.json").is_file());
    assert!(world.report().imported.iter().all(|status| status.changed.is_empty() && !status.files.is_empty()));
    act(Action::Select("Default".to_owned()));
    assert_eq!(off(), both(false));

    // Off, it is removed from where it is.
    switch::set(&world.dir, &["fog/mod.json".to_owned(), "Tool.dll".to_owned()], false).unwrap();
    for status in world.report().imported {
        assert!(remove(&status.id, &world.dir).unwrap().is_empty());
    }
    assert_eq!(world.mods(), ["own/", "own/mod.json"]);
}

#[test]
fn a_mod_put_there_by_hand_is_handed_over() {
    let world = World::new();
    fs::create_dir_all(&world.dir).unwrap();
    fs::write(world.dir.join("Mine.dll"), library_of_version([3, 1, 0, 2])).unwrap();
    fs::write(world.dir.join("Mine.ini"), b"key=1").unwrap();
    assert_eq!(world.report().others.len(), 1);
    adopt(&["Mine.dll".to_owned()], &world.dir).unwrap();
    assert!(adopt(&["Mine.dll".to_owned()], &world.dir).is_err());
    assert!(adopt(&["gone.dll".to_owned()], &world.dir).is_err());
    assert!(adopt(&[], &world.dir).is_err());
    let report = world.report();
    assert!(report.others.is_empty());
    let mine = &report.imported[0];
    assert_eq!((mine.name.as_str(), mine.version.as_str(), mine.from.as_str()), ("Mine", "3.1.0.2", ""));

    // A newer one takes its place, and its settings stay; removed, they stay too: nobody knows whose they are.
    world.import(&world.zip("Mine.zip", &[("Mine.dll", &library("new")), ("Mine.ini", b"key=0")]));
    assert_eq!((world.read("Mine.dll"), world.read("Mine.ini")), (library("new"), b"key=1".to_vec()));
    assert_eq!(world.report().imported[0].id, mine.id);
    assert!(remove(&mine.id, &world.dir).unwrap().is_empty());
    assert_eq!(world.mods(), ["Mine.ini"]);
}

/// A mod of the catalogue that is imported instead is the imported one: the catalogue's is not said to be there.
#[test]
fn a_mod_of_the_catalogue_can_be_brought_by_hand() {
    let mut world = World::new();
    world.catalogue = vec![offered("hook", "SampleHook.dll", b"hook")];
    let look = world.see(&world.file("SampleHook.dll", &library("newer")));
    assert_eq!(look.listed.unwrap().name, "HOOK");
    world.import(&world.given.join("SampleHook.dll"));
    let report = world.report();
    assert_eq!((report.mods[0].state, report.mods[0].files.len()), (State::NotInstalled, 0));
    assert_eq!((report.imported.len(), report.others.len()), (1, 0));
    let error = install_offered(&world, &world.catalogue[0], b"hook").unwrap_err();
    assert!(error.to_string().starts_with("[other-mod]"), "{error}");
    assert_eq!(world.read("SampleHook.dll"), library("newer"));
}

/// The record of a launcher that did not know imports yet is read as it is, and stays the same for the catalogue's mods.
#[test]
fn the_record_of_an_earlier_launcher_is_read() {
    let mut world = World::new();
    world.catalogue = vec![offered("hook", "SampleHook.dll", b"hook")];
    install_offered(&world, &world.catalogue[0], b"hook").unwrap();
    assert!(!String::from_utf8(world.read(MANIFEST)).unwrap().contains("imported"));
    assert!(world.report().imported.is_empty());
}
