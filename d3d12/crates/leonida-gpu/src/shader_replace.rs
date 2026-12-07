//! `LEONIDA_SHADER_REPLACE=<dir>`: a program of the player's own in `dir` in
//! place of a translated one, as `<dir>/<hash>.<stage>[.mask<row>].dxil`,
//! the name `LEONIDA_SHADER_SAVE` gives the translation. Unset, or empty,
//! nothing is read.
//!
//! Only the code is taken from the file. What the program is bound to, what
//! it may write and how it is dispatched stay the translation's, so a file
//! is used only when it fits the program
//! (`leonida_shader::replace::check`) and `dxil.dll` validates its DXIL:
//! D3D12 does not, and code that is not valid can take the driver down. A
//! file not used is said once with why, and the translation is.
//!
//! Not checked: that the program reads the registers the root signature
//! binds and writes what the next stage reads. A program that does not is
//! refused its pipeline, as any other such.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use leonida_shader::emit::HostShader;
use leonida_shader::emit::validator::Validator;
use leonida_shader::replace::{self, Kind, Program};

use crate::pipeline::{Shader, Translated};

/// What came of looking for a program of the player's own for a shader.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// No file of the name: the translation, as it is.
    None,
    /// The file's code is the program's now: how many bytes.
    Code(usize),
    /// There is a file and it is not used: why. The translation is.
    Refused(String),
}

/// `LEONIDA_SHADER_REPLACE=<dir>`: a program of the player's own in `dir` in
/// place of `shader`'s translation, by the name `LEONIDA_SHADER_SAVE` gives
/// it.
pub(crate) fn apply(shader: &Shader, translated: &mut Translated) {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    let Some(dir) = DIR.get_or_init(|| {
        std::env::var_os("LEONIDA_SHADER_REPLACE")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
    }) else {
        return;
    };
    apply_from(dir, shader, translated);
}

/// [`apply`] with the folder given: for a check of the latter without the
/// variable, which is read once. Says what it found ([`Found`]).
pub(crate) fn apply_from(dir: &Path, shader: &Shader, translated: &mut Translated) -> Found {
    let stem = shader.stem();
    let found = take(
        dir,
        &stem,
        shader.stage,
        &mut translated.host,
        translated.threads,
    );
    match &found {
        Found::None => {}
        Found::Code(bytes) => tracing::info!(
            shader = %stem,
            bytes = *bytes,
            "a program of the player's own is used in place of the translation (LEONIDA_SHADER_REPLACE)"
        ),
        Found::Refused(why) => tracing::warn!(
            shader = %stem,
            why = %why,
            "a program of the player's own is not used, the translation is (LEONIDA_SHADER_REPLACE)"
        ),
    }
    found
}

/// Takes the code of `<dir>/<stem>.dxil` for `host` ([`Found`]), which is
/// the translation of a program of the stage `stage` with, for a compute
/// program, the thread group `group`.
fn take(
    dir: &Path,
    stem: &str,
    stage: &str,
    host: &mut HostShader,
    group: Option<[u32; 3]>,
) -> Found {
    let path = dir.join(format!("{stem}.dxil"));
    let mut bytes = Vec::new();
    let read = std::fs::File::open(&path).and_then(|file| {
        (&file)
            .take(replace::MOST as u64 + 1)
            .read_to_end(&mut bytes)
    });
    match read {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Found::None,
        Err(e) => return Found::Refused(format!("it could not be read: {e}")),
    }
    let Some(kind) = Kind::of_stage(stage) else {
        return Found::Refused(format!("no program of the translation's runs as '{stage}'"));
    };
    // Before `dxil.dll` is asked, and for a reason: given fewer bytes than a
    // container's header to validate, it faults and takes the process with
    // it (the Windows SDK 10.0.26100 one, on 4 bytes; a container-shaped
    // file with any `DXIL` in it it refuses). After the check there is a
    // container.
    if let Err(why) = replace::check(&bytes, Program { kind, group }) {
        return Found::Refused(why.to_string());
    }
    if let Err(why) = validated(&mut bytes) {
        return Found::Refused(format!("dxil.dll does not take its DXIL: {why}"));
    }
    host.dxil = bytes;
    Found::Code(host.dxil.len())
}

/// `dxil.dll`'s validator, loaded once: or why there is none. Looked for
/// where [`Validator::default_path`] says.
static VALIDATOR: OnceLock<Result<Mutex<Validator>, String>> = OnceLock::new();

