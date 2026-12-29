//! A Mac: the launcher's own update, which is the whole app.
//!
//! Which version there is, the address book and the places of releases say as everywhere. What is taken of it is the disk image players get ([`MAC_NAME`]), from
//! the forge's packages, and what that has to be stands in the release's [`CHECKSUMS_NAME`], beside the line of the zip that was agreed on. A release without
//! such a line is none for a Mac.
//!
//! The new app is copied beside the one there is, has to be signed as it was made, of that version, and start once ([`STARTS`]) before it takes its place.
//! Whatever fails, the old one is there as it was. Saves, settings, shaders and Apple's part are in the player's folders, not in the app.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

use super::{ASSET_NAME, CHECKSUMS_NAME, Checked, Fetch, Host, Log, MAC_NAME, MAX_CHECKSUMS, NoRelease, Offer, Source, is_not_found, parse_checksum};

/// The app in it.
const APP: &str = "Mandy.app";
/// What a launcher is asked with to say that it starts: it ends at once, and well.
pub(crate) const STARTS: &str = "--starts";
/// The folders beside the app, for as long as it is changed.
const NEW: &str = ".mandy-new-";
const OLD: &str = ".mandy-old-";

/// The image of the release in `offer`; none where a place that answers has no line for it, or not the zip that was agreed on.
pub(super) fn offer_of(fetch: &dyn Fetch, offer: &Offer, log: Log<'_>) -> Result<Option<Offer>> {
    let mut sum: Option<String> = None;
    for host in Host::BOTH.into_iter().filter(|host| offer.sources.contains(&Source::Host(*host))) {
        let sums = match fetch.text(&host.file(&offer.version, CHECKSUMS_NAME), MAX_CHECKSUMS) {
            Ok(sums) => sums,
            Err(error) if is_not_found(&error) => return Ok(None),
            Err(error) => {
                log(&format!("v{}: {} does not say what {MAC_NAME} is ({error:#})", offer.version, host.name()));
                continue;
            }
        };
        let same = parse_checksum(&sums, ASSET_NAME).is_some_and(|zip| zip.eq_ignore_ascii_case(&offer.sha256));
        let Some(its) = parse_checksum(&sums, MAC_NAME).filter(|_| same) else {
            log(&format!("v{}: {} has no {MAC_NAME} for it: nothing for a Mac", offer.version, host.name()));
            return Ok(None);
        };
        if sum.as_ref().is_some_and(|other| *other != its) {
            return Err(anyhow::anyhow!("v{}: not the same {MAC_NAME} everywhere", offer.version).context(NoRelease::FilesDiffer));
        }
        sum = Some(its);
    }
    let sources = vec![Source::Host(Host::Forge)];
    Ok(sum.map(|sha256| Offer { file: MAC_NAME, sha256, sources, size: None, ..offer.clone() }))
}

