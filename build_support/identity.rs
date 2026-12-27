//! Says in a program's own file what it is: its name, version and maker, as Windows shows them under Properties, Details, and
//! in its warnings. Without them a program is one nobody owns up to, and that is what an antivirus looks at first: one of ours
//! was taken for something bad on a player's PC and the update with it. The build scripts of the programs a release has share this.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Puts it into the crate's programs (`rustc-link-arg-bins`) or its library (`rustc-link-arg-cdylib`), as `kind` says.
/// Where there is no `rc.exe` (no Windows Kit), the program is made without, and the build says so.
pub fn identity(kind: &str, file: &str, what: &str) {
    println!("cargo:rerun-if-changed={}", Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs").display());
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let (source, made) = (out.join(format!("{file}.rc")), out.join(format!("{file}.res")));
    std::fs::write(&source, resource(file, what, &version())).expect("the resource's source");
    let done = compiler().map(|rc| Command::new(rc).arg("/nologo").arg("/fo").arg(&made).arg(&source).output());
    match done {
        Some(Ok(output)) if output.status.success() => println!("cargo:{kind}={}", made.display()),
        Some(Ok(output)) => panic!("rc.exe on {}: {}", source.display(), String::from_utf8_lossy(&output.stdout)),
        _ => println!("cargo:warning={file} is made without its name and version: no rc.exe of a Windows Kit"),
    }
}

/// Mandy's version: the one of the workspace at the top, for the native engine's crates have a number of their own.
fn version() -> String {
    let mut folder = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = None;
    while let Some(up) = folder.parent() {
        folder = up;
        let file = folder.join("Cargo.toml");
        if let Ok(text) = std::fs::read_to_string(&file) {
            if let Some(line) = text.lines().find(|line| line.starts_with("version = \"")) {
                println!("cargo:rerun-if-changed={}", file.display());
                found = line.split('"').nth(1).map(str::to_owned);
            }
        }
    }
    found.expect("a version in the workspace's Cargo.toml")
}

fn compiler() -> Option<PathBuf> {
    let kits = std::fs::read_dir(r"C:\Program Files (x86)\Windows Kits\10\bin").ok()?;
    kits.flatten().map(|kit| kit.path().join(r"x64\rc.exe")).filter(|rc| rc.is_file()).max()
}

fn resource(file: &str, what: &str, version: &str) -> String {
    let mut numbers = version.split(['.', '-']).map(|part| part.parse::<u16>().unwrap_or(0)).chain([0; 4]);
    let numbers = [(); 4].map(|()| numbers.next().unwrap()).map(|n| n.to_string()).join(",");
    let library = if file.ends_with(".dll") { 2 } else { 1 };
    format!(
        r#"1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE {library}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Mandy (getmandy.ch)"
      VALUE "FileDescription", "{what}"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "{file}"
      VALUE "LegalCopyright", "GPL-3.0-or-later"
      VALUE "OriginalFilename", "{file}"
      VALUE "ProductName", "Mandy"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}
