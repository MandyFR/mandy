//! A program of the player's own in place of a translated one
//! (`LEONIDA_SHADER_REPLACE`, read by `leonida-gpu`): what the file must be
//! for its code to be used.
//!
//! The file is a DXBC container as `dxc.exe` writes it ([`crate::dxbc`]).
//! Only the code changes. What the program is bound to and how it is
//! dispatched stay the translation's, so a file is refused ([`Refusal`])
//! unless:
//!
//! - its digest is the one its bytes give, the hash D3D12 checks too
//!   (`emit::container_hash`), and it is the container and nothing else: no
//!   byte past its end;
//! - it has one `DXIL` part, not empty, and no `ACCC` part, code of another
//!   kind;
//! - it has no `RTS0` part: the root signature is made from the
//!   translation's bindings, and one written into the file says others. (A
//!   file made from source with a `[RootSignature]` attribute has one.);
//! - it has one `PSV0` part whose shader kind is the stage's ([`Kind`]) and,
//!   for a compute program, whose thread group is the console program's
//!   ([`Program::group`]): the host is told how many groups to run by it.
//!
//! `PSV0` is as `DxilPipelineStateValidation.h` lays it out (public,
//! microsoft/DirectXShaderCompiler): a `u32` with the size of the runtime
//! info, then the info. "Versioning is additive and based on size": with
//! validator 1.0 the info is 24 bytes and names no stage, from 1.1 it is 36
//! and does, from 1.6 it is 48 or more and carries the thread group. What
//! the `dxc.exe` of Windows SDK 10.0.26100 makes was read for this: 52 bytes
//! by default, 36 with `-validator-version 1.1` or `1.5`.
//!
//! Not said here: that the program reads the registers the root signature
//! binds and writes what the next stage reads, and that its DXIL is valid.
//! `dxil.dll` says the last (`leonida-gpu`).

use crate::ShaderError;
use crate::dxbc::{Container, FourCC, u32_at};
use crate::emit::container_hash;

/// The most a file may be.
pub const MOST: usize = 64 << 20;

/// A stage as the `PSV0` part names it (`PSVShaderKind`); the values are the
/// part's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pixel = 0,
    Vertex = 1,
    Geometry = 2,
    Hull = 3,
    Domain = 4,
    Compute = 5,
    Mesh = 13,
    Amplification = 14,
}

impl Kind {
    /// Every stage a program of the translation's has.
    const ALL: [Self; 8] = [
        Self::Pixel,
        Self::Vertex,
        Self::Geometry,
        Self::Hull,
        Self::Domain,
        Self::Compute,
        Self::Mesh,
        Self::Amplification,
    ];

    /// The kind of the stage `stage`, as `leonida-gpu` names a shader by and
    /// `LEONIDA_SHADER_SAVE` its files (`<hash>.<stage>.dxil`).
    pub fn of_stage(stage: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == stage)
    }

    /// The stage's word, as [`Self::of_stage`] reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Pixel => "pixel",
            Self::Vertex => "vertex",
            Self::Geometry => "geometry",
            Self::Hull => "hull",
            Self::Domain => "domain",
            Self::Compute => "compute",
            Self::Mesh => "mesh",
            Self::Amplification => "amplification",
        }
    }
}

/// The stage a `PSV0` shader kind names: one a program of the translation's
/// has ([`Kind::name`]), else one only a file can have.
pub fn stage_name(kind: u8) -> &'static str {
    if let Some(kind) = Kind::ALL.into_iter().find(|k| *k as u8 == kind) {
        return kind.name();
    }
    match kind {
        6 => "library",
        7 => "ray generation",
        8 => "intersection",
        9 => "any hit",
        10 => "closest hit",
        11 => "miss",
        12 => "callable",
        15 => "node",
        _ => "no known",
    }
}

/// What the program a file would replace is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Program {
    pub kind: Kind,
    /// A compute program's threads in a group: the dispatch is sized by them.
    pub group: Option<[u32; 3]>,
}

