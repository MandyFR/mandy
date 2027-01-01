//! Mandy on a Mac: leonida.exe runs under CrossOver's Wine with Apple's D3DMetal (docs/macos.md). What Wine needs for that
//! is in one place, `tools/macos/mandy.sh`, which lies in the app beside the launcher: here it is only asked to run
//! something. Also what the launcher wants to know of the Mac: its screens, its chip, its memory.

use std::{
    env, fs,
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
};

use anyhow::{Context, Result, ensure};

pub use crate::wine::{from_wine_path_in_prefix, kill_process_group, to_wine_path};
use crate::{config::Config, displays::Screen, selfinstall::Drive};

/// Mandy's own folder: its Wine prefix, saves, cache and `mandy.conf`. The one mandy.sh has when it is started by hand.
pub fn home() -> PathBuf {
    let of = |name| env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    of("MANDY_HOME").unwrap_or_else(|| of("HOME").unwrap_or_default().join("Library/Application Support/Mandy"))
}

/// What lies in the app beside its program (`Contents/Resources`); in a developer's build the checkout's own.
pub(crate) fn resource(name: &str) -> Option<PathBuf> {
    let app = env::current_exe().ok().and_then(|exe| Some(exe.parent()?.parent()?.join("Resources").join(name)));
    // (Named in a developer's build alone: one that is given out has no folder of its maker's in it.)
    #[cfg(debug_assertions)]
    let app = app.into_iter().chain([Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/macos").join(name)]);
    app.into_iter().find(|file| file.is_file())
}

/// The value of a line `NAME=value`: mandy.sh reads its `mandy.conf` so.
fn line_of(text: &str, name: &str) -> Option<String> {
    let value = text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='))?;
    (!value.is_empty()).then(|| value.to_owned())
}

/// What the player's `mandy.conf` names, else what the app was made for (`make-app.sh`). The environment goes before both.
fn named(name: &str) -> Option<OsString> {
    let read = |file: PathBuf| line_of(&fs::read_to_string(file).ok()?, name).map(OsString::from);
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .or_else(|| read(home().join("mandy.conf")))
        .or_else(|| read(resource("made-for")?))
}

/// The Wine that is used: one that was named, else the launcher's own ([`crate::mac_parts`]).
pub(crate) fn wine() -> Option<PathBuf> {
    named("WINE").map(PathBuf::from).or_else(crate::mac_parts::own_wine)
}

/// leonida.exe where the app has a program of its own (`make-app.sh --whole`), and so for as long as the app is there.
fn own_program() -> Option<PathBuf> {
    resource("program/leonida.exe")
}

/// The app goes where the player moves it, and macOS runs one that was not moved yet from a place it makes up: what lies in it is looked for at each start. A program the
/// player chose elsewhere stays.
pub fn follow_the_app(exe: &mut PathBuf) {
    follow(exe, own_program());
}

fn follow(exe: &mut PathBuf, own: Option<PathBuf>) {
    let in_an_app = exe.to_string_lossy().contains(".app/Contents/Resources/program/");
    if let Some(own) = own.filter(|_| in_an_app || !exe.is_file()) {
        *exe = own;
    }
}

fn prefix() -> PathBuf {
    named("WINEPREFIX").map_or_else(|| home().join("prefix"), PathBuf::from)
}

pub fn effective_wine_prefix(_config: &Config, _base: &Path) -> PathBuf {
    prefix()
}

/// A first start's folders: those mandy.sh played with before there was a launcher, so that saves, compiled programs and the
/// game are found where they are.
pub fn begin_with(config: &mut Config) {
    let paths = &mut config.paths;
    if env::var_os("LEONIDA_DATA_DIR").is_none() {
        paths.data_dir = home().join("data");
    }
    if env::var_os("LEONIDA_CACHE_DIR").is_none() {
        paths.cache_dir = home().join("cache");
    }
    if let Some(game) = named("MANDY_GAME_DIR").map(PathBuf::from).filter(|dir| dir.join(crate::config::GAME_EXE).is_file()) {
        paths.game_dir = game;
    }
    if let Some(exe) = named("MANDY_PROGRAM").map(|dir| PathBuf::from(dir).join("leonida.exe")).filter(|exe| exe.is_file()) {
        paths.leonida_exe = exe;
    }
    follow_the_app(&mut paths.leonida_exe);
}

/// mandy.sh, told of the folders of `config`.
fn mandy(config: &Config, mode: &str) -> Result<Command> {
    let script = resource("mandy.sh").context("mandy.sh is not in the app: it was not made by tools/macos/make-app.sh")?;
    let program = config.paths.leonida_exe.parent().unwrap_or(Path::new(""));
    let mut child = Command::new("/bin/bash");
    child
        .arg(script)
        .arg(mode)
        .env("MANDY_HOME", home())
        .env("MANDY_GAME_DIR", &config.paths.game_dir)
        .env("MANDY_PROGRAM", program);
    if let Some(wine) = wine() {
        child.env("WINE", wine);
    }
    // (Where the launcher itself was started with some: `env_for` leaves them out.)
    for (key, _) in env::vars_os() {
        if key.to_string_lossy().starts_with("LEONIDA_") {
            child.env_remove(key);
        }
    }
    Ok(child)
}

/// `exe` with `args` as mandy.sh runs it. A name without a folder is one of Wine's own programs.
pub fn wrap_windows_command(
    config: &Config,
    _base: &Path,
    exe: &Path,
    _root: &Path,
    args: &[OsString],
    envs: &[(String, OsString)],
    _diagnostic: bool,
) -> Result<Command> {
    let mut child = mandy(config, "exec")?;
    // (It runs in the folder of leonida.exe.)
    child.arg(exe.file_name().unwrap_or(exe.as_os_str()));
    for arg in args {
        let text = arg.to_string_lossy();
        if text.starts_with('/') { child.arg(to_wine_path(Path::new(text.as_ref()))) } else { child.arg(arg) };
    }
    for (key, value) in envs {
        let text = value.to_string_lossy();
        match key.as_str() {
            // NVIDIA's own part cannot run here. mandy.sh names Apple's bridge to MetalFX in its place.
            "LEONIDA_DLSS_PATH" => {}
            // AMD's lies with the player's things (`home`), where an update of the app leaves it. mandy.sh names that.
            "LEONIDA_FSR_PATH" => {}
            _ if crate::wine::should_translate_env_value(key, &text) => {
                child.env(key, to_wine_path(Path::new(text.as_ref())));
            }
            _ => {
                child.env(key, value);
            }
        }
    }
    crate::wine::in_a_group_of_its_own(&mut child);
    Ok(child)
}

/// A Windows program of somebody else's with `args`, in the Wine the game runs in. (Those of its arguments that are paths have to be Wine's.)
pub fn in_wine(config: &Config, program: &Path, args: &[OsString]) -> Result<Command> {
    let mut child = mandy(config, "exec")?;
    child.arg(to_wine_path(program)).args(args);
    Ok(child)
}

/// Writes what a first start's picture begins with (`mandy.sh options`), so that the launcher shows it. Nothing when the player
/// has settings, or when something is still missing.
pub fn first_options(config: &Config) {
    if config.paths.data_dir.join("7952987A/settings.ini").exists() {
        return;
    }
    let asked = mandy(config, "options").and_then(|mut child| {
        child.env("LEONIDA_DATA_DIR", to_wine_path(&config.paths.data_dir));
        Ok(child.stdin(Stdio::null()).output()?)
    });
    if let Err(error) = asked {
        eprintln!("the settings of a first start could not be written: {error:#}");
    }
}

/// Reads the game's folder. True: it may. macOS guards the player's Documents, Desktop and Downloads and other disks, and asks the player when somebody first
/// reads there; until the answer the reader stands still.
fn may_read(game_dir: &Path) -> bool {
    // (Whether a file is there is told without asking: one has to be read.)
    fs::File::open(game_dir.join(crate::config::GAME_EXE)).and_then(|mut game| game.read_exact(&mut [0])).is_ok()
}

/// Has macOS ask for the game's folder as the launcher opens, by the app's name and with its reason (`make-app.sh`). Else it asks for it once PLAY was
/// pressed, over a game that has just begun.
pub fn ask_for_the_game(config: &Config) {
    let game_dir = config.paths.game_dir.clone();
    std::thread::spawn(move || {
        if game_dir.join(crate::config::GAME_EXE).is_file() && !may_read(&game_dir) {
            eprintln!("the game's folder may not be read: System Settings, Privacy & Security, Files and Folders, Mandy");
        }
    });
}

/// What mandy.sh finds missing, a line each; none when all is there.
pub fn missing(config: &Config) -> Result<Vec<String>> {
    let out = mandy(config, "check")?.stdin(Stdio::null()).output().context("Starting mandy.sh")?;
    let said = String::from_utf8_lossy(&out.stderr);
    ensure!(out.status.success() || !said.trim().is_empty(), "mandy.sh ended with {}", out.status);
    Ok(said.lines().map(|line| line.strip_prefix("Mandy: ").unwrap_or(line).to_owned()).filter(|_| !out.status.success()).collect())
}

/// Ends the game at once, with all that Wine runs in Mandy's prefix: its programs leave the group they were started in.
pub fn end_game(child: &mut Child) {
    kill_process_group(child);
    let server = wine().and_then(|wine| Some(wine.parent()?.join("wineserver")));
    if let Some(server) = server.filter(|server| server.is_file()) {
        let _ = Command::new(server).arg("-k").env("WINEPREFIX", prefix()).env("WINEMSYNC", "1").stdin(Stdio::null()).status();
    }
}

/// What is to be done for the game to have the keyboard, whenever it is looked at.
#[derive(Debug, PartialEq)]
enum Hand {
    /// It has no window yet.
    Wait,
    Give,
    Done,
}

/// `game`: whether it is in front, once it has a window; `ours`: whether the launcher is.
fn hand(game: Option<bool>, ours: bool) -> Hand {
    match game {
        Some(true) => Hand::Done,
        // (The player went to another program: that one stays in front.)
        _ if !ours => Hand::Done,
        Some(false) => Hand::Give,
        None => Hand::Wait,
    }
}

/// Puts the game in front once it has its window. macOS lets no program take the place of the one in front, which is the launcher
/// after a click on PLAY, minimised or not: the game was seen over the whole screen and the keys went to the launcher.
pub fn hand_over() {
    use objc2_app_kit::{NSApplicationActivationOptions, NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
    std::thread::spawn(|| {
        let us = NSRunningApplication::currentApplication();
        for _ in 0..240 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let game = NSWorkspace::sharedWorkspace().runningApplications().to_vec().into_iter().find(|app| {
                let name = app.localizedName().map(|name| name.to_string().to_ascii_lowercase());
                *app != us && app.activationPolicy() == NSApplicationActivationPolicy::Regular && name.is_some_and(|name| name.starts_with("leonida"))
            });
            match hand(game.as_ref().map(|game| game.isActive()), us.isActive()) {
                Hand::Wait => {}
                Hand::Give => {
                    game.inspect(|game| {
                        game.activateFromApplication_options(&us, NSApplicationActivationOptions::ActivateAllWindows);
                    });
                }
                Hand::Done => return,
            }
        }
    });
}

/// The command line of a leonida.exe that plays or prepares the game: its path as Wine was told it, which may be the name alone.
fn plays(command: &str) -> Option<&str> {
    const QUESTIONS: &[&str] = &["config", "displays", "fg-tools", "recommend", "zip-logs"];
    let end = command.to_ascii_lowercase().find("leonida.exe")? + "leonida.exe".len();
    let (path, said) = command.split_at(end);
    // (Wine's loader and the script that started it have it further on.)
    let first = path.starts_with(|c: char| c.is_ascii_alphabetic()) && (path.len() == "leonida.exe".len() || path[1..].starts_with(":\\"));
    let question = said.split_whitespace().take_while(|word| *word != "--").any(|word| QUESTIONS.contains(&word));
    (first && !question).then_some(path)
}

/// The folder of each leonida.exe that plays or prepares the game, whoever started it; none where its path does not say it.
pub fn running_games() -> Vec<Option<PathBuf>> {
    let out = Command::new("/bin/ps").args(["-axww", "-o", "command="]).stdin(Stdio::null()).output();
    let said = out.map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default();
    let folder = |path: &str| from_wine_path_in_prefix(&prefix(), path).parent().filter(|dir| dir.is_absolute()).map(Path::to_owned);
    said.lines().filter_map(|line| plays(line.trim())).map(folder).collect()
}

fn open(args: &[&std::ffi::OsStr]) -> Result<()> {
    Command::new("/usr/bin/open").args(args).stdin(Stdio::null()).spawn().context("Starting open")?;
    Ok(())
}

pub fn open_url(url: &str) -> Result<()> {
    open(&[url.as_ref()])
}

pub fn open_dir(path: &Path) -> Result<()> {
    open(&[path.as_os_str()])
}

/// The Finder with the file selected, or the folder open.
pub fn reveal_path(path: &Path) -> Result<()> {
    if path.is_file() { open(&["-R".as_ref(), path.as_os_str()]) } else { open_dir(path) }
}

/// The free bytes for this user and all of them, on the volume of `path`.
pub fn statvfs_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: the system fills the zeroed structure for a path that ends with a nought.
    let (ok, said) = unsafe {
        let mut said: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut said) == 0, said)
    };
    ok.then(|| (u64::from(said.f_bavail) * said.f_frsize, u64::from(said.f_blocks) * said.f_frsize))
}

