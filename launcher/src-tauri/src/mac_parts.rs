//! What a Mac's Mandy runs on, put into its own folder by the launcher (`tools/macos/parts.sh`): Wine, which the app brings; Microsoft's compiler, which is
//! fetched as on Linux; and Apple's D3DMetal, which is fetched from where Mandy's team keeps it, with Apple's licence ([`fetch_metal`]). Where that fails the player
//! gets it from Apple: a browser keeps the image where the launcher sees it ([`image_in`]), or the player names it.
//!
//! An app without a Wine of its own (`make-app.sh` without `--wine-package`) was made for one Mac and names what lies there: nothing is put anywhere then.

use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::SystemTime,
};

use anyhow::{Context, Result, bail, ensure};
use tempfile::NamedTempFile;

use crate::{mac, runtimes};

/// In the app: CrossOver's Wine as `tools/macos/wine-package.sh` packs it.
const WINE: &str = "wine.tar.xz";
/// Microsoft's file, from where the Linux launcher has it (`proton_setup.rs`). mandy.sh takes no other.
const COMPILER: &str = "d3dcompiler_47.dll";
const COMPILER_URL: &str = "https://raw.githubusercontent.com/mozilla/fxc2/807d26f4e4e9e9d0d0d6c1e05493b28eafb20e91/dll/d3dcompiler_47.dll";
const COMPILER_SHA256: &str = "4432bbd1a390874f3f0a503d45cc48d346abc3a8c0213c289f4b615bf0ee84f3";

/// What `tools/macos/d3dmetal-package.sh` makes of Apple's image, byte for byte: nothing else is taken, and of that only what Apple signed (`parts.sh`).
const METAL_URL: &str = "https://git.getmandy.ch/api/packages/Mandy/generic/d3dmetal/4.0-beta4/d3dmetal-4.0b4.tar.xz";
const METAL_SHA256: &str = "7a4824e16375b5bceabdacd0b8e2859560fbb6994e7da5951f6ae194836a6beb";
const METAL_BYTES: u64 = 27_920_788;

/// The Wine that is Mandy's own to look after, once it is there; none where the app names another.
pub fn own_wine() -> Option<PathBuf> {
    mac::resource(WINE).map(|_| mac::home().join("wine/bin/wine"))
}

/// Whether Apple's D3DMetal still has to come from the player.
pub fn lacks_metal() -> bool {
    mac::wine() == own_wine() && own_wine().is_some() && !has_metal(&mac::home())
}

fn has_metal(home: &Path) -> bool {
    // (Beside the Wine as well as in it: a new Wine is given it, parts.sh.)
    ["wine/lib", "d3dmetal/lib"].iter().any(|lib| home.join(lib).join("external/D3DMetal.framework").is_dir())
}

/// Whether `name` is what Apple calls the image Mandy takes D3DMetal from, as a browser keeps it: also a second one of the name.
fn is_the_toolkit(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['_', '-'], " ");
    name.ends_with(".dmg") && ["game porting toolkit 4.0 beta 4", "evaluation environment for windows games 4.0 beta 4"].iter().any(|its| name.starts_with(its))
}

/// Apple's image in the folder a browser puts it, the last one if there are more; none while it is still coming.
fn image_in(folder: &Path) -> Option<PathBuf> {
    let all = fs::read_dir(folder).into_iter().flatten().flatten().filter(|entry| is_the_toolkit(&entry.file_name().to_string_lossy()));
    // (Firefox holds the name with an empty file while it writes beside it. Safari and Chrome give it the name at the end.)
    let whole = all.filter_map(|entry| Some((entry.metadata().ok().filter(|meta| meta.is_file() && meta.len() > 0)?, entry.path())));
    let coming = |path: &Path| path.with_added_extension("part").exists();
    let when = |meta: &fs::Metadata| meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    whole.filter(|(_, path)| !coming(path)).max_by_key(|(meta, _)| when(meta)).map(|(_, path)| path)
}

/// Apple's image among the player's downloads. macOS asks the player before the first look there.
pub fn image() -> Option<PathBuf> {
    image_in(&PathBuf::from(env::var_os("HOME")?).join("Downloads"))
}

/// `parts.sh what file`: it says why when it did not.
fn parts(home: &Path, what: &str, file: &Path) -> Result<()> {
    let script = mac::resource("parts.sh").context("parts.sh is not in the app: it was not made by tools/macos/make-app.sh")?;
    let out = Command::new("/bin/bash").arg(script).arg(what).arg(file).env("MANDY_HOME", home).stdin(Stdio::null()).output().context("Starting parts.sh")?;
    let said = String::from_utf8_lossy(&out.stderr);
    ensure!(out.status.success(), "{}", said.lines().last().map_or("parts.sh failed", |line| line.trim_start_matches("Mandy: ")));
    Ok(())
}

