//! Mandy's shortcuts: `Mandy.lnk` on the user's Desktop and in their Start menu, to this launcher's exe (offered once at
//! the first start, and again from SETTINGS › Game & Paths, which also points them at an exe moved since).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// The name both shortcuts have; one already there with this name is replaced.
pub const LINK_NAME: &str = "Mandy.lnk";

/// Where the two shortcuts go: the Desktop folder and the user's Start menu programs folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locations {
    pub desktop: PathBuf,
    /// `%APPDATA%` (Roaming): the Start menu folder is `Microsoft\Windows\Start Menu\Programs` under it.
    pub app_data: PathBuf,
}

impl Locations {
    /// This user's folders: the Desktop as Windows knows it (a Desktop moved to OneDrive or another drive included),
    /// and `%APPDATA%`.
    pub fn of_this_user() -> Result<Self> {
        let app_data = std::env::var_os("APPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .context("The APPDATA folder is not set")?;
        Ok(Self { desktop: desktop_folder()?, app_data })
    }

    /// The two shortcut files: on the Desktop first, then in the Start menu.
    pub fn links(&self) -> [PathBuf; 2] {
        [
            self.desktop.join(LINK_NAME),
            self.app_data
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join(LINK_NAME),
        ]
    }
}

/// What a shortcut opens: the exe, started in its own folder, with the exe's own icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub target: PathBuf,
    pub working_dir: PathBuf,
    pub icon: PathBuf,
}

impl Link {
    pub fn to_exe(exe: &Path) -> Result<Self> {
        let working_dir = exe
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .context("The launcher's folder could not be found")?
            .to_owned();
        Ok(Self { target: exe.to_owned(), working_dir, icon: exe.to_owned() })
    }
}

/// Writes one shortcut file (the shell's own format through COM on Windows; tests give their own).
pub trait LinkWriter {
    fn write(&self, file: &Path, link: &Link) -> Result<()>;
}

/// Writes both shortcuts to `exe`, replacing any of the same name; returns their paths. The Start menu folder is made
/// if it is missing; the Desktop must exist.
pub fn create_with(writer: &dyn LinkWriter, locations: &Locations, exe: &Path) -> Result<Vec<PathBuf>> {
    let link = Link::to_exe(exe)?;
    let mut written = Vec::new();
    for file in locations.links() {
        let folder = file.parent().context("A shortcut has no folder")?;
        if file == locations.desktop.join(LINK_NAME) {
            anyhow::ensure!(folder.is_dir(), "The Desktop folder {} does not exist", folder.display());
        } else {
            std::fs::create_dir_all(folder).with_context(|| format!("Creating {}", folder.display()))?;
        }
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).with_context(|| format!("Replacing {}", file.display())),
        }
        writer.write(&file, &link).with_context(|| format!("Creating the shortcut {}", file.display()))?;
        written.push(file);
    }
    Ok(written)
}

/// Both shortcuts, on this user's Desktop and Start menu (or Linux desktop/applications), to the running exe (wherever it is now).
#[cfg(windows)]
pub fn create_for_this_launcher() -> Result<Vec<PathBuf>> {
    let exe = std::env::current_exe().context("Locating the launcher's exe")?;
    create_with(&ShellLinkWriter, &Locations::of_this_user()?, &exe)
}

#[cfg(target_os = "linux")]
pub fn create_for_this_launcher() -> Result<Vec<PathBuf>> {
    let exe = std::env::current_exe().context("Locating the launcher's exe")?;
    linux_desktop::create_for_exe(&exe)
}

