//! Where a mod's files are: its folder in `mods`, or the executable itself for the mods that come with it
//! ([`BUILT_IN`]), whose files are read and never written.

use std::path::{Path, PathBuf};

use crate::manifest::{self, MAX_SCRIPT, Manifest};

/// A mod compiled into the executable: what its folder would be called, and its files.
pub struct BuiltIn {
    pub folder: &'static str,
    files: &'static [(&'static str, &'static str)],
}

macro_rules! built_in {
    ($folder:literal: $($file:literal),+) => {
        BuiltIn {
            folder: $folder,
            files: &[$(($file, include_str!(concat!("../../../mods/", $folder, "/", $file)))),+],
        }
    };
}

/// The mods that come with the runtime. Their other files (`config.txt`, a circuit) are for a copy in a mods folder.
pub static BUILT_IN: [BuiltIn; 2] =
    [built_in!("autopilot": "mod.json", "main.lua"), built_in!("speedometer": "mod.json", "main.lua")];

impl BuiltIn {
    fn file(&self, name: &str) -> Option<&'static str> {
        self.files.iter().find(|(n, _)| *n == name).map(|(_, text)| *text)
    }
}

#[derive(Clone)]
pub enum Files {
    Folder(PathBuf),
    BuiltIn(&'static BuiltIn),
}

/// The Lua in the file at `path`, without the byte order mark an editor may have put before it
/// (`mod.json` may have one too).
fn read_code(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut code = std::fs::read(path)?;
    if code.starts_with(b"\xEF\xBB\xBF") {
        code.drain(..3);
    }
    Ok(code)
}

impl Files {
    /// The folder's name.
    pub fn name(&self) -> String {
        match self {
            Files::Folder(folder) => {
                folder.file_name().map_or_else(|| "mod".into(), |n| n.to_string_lossy().into_owned())
            }
            Files::BuiltIn(m) => m.folder.to_owned(),
        }
    }

    pub fn manifest(&self) -> Result<Manifest, String> {
        match self {
            Files::Folder(folder) => manifest::read(folder),
            Files::BuiltIn(m) => manifest::parse(m.folder, m.file("mod.json").unwrap_or_default()),
        }
    }

    /// The mod's script `name`. In a folder it is a file of that folder: a link that leads out of it is refused, like
    /// the files the mod reads.
    pub fn script(&self, name: &str) -> Result<Vec<u8>, String> {
        let folder = match self {
            Files::Folder(folder) => folder,
            Files::BuiltIn(m) => {
                return m.file(name).map(|t| t.as_bytes().to_vec()).ok_or_else(|| format!("cannot read {name}"));
            }
        };
        let path = manifest::inside(folder, name)?;
        let len = std::fs::metadata(&path).map_err(|e| format!("cannot read {name}: {e}"))?.len();
        if len > MAX_SCRIPT {
            return Err(format!("{name} is larger than {MAX_SCRIPT} bytes"));
        }
        read_code(&path).map_err(|e| format!("cannot read {name}: {e}"))
    }

    /// The code of module `name` (`name.lua` or `name/init.lua`, dots as folders).
    pub fn module(&self, name: &str) -> Result<Vec<u8>, String> {
        let path = name.replace('.', "/");
        let names = [format!("{path}.lua"), format!("{path}/init.lua")];
        let missing = || format!("module `{name}` not found in the mod's folder");
        let folder = match self {
            Files::Folder(folder) => folder,
            Files::BuiltIn(m) => {
                return names.iter().find_map(|n| m.file(n)).map(|t| t.as_bytes().to_vec()).ok_or_else(missing);
            }
        };
        // A module is a file of the mod's own folder: a link that leads out
        // of it is refused, like the files the mod reads.
        let mut refusal = None;
        let found = names
            .iter()
            .filter_map(|rel| match manifest::inside(folder, rel) {
                Ok(p) => Some(p),
                Err(why) => {
                    refusal.get_or_insert(why);
                    None
                }
            })
            .find(|p| p.is_file());
        let file = found.ok_or_else(|| refusal.unwrap_or_else(missing))?;
        if std::fs::metadata(&file).map_err(|e| e.to_string())?.len() > MAX_SCRIPT {
            return Err(format!("module `{name}` is too large"));
        }
        read_code(&file).map_err(|e| e.to_string())
    }

    /// The mod's folder on the disk; `None` for one of the executable's own.
    pub fn folder(&self) -> Option<&Path> {
        match self {
            Files::Folder(folder) => Some(folder),
            Files::BuiltIn(_) => None,
        }
    }

    /// A file of a mod of the executable's own.
    pub fn built_in(&self, name: &str) -> Option<&'static str> {
        match self {
            Files::Folder(_) => None,
            Files::BuiltIn(m) => m.file(name),
        }
    }
}
