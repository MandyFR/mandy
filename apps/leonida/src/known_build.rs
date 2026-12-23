//! Whether the game's executable is of the one build this program knows, asked before anything is prepared for it.
//!
//! Every hook and every table is of that build. Another one was found out in the middle of the start, after the
//! preparation of its shaders, half an hour, and with words for us alone ("no table of the pieces' functions").

use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result};

/// The version of the package with that build.
const VERSION: &str = "1.0.2.1";
/// Goes on all the same: for who adds a build.
const SWITCH: &str = "LEONIDA_ANY_BUILD";

/// An error that says what to do, unless `exe` is the build known or [`SWITCH`] is on.
pub(crate) fn check(exe: &Path) -> Result<()> {
    if leonida_core::switch::on(SWITCH) {
        return Ok(());
    }
    let hash = hash_of(exe).with_context(|| format!("the game's executable {} could not be read", exe.display()))?;
    if leonida_game::identify(&hash).is_some() {
        return Ok(());
    }
    let manifest = exe.with_file_name("MicrosoftGame.config");
    let found = std::fs::read_to_string(manifest).ok().and_then(|text| leonida_hle::runtime::manifest_version(&text));
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    anyhow::bail!("{}", refusal(&name, found.as_deref()))
}

fn hash_of(exe: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(exe)?;
    let mut hash = blake3::Hasher::new();
    let mut bytes = vec![0; 1 << 20];
    loop {
        match file.read(&mut bytes)? {
            0 => return Ok(hash.finalize().to_hex().to_string()),
            n => _ = hash.update(&bytes[..n]),
        }
    }
}

/// What is wrong with the executable `name` of a package whose version is `found`, and what to do.
fn refusal(name: &str, found: Option<&str>) -> String {
    let what = match found {
        Some(VERSION) => format!(
            "{name} is not the file of version {VERSION}: it was changed, or it was not copied whole. Put the original \
             file back in the game's folder"
        ),
        Some(found) => format!(
            "the game in this folder is version {found}, and only version {VERSION} of its Xbox Series package works. \
             Choose the folder of a copy of {VERSION}"
        ),
        None => format!(
            "{name} is not the one of version {VERSION} of the Xbox Series package, the only one that works, and its \
             own version cannot be told (no MicrosoftGame.config beside it). Choose the folder of a copy of {VERSION}"
        ),
    };
    format!("{what}. Nothing was prepared. ({SWITCH}=1 goes on all the same.)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_build_is_refused_with_its_version_and_what_to_do() {
        let dir = std::env::temp_dir().join(format!("leonida-known-build-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("title.exe");
        std::fs::write(&exe, b"a program of ours").unwrap();
        let said = || check(&exe).unwrap_err().to_string();
        assert!(said().contains("its own version cannot be told") && said().contains("a copy of 1.0.2.1"), "{}", said());
        let manifest = |version: &str| {
            let text = format!("<Game configVersion=\"1\">\n<Identity Name=\"A\" Version=\"{version}\"/>\n</Game>");
            std::fs::write(dir.join("MicrosoftGame.config"), text).unwrap();
        };
        manifest("1.0.3.0");
        assert!(said().contains("is version 1.0.3.0, and only version 1.0.2.1"), "{}", said());
        manifest("1.0.2.1");
        assert!(said().contains("title.exe is not the file of version 1.0.2.1: it was changed"), "{}", said());
        let missing = check(&dir.join("not there.exe")).unwrap_err();
        assert!(format!("{missing:#}").contains("could not be read"), "{missing:#}");
        std::fs::remove_dir_all(&dir).unwrap();
        // In parts, the hash is that of the whole file.
        let own = std::env::current_exe().unwrap();
        assert_eq!(hash_of(&own).unwrap(), blake3::hash(&std::fs::read(&own).unwrap()).to_hex().to_string());
    }
}