/// After a package's install: an unpacked Mandy's own menu entry goes, as the package has one, and its icon on the desktop
/// opens the package's launcher, `exe`.
#[cfg(target_os = "linux")]
pub fn leave_to_the_package(exe: &Path) -> Result<()> {
    let (data_home, desktop) = linux_desktop::places()?;
    linux_desktop::leave_to_the_package(exe, &data_home, &desktop)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn create_for_this_launcher() -> Result<Vec<PathBuf>> {
    anyhow::bail!("Desktop shortcuts are not supported on this platform")
}

/// The shell's own shortcut writer: `IShellLinkW` saved through `IPersistFile`, on a thread of its own with COM set up
/// for it (single-threaded apartment), whatever thread asks.
pub struct ShellLinkWriter;

impl LinkWriter for ShellLinkWriter {
    fn write(&self, file: &Path, link: &Link) -> Result<()> {
        let file = file.to_owned();
        let link = link.clone();
        std::thread::spawn(move || com::write_link(&file, &link))
            .join()
            .map_err(|_| anyhow::anyhow!("The shortcut writer stopped"))?
    }
}

#[cfg(windows)]
fn desktop_folder() -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    };
    // SAFETY: the returned string is the shell's, read once and freed with CoTaskMemFree.
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).context("Finding the Desktop folder")?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.as_ptr() as *const _));
        Ok(path)
    }
}

#[cfg(not(windows))]
fn desktop_folder() -> Result<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Desktop")).context("HOME is not set")
}

#[cfg(windows)]
mod com {
    use std::{os::windows::ffi::OsStrExt, path::Path};

