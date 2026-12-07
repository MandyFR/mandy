//! `LEONIDA_SHADER_REPLACE=<dir>`: a program of the player's own in `dir` in
//! place of a translated one, as `<dir>/<hash>.<stage>[.mask<row>].dxil`,
//! the name `LEONIDA_SHADER_SAVE` gives the translation. Unset, or empty,
//! nothing is read.
//!
//! Only the code is taken from the file. What the program is bound to is the
//! translation's still, so a file is used only when it fits the program
//! (`leonida_shader::replace::check`) and `dxil.dll` validates its DXIL:
//! D3D12 does not, and code that is not valid can take the driver down. A
//! file not used is said once with why, and the translation is.
//!
//! What such code does with memory is not known here as the translation's
//! was, so the most is taken of it: that it stores to buffers, by address
//! and through views it picks from the heap, and to images. What it writes
//! is waited for and sent back to the title's memory, as for a program whose
//! code is not known.
//!
//! Two programs are not replaced at all, since their dispatch is not the
//! console's: one translated to run several console groups to a host group
//! (`LEONIDA_GROUP_PACK`), and a compute program whose console thread group
//! is not known, which is what a mesh program's form on a host without mesh
//! shaders is (its dispatch is cut by the translation's group, and a file's
//! group cannot be held to that).
//!
//! Not checked: that the program reads what it is bound as the translation's
//! code read it, and writes what reads it back. D3D12 refuses a pipeline
//! whose program uses a register it does not bind. It does not refuse one
//! that reads another entry of a bound table than those mirrored for the
//! translation, or a view bound as halves read as integers, nor one that
//! does not write what the next stage reads, or the mesh output that the
//! pass-through vertex shader of a mesh program's compute form reads. Such a
//! program reads or draws nothing right, and nothing here says so.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use leonida_shader::emit::HostShader;
use leonida_shader::emit::validator::Validator;
use leonida_shader::replace::{self, Kind, Program};

use crate::pipeline::{Shader, Translated};

/// Said of a program whose dispatch is packed (`Translated::pack`), for
/// which nothing of a file's is taken.
const PACKED: &str = "its dispatch is packed (LEONIDA_GROUP_PACK) and is not the console's";

/// Said of a compute program whose console thread group is not known
/// ([`Translated::threads`]), so a file's group cannot be held to its
/// dispatch: for which nothing of a file's is taken.
const NO_GROUP: &str = "it is a compute program whose console thread group is not known, so its dispatch cannot be held to the file's";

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

/// The folder `LEONIDA_SHADER_REPLACE` names, read once: `None` when unset or
/// empty.
fn dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        std::env::var_os("LEONIDA_SHADER_REPLACE")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
    })
    .as_deref()
}

/// `LEONIDA_SHADER_REPLACE=<dir>`: a program of the player's own in `dir` in
/// place of `shader`'s translation, by the name `LEONIDA_SHADER_SAVE` gives
/// it.
pub(crate) fn apply(shader: &Shader, translated: &mut Translated) {
    if let Some(dir) = dir() {
        apply_from(dir, shader, translated);
    }
}

/// Whether `LEONIDA_SHADER_REPLACE` names the folder `LEONIDA_SHADER_SAVE`
/// does, `save`: said once. What is read from there is then not written over.
pub(crate) fn same_folder(save: &Path) -> bool {
    static SAID: AtomicBool = AtomicBool::new(false);
    let Some(mine) = dir() else {
        return false;
    };
    if !same_place(save, mine) {
        return false;
    }
    if !SAID.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            "LEONIDA_SHADER_SAVE and LEONIDA_SHADER_REPLACE name one folder: the translations are not saved over what is read from it"
        );
    }
    true
}

/// Whether two paths name one folder, written either way: as the file
/// system has them when it has them, else as written, without regard to
/// case. Name both switches the same way: a folder the file system cannot
/// name back (`X:\` for what another path says in full, say) is compared as
/// written only.
fn same_place(one: &Path, other: &Path) -> bool {
    let written = |path: &Path| {
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .to_lowercase()
    };
    written(one) == written(other)
}