/// Has `dxil.dll` validate `bytes` and sign them ([`Validator::validate`]);
/// [`Err`] with why none of that could be.
fn validated(bytes: &mut [u8]) -> Result<(), String> {
    let validator = VALIDATOR
        .get_or_init(|| Validator::load(Validator::default_path().as_deref()).map(Mutex::new));
    match validator {
        Ok(validator) => validator
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .validate(bytes),
        Err(why) => Err(format!(
            "no dxil.dll to validate it ({why}); LEONIDA_DXIL=<path to dxil.dll> names one"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_shader::emit::test_programs::{color_ps, dxc_made};

    const COMPUTE: &str = "RWStructuredBuffer<uint> out_ : register(u0);
[numthreads(64,2,1)]
void main(uint3 t : SV_GroupThreadID, uint3 g : SV_GroupID) {
    out_[g.x * 128 + t.y * 64 + t.x] = t.x;
}";
    const OTHER_GROUP: &str = "RWStructuredBuffer<uint> out_ : register(u0);
[numthreads(8,8,1)]
void main(uint3 t : SV_GroupThreadID) {
    out_[t.x] = t.x;
}";
    const GROUP: [u32; 3] = [64, 2, 1];
    const STEM: &str = "0123456789abcdef.compute";

    /// A translation as `take` is given one.
    fn translation() -> HostShader {
        color_ps([0.25, 0.5, 0.75, 1.0])
    }

    /// What the PC's `dxc.exe` (`LEONIDA_PC_DXC`, else the newest Windows
    /// SDK's) makes of `source`; left out without one to ask.
    fn made(dir: &Path, source: &str) -> Option<Vec<u8>> {
        let dxc = match std::env::var_os("LEONIDA_PC_DXC") {
            Some(path) => PathBuf::from(path),
            None => Validator::default_path()?.with_file_name("dxc.exe"),
        };
        Some(dxc_made(
            &dxc.exists().then_some(dxc)?,
            dir,
            source,
            "cs_6_0",
            &[],
        ))
    }

    /// What `take` makes of the folder `dir` for a compute program of [`GROUP`].
    fn taken(dir: &Path, host: &mut HostShader) -> Found {
        take(dir, STEM, "compute", host, Some(GROUP))
    }

    /// Puts `file` where [`taken`] looks, under the name `LEONIDA_SHADER_SAVE`
    /// gives the translation.
    fn put(dir: &Path, file: &[u8]) {
        std::fs::write(dir.join(format!("{STEM}.dxil")), file).unwrap();
    }

    #[test]
    fn without_a_file_the_translation_stands() {
        let dir = tempfile::tempdir().unwrap();
        let mut host = translation();
        assert_eq!(taken(dir.path(), &mut host), Found::None);
        assert_eq!(host, translation());
    }

    #[test]
    fn a_file_that_is_not_a_program_is_refused_and_said() {
        let dir = tempfile::tempdir().unwrap();
        // Fewer bytes than a container's header: `dxil.dll` faults on them,
        // so this one must be refused before it is asked.
        put(dir.path(), b"nope");
        let mut host = translation();
        assert_eq!(
            taken(dir.path(), &mut host),
            Found::Refused("not a DXBC container".into())
        );
        assert_eq!(host, translation(), "the translation is used");
    }

    #[test]
    fn a_file_of_another_thread_group_is_refused_and_said() {
        let dir = tempfile::tempdir().unwrap();
        let Some(file) = made(dir.path(), OTHER_GROUP) else {
            return;
        };
        put(dir.path(), &file);
        let mut host = translation();
        assert_eq!(
            taken(dir.path(), &mut host),
            Found::Refused("the thread group 8x8x1, and the console program's is 64x2x1".into())
        );
        assert_eq!(host, translation(), "the translation is used");
    }

    #[test]
    fn a_file_that_fits_and_validates_gives_its_code_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let Some(file) = made(dir.path(), COMPUTE) else {
            return;
        };
        put(dir.path(), &file);
        let translation = translation();
        let mut host = translation.clone();
        match taken(dir.path(), &mut host) {
            // Said in the log; where there is no `dxil.dll` there is nothing else to see here.
            Found::Refused(why) if why.contains("no dxil.dll") => return,
            found => assert!(
                matches!(found, Found::Code(n) if n == host.dxil.len()),
                "{found:?} with {} bytes",
                host.dxil.len()
            ),
        }
        assert!(
            host.dxil.starts_with(b"DXBC"),
            "the file's container is the program's now"
        );
        assert!(host.dxil != translation.dxil);
        // Everything but the code is the translation's.
        assert_eq!(
            HostShader {
                dxil: translation.dxil.clone(),
                ..host
            },
            translation
        );
    }

    /// The validator is loaded once a process, so this runs a child of its
    /// own, told of a `dxil.dll` that is not there, and given the folder: the
    /// file is made and put here, since there `dxc.exe` is not looked for
    /// beside that `dxil.dll`.
    #[test]
    fn without_a_dxil_dll_no_file_is_used() {
        const FOLDER: &str = "LEONIDA_SHADER_REPLACE_TEST_FOLDER";
        if let Some(dir) = std::env::var_os(FOLDER) {
            let mut host = translation();
            let found = taken(Path::new(&dir), &mut host);
            assert!(
                matches!(&found, Found::Refused(why) if why.contains("no dxil.dll") && why.contains("LEONIDA_DXIL")),
                "{found:?}"
            );
            assert_eq!(host, translation(), "the translation is used");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let Some(file) = made(dir.path(), COMPUTE) else {
            return;
        };
        put(dir.path(), &file);
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "shader_replace::tests::without_a_dxil_dll_no_file_is_used",
                "--nocapture",
            ])
            .env(FOLDER, dir.path())
            .env("LEONIDA_DXIL", dir.path().join("no-dxil-here.dll"))
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        assert!(
            child.status.success() && said.contains("test result: ok. 1 passed"),
            "the child: {}; {said}",
            child.status
        );
    }
}