/// Where shares of other computers are mounted, by what the system knows of them: asking one that is gone would wait for it.
pub fn shares() -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: without a buffer it only counts; then it fills at most as many as there is room for.
    let mounts = unsafe {
        let count = libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT).max(0) as usize;
        let mut mounts: Vec<libc::statfs> = vec![std::mem::zeroed(); count];
        let filled = libc::getfsstat(mounts.as_mut_ptr(), (count * size_of::<libc::statfs>()) as i32, libc::MNT_NOWAIT);
        mounts.truncate(filled.max(0) as usize);
        mounts
    };
    let place = |mount: &libc::statfs| {
        let name: Vec<u8> = mount.f_mntonname.iter().map(|&c| c as u8).take_while(|&c| c != 0).collect();
        PathBuf::from(std::ffi::OsStr::from_bytes(&name))
    };
    mounts.iter().filter(|mount| mount.f_flags & libc::MNT_LOCAL as u32 == 0).map(place).collect()
}

/// The other volumes, to look for the game or for saves on. (The Mac's own is among them as a link.)
pub fn other_drives() -> Vec<PathBuf> {
    let shares = shares();
    let all = fs::read_dir("/Volumes").into_iter().flatten().flatten().map(|entry| (entry.path(), entry.file_type()));
    all.filter(|(path, _)| !shares.contains(path)).filter(|(_, kind)| kind.as_ref().is_ok_and(|kind| kind.is_dir())).map(|(path, _)| path).collect()
}