/// What was found, for a Mac: the image in the place of the zip, or no update.
pub(super) fn for_a_mac(fetch: &dyn Fetch, checked: Checked, log: Log<'_>) -> Result<Checked> {
    let Checked { mut info, offer } = checked;
    let offer = offer.map(|offer| offer_of(fetch, &offer, log)).transpose()?.flatten();
    if offer.is_none() {
        info.latest_version = info.current_version.clone();
        info.update_available = false;
    }
    info.asset_size = None;
    Ok(Checked { info, offer })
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

/// An image that is open, until this goes.
struct Open(tempfile::TempDir);

impl Open {
    fn image(image: &Path) -> Result<Open> {
        let at = tempfile::tempdir().context("A folder to open the image in")?;
        let opened = quiet("/usr/bin/hdiutil").args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"]).arg(at.path()).arg(image).status();
        ensure!(opened.context("Starting hdiutil")?.success(), "{MAC_NAME} could not be opened");
        Ok(Open(at))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = quiet("/usr/bin/hdiutil").args(["detach", "-force"]).arg(self.0.path()).status();
    }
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

/// Puts the app of `version` that is in `image`, whose sum was checked, in the place of `app`: all of it or nothing.
pub(super) fn put(image: &Path, app: &Path, version: &str) -> Result<()> {
    let folder = app.parent().context("The app's folder")?;
    let beside = tempfile::Builder::new().prefix(NEW).tempdir_in(folder).map_err(|error| super::replace::said(&error, folder))?;
    let new = beside.path().join(APP);
    {
        let open = Open::image(image)?;
        let there = open.0.path().join(APP);
        ensure!(there.is_dir(), "there is no {APP} in {MAC_NAME}");
        // (It keeps what a signature looks at.)
        ensure!(quiet("/usr/bin/ditto").arg(&there).arg(&new).status().context("Starting ditto")?.success(), "the new app could not be copied to {}", folder.display());
    }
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
    use crate::updater::tests::Table;

    const AGREED: &str = "abababababababababababababababababababababababababababababababab";
    const OURS: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";

    fn offer(hosts: &[Host]) -> Offer {
        Offer { file: ASSET_NAME, version: "9.0.0".into(), sha256: AGREED.into(), sources: hosts.iter().map(|host| Source::Host(*host)).collect(), size: Some(5), both: false }
    }

    fn sums(zip: &str, image: Option<&str>) -> String {
        format!("{zip}  {ASSET_NAME}\n") + &image.map_or(String::new(), |image| format!("{image}  {MAC_NAME}\n"))
    }

    #[test]
    fn a_release_is_one_for_a_mac_where_its_sums_name_the_image() {
        let at = |host: Host| host.file("9.0.0", CHECKSUMS_NAME);
        let of = |hosts: &Table, asked: &[Host]| offer_of(hosts, &offer(asked), &|_| {});
        let one = Table::new().with(&at(Host::Forge), sums(AGREED, Some(OURS)).as_bytes());
        let found = of(&one, &[Host::Forge]).unwrap().unwrap();
        assert_eq!((found.file, found.sha256.as_str(), found.version.as_str()), (MAC_NAME, OURS, "9.0.0"));
        assert_eq!(found.sources, [Source::Host(Host::Forge)]);
        // No line, or the sums of another release than the one agreed on: nothing, and never the zip.
        assert!(of(&Table::new().with(&at(Host::Forge), sums(AGREED, None).as_bytes()), &[Host::Forge]).unwrap().is_none());
        assert!(of(&Table::new().with(&at(Host::Forge), sums(OURS, Some(OURS)).as_bytes()), &[Host::Forge]).unwrap().is_none());
        assert!(of(&Table::new(), &[Host::Forge]).unwrap().is_none());
        // Both answer: they have to say the same.
        let both = |other: Option<&str>| Table::new().with(&at(Host::Forge), sums(AGREED, Some(OURS)).as_bytes()).with(&at(Host::GitHub), sums(AGREED, other).as_bytes());
        assert!(of(&both(Some(OURS)), &Host::BOTH).unwrap().is_some());
        assert!(of(&both(None), &Host::BOTH).unwrap().is_none());
        assert_eq!(of(&both(Some(AGREED)), &Host::BOTH).unwrap_err().downcast_ref::<NoRelease>(), Some(&NoRelease::FilesDiffer));
    }

    #[test]
    fn the_image_is_in_the_forges_packages_and_nothing_else_of_them_is_opened() {
        let image = Host::Forge.file("9.0.0", MAC_NAME);
        assert!(image.contains("/api/packages/") && image.ends_with("/generic/mandy-mac/9.0.0/Mandy.dmg"), "{image}");
        assert_eq!(Host::of(&image), Some(Host::Forge));
        for other in [image.replace("mandy-mac", "other"), image.replace("9.0.0", "../9.0.0"), image.replace("9.0.0", "latest"), image.replace(MAC_NAME, "Mandy.pkg"), format!("{image}/more"), image.replace("https", "http")] {
            assert_eq!(Host::of(&other), None, "{other}");
        }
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

    #[cfg(target_os = "macos")]
    fn image_of(folder: &Path, to: &Path) -> PathBuf {
        let image = to.join(MAC_NAME);
        let _ = fs::remove_file(&image);
        assert!(quiet("/usr/bin/hdiutil").args(["create", "-quiet", "-fs", "HFS+", "-volname", "Mandy", "-srcfolder"]).arg(folder).arg(&image).status().unwrap().success());
        image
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
            let error = format!("{:#}", put(&image_of(folder, made.path()), &installed, "2.0.0").unwrap_err());
            assert!(error.contains(why), "{why}: {error}");
            assert_eq!((there(), left()), ("1.0.0".into(), vec![]), "{why}");
        }
        fs::write(made.path().join("no.dmg"), "no image").unwrap();
        assert!(put(&made.path().join("no.dmg"), &installed, "2.0.0").is_err());
        // The right one does, and the next start takes the old one away.
        put(&image_of(&of("good", "2.0.0", &good), made.path()), &installed, "2.0.0").unwrap();
        assert_eq!(there(), "2.0.0");
        assert!(quiet("/usr/bin/codesign").args(["--verify", "--strict"]).arg(&installed).status().unwrap().success());
        assert!(matches!(&left()[..], [old] if old.starts_with(OLD)), "{:?}", left());
        clean_up(&installed);
        assert_eq!((there(), left()), ("2.0.0".into(), vec![]));
        assert!(!fs::read_dir("/Volumes").unwrap().flatten().any(|entry| entry.file_name() == "Mandy 1"), "no image stays open");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_launcher_that_does_not_answer_is_not_waited_for() {
        let home = tempfile::tempdir().unwrap();
        let slow = app(home.path(), "2.0.0", "exec sleep 30");
        assert!(starts(&slow, Duration::from_millis(300)).unwrap_err().to_string().contains("does not answer"));
    }
}
