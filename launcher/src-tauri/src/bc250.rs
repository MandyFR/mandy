//! Linux: the Vulkan driver an ASRock BC-250 needs for the game, which Mandy offers to install.
//!
//! The game draws with mesh shaders. Mesa's own driver for AMD's cards (RADV) has none for this board's chip; DirectMesh is
//! that driver with them (by lonewolf0622, under the MIT licence). On this board alone the launcher asks once whether to install
//! it, and says what it risks; PC Setup has a row for it, which takes it away again too. Never by itself, nor with "Fix all":
//! nobody of the project has the board, and it can freeze.
//!
//! It goes to the launcher's own folder and is named to the game alone (`VK_DRIVER_FILES`): the PC keeps its driver. The file is
//! built by tools/bc250-driver/build.sh and lies beside the zip of every release. Its SHA-256 stands here: another file is
//! refused, wherever it comes from.

use std::{
    cell::RefCell,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

use crate::{
    config::Config,
    linux::{self, LinuxGpu},
    proton_setup::{self, Step},
    runtimes, updater,
};

/// The release's file, and the folder in it.
const FILE: &str = updater::BC250_NAME;
const FOLDER: &str = "bc250-directmesh-1.4";
const SHA256: &str = "6e99e07522d650a63d2fb65d1142b0fe935480d948f95e405ef9aee5ecc0f9b7";
const SIZE: u64 = 5_501_838;
/// What names the driver to Vulkan, and the driver, which it says lies beside it.
const PARTS: [&str; 2] = ["radeon_icd.x86_64.json", "libvulkan_radeon.so"];

const DOWNLOADING: &str = "Downloading the driver";

/// Which driver the game gets on this board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Driver {
    /// The one the player names in the environment.
    Chosen,
    /// The same, but it has no mesh shaders: while it is named, no other driver is looked at.
    Unfit,
    /// The PC's own: it has mesh shaders already.
    Theirs,
    /// The one Mandy installed: the file that names it.
    Ours(PathBuf),
    /// The PC's own, which has none.
    Missing,
    /// The PC's own, and nothing said what it has. Mesa's has none.
    Unknown,
}

/// None on any other card. `chosen`: the player names a driver; `ours`: what [`installed`] says.
fn driver_of(card: &LinuxGpu, chosen: bool, ours: Option<PathBuf>) -> Option<Driver> {
    linux::is_bc_250(card).then(|| match ours {
        _ if chosen && card.has_mesh == Some(false) => Driver::Unfit,
        _ if chosen => Driver::Chosen,
        _ if card.has_mesh == Some(true) => Driver::Theirs,
        Some(file) => Driver::Ours(file),
        None if card.has_mesh.is_none() => Driver::Unknown,
        None => Driver::Missing,
    })
}

/// Which driver the game gets, for the card it runs on. None on any other card than a BC-250.
pub fn driver(card: &LinuxGpu, chosen: impl Fn(&str) -> bool) -> Option<Driver> {
    driver_of(
        card,
        chosen("VK_DRIVER_FILES") || chosen("VK_ICD_FILENAMES"),
        installed(),
    )
}

/// What the game is told of `driver`, beside what the player has `chosen`.
pub fn variables(driver: Driver, chosen: impl Fn(&str) -> bool) -> Vec<(&'static str, OsString)> {
    let Driver::Ours(file) = driver else {
        return Vec::new();
    };
    // Mesa leaves this chip's compute queue out, as broken; DirectMesh opens it, for a kernel with fixes that nothing here can see.
    let mut variables = vec![
        ("VK_DRIVER_FILES", file.into_os_string()),
        ("RADV_QUEUE_DISABLE", "compute".into()),
    ];
    variables.retain(|(name, _)| !chosen(name));
    variables
}

/// Where Mandy's lies once it is installed.
pub fn folder() -> Option<PathBuf> {
    Some(proton_setup::compat_dir()?.join(FOLDER))
}

/// The file that names the driver Mandy installed, when it is whole.
pub fn installed() -> Option<PathBuf> {
    installed_in(&proton_setup::compat_dir()?)
}

