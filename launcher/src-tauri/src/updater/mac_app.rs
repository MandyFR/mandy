//! A Mac: the launcher's own update, which is the whole app.
//!
//! Which version there is, the address book and the places of releases say as everywhere. They agree on one thing, the SHA-256 of mandy-win64.zip, so that zip
//! says what the Mac's installer ([`MAC_NAME`]) must be ([`SUM_ENTRY`]), as it does for the Linux launcher, and nothing else is taken out of it. The installer
//! lies beside the zip at each place. It is opened here and not run: nobody is asked anything, and only the app in it is wanted.
//!
//! The new app is put beside the one there is, has to be signed as it was made, of that version, and start once ([`STARTS`]) before it takes its place.
//! Whatever fails, the old one is there as it was. Saves, settings, shaders and Apple's part are in the player's folders, not in the app.

use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

use super::{CHECKSUMS_NAME, Checked, Fetch, Host, Log, MAC_NAME, MAX_CHECKSUMS, Offer, Source, is_not_found, parse_checksum};

/// In mandy-win64.zip, a line of [`CHECKSUMS_NAME`]'s kind for [`MAC_NAME`] (scripts/make-release.ps1, -MacFile).
pub(super) const SUM_ENTRY: &str = "macos/SHA256SUMS.txt";
/// The app in it, and where it lies once the installer is opened (tools/macos/make-pkg.sh).
const APP: &str = "Mandy.app";
const INSIDE: &str = "Mandy.pkg/Payload";
/// What a launcher is asked with to say that it starts: it ends at once, and well.
pub(crate) const STARTS: &str = "--starts";
/// The folders beside the app, for as long as it is changed.
const NEW: &str = ".mandy-new-";
const OLD: &str = ".mandy-old-";

/// What the release in `zip`, whose SHA-256 was checked, says of the Mac's installer. None: nothing.
pub(super) fn sum_in(zip: File) -> Result<Option<String>> {
    super::sum_in(zip, SUM_ENTRY, MAC_NAME)
}

/// Whether the release in `offer` has something for a Mac, as far as its page says: only whether it is offered hangs on this, what is taken goes by the zip
/// ([`sum_in`]). Where no page answers it is offered.
fn has_one(fetch: &dyn Fetch, offer: &Offer, log: Log<'_>) -> bool {
    let mut silent = true;
    for host in Host::BOTH.into_iter().filter(|host| offer.sources.contains(&Source::Host(*host))) {
        match fetch.text(&host.file(&offer.version, CHECKSUMS_NAME), MAX_CHECKSUMS) {
            Ok(sums) if parse_checksum(&sums, MAC_NAME).is_some() => return true,
            Ok(_) => silent = false,
            Err(error) => {
                silent &= !is_not_found(&error);
                log(&format!("v{}: {} does not say whether it has {MAC_NAME} ({error:#})", offer.version, host.name()));
            }
        }
    }
    if !silent {
        log(&format!("v{}: no {MAC_NAME} in it: nothing for a Mac", offer.version));
    }
    silent
}

/// What was found, for a Mac: a release without anything for one is no update.
pub(super) fn for_a_mac(fetch: &dyn Fetch, checked: Checked, log: Log<'_>) -> Checked {
    let Checked { mut info, offer } = checked;
    let offer = offer.filter(|offer| has_one(fetch, offer, log));
    if offer.is_none() {
        info.latest_version = info.current_version.clone();
        info.update_available = false;
    }
    // (That is the zip's.)
    info.asset_size = None;
    Checked { info, offer }
}

/// The app `exe` is the program of.
pub(crate) fn app_of(exe: &Path) -> Option<PathBuf> {
    let app = exe.ancestors().nth(3)?;
    (exe.parent()?.ends_with("Contents/MacOS") && app.extension()? == "app").then(|| app.to_owned())
}