/// Fetches D3DMetal and puts it in place.
pub fn fetch_metal() -> Result<()> {
    let home = mac::home();
    fs::create_dir_all(&home).with_context(|| format!("Creating {}", home.display()))?;
    // (parts.sh goes by the end of the name.)
    let file = tempfile::Builder::new().prefix(".d3dmetal-").suffix(".tar.xz").tempfile_in(&home)?;
    let file = runtimes::fetch_up_to(&runtimes::client()?, METAL_URL, "D3DMetal", file, METAL_BYTES, &mut |_, _| ()).map_err(runtimes::told_offline)?;
    take_package(&home, file.path())
}

fn take_package(home: &Path, file: &Path) -> Result<()> {
    runtimes::verify(&runtimes::hash(fs::File::open(file)?)?, METAL_SHA256, "D3DMetal")?;
    parts(home, "d3dmetal", file)
}

/// Takes D3DMetal out of Apple's image.
pub fn take_metal(image: &Path) -> Result<()> {
    parts(&mac::home(), "d3dmetal", image)
}

fn is_the_compiler(file: &Path) -> bool {
    fs::File::open(file).ok().and_then(|file| runtimes::hash(file).ok()).is_some_and(|sum| sum == COMPILER_SHA256)
}

/// Wine and the game are Intel programs. macOS runs them with Rosetta, which a new Mac does not have before something wants it; and a program that is started as Wine
/// is, not by a double click, gets no window that offers it, but "Bad CPU type in executable" in a log.
pub fn ensure_rosetta() -> Result<()> {
    let runs_intels = || {
        let quiet = || Stdio::null();
        let mut intels = Command::new("/usr/bin/arch");
        intels.args(["-x86_64", "/usr/bin/true"]).stdin(quiet()).stdout(quiet()).stderr(quiet());
        intels.status().is_ok_and(|status| status.success())
    };
    rosetta(runs_intels, |line| {
        let mut copies = Command::new("/usr/bin/pbcopy").stdin(Stdio::piped()).spawn()?;
        copies.stdin.take().context("pbcopy takes nothing")?.write_all(line.as_bytes())?;
        ensure!(copies.wait()?.success(), "pbcopy failed");
        Ok(())
    })
}

/// `copies` puts a line where the player can paste it from: no text of the launcher's can be marked.
fn rosetta(runs_intels: impl Fn() -> bool, copies: impl Fn(&str) -> Result<()>) -> Result<()> {
    const GETS_IT: &str = "softwareupdate --install-rosetta";
    if runs_intels() {
        return Ok(());
    }
    let paste = if copies(GETS_IT).is_ok() { "paste (the line is on your clipboard already)" } else { "type this line" };
    bail!(
        "Rosetta is missing on this Mac, and the game needs it. It is Apple's, and free. Open the Terminal app, {paste} and press Return: \
         {GETS_IT} - then press PLAY again."
    )
}