fn installed_in(dir: &Path) -> Option<PathBuf> {
    let folder = dir.join(FOLDER);
    PARTS
        .iter()
        .all(|part| folder.join(part).is_file())
        .then(|| folder.join(PARTS[0]))
}

/// Installs it: from the file beside leonida.exe when somebody put one there, else from where Mandy's releases are.
pub fn install(
    config: &Config,
    base: &Path,
    say: &mut dyn FnMut(Step),
    canceled: &dyn Fn() -> bool,
) -> Result<String> {
    ensure!(
        cfg!(target_arch = "x86_64"),
        "This driver is for x86-64 PCs only."
    );
    let _one = proton_setup::one_at_a_time(say, canceled)?;
    let dir = proton_setup::compat_dir().context("No home folder to install the driver in")?;
    fs::create_dir_all(&dir).with_context(|| format!("Creating {}", dir.display()))?;
    proton_setup::clean_up(&dir);
    let logs = base.join("logs");
    fs::create_dir_all(&logs)?;
    let log = logs.join("proton-setup.log");
    say(Step {
        message: DOWNLOADING.to_owned(),
        bytes: 0,
        total: Some(SIZE),
    });
    let beside = given(&config.paths.leonida_exe);
    put_either(
        beside,
        || download(base, &dir, say, canceled),
        SHA256,
        &dir,
        &log,
        canceled,
    )?;
    Ok("The driver for this board is installed, for the game alone.".to_owned())
}

/// Takes it away: the game goes back to the PC's own driver.
pub fn remove() -> Result<String> {
    let _one = proton_setup::one_at_a_time(&mut |_| {}, &|| false)?;
    remove_from(&proton_setup::compat_dir().context("No home folder")?)?;
    Ok("The driver is removed: the game uses this PC's own again.".to_owned())
}

fn remove_from(dir: &Path) -> Result<()> {
    let folder = dir.join(FOLDER);
    if folder.exists() {
        fs::remove_dir_all(&folder).with_context(|| format!("Removing {}", folder.display()))?;
    }
    Ok(())
}

/// The file beside leonida.exe, for who has it before a release does.
fn given(leonida: &Path) -> Option<PathBuf> {
    leonida
        .parent()
        .map(|folder| folder.join(FILE))
        .filter(|file| file.is_file())
}

/// [`put`] with the file `beside` the game, else with what `fetch` brings: a wrong or half-written one does not stand in the way.
fn put_either(
    beside: Option<PathBuf>,
    fetch: impl FnOnce() -> Result<tempfile::NamedTempFile>,
    sha256: &str,
    dir: &Path,
    log: &Path,
    canceled: &dyn Fn() -> bool,
) -> Result<()> {
    if beside.is_some_and(|file| put(&file, sha256, dir, log, canceled).is_ok()) {
        return Ok(());
    }
    put(fetch()?.path(), sha256, dir, log, canceled)
}

/// Unpacks `archive` into `dir` when it is the file with this `sha256`.
fn put(
    archive: &Path,
    sha256: &str,
    dir: &Path,
    log: &Path,
    canceled: &dyn Fn() -> bool,
) -> Result<()> {
    let file = fs::File::open(archive).with_context(|| format!("Opening {}", archive.display()))?;
    runtimes::verify(&runtimes::hash_up_to(file, SIZE)?, sha256, FILE)?;
    proton_setup::unpack(archive, dir, FOLDER, log, canceled)?;
    installed_in(dir).context("The archive holds no driver")?;
    Ok(())
}