/// Why a file is not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// More than [`MOST`] bytes.
    TooLarge,
    NotDxbc,
    /// A container whose parts do not lie in it.
    Malformed(String),
    /// The digest in the header is not the one the bytes give.
    Digest,
    /// No `DXIL` part, or an empty one.
    NoCode,
    CodeTwice,
    /// An `ACCC` part: code of another kind, beside the `DXIL`.
    OtherCode,
    /// An `RTS0` part: a root signature of the file's own.
    RootSignature,
    /// No `PSV0` part; a library has none.
    NoPsv0,
    Psv0Twice,
    /// `PSV0` names no stage (validator 1.0).
    NoStage,
    OtherStage {
        found: u8,
        wanted: Kind,
    },
    /// `PSV0` names no thread group (a validator older than 1.6).
    NoGroup,
    OtherGroup {
        found: [u32; 3],
        wanted: [u32; 3],
    },
}

impl std::fmt::Display for Refusal {
    /// A clause for the log, after "not used: ".
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let group = |g: [u32; 3]| format!("{}x{}x{}", g[0], g[1], g[2]);
        match self {
            Self::TooLarge => write!(f, "more than {} MiB", MOST >> 20),
            Self::NotDxbc => write!(f, "not a DXBC container"),
            Self::Malformed(why) => write!(f, "{why}"),
            Self::Digest => write!(f, "a digest that is not the one its bytes give"),
            Self::NoCode => write!(f, "no DXIL part, or an empty one"),
            Self::CodeTwice => write!(f, "more than one DXIL part"),
            Self::OtherCode => write!(f, "an ACCC part, code of another kind beside the DXIL"),
            Self::RootSignature => write!(
                f,
                "an RTS0 part, a root signature of its own: the root signature is the translation's (compile the source without a [RootSignature] attribute)"
            ),
            Self::NoPsv0 => write!(
                f,
                "no PSV0 part; a library has none (compile the entry alone, -T <stage>_6_x)"
            ),
            Self::Psv0Twice => write!(f, "more than one PSV0 part"),
            Self::NoStage => write!(
                f,
                "a PSV0 that names no stage (validator 1.0; compile with -validator-version 1.1 or later)"
            ),
            Self::OtherStage { found, wanted } => {
                write!(
                    f,
                    "a {} program's, and a {} program's is wanted",
                    stage_name(*found),
                    wanted.name()
                )
            }
            Self::NoGroup => write!(
                f,
                "a PSV0 that names no thread group (a validator older than 1.6; compile with -validator-version 1.6 or later)"
            ),
            Self::OtherGroup { found, wanted } => write!(
                f,
                "the thread group {}, and the console program's is {}",
                group(*found),
                group(*wanted)
            ),
        }
    }
}

/// Whether the file `bytes` is may give its code to the program `program`:
/// [`Err`] with why not.
pub fn check(bytes: &[u8], program: Program) -> Result<(), Refusal> {
    if bytes.len() > MOST {
        return Err(Refusal::TooLarge);
    }
    let container = Container::parse(bytes).map_err(|e| match e {
        ShaderError::NotDxbc => Refusal::NotDxbc,
        e => Refusal::Malformed(e.to_string()),
    })?;
    // From the version fields to the end of the container, as `dxc.exe` hashes it.
    let end = u32_at(bytes, 0x18).map_err(|e| Refusal::Malformed(e.to_string()))? as usize;
    if end != bytes.len() {
        return Err(Refusal::Malformed("bytes past the container's end".into()));
    }
    if container.digest != container_hash(&bytes[20..end]) {
        return Err(Refusal::Digest);
    }
    let code = one(&container, FourCC::DXIL).map_err(|n| match n {
        0 => Refusal::NoCode,
        _ => Refusal::CodeTwice,
    })?;
    if code.is_empty() {
        return Err(Refusal::NoCode);
    }
    if container.part(FourCC::ACCC).is_some() {
        return Err(Refusal::OtherCode);
    }
    if container.part(FourCC::RTS0).is_some() {
        return Err(Refusal::RootSignature);
    }
    let psv = one(&container, FourCC::PSV0).map_err(|n| match n {
        0 => Refusal::NoPsv0,
        _ => Refusal::Psv0Twice,
    })?;
    // The runtime info: as many bytes as its first word says, from the fifth.
    let size = u32_at(psv, 0).map_err(|e| Refusal::Malformed(format!("PSV0: {e}")))? as usize;
    let info = psv
        .get(4..)
        .and_then(|rest| rest.get(..size))
        .ok_or_else(|| {
            Refusal::Malformed("PSV0: its runtime info does not fit in the part".into())
        })?;
    // `PSVRuntimeInfo1::ShaderStage`.
    let found = info.get(24).copied().ok_or(Refusal::NoStage)?;
    if found != program.kind as u8 {
        return Err(Refusal::OtherStage {
            found,
            wanted: program.kind,
        });
    }
    if let Some(wanted) = program.group {
        // `PSVRuntimeInfo2::NumThreadsX/Y/Z`.
        let words = info.get(36..48).ok_or(Refusal::NoGroup)?.as_chunks::<4>().0;
        let found = std::array::from_fn::<_, 3, _>(|k| u32::from_le_bytes(words[k]));
        if found != wanted {
            return Err(Refusal::OtherGroup { found, wanted });
        }
    }
    Ok(())
}