/// [`apply`] with the folder given: for a check of the latter without the
/// variable, which is read once. Says what it found ([`Found`]).
pub(crate) fn apply_from(dir: &Path, shader: &Shader, translated: &mut Translated) -> Found {
    let stem = shader.stem();
    let not = if translated.pack.is_some() {
        Some(PACKED)
    } else if shader.stage == "compute" && translated.threads.is_none() {
        Some(NO_GROUP)
    } else {
        None
    };
    let found = take(
        dir,
        &stem,
        shader.stage,
        &mut translated.host,
        translated.threads,
        not,
    );
    if let Found::Code(_) = found {
        // Of code that is not the translation's nothing is known: the most is
        // taken of it, as of a program whose code is not known.
        translated.stores = true;
        translated.stores_by_address = true;
        translated.stores_past_views = true;
        translated.writes = true;
        crate::picked::may_pick(&translated.picks);
    }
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

/// Takes the code of `<dir>/<stem>.dxil` for `host` ([`Found`]), which is the
/// translation of a program of the stage `stage` with, for a compute program,
/// the thread group `group`. `not`: why nothing of a file's may be taken,
/// when there is a file.
fn take(
    dir: &Path,
    stem: &str,
    stage: &str,
    host: &mut HostShader,
    group: Option<[u32; 3]>,
    not: Option<&'static str>,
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
    if let Some(why) = not {
        return Found::Refused(why.to_owned());
    }
    let Some(kind) = Kind::of_stage(stage) else {
        return Found::Refused(format!("no program of the translation's runs as '{stage}'"));
    };
    let program = Program { kind, group };
    // Before `dxil.dll` is asked, and for a reason: given fewer bytes than a
    // container's header to validate, it faults and takes the process with
    // it (the Windows SDK 10.0.26100 one, on 4 bytes; a container-shaped
    // file with any `DXIL` in it it refuses). After the check there is a
    // container.
    if let Err(why) = replace::check(&bytes, program) {
        return Found::Refused(why.to_string());
    }
    if let Err(why) = validated(&mut bytes) {
        return Found::Refused(format!("dxil.dll does not take its DXIL: {why}"));
    }
    // `dxil.dll` signs in place, and leaves a container it takes as it found
    // it (404 of 407 translated programs, measured). Were it to change one,
    // the digest checked would not be the one D3D12 gets.
    if let Err(why) = replace::check(&bytes, program) {
        return Found::Refused(format!("as dxil.dll left it: {why}"));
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

/// The PC's `dxc.exe` for the tests of this crate that need a program
/// `dxil.dll` takes.
#[cfg(test)]
pub(crate) mod dxc {
    use super::*;

    /// `LEONIDA_PC_DXC`, else the one beside the `dxil.dll` the tests load.
    /// None where there is not one; the tests that need it are then left out.
    pub(crate) fn for_tests() -> Option<PathBuf> {
        let dxc = match std::env::var_os("LEONIDA_PC_DXC") {
            Some(path) => PathBuf::from(path),
            None => Validator::default_path()?.with_file_name("dxc.exe"),
        };
        dxc.exists().then_some(dxc)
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

    /// What the PC's `dxc.exe` ([`super::dxc::for_tests`]) makes of `source`;
    /// left out without one to ask.
    fn made(dir: &Path, source: &str) -> Option<Vec<u8>> {
        Some(dxc_made(&dxc::for_tests()?, dir, source, "cs_6_0", &[]))
    }

    /// What `take` makes of the folder `dir` for a compute program of
    /// [`GROUP`] whose file may be taken.
    fn taken(dir: &Path, host: &mut HostShader) -> Found {
        take(dir, STEM, "compute", host, Some(GROUP), None)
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
        // What was checked is what D3D12 gets: `dxil.dll` leaves a file it takes as it is.
        assert_eq!(host.dxil, file);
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

    #[test]
    fn a_file_of_a_program_that_may_not_be_replaced_is_refused_and_said() {
        let dir = tempfile::tempdir().unwrap();
        let mut host = translation();
        let not = take(
            dir.path(),
            STEM,
            "compute",
            &mut host,
            Some(GROUP),
            Some("not this one"),
        );
        assert_eq!(not, Found::None, "no file, nothing said");
        put(dir.path(), b"whatever");
        let not = take(
            dir.path(),
            STEM,
            "compute",
            &mut host,
            Some(GROUP),
            Some("not this one"),
        );
        assert_eq!(not, Found::Refused("not this one".into()));
        assert_eq!(host, translation(), "the translation is used");
    }

    #[test]
    fn one_folder_written_two_ways_is_one_folder() {
        let one = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        assert!(same_place(one.path(), &one.path().join(".")));
        assert!(!same_place(one.path(), other.path()));
        let mut upper = one.path().as_os_str().to_string_lossy().into_owned();
        upper.make_ascii_uppercase();
        assert!(same_place(one.path(), Path::new(&upper)), "{upper}");
    }

    /// What a subscriber of the child below writes, kept to be read.
    #[derive(Clone, Default)]
    struct Kept(std::sync::Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Kept {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// The folder is read once a process, so this runs a child of its own
    /// with the variable set; there too that it is said of one folder once.
    #[test]
    fn the_save_folder_is_known_to_be_the_one_read_from() {
        const FOLDER: &str = "LEONIDA_SHADER_REPLACE_TEST_SAME";
        let read = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        if std::env::var_os(FOLDER).is_none() {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "shader_replace::tests::the_save_folder_is_known_to_be_the_one_read_from",
                    "--nocapture",
                ])
                .env(FOLDER, read.path())
                .env("LEONIDA_SHADER_REPLACE", read.path())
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
            return;
        }
        // The child: its folder is the one it was given, written with a dot.
        let read = PathBuf::from(std::env::var_os(FOLDER).unwrap());
        let kept = Kept::default();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::WARN)
            .without_time()
            .with_ansi(false)
            .with_writer({
                let kept = kept.clone();
                move || kept.clone()
            })
            .finish();
        let _on = tracing::subscriber::set_default(subscriber);
        assert!(same_folder(&read.join(".")));
        assert!(same_folder(&read));
        assert!(!same_folder(elsewhere.path()));
        drop(_on);
        let said = String::from_utf8_lossy(&kept.0.lock().unwrap()).into_owned();
        assert_eq!(said.matches("name one folder").count(), 1, "{said}");
    }

    /// A compute program's file made by hand, so that no `dxc.exe` is needed
    /// to have one: a container as `dxc.exe` leaves it (its digest is the one
    /// D3D12 checks) of a `DXIL` part that is seven bytes of no program, and
    /// of the `PSV0` of a program of [`GROUP`]: 52 bytes of runtime info, the
    /// kind at its 24th byte and the group from its 36th.
    const SEALED: [u8; 119] = [
        0x44, 0x58, 0x42, 0x43, 0x2b, 0xa6, 0xf5, 0xc1, 0xd0, 0x91, 0xcb, 0xbb, 0xff, 0xb1, 0x53,
        0x51, 0xe6, 0x80, 0xe0, 0xed, 0x01, 0x00, 0x00, 0x00, 0x77, 0x00, 0x00, 0x00, 0x02, 0x00,
        0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x37, 0x00, 0x00, 0x00, 0x44, 0x58, 0x49, 0x4c, 0x07,
        0x00, 0x00, 0x00, 0x6e, 0x6f, 0x74, 0x68, 0x69, 0x6e, 0x67, 0x50, 0x53, 0x56, 0x30, 0x38,
        0x00, 0x00, 0x00, 0x34, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0x00,
        0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    /// The validator is loaded once a process, so this runs a child of its
    /// own, told of a `dxil.dll` that is not there: a file that fits is
    /// still not used, and the refusal says where one is named.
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
        // It fits, as the loader itself asks; so nothing else keeps it from the validator.
        assert_eq!(
            replace::check(
                &SEALED,
                Program {
                    kind: Kind::Compute,
                    group: Some(GROUP)
                }
            ),
            Ok(())
        );
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), &SEALED);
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