/// Whether `app` can be changed where it is. (macOS runs one that was just downloaded from a place of its own, which is gone afterwards; and a disk image takes
/// nothing.) The codes are worded by the window.
pub(super) fn ensure_place(app: &Path) -> Result<()> {
    let folder = app.parent().context("The app's folder")?;
    let elsewhere = || format!("[mac-place] {} is no place to update Mandy in: drag it into Applications and open it there", folder.display());
    ensure!(!app.components().any(|part| part.as_os_str() == "AppTranslocation"), elsewhere());
    match tempfile::Builder::new().prefix(NEW).tempdir_in(folder) {
        Ok(_) => Ok(()),
        Err(error) if matches!(error.kind(), std::io::ErrorKind::ReadOnlyFilesystem | std::io::ErrorKind::PermissionDenied) => bail!(elsewhere()),
        Err(error) => Err(super::replace::said(&error, folder)),
    }
}

fn quiet(program: &str) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

/// A word of an app's Info.plist.
fn says(app: &Path, key: &str) -> Option<String> {
    let mut plutil = Command::new("/usr/bin/plutil");
    let out = plutil.args(["-extract", key, "raw", "-o", "-"]).arg(app.join("Contents/Info.plist")).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Whether the program of `app` starts here, within `patience`.
fn starts(app: &Path, patience: Duration) -> Result<()> {
    let program = says(app, "CFBundleExecutable").context("the new app names no program")?;
    let mut asked = quiet(app.join("Contents/MacOS").join(program).to_str().context("the app's name")?).arg(STARTS).spawn().context("Starting the new launcher")?;
    let began = Instant::now();
    loop {
        if let Some(ended) = asked.try_wait()? {
            ensure!(ended.success(), "the new launcher does not start on this Mac ({ended})");
            return Ok(());
        }
        if began.elapsed() >= patience {
            let _ = asked.kill();
            let _ = asked.wait();
            bail!("the new launcher does not answer");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Puts the app of `version` that is in `installer`, whose sum was checked, in the place of `app`: all of it or nothing.
pub(super) fn put(installer: &Path, app: &Path, version: &str) -> Result<()> {
    let folder = app.parent().context("The app's folder")?;
    let beside = tempfile::Builder::new().prefix(NEW).tempdir_in(folder).map_err(|error| super::replace::said(&error, folder))?;
    let new = beside.path().join(APP);
    // (Opened beside the app it becomes: what is in it is moved, not copied, and keeps what a signature looks at.)
    let opened = beside.path().join("opened");
    let expanded = quiet("/usr/sbin/pkgutil").arg("--expand-full").arg(installer).arg(&opened).status().context("Starting pkgutil")?;
    ensure!(expanded.success(), "{MAC_NAME} could not be opened in {}", folder.display());
    let there = opened.join(INSIDE).join(APP);
    ensure!(there.is_dir(), "there is no {APP} in {MAC_NAME}");
    fs::rename(&there, &new).with_context(|| format!("The new app could not be put in {}", folder.display()))?;
    let its = says(&new, "CFBundleShortVersionString");
    ensure!(its.as_deref() == Some(version), "the app in {MAC_NAME} is {}, not {version}", its.as_deref().unwrap_or("of no version"));
    ensure!(says(&new, "CFBundleIdentifier") == says(app, "CFBundleIdentifier"), "the app in {MAC_NAME} is another one");
    let signed = quiet("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&new).status().context("Starting codesign")?;
    ensure!(signed.success(), "the new app is not as it was signed");
    starts(&new, Duration::from_secs(60))?;

    let kept = tempfile::Builder::new().prefix(OLD).tempdir_in(folder).map_err(|error| super::replace::said(&error, folder))?;
    let old = kept.path().join(APP);
    // (macOS may keep a program from changing an app, even itself: "App Management".)
    let refused = |error: std::io::Error| anyhow::anyhow!("[mac-kept] macOS did not let Mandy take the place of {}: {error}", app.display());
    fs::rename(app, &old).map_err(refused)?;
    if let Err(error) = fs::rename(&new, app) {
        fs::rename(&old, app).with_context(|| format!("The old app is in {}", kept.path().display()))?;
        return Err(refused(error));
    }
    // This launcher still runs from it: the next one takes it away.
    let _ = kept.keep();
    Ok(())
}

/// At the launcher's start: what an update left beside `app`.
pub(crate) fn clean_up(app: &Path) {
    for entry in app.parent().and_then(|folder| fs::read_dir(folder).ok()).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if [NEW, OLD].iter().any(|ours| name.to_string_lossy().starts_with(ours)) && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, Write};

    use crate::updater::{ASSET_NAME, beside, tests::Table};

    fn offer(hosts: &[Host]) -> Offer {
        Offer { file: ASSET_NAME, version: "9.0.0".into(), sha256: "ab".repeat(32), sources: hosts.iter().map(|host| Source::Host(*host)).collect(), size: Some(5), both: false }
    }

    fn sums(names: &[&str]) -> Vec<u8> {
        names.iter().map(|name| format!("{}  {name}\n", "cd".repeat(32))).collect::<String>().into_bytes()
    }

    #[test]
    fn a_release_is_offered_to_a_mac_where_its_page_names_the_installer_or_no_page_answers() {
        let at = |host: Host| host.file("9.0.0", CHECKSUMS_NAME);
        let has = |hosts: &Table| has_one(hosts, &offer(&Host::BOTH), &|_| {});
        let (with, without) = (sums(&[ASSET_NAME, MAC_NAME]), sums(&[ASSET_NAME]));
        assert!(has(&Table::new().with(&at(Host::Forge), &with)));
        assert!(has(&Table::new().with(&at(Host::Forge), &without).with(&at(Host::GitHub), &with)), "one of them is enough");
        assert!(!has(&Table::new().with(&at(Host::Forge), &without).with(&at(Host::GitHub), &without)));
        // It comes from another place of the address book, whose page nobody asks: the zip will say.
        assert!(has_one(&Table::new(), &offer(&[]), &|_| {}));
    }

    #[test]
    fn the_installer_lies_beside_the_zip_and_the_zip_says_what_it_is() {
        for host in Host::BOTH {
            let installer = host.file("9.0.0", MAC_NAME);
            assert_eq!(installer, host.file("9.0.0", ASSET_NAME).replace(ASSET_NAME, "Mandy.pkg"));
            assert_eq!(Host::of(&installer), Some(host));
        }
        assert_eq!(Host::of(&Host::Forge.file("9.0.0", "Mandy.dmg")), None);
        let sum = "ef".repeat(32);
        let own = beside(&offer(&Host::BOTH), MAC_NAME, sum.clone());
        assert_eq!((own.file, &own.sha256, own.sources.len()), (MAC_NAME, &sum, 2));
        let zip = |entry: &str, line: String| {
            let mut zip = zip::ZipWriter::new(tempfile::tempfile().unwrap());
            zip.start_file(entry, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(line.as_bytes()).unwrap();
            let mut file = zip.finish().unwrap();
            file.rewind().unwrap();
            file
        };
        assert_eq!(sum_in(zip(SUM_ENTRY, format!("{sum}  {MAC_NAME}\n"))).unwrap(), Some(sum.clone()));
        assert_eq!(sum_in(zip(SUM_ENTRY, format!("{sum}  {ASSET_NAME}\n"))).unwrap(), None);
        assert_eq!(sum_in(zip("leonida.exe", "x".into())).unwrap(), None, "a release before");
    }

    #[test]
    fn the_app_is_known_by_its_program_and_not_changed_where_that_would_be_lost() {
        assert_eq!(app_of(Path::new("/Applications/Mandy.app/Contents/MacOS/Mandy")), Some("/Applications/Mandy.app".into()));
        assert_eq!(app_of(Path::new("/build/release/leonida-launcher")), None);
        let moved = ensure_place(Path::new("/private/var/folders/x/T/AppTranslocation/1-2/d/Mandy.app")).unwrap_err().to_string();
        assert!(moved.starts_with("[mac-place] "), "{moved}");
        let dir = tempfile::tempdir().unwrap();
        ensure_place(&dir.path().join(APP)).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// An app whose program is `script`, signed for this Mac.
    #[cfg(target_os = "macos")]
    fn app(folder: &Path, version: &str, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let app = folder.join(APP);
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        let program = app.join("Contents/MacOS/Mandy");
        fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(app.join("Contents/Resources/version"), version).unwrap();
        let word = |key: &str, value: &str| format!("<key>{key}</key><string>{value}</string>");
        let words = word("CFBundleExecutable", "Mandy") + &word("CFBundleIdentifier", "app.mandy.test") + &word("CFBundleShortVersionString", version);
        fs::write(app.join("Contents/Info.plist"), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>{words}</dict></plist>")).unwrap();
        assert!(quiet("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&app).status().unwrap().success());
        app
    }

    /// An installer of what is in `folder`, as tools/macos/make-pkg.sh makes one.
    #[cfg(target_os = "macos")]
    fn installer_of(folder: &Path, to: &Path) -> PathBuf {
        let (parts, installer) = (tempfile::tempdir().unwrap(), to.join(MAC_NAME));
        let _ = fs::remove_file(&installer);
        let part = parts.path().join("Mandy.pkg");
        let packed = quiet("/usr/bin/pkgbuild").args(["--identifier", "app.mandy.test.pkg", "--version", "1", "--install-location", "/Applications", "--root"]).arg(folder).arg(&part).status();
        assert!(packed.unwrap().success());
        assert!(quiet("/usr/bin/productbuild").arg("--package").arg(&part).arg(&installer).status().unwrap().success());
        installer
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_new_app_takes_the_place_of_the_old_one_whole_or_not_at_all() {
        let (home, made) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let installed = app(home.path(), "1.0.0", "exit 0");
        let there = || fs::read_to_string(installed.join("Contents/Resources/version")).unwrap();
        let left = || fs::read_dir(home.path()).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| name != APP).collect::<Vec<_>>();
        let of = |name: &str, version: &str, script: &str| {
            let folder = made.path().join(name);
            fs::create_dir(&folder).unwrap();
            app(&folder, version, script);
            folder
        };
        let good = format!("[ \"$1\" = {STARTS} ]");
        // None of these changes anything.
        let wrong = [
            (of("ends-badly", "2.0.0", "exit 3"), "does not start"),
            (of("another-version", "1.9.0", &good), "not 2.0.0"),
            (made.path().join("empty"), "no Mandy.app"),
        ];
        fs::create_dir(&wrong[2].0).unwrap();
        let changed = of("changed", "2.0.0", &good);
        fs::write(changed.join(APP).join("Contents/Resources/version"), "other").unwrap();
        for (folder, why) in wrong.iter().map(|(folder, why)| (folder, *why)).chain([(&changed, "not as it was signed")]) {
            let error = format!("{:#}", put(&installer_of(folder, made.path()), &installed, "2.0.0").unwrap_err());
            assert!(error.contains(why), "{why}: {error}");
            assert_eq!((there(), left()), ("1.0.0".into(), vec![]), "{why}");
        }
        fs::write(made.path().join("no.pkg"), "no installer").unwrap();
        assert!(put(&made.path().join("no.pkg"), &installed, "2.0.0").is_err());
        // The right one does, and the next start takes the old one away.
        put(&installer_of(&of("good", "2.0.0", &good), made.path()), &installed, "2.0.0").unwrap();
        assert_eq!(there(), "2.0.0");
        assert!(quiet("/usr/bin/codesign").args(["--verify", "--strict"]).arg(&installed).status().unwrap().success());
        assert!(matches!(&left()[..], [old] if old.starts_with(OLD)), "{:?}", left());
        clean_up(&installed);
        assert_eq!((there(), left()), ("2.0.0".into(), vec![]));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_launcher_that_does_not_answer_is_not_waited_for() {
        let home = tempfile::tempdir().unwrap();
        let slow = app(home.path(), "2.0.0", "exec sleep 30");
        assert!(starts(&slow, Duration::from_millis(300)).unwrap_err().to_string().contains("does not answer"));
    }
}