/// The one part `fourcc` names; [`Err`] with how many there are when not one.
fn one<'a>(container: &Container<'a>, fourcc: FourCC) -> Result<&'a [u8], usize> {
    let mut found = container.parts.iter().filter(|p| p.fourcc == fourcc);
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one.data),
        (None, _) => Err(0),
        (Some(_), Some(_)) => Err(2 + found.count()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxbc::build;

    const PIXEL: Program = Program {
        kind: Kind::Pixel,
        group: None,
    };
    const GROUP: [u32; 3] = [64, 2, 1];
    const COMPUTE: Program = Program {
        kind: Kind::Compute,
        group: Some(GROUP),
    };

    /// A `PSV0` part: `size` bytes of runtime info, the shader kind at its
    /// 24th byte and the thread group from its 36th, as the validator of 1.6
    /// has `dxc.exe` write it.
    fn psv(kind: u8, group: [u32; 3], size: usize) -> Vec<u8> {
        let mut info = [0u8; 52];
        info[24] = kind;
        for (k, n) in group.into_iter().enumerate() {
            info[36 + 4 * k..40 + 4 * k].copy_from_slice(&n.to_le_bytes());
        }
        let mut part = (size as u32).to_le_bytes().to_vec();
        part.extend_from_slice(&info[..size]);
        part
    }

    /// A container of these parts with its digest right, as `dxc.exe` leaves one.
    fn sealed(parts: &[(FourCC, &[u8])]) -> Vec<u8> {
        let mut bytes = build(parts);
        let digest = container_hash(&bytes[20..]);
        bytes[4..20].copy_from_slice(&digest);
        bytes
    }

    /// A compute program's file that is taken.
    fn good() -> Vec<u8> {
        sealed(&[
            (FourCC::SFI0, &[0; 8]),
            (FourCC::PSV0, &psv(5, GROUP, 52)),
            (FourCC::HASH, &[0; 20]),
            (FourCC::DXIL, b"code"),
        ])
    }

    #[test]
    fn a_well_made_file_is_taken() {
        assert_eq!(check(&good(), COMPUTE), Ok(()));
    }

    #[test]
    fn the_digest_is_held_to_the_bytes() {
        let mut changed = good();
        let last = changed.len() - 1;
        changed[last] ^= 1;
        assert_eq!(check(&changed, COMPUTE), Err(Refusal::Digest));
        let mut zero = good();
        zero[4..20].fill(0);
        assert_eq!(check(&zero, COMPUTE), Err(Refusal::Digest));
    }

    #[test]
    fn a_file_with_bytes_past_the_container_is_refused() {
        let mut extra = good();
        extra.push(0);
        assert_eq!(
            check(&extra, COMPUTE),
            Err(Refusal::Malformed("bytes past the container's end".into()))
        );
    }

    #[test]
    fn not_a_container_is_refused() {
        assert_eq!(check(b"nope", COMPUTE), Err(Refusal::NotDxbc));
        let mut cut = good();
        cut.truncate(cut.len() - 1);
        assert!(matches!(check(&cut, COMPUTE), Err(Refusal::Malformed(_))));
    }

    #[test]
    fn a_file_too_large_is_refused() {
        assert_eq!(check(&vec![0; MOST + 1], COMPUTE), Err(Refusal::TooLarge));
    }

    #[test]
    fn a_file_without_code_is_refused() {
        let without = sealed(&[(FourCC::PSV0, &psv(5, GROUP, 52))]);
        assert_eq!(check(&without, COMPUTE), Err(Refusal::NoCode));
        let empty = sealed(&[(FourCC::PSV0, &psv(5, GROUP, 52)), (FourCC::DXIL, b"")]);
        assert_eq!(check(&empty, COMPUTE), Err(Refusal::NoCode));
        let twice = sealed(&[
            (FourCC::DXIL, b"one"),
            (FourCC::PSV0, &psv(5, GROUP, 52)),
            (FourCC::DXIL, b"two"),
        ]);
        assert_eq!(check(&twice, COMPUTE), Err(Refusal::CodeTwice));
    }

    #[test]
    fn a_file_with_code_of_another_kind_is_refused() {
        let both = sealed(&[
            (FourCC::DXIL, b"code"),
            (FourCC::ACCC, b"native"),
            (FourCC::PSV0, &psv(5, GROUP, 52)),
        ]);
        assert_eq!(check(&both, COMPUTE), Err(Refusal::OtherCode));
    }

    #[test]
    fn a_root_signature_in_the_file_is_refused() {
        let signed = sealed(&[
            (FourCC::DXIL, b"code"),
            (FourCC::RTS0, &[0; 8]),
            (FourCC::PSV0, &psv(5, GROUP, 52)),
        ]);
        assert_eq!(check(&signed, COMPUTE), Err(Refusal::RootSignature));
    }

    #[test]
    fn a_file_without_a_psv0_is_refused() {
        let none = sealed(&[(FourCC::DXIL, b"code")]);
        assert_eq!(check(&none, COMPUTE), Err(Refusal::NoPsv0));
        let twice = sealed(&[
            (FourCC::DXIL, b"code"),
            (FourCC::PSV0, &psv(5, GROUP, 52)),
            (FourCC::PSV0, &psv(5, GROUP, 52)),
        ]);
        assert_eq!(check(&twice, COMPUTE), Err(Refusal::Psv0Twice));
    }

    #[test]
    fn a_psv0_that_fits_no_info_is_refused() {
        let none = sealed(&[(FourCC::DXIL, b"code"), (FourCC::PSV0, b"")]);
        assert!(matches!(check(&none, COMPUTE), Err(Refusal::Malformed(_))));
        let short = sealed(&[
            (FourCC::DXIL, b"code"),
            (FourCC::PSV0, &psv(5, GROUP, 52)[..4 + 36]),
        ]);
        assert!(matches!(check(&short, COMPUTE), Err(Refusal::Malformed(_))));
    }

    #[test]
    fn a_psv0_that_names_no_stage_is_refused() {
        for size in [16, 24] {
            let old = sealed(&[
                (FourCC::DXIL, b"code"),
                (FourCC::PSV0, &psv(5, GROUP, size)),
            ]);
            assert_eq!(
                check(&old, COMPUTE),
                Err(Refusal::NoStage),
                "info of {size} bytes"
            );
        }
    }

    #[test]
    fn a_psv0_of_another_stage_is_refused() {
        let pixel = sealed(&[(FourCC::DXIL, b"code"), (FourCC::PSV0, &psv(0, [0; 3], 52))]);
        assert_eq!(
            check(&pixel, COMPUTE),
            Err(Refusal::OtherStage {
                found: 0,
                wanted: Kind::Compute
            })
        );
        assert_eq!(check(&pixel, PIXEL), Ok(()));
        let library = sealed(&[(FourCC::DXIL, b"code"), (FourCC::PSV0, &psv(6, [0; 3], 52))]);
        assert_eq!(
            check(&library, PIXEL),
            Err(Refusal::OtherStage {
                found: 6,
                wanted: Kind::Pixel
            })
        );
    }

    #[test]
    fn a_compute_program_is_held_to_its_thread_group() {
        let other = sealed(&[
            (FourCC::DXIL, b"code"),
            (FourCC::PSV0, &psv(5, [8, 8, 1], 52)),
        ]);
        assert_eq!(
            check(&other, COMPUTE),
            Err(Refusal::OtherGroup {
                found: [8, 8, 1],
                wanted: GROUP
            })
        );
        // A validator from 1.1 to 1.5 writes no thread group to hold it to.
        let old = sealed(&[(FourCC::DXIL, b"code"), (FourCC::PSV0, &psv(5, GROUP, 36))]);
        assert_eq!(check(&old, COMPUTE), Err(Refusal::NoGroup));
        let loose = Program {
            group: None,
            ..COMPUTE
        };
        assert_eq!(check(&old, loose), Ok(()));
        // Another stage is not asked for one.
        let pixel = sealed(&[(FourCC::DXIL, b"code"), (FourCC::PSV0, &psv(0, [0; 3], 36))]);
        assert_eq!(check(&pixel, PIXEL), Ok(()));
    }

    #[test]
    fn the_stage_words_are_the_ones_shaders_are_named_by() {
        for kind in Kind::ALL {
            assert_eq!(Kind::of_stage(kind.name()), Some(kind));
            assert_eq!(stage_name(kind as u8), kind.name());
        }
        assert_eq!(Kind::of_stage("raygeneration"), None);
        assert_eq!(stage_name(6), "library");
        assert_eq!(stage_name(255), "no known");
    }

    #[test]
    fn every_refusal_says_what_to_do() {
        let said = |refusal: Refusal| refusal.to_string();
        assert!(said(Refusal::RootSignature).contains("[RootSignature]"));
        assert!(said(Refusal::NoPsv0).contains("library"));
        assert!(said(Refusal::NoStage).contains("-validator-version 1.1"));
        assert!(said(Refusal::NoGroup).contains("-validator-version 1.6"));
        let other = said(Refusal::OtherGroup {
            found: [8, 8, 1],
            wanted: GROUP,
        });
        assert!(
            other.contains("8x8x1") && other.contains("64x2x1"),
            "{other}"
        );
        let other = said(Refusal::OtherStage {
            found: 0,
            wanted: Kind::Compute,
        });
        assert!(
            other.contains("pixel") && other.contains("compute"),
            "{other}"
        );
    }

    /// `dxil.dll` is asked only of what [`check`] took, which is a container.
    /// What it makes of one whose code is nothing: refused, not a fault.
    /// Without a `dxil.dll` to ask, left out, and said so in the test's output.
    #[cfg(windows)]
    #[test]
    fn dxil_dll_refuses_a_container_whose_code_is_nothing() {
        use crate::emit::validator::Validator;
        let Ok(mut validator) = Validator::load(Validator::default_path().as_deref()) else {
            eprintln!("no dxil.dll; check skipped");
            return;
        };
        let mut wrapper = 0x0B17_C0DEu32.to_le_bytes().to_vec();
        wrapper.extend([0; 60]);
        for code in [vec![0x41; 64], wrapper] {
            let mut file = sealed(&[(FourCC::PSV0, &psv(5, GROUP, 52)), (FourCC::DXIL, &code)]);
            assert_eq!(
                check(&file, COMPUTE),
                Ok(()),
                "a container, and nothing else is wrong with it"
            );
            assert!(
                validator.validate(&mut file).is_err(),
                "dxil.dll took a container whose code is nothing"
            );
        }
    }
}