    use anyhow::{Context, Result};
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
                CoInitializeEx, CoUninitialize, IPersistFile,
            },
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::{Interface, PCWSTR},
    };

    use super::Link;

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    pub fn write_link(file: &Path, link: &Link) -> Result<()> {
        // SAFETY: COM is set up on this thread for this call only (balanced by CoUninitialize when it succeeded); the
        // wide strings outlive the calls that read them.
        unsafe {
            let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let result = (|| -> Result<()> {
                init.ok().context("Starting COM")?;
                let shell: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).context("Creating a shell link")?;
                let target = wide(&link.target);
                let dir = wide(&link.working_dir);
                let icon = wide(&link.icon);
                shell.SetPath(PCWSTR(target.as_ptr())).context("Setting the shortcut's target")?;
                shell.SetWorkingDirectory(PCWSTR(dir.as_ptr())).context("Setting the shortcut's folder")?;
                shell.SetIconLocation(PCWSTR(icon.as_ptr()), 0).context("Setting the shortcut's icon")?;
                let persist: IPersistFile = shell.cast().context("Saving a shell link")?;
                let file = wide(file);
                persist.Save(PCWSTR(file.as_ptr()), true).context("Writing the shortcut file")?;
                Ok(())
            })();
            if init.is_ok() {
                CoUninitialize();
            }
            result
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_desktop {
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
    };

    use anyhow::{Context, Result};

    const ICON_PNG: &[u8] = include_bytes!("../icons/icon.png");
    const ICON_NAME: &str = "app.mandy.launcher";

    /// A path as a value of a desktop entry: a bar begins an escape there.
    fn value(path: &Path) -> String {
        path.to_string_lossy().replace('\\', r"\\").replace('\n', r"\n").replace('\t', r"\t").replace('\r', r"\r")
    }

    /// A path as the program of an `Exec` line, as it is when nothing in it means something there. Between quotes, four
    /// characters are escaped, before those of any value; `%` begins a field code everywhere in it.
    fn program(path: &Path) -> String {
        if path.to_string_lossy().chars().all(|c| c.is_alphanumeric() || "/._-+,:@".contains(c)) {
            return value(path);
        }
        let mut quoted = "\"".to_owned();
        for c in path.to_string_lossy().chars() {
            match c {
                '"' | '`' | '$' | '\\' => quoted.extend(['\\', c]),
                '%' => quoted.push_str("%%"),
                c => quoted.push(c),
            }
        }
        quoted.push('"');
        // GNOME and KDE look for the program under its escaped name, with both signs: `env` has it as an argument.
        let through = if quoted.contains('%') { "env " } else { "" };
        format!("{through}{}", value(Path::new(&quoted)))
    }

    pub fn render_desktop_entry(exe: &Path, working_dir: &Path, icon_path: &Path) -> String {
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Mandy\n\
             Comment=Mandy Launcher\n\
             Exec={}\n\
             Path={}\n\
             Icon={}\n\
             Terminal=false\n\
             Categories=Game;\n\
             StartupNotify=true\n\
             StartupWMClass=Mandy\n",
            program(exe),
            value(working_dir),
            value(icon_path),
        )
    }

    fn xdg_desktop_dir(home: &Path) -> Option<PathBuf> {
        let config_home = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let user_dirs = fs::read_to_string(config_home.join("user-dirs.dirs")).ok()?;
        for line in user_dirs.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("XDG_DESKTOP_DIR=") {
                let raw = rest.trim().trim_matches('"');
                if let Some(sub) = raw.strip_prefix("$HOME/") {
                    return Some(home.join(sub));
                }
                if raw.starts_with('/') {
                    return Some(PathBuf::from(raw));
                }
            }
        }
        None
    }

    pub fn create_in(exe: &Path, data_home: &Path, desktop: Option<&Path>) -> Result<Vec<PathBuf>> {
        let working_dir = exe
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .context("The launcher's folder could not be found")?;
        let icon_dir = data_home.join("icons/hicolor/256x256/apps");
        fs::create_dir_all(&icon_dir).with_context(|| format!("Creating {}", icon_dir.display()))?;
        let icon_path = icon_dir.join(format!("{ICON_NAME}.png"));
        fs::write(&icon_path, ICON_PNG).with_context(|| format!("Writing {}", icon_path.display()))?;

        let contents = render_desktop_entry(exe, working_dir, &icon_path);
        let mut targets = Vec::new();
        // A package brings its own menu entry: one of the player's would hide it, and stay when the package goes.
        if !crate::selfinstall::is_packaged(exe) {
            let apps_dir = data_home.join("applications");
            fs::create_dir_all(&apps_dir).with_context(|| format!("Creating {}", apps_dir.display()))?;
            targets.push(apps_dir.join("Mandy.desktop"));
        }
        if let Some(desktop) = desktop.filter(|d| d.is_dir()) {
            targets.push(desktop.join("Mandy.desktop"));
        }
        for file in &targets {
            fs::write(file, &contents).with_context(|| format!("Writing {}", file.display()))?;
            fs::set_permissions(file, fs::Permissions::from_mode(0o755))
                .with_context(|| format!("Setting permissions on {}", file.display()))?;
        }
        Ok(targets)
    }

    /// Whether `file` is an entry the launcher wrote ([`render_desktop_entry`]), and not one the player made.
    fn is_ours(file: &Path) -> bool {
        fs::read_to_string(file).is_ok_and(|text| {
            ["Name=Mandy", "Comment=Mandy Launcher", "StartupWMClass=Mandy"]
                .iter()
                .all(|ours| text.lines().any(|line| line == *ours))
        })
    }

    pub fn leave_to_the_package(exe: &Path, data_home: &Path, desktop: &Path) -> Result<()> {
        let menu = data_home.join("applications/Mandy.desktop");
        if is_ours(&menu) {
            fs::remove_file(&menu).with_context(|| format!("Removing {}", menu.display()))?;
        }
        if is_ours(&desktop.join("Mandy.desktop")) {
            create_in(exe, data_home, Some(desktop))?;
        }
        Ok(())
    }

    /// Where this user's programs have their data, and the desktop.
    pub fn places() -> Result<(PathBuf, PathBuf)> {
        let home = std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")?;
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        let desktop = xdg_desktop_dir(&home).unwrap_or_else(|| home.join("Desktop"));
        Ok((data_home, desktop))
    }

    pub fn create_for_exe(exe: &Path) -> Result<Vec<PathBuf>> {
        let (data_home, desktop) = places()?;
        create_in(exe, &data_home, desktop.is_dir().then_some(desktop.as_path()))
    }
}

#[cfg(not(windows))]
mod com {
    use std::path::Path;

    use anyhow::{Result, bail};

    use super::Link;

    pub fn write_link(_file: &Path, _link: &Link) -> Result<()> {
        bail!("Shortcuts are made on Windows only")
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, fs};

    use super::*;

    /// Records what it was asked to write, and writes a small file so a replace can be seen.
    #[derive(Default)]
    struct Recorder {
        calls: RefCell<Vec<(PathBuf, Link)>>,
        fail: bool,
    }

