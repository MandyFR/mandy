//! Microsoft's Visual C++ runtime (VCRUNTIME140, VCRUNTIME140_1, MSVCP140), which leonida.exe links with. Mandy
//! built the game on the player's PC, whose C++ build tools brought the runtime along; a prebuilt leonida.exe does
//! not, so the launcher installs Microsoft's own Redistributable when it is missing (one administrator prompt).

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::{blocking::Client, redirect};

use crate::process::command;

/// Microsoft's permanent link to the latest Visual C++ 2015-2022 Redistributable for x64.
const URL: &str = "https://aka.ms/vs/17/release/vc_redist.x64.exe";
/// The installer is some 25 MB; anything far larger is not it.
const MAX_DOWNLOAD: u64 = 64 << 20;
/// The DLLs leonida.exe imports from the runtime.
const DLLS: [&str; 3] = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"];

/// Whether the runtime leonida.exe needs is in Windows' system folder.
pub fn installed() -> bool {
    let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    installed_in(&root.join("System32"))
}

fn installed_in(system32: &Path) -> bool {
    DLLS.iter().all(|dll| system32.join(dll).is_file())
}

/// The redirect hosts allowed between the link and the file: Microsoft's own.
fn allowed_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host == "aka.ms" || host == "microsoft.com" || host.ends_with(".microsoft.com")
}

/// The Redistributable's exit codes that leave the runtime installed: done, done but Windows wants a restart, a newer
/// one was already there.
fn install_succeeded(code: i32) -> bool {
    matches!(code, 0 | 3010 | 1638)
}

/// Downloads Microsoft's installer, checks that Microsoft signed it (Windows' own signature check), and runs it quietly
/// as administrator (one prompt). Ok(true) when Windows wants a restart to finish.
pub fn install() -> Result<bool> {
    let dir = tempfile::tempdir().context("Creating a temporary folder")?;
    let file = dir.path().join("vc_redist.x64.exe");
    download(&file)?;
    let script = format!(
        "$f = {path}; $s = Get-AuthenticodeSignature -LiteralPath $f; \
         if ($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {{ exit 9001 }}; \
         try {{ $p = Start-Process -FilePath $f -ArgumentList '/install','/quiet','/norestart' -Verb RunAs -Wait -PassThru -ErrorAction Stop; exit $p.ExitCode }} \
         catch {{ exit 1223 }}",
        path = format!("'{}'", file.to_string_lossy().replace('\'', "''")),
    );
    let status = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .status()
        .context("Starting PowerShell")?;
    match status.code() {
        Some(code) if install_succeeded(code) => Ok(code == 3010),
        Some(9001) => bail!("The downloaded Visual C++ installer is not signed by Microsoft: it was not run."),
        Some(1223) => bail!("The Visual C++ runtime was not installed (administrator approval declined)."),
        code => bail!("The Visual C++ installer failed (exit code {}).", code.map_or("none".to_owned(), |c| c.to_string())),
    }
}

fn download(file: &Path) -> Result<()> {
    let client = Client::builder()
        .timeout(Duration::from_secs(600))
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > 5 {
                attempt.error("too many redirects")
            } else if attempt.url().scheme() == "https" && attempt.url().host_str().is_some_and(allowed_host) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .context("Preparing the download")?;
    let mut response = client
        .get(URL)
        .send()
        .context("Downloading the Visual C++ runtime")?
        .error_for_status()
        .context("Downloading the Visual C++ runtime")?;
    ensure!(
        response.url().host_str().is_some_and(allowed_host),
        "The Visual C++ runtime's link went to an unexpected site"
    );
    let mut out = std::fs::File::create(file).context("Writing the Visual C++ installer")?;
    let mut buffer = vec![0u8; 128 * 1024];
    let mut bytes = 0u64;
    loop {
        let read = response.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        ensure!(bytes <= MAX_DOWNLOAD, "The Visual C++ installer is larger than expected");
        out.write_all(&buffer[..read])?;
    }
    ensure!(bytes > 1 << 20, "The Visual C++ installer download is incomplete");
    out.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_microsofts_hosts_are_followed() {
        assert!(allowed_host("aka.ms"));
        assert!(allowed_host("download.visualstudio.microsoft.com"));
        assert!(allowed_host("Microsoft.com"));
        assert!(!allowed_host("microsoft.com.example.net"));
        assert!(!allowed_host("evilmicrosoft.com"));
    }

    #[test]
    fn installed_needs_all_three_dlls() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!installed_in(dir.path()));
        for dll in &DLLS[..2] {
            std::fs::write(dir.path().join(dll), b"x").unwrap();
        }
        assert!(!installed_in(dir.path()));
        std::fs::write(dir.path().join(DLLS[2]), b"x").unwrap();
        assert!(installed_in(dir.path()));
    }

    #[test]
    fn redistributable_success_codes() {
        assert!(install_succeeded(0));
        assert!(install_succeeded(3010));
        assert!(install_succeeded(1638));
        assert!(!install_succeeded(1223));
        assert!(!install_succeeded(1603));
    }
}