/// What `dxc.exe` makes, read as it lays it out. Without a `dxc.exe` to ask
/// (`LEONIDA_PC_DXC`, else the newest Windows SDK's) each is left out.
#[cfg(all(test, windows))]
mod dxc_tests {
    use super::*;
    use std::path::PathBuf;

    const COMPUTE: &str = "RWStructuredBuffer<uint> out_ : register(u0);
[numthreads(64,2,1)]
void main(uint3 t : SV_GroupThreadID, uint3 g : SV_GroupID) {
    out_[g.x * 128 + t.y * 64 + t.x] = t.x;
}";
    const WITH_SIGNATURE: &str = "#define RS \"RootFlags(0), UAV(u0)\"
RWStructuredBuffer<uint> out_ : register(u0);
[RootSignature(RS)]
[numthreads(8,8,1)]
void main(uint3 t : SV_GroupThreadID) {
    out_[t.x] = t.x;
}";
    const PIXEL: &str =
        "float4 main(float4 pos : SV_Position, float2 uv : TEXCOORD0) : SV_Target { return pos; }";
    const MESH: &str = "struct V { float4 pos : SV_Position; };
[outputtopology(\"triangle\")]
[numthreads(32,1,1)]
void main(uint3 t : SV_GroupThreadID, out vertices V v[3], out indices uint3 tri[1]) {
    SetMeshOutputCounts(3, 1);
    v[t.x].pos = float4(t.x, 0, 0, 1);
    tri[0] = uint3(0, 1, 2);
}";
    const GROUP: [u32; 3] = [64, 2, 1];
    const COMPUTE_PROGRAM: Program = Program {
        kind: Kind::Compute,
        group: Some(GROUP),
    };

    /// A folder for what is made, gone after the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("leonida-replace-test-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The PC's `dxc.exe`: `LEONIDA_PC_DXC`, else the newest Windows SDK's,
    /// beside its `dxil.dll`.
    fn dxc() -> Option<PathBuf> {
        let dxc = match std::env::var_os("LEONIDA_PC_DXC") {
            Some(path) => PathBuf::from(path),
            None => crate::emit::validator::Validator::default_path()?.with_file_name("dxc.exe"),
        };
        dxc.exists().then_some(dxc)
    }

    /// What `dxc.exe` makes of `source` for the target `profile`, with `more`
    /// said to it; `None` without a `dxc.exe` to ask.
    fn made(folder: &Folder, source: &str, profile: &str, more: &[&str]) -> Option<Vec<u8>> {
        Some(crate::emit::test_programs::dxc_made(
            &dxc()?,
            &folder.0,
            source,
            profile,
            more,
        ))
    }

    #[test]
    fn a_compute_program_dxc_makes_for_the_translation_is_taken() {
        let folder = Folder::new();
        let Some(file) = made(&folder, COMPUTE, "cs_6_0", &[]) else {
            return;
        };
        assert_eq!(check(&file, COMPUTE_PROGRAM), Ok(()));
        let other = Program {
            group: Some([1, 1, 1]),
            ..COMPUTE_PROGRAM
        };
        assert_eq!(
            check(&file, other),
            Err(Refusal::OtherGroup {
                found: GROUP,
                wanted: [1, 1, 1]
            })
        );
    }

    #[test]
    fn a_file_dxc_makes_for_another_stage_is_refused() {
        let folder = Folder::new();
        let Some(pixel) = made(&folder, PIXEL, "ps_6_0", &[]) else {
            return;
        };
        assert_eq!(
            check(&pixel, COMPUTE_PROGRAM),
            Err(Refusal::OtherStage {
                found: 0,
                wanted: Kind::Compute
            })
        );
        let mesh = Program {
            kind: Kind::Mesh,
            group: None,
        };
        let Some(ms) = made(&folder, MESH, "ms_6_5", &[]) else {
            return;
        };
        assert_eq!(check(&ms, mesh), Ok(()));
    }

    #[test]
    fn a_file_dxc_makes_with_a_root_signature_is_refused() {
        let folder = Folder::new();
        let Some(file) = made(&folder, WITH_SIGNATURE, "cs_6_0", &[]) else {
            return;
        };
        assert_eq!(check(&file, COMPUTE_PROGRAM), Err(Refusal::RootSignature));
    }

    #[test]
    fn a_file_dxc_makes_with_an_older_validator_names_no_thread_group() {
        let folder = Folder::new();
        let Some(old) = made(&folder, COMPUTE, "cs_6_0", &["-validator-version", "1.5"]) else {
            return;
        };
        assert_eq!(check(&old, COMPUTE_PROGRAM), Err(Refusal::NoGroup));
    }

    #[test]
    fn a_library_dxc_makes_is_refused() {
        let folder = Folder::new();
        let Some(library) = made(&folder, MESH, "lib_6_5", &[]) else {
            return;
        };
        let mesh = Program {
            kind: Kind::Mesh,
            group: None,
        };
        assert_eq!(check(&library, mesh), Err(Refusal::NoPsv0));
    }
}