    impl LinkWriter for Recorder {
        fn write(&self, file: &Path, link: &Link) -> Result<()> {
            anyhow::ensure!(!self.fail, "Access is denied");
            fs::write(file, b"new link").unwrap();
            self.calls.borrow_mut().push((file.to_owned(), link.clone()));
            Ok(())
        }
    }

    fn locations(root: &Path) -> Locations {
        Locations { desktop: root.join("Desktop"), app_data: root.join("AppData").join("Roaming") }
    }

    #[test]
    fn the_two_shortcuts_are_on_the_desktop_and_in_the_start_menu_programs() {
        let root = Path::new(r"C:\Users\Player");
        let [desktop, start] = locations(root).links();
        assert_eq!(desktop, root.join("Desktop").join("Mandy.lnk"));
        assert_eq!(
            start,
            root.join("AppData")
                .join("Roaming")
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Mandy.lnk")
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_shortcut_opens_the_exe_in_its_folder_with_its_icon() {
        let exe = Path::new(r"D:\Games\Leonida\bin\Mandy.exe");
        assert_eq!(
            Link::to_exe(exe).unwrap(),
            Link { target: exe.to_owned(), working_dir: PathBuf::from(r"D:\Games\Leonida\bin"), icon: exe.to_owned() }
        );
    }

    #[test]
    fn both_shortcuts_are_written_to_the_exe_and_one_already_there_is_replaced() {
        let root = tempfile::tempdir().unwrap();
        let places = locations(root.path());
        fs::create_dir_all(&places.desktop).unwrap();
        let [desktop, start] = places.links();
        fs::write(&desktop, b"old link").unwrap();
        let exe = root.path().join("bin").join("Mandy.exe");
        let writer = Recorder::default();
        let written = create_with(&writer, &places, &exe).unwrap();
        assert_eq!(written, vec![desktop.clone(), start.clone()]);
        assert_eq!(fs::read(&desktop).unwrap(), b"new link");
        assert!(start.is_file(), "the Start menu folder is made");
        let calls = writer.calls.borrow();
        assert_eq!(calls.len(), 2);
        assert!(calls.iter().all(|(_, link)| link.target == exe && link.working_dir == root.path().join("bin")));
    }

    /// The exe moved: the shortcuts made again point at where it is now.
    #[test]
    fn shortcuts_made_again_follow_a_moved_exe() {
        let root = tempfile::tempdir().unwrap();
        let places = locations(root.path());
        fs::create_dir_all(&places.desktop).unwrap();
        let writer = Recorder::default();
        create_with(&writer, &places, &root.path().join("old").join("Mandy.exe")).unwrap();
        let moved = root.path().join("new").join("Mandy.exe");
        create_with(&writer, &places, &moved).unwrap();
        let calls = writer.calls.borrow();
        assert!(calls[2..].iter().all(|(_, link)| link.target == moved));
    }

    #[test]
    fn a_writer_that_fails_says_which_shortcut() {
        let root = tempfile::tempdir().unwrap();
        let places = locations(root.path());
        fs::create_dir_all(&places.desktop).unwrap();
        let writer = Recorder { fail: true, ..Recorder::default() };
        let error = format!("{:#}", create_with(&writer, &places, &root.path().join("Mandy.exe")).unwrap_err());
        assert!(error.contains("Mandy.lnk") && error.contains("Access is denied"), "{error}");
    }

    #[test]
    fn a_missing_desktop_is_an_error_not_a_new_folder() {
        let root = tempfile::tempdir().unwrap();
        let places = locations(root.path());
        let error = create_with(&Recorder::default(), &places, &root.path().join("Mandy.exe")).unwrap_err();
        assert!(error.to_string().contains("Desktop"), "{error}");
        assert!(!places.desktop.exists());
    }

    /// The shell's writer, into a temporary folder only (never this PC's Desktop or Start menu): the file is a shell
    /// link (its header size 0x4C and the ShellLink class id) and holds the target's name.
    #[cfg(windows)]
    #[test]
    fn the_shell_writer_writes_a_shell_link_file() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("bin").join("Mandy.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"MZ").unwrap();
        let file = root.path().join("Mandy.lnk");
        ShellLinkWriter.write(&file, &Link::to_exe(&exe).unwrap()).unwrap();
        let bytes = fs::read(&file).unwrap();
        assert_eq!(&bytes[..4], &[0x4C, 0, 0, 0]);
        assert_eq!(&bytes[4..8], &[0x01, 0x14, 0x02, 0x00]);
        let utf16: Vec<u8> = "Mandy.exe".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(bytes.windows(utf16.len()).any(|w| w == utf16.as_slice()) || bytes.windows(9).any(|w| w == b"Mandy.exe"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_with_special_characters_is_escaped_in_a_desktop_entry() {
        let entry = |dir: &str| linux_desktop::render_desktop_entry(&Path::new(dir).join("Mandy"), Path::new(dir), Path::new("/i.png"));
        for (dir, exec, path) in [
            ("/opt/Mandy-2.2", "/opt/Mandy-2.2/Mandy", "/opt/Mandy-2.2"),
            ("/opt/My Games", r#""/opt/My Games/Mandy""#, "/opt/My Games"),
            ("/opt/Rock & Roll; #1", r#""/opt/Rock & Roll; #1/Mandy""#, "/opt/Rock & Roll; #1"),
            ("/opt/100%", r#"env "/opt/100%%/Mandy""#, "/opt/100%"),
            (r#"/opt/a"b`c$d\e"#, r#""/opt/a\\"b\\`c\\$d\\\\e/Mandy""#, r#"/opt/a"b`c$d\\e"#),
        ] {
            let entry = entry(dir);
            assert!(entry.contains(&format!("\nExec={exec}\nPath={path}\nIcon=/i.png\n")), "{dir}: {entry}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_desktop_entries_and_icon_are_written_and_executable() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let data_home = root.path().join("share");
        let desktop = root.path().join("Desktop");
        fs::create_dir_all(&desktop).unwrap();
        let exe = root.path().join("Mandy");
        fs::write(&exe, b"ELF").unwrap();

        let written = linux_desktop::create_in(&exe, &data_home, Some(&desktop)).unwrap();
        assert_eq!(written.len(), 2);
        assert!(data_home.join("icons/hicolor/256x256/apps/app.mandy.launcher.png").is_file());
        for file in written {
            let text = fs::read_to_string(&file).unwrap();
            assert!(text.contains("[Desktop Entry]"), "{text}");
            assert!(text.contains(&format!("\nExec={}\nPath={}\n", exe.display(), root.path().display())), "{text}");
            let mode = fs::metadata(&file).unwrap().permissions().mode();
            assert_ne!(mode & 0o111, 0, "{file:?} should be executable");
        }
    }

    /// Only what the launcher wrote itself: an entry the player made or changed the name of stays.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_unpacked_mandys_shortcuts_give_way_to_the_packages() {
        let root = tempfile::tempdir().unwrap();
        let (data_home, desktop) = (root.path().join("share"), root.path().join("Desktop"));
        fs::create_dir_all(&desktop).unwrap();
        let (menu, icon) = (data_home.join("applications/Mandy.desktop"), desktop.join("Mandy.desktop"));
        let package = Path::new("/usr/bin/Mandy");
        linux_desktop::leave_to_the_package(package, &data_home, &desktop).unwrap();
        assert!(!menu.exists() && !icon.exists(), "none is made where there was none");

        linux_desktop::create_in(&root.path().join("Mandy"), &data_home, Some(&desktop)).unwrap();
        linux_desktop::leave_to_the_package(package, &data_home, &desktop).unwrap();
        assert!(!menu.exists(), "the package has its own");
        assert!(fs::read_to_string(&icon).unwrap().contains("\nExec=/usr/bin/Mandy\n"));

        let own = "[Desktop Entry]\nType=Application\nName=My Mandy\nExec=/opt/mine\n";
        fs::write(&menu, own).unwrap();
        fs::write(&icon, own).unwrap();
        linux_desktop::leave_to_the_package(package, &data_home, &desktop).unwrap();
        assert!([menu, icon].iter().all(|file| fs::read_to_string(file).unwrap() == own));
    }
}