fn download(
    base: &Path,
    dir: &Path,
    say: &mut dyn FnMut(Step),
    canceled: &dyn Fn() -> bool,
) -> Result<tempfile::NamedTempFile> {
    let (base, dir) = (base.to_owned(), dir.to_owned());
    proton_setup::stoppable(
        move |_, on_progress| {
            let on_progress = RefCell::new(on_progress);
            updater::fetch_beside(&base, FILE, SHA256, SIZE, &dir, &|_, _, bytes, total| {
                (on_progress.borrow_mut())(bytes, total)
            })
        },
        &mut |bytes, total| {
            say(Step {
                message: DOWNLOADING.to_owned(),
                bytes,
                total: total.or(Some(SIZE)),
            });
        },
        canceled,
    )
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn card(vendor: u32, device: u32, has_mesh: Option<bool>) -> LinuxGpu {
        LinuxGpu {
            vendor,
            device,
            has_mesh,
            ..LinuxGpu::default()
        }
    }

    /// Nobody else is offered a driver, nor given one that lies there.
    #[test]
    fn the_driver_is_for_a_bc_250_alone() {
        let ours = PathBuf::from("/x/radeon_icd.x86_64.json");
        for (vendor, device) in [
            (0x1002, 0x731f),
            (0x1002, 0x73bf),
            (0x1002, 0x163f),
            (0x10de, 0x13fe),
            (0x8086, 0x143f),
        ] {
            for has_mesh in [None, Some(false), Some(true)] {
                assert_eq!(
                    driver_of(&card(vendor, device, has_mesh), false, Some(ours.clone())),
                    None,
                    "{vendor:#x}:{device:#x}"
                );
            }
        }
        for device in [0x13fe, 0x143f] {
            let of = |has_mesh, chosen, ours: Option<&PathBuf>| {
                driver_of(&card(0x1002, device, has_mesh), chosen, ours.cloned()).unwrap()
            };
            assert_eq!(of(Some(false), false, None), Driver::Missing);
            assert_eq!(
                of(None, false, None),
                Driver::Unknown,
                "without vulkaninfo nobody can say"
            );
            assert_eq!(of(None, false, Some(&ours)), Driver::Ours(ours.clone()));
            assert_eq!(
                of(Some(false), false, Some(&ours)),
                Driver::Ours(ours.clone())
            );
            // A system whose own driver has them, and a player's own word, go before ours.
            assert_eq!(of(Some(true), false, Some(&ours)), Driver::Theirs);
            assert_eq!(of(Some(true), true, Some(&ours)), Driver::Chosen);
            assert_eq!(of(None, true, None), Driver::Chosen);
            // While theirs is named, ours would not be looked at: they are told, and not offered it.
            assert_eq!(of(Some(false), true, None), Driver::Unfit);
            assert_eq!(of(Some(false), true, Some(&ours)), Driver::Unfit);
        }
    }

    /// Mesa leaves this chip's compute queue out; DirectMesh opens it, for a kernel with fixes nobody here can see.
    #[test]
    fn our_driver_alone_is_named_and_its_compute_queue_stays_shut() {
        let ours = || Driver::Ours("/x/radeon_icd.x86_64.json".into());
        let file = (
            "VK_DRIVER_FILES",
            OsString::from("/x/radeon_icd.x86_64.json"),
        );
        let shut = ("RADV_QUEUE_DISABLE", OsString::from("compute"));
        assert_eq!(variables(ours(), |_| false), [file.clone(), shut]);
        assert_eq!(
            variables(ours(), |name| name == "RADV_QUEUE_DISABLE"),
            [file]
        );
        for other in [
            Driver::Chosen,
            Driver::Unfit,
            Driver::Theirs,
            Driver::Missing,
            Driver::Unknown,
        ] {
            assert_eq!(variables(other.clone(), |_| false), [], "{other:?}");
        }
    }

    /// An archive with `files` in the driver's folder, and its SHA-256.
    fn archive(dir: &Path, files: &[&str]) -> (PathBuf, String) {
        let source = dir.join("source");
        fs::create_dir_all(source.join(FOLDER)).unwrap();
        for file in files {
            fs::write(source.join(FOLDER).join(file), file).unwrap();
        }
        let at = dir.join(FILE);
        assert!(
            Command::new("tar")
                .arg("-czf")
                .arg(&at)
                .arg("-C")
                .arg(&source)
                .arg(FOLDER)
                .status()
                .unwrap()
                .success()
        );
        let sum = runtimes::hash_up_to(fs::File::open(&at).unwrap(), SIZE).unwrap();
        (at, sum)
    }

    #[test]
    fn only_the_file_with_its_sum_is_unpacked() {
        let temp = tempfile::tempdir().unwrap();
        let (at, sum) = archive(temp.path(), &PARTS);
        let (dir, log) = (temp.path().join("compat"), temp.path().join("log"));
        fs::create_dir_all(&dir).unwrap();
        let error = put(&at, SHA256, &dir, &log, &|| false).unwrap_err();
        assert!(format!("{error:#}").contains(FILE), "{error:#}");
        assert_eq!(
            (installed_in(&dir), fs::read_dir(&dir).unwrap().count()),
            (None, 0),
            "another file leaves nothing"
        );
        put(&at, &sum, &dir, &log, &|| false).unwrap();
        assert_eq!(installed_in(&dir), Some(dir.join(FOLDER).join(PARTS[0])));
        fs::remove_file(dir.join(FOLDER).join(PARTS[1])).unwrap();
        assert_eq!(
            installed_in(&dir),
            None,
            "a driver that lost its file is not named to the game"
        );
        // Taken away, whole or not, with nothing else of the launcher's; and again, when it is gone already.
        fs::create_dir(dir.join("umu")).unwrap();
        remove_from(&dir).unwrap();
        remove_from(&dir).unwrap();
        assert!(!dir.join(FOLDER).exists() && dir.join("umu").is_dir());
    }

    /// Half a download, or another build under its name, beside the game: the right one is fetched.
    #[test]
    fn a_wrong_file_beside_the_game_does_not_stop_the_install() {
        let temp = tempfile::tempdir().unwrap();
        let (at, sum) = archive(temp.path(), &PARTS);
        let wrong = temp.path().join("wrong");
        fs::write(&wrong, "half").unwrap();
        let log = temp.path().join("log");
        let install = |name: &str, beside: Option<&PathBuf>, fetched: Result<&PathBuf>| {
            let dir = temp.path().join(name);
            fs::create_dir_all(&dir).unwrap();
            let fetch = || {
                let mut file = tempfile::NamedTempFile::new()?;
                std::io::copy(&mut fs::File::open(fetched?)?, &mut file)?;
                Ok(file)
            };
            put_either(beside.cloned(), fetch, &sum, &dir, &log, &|| false)?;
            installed_in(&dir).context("nothing is installed")
        };
        let offline = || Err(anyhow::anyhow!("no network"));
        assert!(install("fetched", Some(&wrong), Ok(&at)).is_ok());
        assert!(
            install("beside", Some(&at), offline()).is_ok(),
            "nothing is asked of anybody"
        );
        let error = install("neither", Some(&wrong), offline()).unwrap_err();
        assert_eq!(error.to_string(), "no network");
        assert!(
            install("bad", None, Ok(&wrong)).is_err(),
            "what is fetched is checked too"
        );
    }

    #[test]
    fn a_file_beside_the_game_goes_before_a_download() {
        let temp = tempfile::tempdir().unwrap();
        let leonida = temp.path().join("leonida.exe");
        assert_eq!(given(&leonida), None);
        fs::write(temp.path().join(FILE), "x").unwrap();
        assert_eq!(given(&leonida), Some(temp.path().join(FILE)));
        assert_eq!(given(Path::new("")), None);
    }

    /// The file that is really released: `MANDY_TEST_BC250` is what tools/bc250-driver/build.sh wrote.
    #[test]
    #[ignore = "wants the built driver; set MANDY_TEST_BC250"]
    fn the_built_driver_is_the_one_that_is_pinned() {
        let temp = tempfile::tempdir().unwrap();
        put(
            &PathBuf::from(std::env::var_os("MANDY_TEST_BC250").unwrap()),
            SHA256,
            temp.path(),
            &temp.path().join("log"),
            &|| false,
        )
        .unwrap();
        let named: serde_json::Value =
            serde_json::from_slice(&fs::read(installed_in(temp.path()).unwrap()).unwrap()).unwrap();
        assert_eq!(named["ICD"]["library_path"], format!("./{}", PARTS[1]));
    }
}