/// Wine and the compiler, before anything runs with them: a look at each when they are there. `say` hears what takes time.
pub fn ensure_ready(say: &mut dyn FnMut(String)) -> Result<()> {
    let Some(packed) = mac::resource(WINE).filter(|_| mac::wine() == own_wine()) else { return Ok(()) };
    let home = mac::home();
    if !home.join("wine/bin/wine").is_file() {
        say("Unpacking Wine".into());
    }
    parts(&home, "wine", &packed)?;
    let compiler = home.join(COMPILER);
    if !is_the_compiler(&compiler) {
        say(format!("Downloading {COMPILER}"));
        let file = runtimes::fetch_up_to(&runtimes::client()?, COMPILER_URL, COMPILER, NamedTempFile::new_in(&home)?, 16 << 20, &mut |_, _| ())
            .map_err(runtimes::told_offline)?;
        runtimes::verify(&runtimes::hash(file.reopen()?)?, COMPILER_SHA256, COMPILER)?;
        file.persist(&compiler).with_context(|| format!("Installing {COMPILER}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_without_rosetta_is_told_how_to_get_it() {
        let copied = std::cell::RefCell::new(Vec::new());
        let copies = |line: &str| {
            copied.borrow_mut().push(line.to_owned());
            Ok(())
        };
        assert!(rosetta(|| true, copies).is_ok() && copied.borrow().is_empty(), "nobody's clipboard is touched for nothing");
        let said = rosetta(|| false, copies).unwrap_err().to_string();
        assert!(said.starts_with("Rosetta is missing on this Mac") && said.contains("on your clipboard already"), "{said}");
        assert!(said.contains(": softwareupdate --install-rosetta - then press PLAY again"), "{said}");
        assert_eq!(*copied.borrow(), ["softwareupdate --install-rosetta"]);
        let said = rosetta(|| false, |_| bail!("no clipboard")).unwrap_err().to_string();
        assert!(said.contains("type this line and press Return: softwareupdate --install-rosetta"), "{said}");
        // (Whoever runs these tests has it: Wine's own run with it.)
        assert!(ensure_rosetta().is_ok());
    }

    #[test]
    fn apples_image_is_known_by_the_name_a_browser_gives_it() {
        for name in ["Game_Porting_Toolkit_4.0_beta_4.dmg", "Game_Porting_Toolkit_4.0_beta_4 (1).dmg", "Game_Porting_Toolkit_4.0_beta_4-2.dmg", "Evaluation environment for Windows games 4.0 beta 4.dmg"] {
            assert!(is_the_toolkit(name), "{name}");
        }
        for name in ["Game_Porting_Toolkit_3.0.dmg", "Game_Porting_Toolkit_4.0_beta_4.dmg.crdownload", "Game_Porting_Toolkit_4.0_beta_4.dmg.download", "Something 4.0 beta 4.dmg"] {
            assert!(!is_the_toolkit(name), "{name}");
        }
    }

    #[test]
    fn an_image_is_taken_once_it_is_whole() {
        let dir = tempfile::tempdir().unwrap();
        let of = |name: &str| dir.path().join(name);
        let name = "Game_Porting_Toolkit_4.0_beta_4.dmg";
        assert_eq!(image_in(dir.path()), None);
        // Firefox: the name is there from the start.
        fs::write(of(name), "").unwrap();
        fs::write(of("Game_Porting_Toolkit_4.0_beta_4.dmg.part"), "some of it").unwrap();
        assert_eq!(image_in(dir.path()), None);
        fs::write(of(name), "all of it").unwrap();
        assert_eq!(image_in(dir.path()), None, "it is written beside still");
        fs::remove_file(of("Game_Porting_Toolkit_4.0_beta_4.dmg.part")).unwrap();
        assert_eq!(image_in(dir.path()), Some(of(name)));
        assert_eq!(image_in(&of("no such folder")), None);
    }

    #[test]
    fn metal_counts_as_there_beside_wine_as_well_as_in_it() {
        let home = tempfile::tempdir().unwrap();
        assert!(!has_metal(home.path()));
        fs::create_dir_all(home.path().join("d3dmetal/lib/external/D3DMetal.framework")).unwrap();
        assert!(has_metal(home.path()), "the next Wine is given it");
    }

    /// (With MANDY_TEST_D3DMETAL=<d3dmetal-package.sh's package> the real one is put in place as well.)
    #[test]
    fn no_other_package_than_the_pinned_one_is_unpacked() {
        let home = tempfile::tempdir().unwrap();
        let other = home.path().join("other.tar.xz");
        fs::write(&other, "another").unwrap();
        assert!(take_package(home.path(), &other).unwrap_err().to_string().starts_with("SHA-256 mismatch for D3DMetal"));
        assert!(!has_metal(home.path()));
        assert!(METAL_URL.starts_with("https://") && METAL_URL.ends_with("d3dmetal-4.0b4.tar.xz"));
        if let Some(real) = env::var_os("MANDY_TEST_D3DMETAL") {
            assert_eq!(fs::metadata(&real).unwrap().len(), METAL_BYTES);
            take_package(home.path(), Path::new(&real)).unwrap();
            assert!(has_metal(home.path()) && home.path().join("d3dmetal/License.rtf").is_file());
        }
    }

    #[test]
    fn what_parts_sh_says_is_why() {
        let home = tempfile::tempdir().unwrap();
        let none = parts(home.path(), "d3dmetal", Path::new("/no/such.dmg")).unwrap_err();
        assert_eq!(none.to_string(), "/no/such.dmg is not there");
        let bad = home.path().join("bad.tar.xz");
        fs::write(&bad, "no archive").unwrap();
        assert!(parts(home.path(), "wine", &bad).unwrap_err().to_string().starts_with("Wine cannot be unpacked from "));
    }

    #[test]
    fn the_compiler_is_the_one_mandy_sh_and_linux_take() {
        for text in [include_str!("../../../tools/macos/mandy.sh"), include_str!("proton_setup.rs")] {
            assert!(text.contains(COMPILER_SHA256));
        }
        assert!(include_str!("proton_setup.rs").contains(COMPILER_URL));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(COMPILER);
        assert!(!is_the_compiler(&file));
        fs::write(&file, "another").unwrap();
        assert!(!is_the_compiler(&file));
    }
}