pub fn mounted_drives() -> Vec<Drive> {
    let home = env::var_os("HOME").map(PathBuf::from);
    let space = |root: PathBuf| statvfs_space(&root).map(|(free_bytes, total_bytes)| Drive { root, free_bytes, total_bytes });
    home.into_iter().chain(other_drives()).filter_map(space).collect()
}

pub fn asked(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().ok()?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !said.is_empty()).then_some(said)
}

/// The chip ("Apple M4 Max"), the Mac's memory in bytes, and the system with its version. Asked once.
pub fn this_mac() -> &'static (Option<String>, u64, String) {
    static MAC: OnceLock<(Option<String>, u64, String)> = OnceLock::new();
    MAC.get_or_init(|| {
        let memory = asked("/usr/sbin/sysctl", &["-n", "hw.memsize"]).and_then(|bytes| bytes.parse().ok()).unwrap_or(0);
        let version = asked("/usr/bin/sw_vers", &["-productVersion"]).map_or("macOS".into(), |version| format!("macOS {version}"));
        (asked("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"]), memory, version)
    })
}

/// A display as CoreGraphics knows it.
#[derive(Clone, Copy)]
struct Display {
    main: bool,
    builtin: bool,
    /// Shows what another one shows: Wine has no number for it.
    mirrors: bool,
    /// In the screen's own pixels.
    size: (u32, u32),
}

/// As Wine names them for the game: numbered as macOS lists them, but the main one changes places with the first
/// (`macdrv_get_adapters` in its `cocoa_display.m`).
fn as_wine_numbers(mut all: Vec<Display>) -> Vec<Screen> {
    all.retain(|display| !display.mirrors);
    if let Some(main) = all.iter().position(|display| display.main) {
        all.swap(0, main);
    }
    let screen = |(number, display): (u32, Display)| Screen {
        id: format!(r"\\.\DISPLAY{number}"),
        name: String::new(),
        width: display.size.0,
        height: display.size.1,
        primary: display.main,
        number,
        builtin: display.builtin,
    };
    (1..).zip(all).map(screen).collect()
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetOnlineDisplayList(most: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayIsMain(display: u32) -> u32;
    fn CGDisplayIsBuiltin(display: u32) -> u32;
    fn CGDisplayMirrorsDisplay(display: u32) -> u32;
    fn CGDisplayCopyDisplayMode(display: u32) -> *mut std::ffi::c_void;
    fn CGDisplayModeGetPixelWidth(mode: *mut std::ffi::c_void) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: *mut std::ffi::c_void) -> usize;
    fn CGDisplayModeRelease(mode: *mut std::ffi::c_void);
}

/// The displays the game can open on.
pub fn screens() -> Vec<Screen> {
    let mut ids = [0u32; 16];
    let mut count = 0;
    // SAFETY: the system writes at most as many as there is room for, and says how many.
    if unsafe { CGGetOnlineDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) } != 0 {
        return Vec::new();
    }
    // SAFETY: plain questions about a display; a mode that was given is given back.
    let display = |&id: &u32| unsafe {
        let mode = CGDisplayCopyDisplayMode(id);
        let size = if mode.is_null() { (0, 0) } else { (CGDisplayModeGetPixelWidth(mode) as u32, CGDisplayModeGetPixelHeight(mode) as u32) };
        if !mode.is_null() {
            CGDisplayModeRelease(mode);
        }
        Display { main: CGDisplayIsMain(id) != 0, builtin: CGDisplayIsBuiltin(id) != 0, mirrors: CGDisplayMirrorsDisplay(id) != 0, size }
    };
    as_wine_numbers(ids[..count as usize].iter().map(display).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (macOS itself cannot be made to ask by a test: a folder without rights stands for one the player said no to.)
    #[test]
    fn the_games_folder_is_read_and_not_only_looked_for() {
        use std::os::unix::fs::PermissionsExt;
        let dir = env::temp_dir().join(format!("mandy-may-read-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(crate::config::GAME_EXE), "the game").unwrap();
        let rights = |bits| fs::set_permissions(&dir, fs::Permissions::from_mode(bits)).unwrap();
        assert!(may_read(&dir));
        rights(0o000);
        let refused = may_read(&dir);
        rights(0o700);
        fs::remove_dir_all(&dir).unwrap();
        assert!(!refused);
        assert!(!may_read(&dir), "it is not there");
        assert!(!may_read(Path::new("")), "no game was chosen yet");
    }

    #[test]
    fn the_apps_own_program_is_found_wherever_the_app_went() {
        let dir = tempfile::tempdir().unwrap();
        let (own, chosen) = (dir.path().join("own.exe"), dir.path().join("chosen.exe"));
        fs::write(&chosen, "").unwrap();
        let after = |exe: &Path, own: Option<&PathBuf>| {
            let mut exe = exe.to_owned();
            follow(&mut exe, own.cloned());
            exe
        };
        let before = Path::new("/private/var/folders/x/AppTranslocation/1/d/Mandy.app/Contents/Resources/program/leonida.exe");
        assert_eq!(after(before, Some(&own)), own);
        assert_eq!(after(Path::new(""), Some(&own)), own, "none was chosen");
        assert_eq!(after(&chosen, Some(&own)), chosen, "the player's own choice");
        assert_eq!(after(before, None), before, "an app without one");
    }

    #[test]
    fn a_line_of_mandy_conf_is_taken_as_it_stands() {
        let text = "# WINE=no\nWINE=/a folder/wine=11\nMANDY_PROGRAM=\nWINEPREFIX=/p\n";
        assert_eq!(line_of(text, "WINE").as_deref(), Some("/a folder/wine=11"));
        assert_eq!((line_of(text, "MANDY_PROGRAM"), line_of(text, "MANDY_GAME_DIR")), (None, None));
    }

    #[test]
    fn the_main_display_is_wines_first_and_changes_places_with_it() {
        let of = |main, builtin, size| Display { main, builtin, mirrors: false, size };
        let own = of(false, true, (3456, 2234));
        let all = as_wine_numbers(vec![own, Display { mirrors: true, ..own }, of(false, false, (1920, 1080)), of(true, false, (3840, 2160))]);
        let said: Vec<_> = all.iter().map(|screen| (screen.id.as_str(), screen.width, screen.primary, screen.builtin)).collect();
        assert_eq!(
            said,
            [(r"\\.\DISPLAY1", 3840, true, false), (r"\\.\DISPLAY2", 1920, false, false), (r"\\.\DISPLAY3", 3456, false, true)]
        );
        assert!(all.iter().all(|screen| crate::displays::launch_value(&screen.id).as_ref() == Some(&screen.id)));
    }

    #[test]
    fn a_game_is_told_from_a_question_and_from_what_started_it() {
        let game = r"Z:\Users\me\a program\leonida.exe";
        for (command, path) in [
            (format!(r"{game} run Z:\game\game.exe --execute --console series-x -- -skipToIIS"), Some(game)),
            ("leonida.exe run Z:\\game.exe -- recommend".into(), Some("leonida.exe")),
            (format!("{game} --lang en zip-logs"), None),
            (format!("{game} recommend Z:\\game.exe"), None),
            ("/bin/bash /App/mandy.sh exec leonida.exe run Z:\\game.exe".into(), None),
            ("/opt/wine/bin/wine leonida.exe run Z:\\game.exe".into(), None),
            ("leonida-native.exe play".into(), None),
        ] {
            assert_eq!(plays(&command), path, "{command}");
        }
    }

    #[test]
    fn what_wine_is_given_names_files_as_windows_does_and_no_dlss_of_nvidias() {
        let mut config = Config::default();
        config.paths.leonida_exe = "/a program/leonida.exe".into();
        config.paths.game_dir = "/the game".into();
        let envs = [("LEONIDA_CACHE_DIR", "/a cache"), ("LEONIDA_DLSS_PATH", "/a program/dlss"), ("LEONIDA_FSR_PATH", "/a program/fsr"), ("LEONIDA_LANGUAGE", "fr")];
        let envs = envs.map(|(key, value)| (key.to_owned(), OsString::from(value)));
        let args = ["run".into(), "/the game/game.exe".into(), "--execute".into()];
        let child = wrap_windows_command(&config, Path::new("/base"), &config.paths.leonida_exe, Path::new("/a program"), &args, &envs, false).unwrap();
        let args: Vec<_> = child.get_args().skip(1).map(|arg| arg.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["exec", "leonida.exe", "run", r"Z:\the game\game.exe", "--execute"]);
        let of = |name: &str| child.get_envs().find(|(key, _)| *key == name).and_then(|(_, value)| Some(value?.to_string_lossy().into_owned()));
        assert_eq!((of("LEONIDA_CACHE_DIR").as_deref(), of("LEONIDA_LANGUAGE").as_deref()), (Some(r"Z:\a cache"), Some("fr")));
        assert_eq!(of("LEONIDA_DLSS_PATH"), None, "mandy.sh names Apple's");
        assert_eq!(of("LEONIDA_FSR_PATH"), None, "AMD's lie in Mandy's own folder there, and mandy.sh names it");
        assert_eq!((of("MANDY_GAME_DIR").as_deref(), of("MANDY_PROGRAM").as_deref()), (Some("/the game"), Some("/a program")));
    }

    /// VIrage is a library in the game's process: it takes what it is told of files as Windows names them.
    #[test]
    fn a_benchmark_is_told_of_its_files_as_windows_names_them() {
        let config = Config { ..Default::default() };
        let envs = ["LEONIDA_BENCHMARK_DLL", "BENCHMARK_RUN_DIR", "BENCHMARK_GAME_EXE", "BENCHMARK_PORT_MANIFEST", "VIRAGE_SERIES_DIR", "VIRAGE_ROUTE"];
        let told: Vec<_> = envs.iter().map(|key| ((*key).to_owned(), OsString::from(if *key == "VIRAGE_ROUTE" { "tracks/one.toml" } else { "/a run/it" }))).collect();
        let child = wrap_windows_command(&config, Path::new("/base"), Path::new("/a program/leonida.exe"), Path::new("/a program"), &[], &told, false).unwrap();
        let of = |name: &str| child.get_envs().find(|(key, _)| *key == name).and_then(|(_, value)| Some(value?.to_string_lossy().into_owned())).unwrap();
        for key in &envs[..5] {
            assert_eq!(of(key), r"Z:\a run\it", "{key}");
        }
        assert_eq!(of("VIRAGE_ROUTE"), "tracks/one.toml", "beside the library");
        let check = in_wine(&config, Path::new("/tools/VIrage-App.exe"), &["verify".into(), r"Z:\a run".into()]).unwrap();
        assert_eq!(check.get_args().skip(1).collect::<Vec<_>>(), ["exec", r"Z:\tools\VIrage-App.exe", "verify", r"Z:\a run"]);
    }

    #[test]
    fn the_keyboard_goes_to_the_game_from_the_launcher_alone() {
        // (Whether the game has a window yet, and is in front; whether the launcher is in front.)
        assert_eq!(hand(None, true), Hand::Wait);
        assert_eq!(hand(Some(false), true), Hand::Give);
        assert_eq!(hand(Some(true), false), Hand::Done);
        // The player went to another program meanwhile: it stays in front.
        assert_eq!((hand(None, false), hand(Some(false), false)), (Hand::Done, Hand::Done));
    }

    #[test]
    fn this_mac_says_what_it_is() {
        let (chip, memory, system) = this_mac();
        assert!(chip.as_ref().is_some_and(|chip| chip.starts_with("Apple")) && *memory > 4 << 30 && system.starts_with("macOS "), "{chip:?} {memory} {system}");
        assert!(!shares().contains(&PathBuf::from("/")));
        assert!(statvfs_space(Path::new("/")).is_some_and(|(free, all)| 0 < free && free < all));
        // (A Mac that builds this may have no screen.)
        for screen in screens() {
            assert!(screen.width > 0 && screen.height > 0, "{screen:?}");
        }
    }
}
