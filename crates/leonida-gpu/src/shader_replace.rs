//! Our own compiled shaders in place of the translator's output, chosen by
//! the title program's hash (the binding contract: `shaders/replace/README.md`).
//!
//! The folder ([`folder`]) is `shader-replace` beside the executable (a
//! release's layout), else the build tree's `target\shader-replace` when the
//! executable is in `target\<profile>\`; `LEONIDA_SHADER_REPLACE=<folder>`
//! names another, and `LEONIDA_SHADER_REPLACE=0` (`off`, `none`) reads none:
//! every shader is then the translation's, as it is when no such folder
//! exists. `leonida run` and `translate` stop at their start when the folder
//! named cannot be read ([`open`]): the programs the layer runs are those with
//! their replacements.
//!
//! Some files of a folder are never used: those of a retired replacement
//! ([`RETIRED`]), those of the local shadow atlas's programs in a folder
//! without [`ATLAS_MARK`] (an older package's, written for the atlas's older
//! layout: [`OLD_SHADOW_ATLAS`]), and those the host cannot run
//! ([`host_allows`]).
//!
//! The folder holds `<hash>.<stage>.dxil`: the 16 hex digits the layer
//! prints for a program, and `vertex`, `pixel`, `compute` or `mesh`. Only
//! the code is replaced: the translation still runs (or comes from the
//! shader cache, which therefore never holds a replacement) and its
//! [`HostShader`] is kept, its `dxil` swapped for the file's bytes. So a
//! replacement binds a subset of what the translation binds; that is
//! checked against the container's `PSV0` at the program's first use.
//!
//! The folder is read once per process, at [`open`]; every file is checked
//! then and a file that is not a usable container is refused with one
//! line. A refused file, or a replacement whose bindings the host does not
//! declare, leaves the translation in place, as does one whose program uses
//! native 16-bit types (`float16_t`, `SFI0`) on a host device without native
//! 16-bit shader operations ([`device_refusal`]).
//!
//! Beside a container, `<hash>.<stage>.views` declares the structure views
//! the replacement traces with ray queries ([`View`]): what the translation
//! of a program in `sites::TABLE` declares when its walk is substituted, for
//! a program whose walk is not. [`apply`] adds them to the translation's
//! interface. A view declared with `positions` also has its top level's
//! instance array and the pool of the triangles' positions (`crate::rt`) and
//! the counters (`u252`) bound, for the replacement's position reads. A
//! `heap` line says the replacement also traces structures it picks from the
//! view heap by index, which the layer shows in their slots (`crate::rt`
//! "heap slots").
//!
//! A program that does not translate has no interface to take. Its
//! replacement comes with `<hash>.<stage>.interface` ([`Interface`]): the
//! interface is made from the console's layout and that file
//! ([`without_translation`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use leonida_shader::emit::sites::{RTAS_VIEWS, SLOT_RT_COUNTS, SLOT_RTAS, USER_RTAS, is_rtas_slot};
use leonida_shader::emit::{
    HostShader, ROOT_CBV_SPACE, SAMPLER_SPACE, SLOT_SHIFTS, SLOT_STRIDES, SLOT_TABLES, StaticSampler, USER_DATA_SPACE,
    USER_GROUP_BASE, UserData,
};
use leonida_shader::{Container, DxilProgram, FourCC, HwStage, NativeProgram, ResourceType, RootType, ShaderKind};

/// The stages a replacement can be for, as the layer names them.
const STAGES: [(&str, ShaderKind); 4] = [
    ("vertex", ShaderKind::Vertex),
    ("pixel", ShaderKind::Pixel),
    ("compute", ShaderKind::Compute),
    ("mesh", ShaderKind::Mesh),
];

/// The layer's name of a translated program's stage.
pub fn stage_name(stage: HwStage) -> Option<&'static str> {
    match stage {
        HwStage::Vs => Some("vertex"),
        HwStage::Ps => Some("pixel"),
        HwStage::Cs => Some("compute"),
        HwStage::Ms => Some("mesh"),
        _ => None,
    }
}

/// A resource bound by register, as `PSV0` lists it.
#[derive(Debug, Clone, Copy)]
struct Binding {
    /// PSV resource type: 1 sampler, 2 CBV, 3 to 5 SRV (typed, raw,
    /// structured), 6 to 9 UAV (the same, and structured with a counter).
    kind: u32,
    space: u32,
    lower: u32,
    upper: u32,
    /// Whether the resource is a `RaytracingAccelerationStructure` (DXIL
    /// resource kind 16, in the records of `PSV0` version 1 and later; a raw
    /// SRV by its type).
    structure: bool,
    /// DXIL's resource kind (the view's dimension), in the records of `PSV0` version 1 and later.
    resource_kind: Option<u32>,
}

impl Binding {
    /// Whether the binding is a view of the promoted table view shape `shape` ([`PromotedTable`]):
    /// a raw view (SRV type 4, UAV type 7) exactly for the raw shape, a typed one (3, 6) for the
    /// others, and the same dimension where the record gives one. (`PSV0` does not say whether a
    /// view is read as integers.)
    fn has_shape(&self, shape: u8) -> bool {
        let kind = shape & !SHAPE_INTEGER;
        let raw = matches!(self.kind, 4 | 7);
        raw == (kind == SHAPE_RAW) && self.resource_kind.is_none_or(|k| k == u32::from(kind))
    }
}

/// DXIL's resource kind of a `RaytracingAccelerationStructure`.
const KIND_STRUCTURE: u32 = 16;

/// A structure view a replacement declares: the host top level bound at
/// `t<SLOT_RTAS + k> space1` is the one the title's view names that begins
/// at dword `dword` of the descriptor table at root parameter `slot`, as the
/// translation of a substituted walk declares it (`emit::sites`: root SRV
/// `SLOT_RTAS + k` and a user-data dword of kind `USER_RTAS + k` naming the
/// table and dword, which the shader does not read).
///
/// With `positions` (the word after the dword): also the root UAVs
/// `u<SLOT_INSTANCES + k> space1`, the instance array of that top level,
/// `u<SLOT_POOL> space1`, the pool of the bottom levels' copies of their
/// triangles' positions, and `u<SLOT_RT_COUNTS> space1`, the counters the
/// replacement adds to (`crate::rt::POSITION_COUNTS_AT`), all read only but
/// the counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct View {
    k: u8,
    slot: u8,
    dword: u32,
    positions: bool,
}

impl std::fmt::Display for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (class, what) = match self.kind {
            4 if self.structure => ('t', "ray-tracing structure"),
            1 => ('s', "sampler"),
            2 => ('b', "constant buffer"),
            3 => ('t', "typed SRV"),
            4 => ('t', "raw SRV"),
            5 => ('t', "structured SRV"),
            6 => ('u', "typed UAV"),
            7 => ('u', "raw UAV"),
            8 => ('u', "structured UAV"),
            9 => ('u', "structured UAV with a counter"),
            _ => ('?', "resource of unknown type"),
        };
        write!(f, "{what} {class}{}", self.lower)?;
        if self.upper != self.lower {
            write!(f, "..{}", self.upper)?;
        }
        write!(f, " space{}", self.space)
    }
}

/// A compact key for the replacement filename's 16 hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ReplacementHash(u64);

impl ReplacementHash {
    fn parse(hash: &str) -> Option<Self> {
        if hash.len() != 16 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        u64::from_str_radix(hash, 16).ok().map(Self)
    }
}

/// A usable file of the folder.
struct File {
    path: PathBuf,
    /// The container, its digest set if the file's did not match.
    bytes: Vec<u8>,
    /// Whether the file's digest was wrong (zero: compiled without
    /// validation) and was set.
    digest_set: bool,
    bindings: Vec<Binding>,
    /// Its program uses native 16-bit types ([`uses_native_16bit`]).
    native_16bit: bool,
    /// The structure views its `.views` file declares (none without one).
    views: Vec<View>,
    /// Its `.views` file has a `heap` line: it picks structures from the view heap.
    heap: bool,
    /// Its `.interface` file, for a program that does not translate.
    interface: Option<Interface>,
    /// The bindings its `.cbvs`, `.srvs`, `.tsrvs` and `.tuavs` files declare ([`Promoted`]);
    /// none without them.
    promoted: Option<Promoted>,
    /// Same program and interface compiled for the 2M-slot descriptor heap.
    wide: Option<Box<File>>,
    /// Sidecar `-Od` build for drivers whose compiler OOMs on the `-O3` binary.
    od: Option<Box<File>>,
    /// The same source compiled with `LEONIDA_HLSL_COMMITTED_GUARD=0` (`committed-unguarded/`, its
    /// own `wide` beside it): the committed hit getters read as before the guard. Taken only
    /// when the variable turns the guard off ([`committed_guard`]).
    unguarded: Option<Box<File>>,
    /// The switches the source has of [`TITLE_FORMS`] and [`ASKED_FORMS`], and for each the same source compiled with
    /// it 0 (its folder there, its own `wide` and `od` beside it): the program without what we added to the title's. The
    /// first whose switch is off is taken ([`takes_its_own`]).
    title: Vec<(&'static str, Box<File>)>,
    /// The same source compiled without the `fast` flag ([`EXACT`]), which a Radeon takes under Windows
    /// ([`takes_exact`]); for the portable view heap alone.
    exact: Option<Box<File>>,
    /// The same source compiled so that the card is given sound rays alone ([`SOUND`], its own `wide` beside it), for the
    /// cards that take those ([`takes_sound_rays`]).
    sound: Option<Box<File>>,
    /// The same source compiled with rays that all miss ([`NO_RAYS`], its own `wide` beside it), for a card that has no ray
    /// queries. It declares no structure.
    no_rays: Option<Box<File>>,
}

/// The usable files of the folder, or why the folder was not read.
static FOLDER: OnceLock<Result<HashMap<(ReplacementHash, &'static str), File>, String>> =
    OnceLock::new();

/// Programs replaced; files refused (when the folder was read, or at a
/// program's first use); files whose program does not translate.
static REPLACED: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static UNTRANSLATED: AtomicU64 = AtomicU64::new(0);
/// Programs replaced without a translation (an interface from the layout and the file).
static WITHOUT: AtomicU64 = AtomicU64::new(0);

/// What the folder [`open`] read holds, taken just before [`read`]: every
/// file of it and of its variant folders, by name and bytes, not where the
/// folder is ([`folder_identity`]).
static READ_IDENTITY: OnceLock<[u8; 32]> = OnceLock::new();

/// The same of its builds without a switch that is off ([`title_identity`]), taken with it.
static TITLE_IDENTITY: OnceLock<[u8; 32]> = OnceLock::new();

/// The replacements of the folder that `LEONIDA_SHADER_REPLACE_SKIP` leaves out, sorted ([`leave_out`]).
static LEFT_OUT: OnceLock<Vec<(ReplacementHash, &'static str)>> = OnceLock::new();

/// Takes out of `files` the replacements of the programs `asked` names (`LEONIDA_SHADER_REPLACE_SKIP`): their hashes, with
/// anything but letters and digits between two. Those programs run as translated, in the form of any other. What was taken
/// out, sorted, and the words that name no program of the folder.
fn leave_out(
    files: &mut HashMap<(ReplacementHash, &'static str), File>,
    asked: &str,
) -> (Vec<(ReplacementHash, &'static str)>, Vec<String>) {
    let (mut out, mut unknown) = (Vec::new(), Vec::new());
    for word in asked.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        let hash = ReplacementHash::parse(&word.to_ascii_lowercase());
        let named: Vec<_> = files.keys().filter(|k| Some(k.0.0) == hash.map(|h| h.0)).copied().collect();
        if named.is_empty() {
            unknown.push(word.to_owned());
        }
        for key in named {
            files.remove(&key);
            out.push(key);
        }
    }
    out.sort_unstable_by_key(|k| (k.0.0, k.1));
    (out, unknown)
}

/// The same of the builds an Intel card takes ([`RAW_ATOMICS`]), whatever the card: the folder is read before there is one.
static TYPED_IDENTITY: OnceLock<[u8; 32]> = OnceLock::new();

/// The same of the builds a Radeon takes ([`EXACT`]).
static EXACT_IDENTITY: OnceLock<[u8; 32]> = OnceLock::new();

/// The same of the builds that give the card sound rays alone ([`SOUND`]).
static SOUND_IDENTITY: OnceLock<[u8; 32]> = OnceLock::new();

/// The same of the builds a card without ray queries takes ([`NO_RAYS`]).
static NO_RAYS_IDENTITY: OnceLock<[u8; 32]> = OnceLock::new();

/// The folder of mesh programs written by hand, in the replacements' one (`shaders/replace/meshes`): they are taken with
/// `LEONIDA_OWN_MESHES` alone.
const MESHES: &str = "meshes";

/// What [`MESHES`] holds, taken with [`READ_IDENTITY`] where the switch is on.
static MESHES_IDENTITY: OnceLock<[u8; 32]> = OnceLock::new();

/// What identifies the replacements this run uses, for the first start's id
/// (`pipeline::precompile::replacements`, which the first start's naming
/// takes): whether there are none (`LEONIDA_SHADER_REPLACE` unset or `0`, the
/// same id), whether and why the folder was not
/// read, and what it holds ([`READ_IDENTITY`]).
pub(crate) fn identity() -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(&[u8::from(folder().is_none())]);
    match FOLDER.get() {
        None => {
            hash.update(b"unopened");
        }
        Some(Err(why)) => {
            hash.update(b"unread");
            hash.update(why.as_bytes());
        }
        Some(Ok(_)) => {
            hash.update(b"read");
            hash.update(READ_IDENTITY.get().map_or(&[0u8; 32][..], |id| &id[..]));
            // Which build of the guarded sources is taken: the pipelines made from the other are not these.
            hash.update(&[u8::from(committed_guard())]);
            // The builds without a switch only where it is off: a change of one makes no other card go over its list.
            if TITLE_FORMS.iter().any(|(switch, _)| *switch != RAW_ATOMICS && !steady(switch)) {
                hash.update(TITLE_IDENTITY.get().map_or(&[0u8; 32][..], |id| &id[..]));
            }
            // Those left to their translation, likewise only where there are any.
            for (hash_of, stage) in LEFT_OUT.get().into_iter().flatten() {
                hash.update(&hash_of.0.to_le_bytes());
                hash.update(stage.as_bytes());
            }
            // The mesh programs only where they are asked for.
            if let Some(meshes) = MESHES_IDENTITY.get() {
                hash.update(meshes);
            }
            if !steady(RAW_ATOMICS) {
                hash.update(TYPED_IDENTITY.get().map_or(&[0u8; 32][..], |id| &id[..]));
            }
            // And those other makers' cards leave to their translation, on these alone: the bent cones were theirs too
            // before ([`NVIDIA_ONLY`]; the first of it never was), the sun's shadows a Radeon's.
            let host = Host::now();
            // (No widest wave: no device yet, and no maker known.)
            if host.max_wave != 0 && !host.nvidia {
                hash.update(&NVIDIA_ONLY[1].to_le_bytes());
            }
            if !sun_shadows_replaced(&host) {
                hash.update(&SUN_SHADOWS.to_le_bytes());
            }
            // And what a compiler does not get to the end of: its pipelines, kept out as bad, are made again.
            if host.tired_compiler {
                hash.update(&SUN_SHADOWS_IN_TWO.map(u64::to_le_bytes).concat());
            }
            // And the builds a Radeon takes, on it alone.
            if takes_exact(&host) {
                hash.update(EXACT_IDENTITY.get().map_or(&[0u8; 32][..], |id| &id[..]));
            }
            // And those that give it sound rays alone, on the cards that take them.
            if takes_sound_rays(&host) {
                hash.update(SOUND_IDENTITY.get().map_or(&[0u8; 32][..], |id| &id[..]));
            }
            // And those of a card without ray queries, likewise.
            if host.rays_miss {
                hash.update(NO_RAYS_IDENTITY.get().map_or(&[0u8; 32][..], |id| &id[..]));
            }
        }
    }
    *hash.finalize().as_bytes()
}

/// The folder's files and those of its variant folders ([`attach_variants`]),
/// each by its path in the folder and its bytes, in sorted order; a file that
/// does not read counts by its error's kind. Leonida (this base): not the
/// folder's own path: the same files moved elsewhere, or the folder named in
/// another spelling, name the pipelines' blobs as before. The builds without a switch of [`TITLE_FORMS`] have an
/// identity of their own ([`TITLE_IDENTITY`]).
fn folder_identity(dir: &Path) -> [u8; 32] {
    identity_of(
        dir,
        &[
            "",
            "heap-2097152",
            "nvidia-od",
            "nvidia-od/heap-2097152",
            "committed-unguarded",
            "committed-unguarded/heap-2097152",
        ],
    )
}

/// [`folder_identity`] of the builds without a switch of [`TITLE_FORMS`], those of the switches `on` says are off: the
/// ones this run takes.
fn title_identity(dir: &Path, on: impl Fn(&str) -> bool) -> [u8; 32] {
    let taken = TITLE_FORMS.iter().filter(|(switch, _)| !on(switch));
    let subs: Vec<String> = taken
        .flat_map(|(_, folder)| ["", "/heap-2097152", "/nvidia-od", "/nvidia-od/heap-2097152"].map(|sub| format!("{folder}{sub}")))
        .collect();
    identity_of(dir, &subs.iter().map(String::as_str).collect::<Vec<_>>())
}

/// [`folder_identity`] of the builds a Radeon takes ([`EXACT`]).
fn exact_identity(dir: &Path) -> [u8; 32] {
    let forms = TITLE_FORMS.iter().filter(|(switch, _)| *switch != RAW_ATOMICS).map(|(_, folder)| format!("{EXACT}/{folder}"));
    let subs: Vec<String> = std::iter::once(EXACT.to_owned()).chain(forms).collect();
    identity_of(dir, &subs.iter().map(String::as_str).collect::<Vec<_>>())
}

/// [`folder_identity`] of the builds that give the card sound rays alone ([`SOUND`]).
fn sound_identity(dir: &Path) -> [u8; 32] {
    let typed = TITLE_FORMS.iter().filter(|(switch, _)| *switch == RAW_ATOMICS).map(|(_, folder)| format!("/{folder}"));
    let within = std::iter::once(String::new()).chain(typed);
    let subs: Vec<String> = within.flat_map(|at| ["", "/heap-2097152"].map(|heap| format!("{SOUND}{at}{heap}"))).collect();
    identity_of(dir, &subs.iter().map(String::as_str).collect::<Vec<_>>())
}

/// [`folder_identity`] of the builds a card without ray queries takes ([`NO_RAYS`]).
fn no_rays_identity(dir: &Path) -> [u8; 32] {
    identity_of(dir, &[NO_RAYS, &format!("{NO_RAYS}/heap-2097152")])
}

/// [`folder_identity`] of the folders `subs` of `dir`.
fn identity_of(dir: &Path, subs: &[&str]) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    let mut part = |bytes: &[u8]| {
        hash.update(&(bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    for sub in subs {
        let at = if sub.is_empty() { dir.to_path_buf() } else { dir.join(sub) };
        let Ok(entries) = std::fs::read_dir(&at) else {
            part(format!("{sub}: none").as_bytes());
            continue;
        };
        let mut names: Vec<_> =
            entries.flatten().filter(|e| e.path().is_file()).map(|e| e.file_name()).collect();
        names.sort();
        part(format!("{sub}: {}", names.len()).as_bytes());
        for name in names {
            part(name.as_encoded_bytes());
            match std::fs::read(at.join(&name)) {
                Ok(bytes) if name == MADE_LIST => part(&without_typed(&bytes)),
                Ok(bytes) => part(&bytes),
                Err(e) => part(format!("unreadable: {:?}", e.kind()).as_bytes()),
            }
        }
    }
    *hash.finalize().as_bytes()
}

/// The list of what the build made ([`MADE_LIST`]) as every card's identity takes it: without the builds that are an
/// Intel card's alone ([`RAW_ATOMICS`]), a Radeon's ([`EXACT`]), an old card's ([`NO_RAYS`]), those that give a card sound rays
/// alone ([`SOUND`]), an option's ([`ASKED_FORMS`]) or a switch's ([`MESHES`]), for which nobody else is to go over their
/// pipelines again.
fn without_typed(list: &[u8]) -> Vec<u8> {
    let typed = TITLE_FORMS.iter().filter(|(switch, _)| *switch == RAW_ATOMICS);
    let folders: Vec<&str> = typed.chain(ASKED_FORMS).map(|(_, folder)| *folder).chain([EXACT, SOUND, NO_RAYS, MESHES]).collect();
    let within = |line: &[u8], folder: &str| line.strip_prefix(folder.as_bytes()).is_some_and(|rest| rest.starts_with(b"/"));
    let theirs = |line: &&[u8]| folders.iter().any(|folder| within(line, folder));
    list.split_inclusive(|&b| b == b'\n').filter(|line| !theirs(line)).collect::<Vec<_>>().concat()
}

/// The programs whose replacement in use picks structures from the view heap, by hash.
static HEAP: std::sync::Mutex<Vec<ReplacementHash>> = std::sync::Mutex::new(Vec::new());

/// What `<hash>.<stage>.interface` declares, one per line (`#` begins a comment):
/// - `user <index> group-base`: user-data dword `index` is the number of the first thread
///   group in x (`USER_GROUP_BASE`), which a dispatch in parts sets;
/// - `strides`: the root SRV `t<SLOT_STRIDES> space1`, the stride table of the view heap's
///   buffer views, which also has those views made ready for the dispatch;
/// - `sampler <n> <w0> <w1> <w2> <w3> [compare]`: the immediate sampler `s<n> space0`, the
///   console's four sampler words in hex (a comparison sampler with `compare`), `n` from 0
///   without gaps.
///
/// The rest of the interface is the console layout's (see [`without_translation`]).
#[derive(Debug, Clone, Default)]
struct Interface {
    group_base: Option<u32>,
    strides: bool,
    samplers: Vec<([u32; 4], bool)>,
}

/// The first register of a promoted root view: `b<PROMOTED_BASE + k> space1` for a constant
/// view, `t<PROMOTED_BASE + k> space1` for a buffer's bytes ([`Promoted`]). Every root view of
/// the translation's is below it (the title's root parameters) or one of ours from
/// `sites::SLOT_RTAS` on.
pub(crate) const PROMOTED_BASE: u8 = 128;

/// The register space of a replacement's one-descriptor table views ([`Promoted::tables`]).
pub(crate) const PROMOTED_TABLE_SPACE: u32 = 2;

/// The shape of a raw buffer view (DXIL's resource kind of a `ByteAddressBuffer`), and the bit
/// of a shape that says the view is read as integers ([`PromotedTable::shape`]).
pub(crate) const SHAPE_RAW: u8 = 11;
const SHAPE_INTEGER: u8 = 0x80;

/// The root SRVs one replacement may declare: `t128` to `t143`, a two-bit field each in the
/// dword of shifts.
const PROMOTED_SRVS: u8 = 16;

/// What a replacement binds beyond the translation's interface, by the files beside its
/// container (`<hash>.<stage>.cbvs`, `.srvs`, `.tsrvs`, `.tuavs`): views of the title's tables
/// bound by the host at each draw or dispatch, so that the code reads them without looking them
/// up in the table lists (`t<SLOT_TABLES>`). A replacement without those files has none, and no
/// translation has any.
///
/// Each file has one view a line (decimal numbers, `#` begins a comment), named by the title's
/// root parameter of its table and its entry there (a descriptor of 32 bytes):
/// - `.cbvs`: `<b> <table> <entry>`: the constant view, as the root CBV `b<b> space1` (b from
///   [`PROMOTED_BASE`]);
/// - `.srvs`: `<t> <table> <entry> <bytes>`: the bytes of the buffer view (the first `bytes` of
///   them, 16 to 65,536, past which the program reads nothing: no more are brought up to date for
///   it), as the raw root SRV `t<t> space1` (t from [`PROMOTED_BASE`], [`PROMOTED_SRVS`] at most);
/// - `.tsrvs`, `.tuavs`: `<t|u> <table> <entry> <shape>`: the view, as `t<t>` or `u<u>` in
///   [`PROMOTED_TABLE_SPACE`] (one descriptor of a table), the shape the program declares it
///   with ([`shape`]).
///
/// A root SRV is bound on 16 bytes, and a raw table view begins up to 12 bytes before the
/// title's (as every raw view of the heap: `leonida_shader::emit::SLOT_SHIFTS`): the program adds
/// those bytes, which it reads from one user-data dword (`shift <dword>` in any of `.srvs`,
/// `.tsrvs`, `.tuavs`; `leonida_shader::emit::USER_PROMOTED_SHIFTS`), two bits each, the bytes
/// over 4: root SRV `t<128 + k>` at field k (bits 2k and 2k + 1), raw table SRV `t<n>` at field
/// 15 - n, raw table UAV `u<n>` at field 15 - b - n, b one past the highest raw table SRV's
/// register (0 without one). The layout of another port's replacements, kept so that their
/// sources build unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Promoted {
    pub(crate) cbvs: Vec<PromotedRoot>,
    pub(crate) srvs: Vec<PromotedRoot>,
    /// The table SRVs, then the table UAVs, in their files' order.
    pub(crate) tables: Vec<PromotedTable>,
    /// The user-data dword of the shifts, where a raw view needs it.
    pub(crate) shift_dword: Option<u32>,
}

/// A root view of [`Promoted`]: its register, the title's root parameter of its table, its
/// entry there, and (an SRV's) the bytes the program reads at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PromotedRoot {
    pub(crate) reg: u8,
    pub(crate) table: u8,
    pub(crate) entry: u32,
    pub(crate) bytes: u32,
}

/// A table view of [`Promoted`]: its register (an unordered access view's with `uav`), the
/// title's root parameter of its table and its entry there, its shape ([`shape`]), and the field
/// of the dword of shifts it has (a raw view's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PromotedTable {
    pub(crate) reg: u8,
    pub(crate) uav: bool,
    pub(crate) table: u8,
    pub(crate) entry: u32,
    pub(crate) shape: u8,
    pub(crate) shift_field: Option<u8>,
}

impl PromotedTable {
    /// A raw buffer view.
    pub(crate) fn raw(&self) -> bool {
        self.shape & !SHAPE_INTEGER == SHAPE_RAW
    }
}

impl Promoted {
    /// Whether the dword of shifts is read: a root SRV or a raw table view.
    fn needs_shifts(&self) -> bool {
        !self.srvs.is_empty() || self.tables.iter().any(PromotedTable::raw)
    }

    /// The fields of the raw table views, and the checks of the whole: a dword of shifts where
    /// one is read, and no two views on one field.
    fn finish(&mut self) -> Result<(), String> {
        if self.needs_shifts() && self.shift_dword.is_none() {
            return Err("a root SRV or a raw table view, and no `shift <dword>` line".to_owned());
        }
        let srv_fields =
            self.tables.iter().filter(|t| !t.uav && t.raw()).map(|t| t.reg + 1).max().unwrap_or(0);
        let mut taken = [false; 16];
        for s in &self.srvs {
            taken[usize::from(s.reg - PROMOTED_BASE)] = true;
        }
        for t in self.tables.iter_mut().filter(|t| t.raw()) {
            let below = if t.uav { srv_fields } else { 0 };
            let field = 15u8.checked_sub(below).and_then(|f| f.checked_sub(t.reg)).ok_or_else(|| {
                format!("raw table view {}{} has no field of the dword of shifts", if t.uav { 'u' } else { 't' }, t.reg)
            })?;
            if std::mem::replace(&mut taken[usize::from(field)], true) {
                return Err(format!(
                    "raw table view {}{} and another view share field {field} of the dword of shifts",
                    if t.uav { 'u' } else { 't' },
                    t.reg
                ));
            }
            t.shift_field = Some(field);
        }
        Ok(())
    }

    /// Adds the lines of the file `ext` (`cbvs`, `srvs`, `tsrvs` or `tuavs`) of text `text`.
    fn read(&mut self, ext: &str, text: &str) -> Result<(), String> {
        let mut any = false;
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            let bad = |what: &str| format!("line {}: {what}", n + 1);
            let words: Vec<&str> = line.split_whitespace().collect();
            if let ["shift", dword] = words.as_slice() {
                if ext == "cbvs" {
                    return Err(bad("a `shift` line in a .cbvs file"));
                }
                let dword: u32 = dword.parse().map_err(|_| bad("a dword of shifts that is not a decimal number"))?;
                if dword >= 64 {
                    return Err(bad("a dword of shifts past the 64 a root signature holds"));
                }
                if self.shift_dword.is_some_and(|d| d != dword) {
                    return Err(bad("another dword of shifts than the files' before"));
                }
                self.shift_dword = Some(dword);
                continue;
            }
            let number = |at: usize, what: &str| -> Result<u32, String> {
                words.get(at).and_then(|w| w.parse().ok()).ok_or_else(|| bad(&format!("{what} is not a decimal number")))
            };
            let reg = number(0, "the register")?;
            let table = u8::try_from(number(1, "the root parameter")?).map_err(|_| bad("a root parameter past 255"))?;
            let entry = number(2, "the entry")?;
            match ext {
                "cbvs" | "srvs" => {
                    let wanted = if ext == "cbvs" { 3 } else { 4 };
                    if words.len() != wanted {
                        return Err(bad(&format!("not {wanted} numbers")));
                    }
                    let most = if ext == "cbvs" { u8::MAX - PROMOTED_BASE } else { PROMOTED_SRVS - 1 };
                    let reg = u8::try_from(reg)
                        .ok()
                        .filter(|r| r.checked_sub(PROMOTED_BASE).is_some_and(|k| k <= most))
                        .ok_or_else(|| bad(&format!("register {reg} out of {PROMOTED_BASE}..={}", PROMOTED_BASE + most)))?;
                    let bytes = if ext == "srvs" { number(3, "the bytes read")? } else { 0 };
                    if ext == "srvs" && !(16..=65_536).contains(&bytes) {
                        return Err(bad("bytes read out of 16..=65536"));
                    }
                    let list = if ext == "cbvs" { &mut self.cbvs } else { &mut self.srvs };
                    if list.iter().any(|v| v.reg == reg) {
                        return Err(bad(&format!("register {reg} declared twice")));
                    }
                    list.push(PromotedRoot { reg, table, entry, bytes });
                }
                _ => {
                    if words.len() != 4 {
                        return Err(bad("not a register, a root parameter, an entry and a shape"));
                    }
                    let uav = ext == "tuavs";
                    let reg = u8::try_from(reg).map_err(|_| bad("a register past 255"))?;
                    let shape = shape(words[3]).ok_or_else(|| bad(&format!("unknown shape `{}`", words[3])))?;
                    if self.tables.iter().any(|t| t.uav == uav && t.reg == reg) {
                        return Err(bad(&format!("register {reg} declared twice")));
                    }
                    self.tables.push(PromotedTable { reg, uav, table, entry, shape, shift_field: None });
                }
            }
            any = true;
        }
        if !any {
            return Err("it declares no view".to_owned());
        }
        Ok(())
    }
}

/// The shape a promoted table view's line names: DXIL's resource kind of the view the program
/// declares (`raw` a `ByteAddressBuffer`, `buf` a typed buffer, `tex1d` to `tex2darray` the
/// textures), [`SHAPE_INTEGER`] added for one read as integers (a `u` after the name).
fn shape(word: &str) -> Option<u8> {
    let (name, integer) = match word.strip_suffix('u') {
        Some(name) => (name, SHAPE_INTEGER),
        _ => (word, 0),
    };
    let kind = match name {
        "raw" if integer == 0 => SHAPE_RAW,
        "buf" => 10,
        "tex1d" => 1,
        "tex2d" => 2,
        "tex3d" => 4,
        "texcube" => 5,
        "tex1darray" => 6,
        "tex2darray" => 7,
        _ => return None,
    };
    Some(kind | integer)
}

/// The extensions of the files of a replacement's promoted bindings ([`Promoted`]), in the order
/// they are read (the table SRVs before the table UAVs, whose fields follow theirs).
const PROMOTED_FILES: [&str; 4] = ["cbvs", "srvs", "tsrvs", "tuavs"];

/// The promoted bindings of the replacement of program `hash` of `stage`, read beside it
/// ([`Promoted`]), if it is used and has any: what the host pipeline binds for it beside the
/// translation's interface (`pipeline::host`).
pub(crate) fn promoted(hash: &str, stage: &str) -> Option<&'static Promoted> {
    entry(hash, stage).and_then(|f| f.promoted.as_ref())
}

fn entry(hash: &str, stage: &str) -> Option<&'static File> {
    let stage = STAGES.iter().find(|s| s.0 == stage)?.0;
    let hash = ReplacementHash::parse(hash)?;
    let file = files().get(&(hash, stage))?;
    (host_allows(hash.0, stage, &Host::now()) && !left_to_translation(hash.0, Left::now()) && !has_second_way(hash.0))
        .then_some(file)
}

/// Whether the folder has a file for program `hash` of `stage`, used on this host or left to the translation
/// (`LEONIDA_SHADER_REPLACE_SKIP`, [`host_allows`]): a pipeline of it that `warm-bad.txt` lists may have ended its process
/// with that file, now or in a version that used it here (`crate::pipeline::fallback`).
pub(crate) fn in_folder(hash: &str, stage: &str) -> bool {
    let (Some(Ok(files)), Some(hash)) = (FOLDER.get(), ReplacementHash::parse(hash)) else { return false };
    let left_out = LEFT_OUT.get().into_iter().flatten().any(|k| k.0 == hash && k.1 == stage);
    left_out || files.keys().any(|k| k.0 == hash && k.1 == stage)
}

/// Whether program `hash` runs as its translation because the player asked, at the start, for the reflections as their
/// rays gave them: its second translation (`leonida_shader::emit::raw_reflections::PROGRAMS`) stands beside that, and
/// the hand-written one has none.
fn has_second_way(hash: u64) -> bool {
    use leonida_shader::emit::raw_reflections;
    raw_reflections::from_the_start() && raw_reflections::PROGRAMS.contains(&hash)
}

/// What the raw reflections asked for at the start change of the replacements ([`has_second_way`], [`ASKED_FORMS`]):
/// the programs set aside, by hash, and how many run in the build that counts in whole numbers. For the line said then.
pub fn raw_reflections_change() -> (Vec<String>, usize) {
    let Some(Ok(files)) = FOLDER.get() else { return Default::default() };
    let aside = leonida_shader::emit::raw_reflections::PROGRAMS.into_iter().filter(|&hash| has_second_way(hash));
    let aside = aside.filter(|&hash| files.contains_key(&(ReplacementHash(hash), "compute")));
    let asked = |switch: &str| ASKED_FORMS.iter().any(|(asked, _)| *asked == switch) && !takes_its_own(switch);
    let whole = files.values().filter(|f| f.title.iter().any(|(switch, _)| asked(switch)));
    (aside.map(|hash| format!("{hash:016x}")).collect(), whole.count())
}

/// The replaced programs that hold a screen effect the player can leave out (`leonida_shader::emit::postfx`): depth of
/// field's indirect composite, and the heat haze's indirect in-scattering. A test beside the game's own shaders keeps
/// the two in step with the folder (`apps/leonida` `shader.rs`).
const DEPTH_OF_FIELD_PROGRAM: u64 = 0x456f_02b5_2910_aabc;
const HEAT_HAZE_PROGRAM: u64 = 0x731a_3917_1b56_8298;

/// The replaced programs that draw the title's permanent vignette (`leonida_shader::emit::vignette`): its two final
/// composites in use, with and without the motion blur's layer. The other eleven programs that draw it have no
/// replacement (the same test).
const VIGNETTE_PROGRAMS: [u64; 2] = [0x6318_f669_e4f1_7d65, 0x7c64_9c42_2f62_08e4];

/// What the player's options leave out of the picture, that a hand-written program may still have: the screen effects
/// (`depth_of_field`, `heat_haze`) and the permanent vignette (`no_vignette`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Left {
    pub strips: leonida_shader::emit::postfx::Strips,
    pub vignette: bool,
}

impl Left {
    fn now() -> Self {
        Self { strips: leonida_shader::emit::postfx::left_out(), vignette: leonida_shader::emit::vignette::left_out() }
    }
}

/// Whether program `hash` runs as its translation with `left` left out: the effect is gone from that, and not from
/// the hand-written program.
fn left_to_translation(hash: u64, left: Left) -> bool {
    left.strips.dof && hash == DEPTH_OF_FIELD_PROGRAM
        || left.strips.heat_haze && hash == HEAT_HAZE_PROGRAM
        || left.vignette && VIGNETTE_PROGRAMS.contains(&hash)
}

/// [`left_to_translation`], for a program of the folder by its name.
pub fn left_to_translation_named(hash: &str, left: Left) -> bool {
    ReplacementHash::parse(hash).is_some_and(|hash| left_to_translation(hash.0, left))
}

/// The replacements of the folder that stand aside for the `no_vignette` option ([`VIGNETTE_PROGRAMS`]), by hash; none
/// before [`open`], or without a folder. For the line said at the start (`apps/leonida` `hooks.rs`).
pub fn vignette_set_aside() -> Vec<String> {
    let Some(Ok(files)) = FOLDER.get() else { return Vec::new() };
    let there = |hash: &&u64| files.contains_key(&(ReplacementHash(**hash), "pixel"));
    VIGNETTE_PROGRAMS.iter().filter(there).map(|hash| format!("{hash:016x}")).collect()
}

/// The compute replacements that declare `[WaveSize(32)]` (in their source or
/// an include). A host whose widest wave is narrower (some Intel drivers say 8
/// or 16) cannot make their pipelines, so there the translation runs. RDNA (32
/// and 64) and NVIDIA (32) take them. A test keeps the list in step with the
/// sources.
const WAVE32_ONLY: [u64; 86] = [
    0x002e_93a6_cc2a_a355,
    0x0273_7aba_304c_298a,
    0x07c9_3bfb_77fe_cebb,
    0x0873_f80d_d84a_3c5c,
    0x08e5_0a38_1bf0_a55d,
    0x0908_c3a8_5098_c08c,
    0x0e64_f14f_ae06_0d04,
    0x0f93_82de_7390_1605,
    0x0fa0_a1fc_b90a_8d21,
    0x1171_43a2_78e9_a631,
    0x11bb_ed94_ee7a_3243,
    0x1250_dc06_56b3_c091,
    0x1782_9ac7_1aab_4e8d,
    0x2219_25bf_9ed4_e06e,
    0x22f3_f0f7_4693_bff9,
    0x2561_af95_77c4_7289,
    0x2dc3_64df_5d32_78b8,
    0x2fc5_d11e_ce80_c884,
    0x306e_8053_bb5c_7b83,
    0x32ed_072b_9f84_5048,
    0x34fb_51b8_a031_2e82,
    0x3592_426e_3e91_42d8,
    0x36f0_4a4e_d0ad_1d9b,
    0x381e_f164_94cc_782d,
    0x3adb_6fc8_6da1_1a5b,
    0x3d12_1c93_c7f9_a057,
    0x41d9_4341_5588_0e8a,
    0x43ce_3255_529b_200a,
    0x47c4_6db3_87f3_0d7e,
    0x488b_12f5_81b3_7bfc,
    0x4e81_6e1e_f600_ddcf,
    0x51ad_a146_938b_49a2,
    0x534b_3645_dd34_4ab2,
    0x559d_9f01_84e1_5fe3,
    0x5772_4872_8544_d74b,
    0x5f13_c955_0dc4_ab39,
    0x645f_9200_02a6_a43f,
    0x693d_1d78_7d4a_22eb,
    0x6d7f_e774_5ab9_c6d8,
    0x731a_3917_1b56_8298,
    0x776d_835d_a5ff_a646,
    0x7ec1_22fc_9eed_f367,
    0x8137_8347_8ebb_80e6,
    0x8816_46f6_29ed_5b13,
    0x8cb2_7ccf_2d50_c606,
    0x8e5d_070d_8d47_93ea,
    0x922e_1d0e_e1e1_9a85,
    0x940c_2635_dc13_12f4,
    0x96cc_b14e_f981_fd85,
    0x9701_445d_b7a7_e2f9,
    0x9ac4_b1d1_24bf_5473,
    0x9ad3_5778_22ed_8af2,
    0xa1b2_0bc4_7e3c_9597,
    0xa25e_d0e3_d4d5_21ba,
    0xa41f_0b55_3a07_e79d,
    0xa74a_0746_279f_960d,
    0xa96b_b7e1_9625_fc8d,
    0xaeb9_3e08_8825_0bd3,
    0xafee_a48b_bb99_13ad,
    0xb0f7_1128_0e29_8008,
    0xb1e1_f8b5_8b12_a8bb,
    0xb1eb_5db3_61c1_0621,
    0xb58e_b3ca_6ee4_6427,
    0xb8f3_f797_9d6b_bc50,
    0xbe1e_7049_f0bd_75d0,
    0xbe59_cd59_3738_e557,
    0xbe6c_e5d8_49d5_1127,
    0xc078_2359_1d4c_66c0,
    0xc2d3_fdef_fa83_9418,
    0xc446_97c4_f620_d86e,
    0xca91_c139_2fd0_98a4,
    0xcaf9_6a32_2914_5fa6,
    0xd50c_03da_6d93_5d87,
    0xd5f6_125b_5272_3fc9,
    0xdbdb_f362_9872_7135,
    0xdf11_dcd0_12cd_7382,
    0xe8c9_6235_8d86_2e3f,
    0xe9c3_9e7e_fe3c_508d,
    0xeae3_498e_6553_afa8,
    0xf0c9_1b4d_2578_f5bf,
    0xf22a_76fc_b967_ee59,
    0xf607_780a_a8e5_02d0,
    0xf656_e96a_62bb_116b,
    0xf76a_be01_1ea6_78b3,
    0xfb51_5ca9_5d69_4c18,
    0xffd9_788b_a9fe_c033,
];

/// The character rig's formula program (`CS_FormulaOperation`). Its
/// replacement, from another port, was written and checked for AMD cards
/// under Wine or Proton (RADV) with waves of 64 and the 1,000,000-slot view
/// heap; everywhere else its translation runs.
const FACE_RIG: u64 = 0x0aa7_9340_9479_4dbf;

/// Replacements from another port, written and measured on NVIDIA cards only; on any other the
/// translation runs.
///
/// - `577248728544d74b`, the volumetric fog and cloud upsample and composite: so in that port too.
/// - `117143a278e9a631`, the screen space bent cones of the ambient light (ScreenSpaceBentConesCheckerboard):
///   on a Radeon RX 6650 XT it took the ambient light in the shade down to black, and leaving out
///   this one replacement of 141 brought it back. The sign of a slice's tilt was the likely cause (another port found it on an
///   RX 6800, and it is written otherwise now); to be seen on a Radeon before it runs there again.
const NVIDIA_ONLY: [u64; 2] = [0x5772_4872_8544_d74b, 0x1171_43a2_78e9_a631];

/// The sun's shadows, tile by tile (`CS_ShadowRenderTiledCascades`). Its replacement was written for NVIDIA's compiler,
/// which takes gigabytes over the translation. AMD's makes half as many instructions of the translation as of the
/// replacement, with half the registers (RX 5000 to RX 9000), and the translation was the faster one wherever other ports
/// timed the two on a Radeon: 0.20 ms against 0.52 on a Ryzen's graphics, some 2 frames a second on an RX 9070, and
/// chosen by the clock on an RX 7900 XT. So on a Radeon under Windows it runs, unless `LEONIDA_NVIDIA_SHADOW_REPLACE` asks
/// for the replacement by name.
// Adapted: see docs/credits.md.
const SUN_SHADOWS: u64 = 0x191e_caed_66ee_a3b1;

/// The same shadows drawn a pixel in two (`CS_ShadowRenderTiledCascadesCB`) and the same with see-through casters
/// (`CS_ShadowRenderTiledCascadesAlphaCB`). NVIDIA's compiler of the drivers 616 to 620 does not come to an end with their
/// replacements for an RTX 50 ([`tires_the_compiler`]): on an RTX 5070 Ti Laptop with 616.87 each took the precompile's
/// 180 s twice, was kept out for good, and some 300 draws a frame were missing, the picture in blocks. With the two
/// replacements away it was whole. The build of [`SUN_SHADOWS`] for those drivers (`nvidia-od/`) has none of its kind here:
/// the translation is what was seen to work.
const SUN_SHADOWS_IN_TWO: [u64; 2] = [0xbe6c_e5d8_49d5_1127, 0x922e_1d0e_e1e1_9a85];

/// Whether NVIDIA's compiler of `driver` (`61687` for 616.87) runs out of memory or time on the longest replacements of the
/// sun's shadows for an RTX 50 (`blackwell`).
fn tires_the_compiler(driver: Option<u32>, blackwell: bool) -> bool {
    blackwell && driver.is_some_and(|v| (61600..62100).contains(&v))
}

/// Whether `value` (`LEONIDA_NVIDIA_SHADOW_REPLACE`) asks for the replacements of the sun's shadows as they are.
fn sun_shadows_forced(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "o3" | "on"))
}

/// Whether `value` (`LEONIDA_NVIDIA_SHADOW_REPLACE`) names a build of the replacement of [`SUN_SHADOWS`].
fn sun_shadows_asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "o3" | "on" | "od"))
}

/// Whether [`SUN_SHADOWS`] runs its replacement on `host`, as far as the card goes.
fn sun_shadows_replaced(host: &Host) -> bool {
    !host.amd || host.wine || host.shadows_asked
}

/// What [`host_allows`] reads of the host.
#[derive(Debug, Clone, Copy)]
struct Host {
    amd: bool,
    nvidia: bool,
    /// An Intel card under Windows (`leonida_shader::emit::host_intel`).
    intel: bool,
    wine: bool,
    /// The widest wave, in lanes (0 before the host device is made, offline).
    max_wave: u32,
    /// The view heap's null slot (`leonida_shader::emit::view_heap_limit`).
    null_slot: u32,
    /// [`sun_shadows_asked`].
    shadows_asked: bool,
    /// `LEONIDA_EXACT_REPLACEMENTS`: on unless `0`, `off`, `false` or `no`.
    exact_asked: bool,
    /// `LEONIDA_RAY_SOUND`: on unless it says no, as the translations of the same programs have it.
    sound_asked: bool,
    /// [`tires_the_compiler`], unless [`sun_shadows_forced`] (false before the host device is made, offline).
    tired_compiler: bool,
    /// Its driver takes no ray query, and it gets the builds without ([`rays_miss`]; false before the host device is made,
    /// offline).
    rays_miss: bool,
}

static RAYS_MISS: AtomicBool = AtomicBool::new(false);

/// Told as the host device is made whether it takes ray queries (DirectX ray tracing 1.1) and whether it is an Intel
/// card: whether the replacements that trace are to run in their build whose rays all miss ([`NO_RAYS`]). They are where
/// the card takes none and the folder has such builds; not on an Intel card, whose atomics are other builds' too. This is
/// what the card has: neither a choice of the player's nor a variable changes it, so a card that traces never gets another
/// program for one.
///
/// The programs they stand in for are then to be translated as for a card that takes ray queries: that is the form the
/// replacements were written for, down to the places of the numbers they are given.
pub(crate) fn rays_miss(queries: bool, intel: bool) -> bool {
    let there = || FOLDER.get().and_then(|f| f.as_ref().ok()).is_some_and(|files| files.values().any(|f| f.no_rays.is_some()));
    let miss = !queries && !intel && there();
    RAYS_MISS.store(miss, Relaxed);
    if miss {
        tracing::info!(
            "shader replacements: this card takes no ray query (DirectX ray tracing 1.1), so the programs that trace run in \
             builds whose rays all miss"
        );
    }
    miss
}

impl Host {
    fn now() -> Self {
        static SHADOWS_ASKED: OnceLock<bool> = OnceLock::new();
        let asked = || sun_shadows_asked(std::env::var("LEONIDA_NVIDIA_SHADOW_REPLACE").ok().as_deref());
        static EXACT_ASKED: OnceLock<bool> = OnceLock::new();
        static FORCED: OnceLock<bool> = OnceLock::new();
        let forced = || sun_shadows_forced(std::env::var("LEONIDA_NVIDIA_SHADOW_REPLACE").ok().as_deref());
        let (driver, blackwell) = initialized_nvidia_shadow_info(crate::host::host_cell(), |h| {
            (h.nvidia_driver_version(), h.is_nvidia_blackwell())
        });
        Self {
            rays_miss: RAYS_MISS.load(Relaxed),
            tired_compiler: tires_the_compiler(driver, blackwell) && !*FORCED.get_or_init(forced),
            exact_asked: *EXACT_ASKED
                .get_or_init(|| steady_from(std::env::var("LEONIDA_EXACT_REPLACEMENTS").ok().as_deref())),
            shadows_asked: *SHADOWS_ASKED.get_or_init(asked),
            amd: leonida_shader::emit::host_amd(),
            nvidia: leonida_shader::emit::host_nvidia(),
            intel: leonida_shader::emit::host_intel(),
            wine: crate::host::on_wine(),
            sound_asked: leonida_shader::emit::amd::RAY_SOUND.asked() != Some(false),
            max_wave: leonida_shader::emit::host_max_wave(),
            null_slot: leonida_shader::emit::view_heap_limit(),
        }
    }
}

/// Whether `host` can run the replacement of program `hash` of `stage`:
/// [`WAVE32_ONLY`] needs waves of 32 lanes or more (an unknown width, 0, is
/// let through: the pipeline's creation is then the test), [`FACE_RIG`] an AMD
/// card under Wine with waves of 64 and the 1,000,000-slot heap, [`SUN_SHADOWS`]
/// a card that is not AMD's under Windows, [`SUN_SHADOWS_IN_TWO`] a driver whose
/// compiler gets to their end.
fn host_allows(hash: u64, stage: &str, host: &Host) -> bool {
    if stage != "compute" {
        return true;
    }
    if hash == FACE_RIG {
        return host.amd && host.wine && host.max_wave == 64 && host.null_slot == 999_999;
    }
    if NVIDIA_ONLY.contains(&hash) && !host.nvidia || hash == SUN_SHADOWS && !sun_shadows_replaced(host) {
        return false;
    }
    if SUN_SHADOWS_IN_TWO.contains(&hash) && host.tired_compiler {
        return false;
    }
    !(WAVE32_ONLY.contains(&hash) && host.max_wave != 0 && host.max_wave < 32)
}

/// Whether `host` takes the replacements compiled without the `fast` flag ([`EXACT`]): a Radeon under Windows, unless
/// `LEONIDA_EXACT_REPLACEMENTS` is off. That flag lets AMD's compiler take out the guards against infinite numbers and
/// those that are none, which other ports saw as black patches that grow in the shade on RX 6000 and RX 7000; our
/// translations have no such flag there either. Under Wine the driver is another (RADV).
fn takes_exact(host: &Host) -> bool {
    host.amd && !host.wine && host.exact_asked
}

/// Whether `host` takes the replacements that give it sound rays alone ([`SOUND`]): an Intel card under Windows and a Radeon
/// under Wine, unless `LEONIDA_RAY_SOUND` says no. Direct3D says of no ray without a place or a way what a card is to do with
/// it, and Radeons were lost over such rays; nobody has seen one do harm on an NVIDIA card, which gets every ray as before. A
/// Radeon under Windows has the like in its own builds ([`takes_exact`]).
fn takes_sound_rays(host: &Host) -> bool {
    (host.intel || host.amd && host.wine) && host.sound_asked
}

/// The build of `file` that gives the card sound rays alone, where `host` takes those and there is one for its view heap; else
/// `file`. (A Radeon has the large heap only where `LEONIDA_UNCAPPED_VIEWS` asks for it, and some programs no such build there.)
fn with_sound_rays<'a>(file: &'a File, host: &Host) -> &'a File {
    let fits = |sound: &&File| host.null_slot != LARGE_HEAPS_NULL_SLOT || sound.wide.is_some();
    file.sound.as_deref().filter(|_| takes_sound_rays(host)).filter(fits).unwrap_or(file)
}

/// The null slot of the large view heap (2,097,152 views).
const LARGE_HEAPS_NULL_SLOT: u32 = (1 << 21) - 1;

fn pick_heap_variant(file: &File) -> Option<&File> {
    build_for(file, &Host::now())
}

/// The build of `file` that `host` takes: with sound rays alone where it takes those, for its view heap, and exact.
fn build_for<'a>(file: &'a File, host: &Host) -> Option<&'a File> {
    pick_heap_variant_for(with_sound_rays(file, host), host.null_slot, takes_exact(host))
}

/// The build of `file` for a view heap whose null slot is `null_slot`, and without the `fast` flag where `exact` asks for
/// it and there is one. (No Radeon has the large heap unless `LEONIDA_UNCAPPED_VIEWS` asks for it: that has none.)
fn pick_heap_variant_for(file: &File, null_slot: u32, exact: bool) -> Option<&File> {
    if null_slot == LARGE_HEAPS_NULL_SLOT {
        return file.wide.as_deref();
    }
    Some(file.exact.as_deref().filter(|_| exact).unwrap_or(file))
}

/// The usable file for program `hash` of `stage`.
fn file(hash: &str, stage: &str) -> Option<&'static File> {
    entry(hash, stage).map(pick_switched_variant).and_then(pick_heap_variant)
}

/// Whether the replacements read a ray query's committed hit getters only on a committed
/// triangle hit (`#if LEONIDA_HLSL_COMMITTED_GUARD` in their sources): on unless
/// `LEONIDA_HLSL_COMMITTED_GUARD` is `0`, `off` or `false`, which takes the build of those
/// sources with the reads as they were before (`committed-unguarded/`).
pub fn committed_guard() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| committed_guard_from(std::env::var("LEONIDA_HLSL_COMMITTED_GUARD").ok().as_deref()))
}

fn committed_guard_from(value: Option<&str>) -> bool {
    !value.map(str::trim).is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("false"))
}

/// The build of `file` the guard's switch takes: its `committed-unguarded/` one with the guard
/// off and one beside it; else `file` (a source without the guard has none, the same either way).
fn pick_guard_variant(file: &File) -> &File {
    pick_guard_variant_for(file, committed_guard())
}

fn pick_guard_variant_for(file: &File, guard: bool) -> &File {
    match (&file.unguarded, guard) {
        (Some(unguarded), false) => unguarded,
        _ => file,
    }
}

/// Whether what `switch` names (one of [`TITLE_FORMS`]) is in the replacements that have it: on unless its variable is
/// `0`, `off`, `false` or `no`, but for [`STEADY_AMBIENT`], off unless asked for; [`RAW_ATOMICS`], on every host but one whose translations have typed atomics too
/// (`LEONIDA_TABLE_ATOMICS`: an Intel card under Windows).
fn steady(switch: &str) -> bool {
    if switch == RAW_ATOMICS {
        return !leonida_shader::emit::amd::TABLE_ATOMICS.on();
    }
    let value = std::env::var(switch).ok();
    if switch == STEADY_AMBIENT { steady_if_asked(value.as_deref()) } else { steady_from(value.as_deref()) }
}

/// The switch of the indirect light's resolve over time. Off by default since 2.2.2: another port's smoothing in the same
/// program left a dark, stepped trail behind moving cars, and the title's own resolve has none.
const STEADY_AMBIENT: &str = "LEONIDA_STEADY_AMBIENT";

fn steady_if_asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.trim().is_empty() && steady_from(Some(v)))
}

/// [`steady`], and for one of [`ASKED_FORMS`] whether the player's option leaves the folder's own build.
fn takes_its_own(switch: &str) -> bool {
    if ASKED_FORMS.iter().any(|(asked, _)| *asked == switch) {
        return !leonida_shader::emit::raw_reflections::places_whole();
    }
    steady(switch)
}

fn steady_from(value: Option<&str>) -> bool {
    !value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// What to say of each switch of [`TITLE_FORMS`] that is off (`on`) while the folder has no build without it, of which
/// `there` are the switches: the programs keep what was to go.
fn without_title_forms(there: impl Iterator<Item = &'static str>, on: impl Fn(&str) -> bool) -> Vec<String> {
    let there: Vec<&str> = there.collect();
    let missing = TITLE_FORMS.iter().filter(|(switch, _)| !on(switch) && !there.contains(switch));
    missing
        .map(|(switch, folder)| format!("{switch} is off, but the folder has no {folder}/: the programs run as if it were on"))
        .collect()
}

/// The build of `file` its switches of [`TITLE_FORMS`] and [`ASKED_FORMS`] take: the one without what a switch adds,
/// of the first `on` says is off and there is one for; else `file`.
fn pick_title_form(file: &File, on: impl Fn(&str) -> bool) -> &File {
    file.title.iter().find(|(switch, _)| !on(switch)).map_or(file, |(_, title)| title)
}

/// The build of `file` the switches of its source take (no source has the guard and one of [`TITLE_FORMS`] or
/// [`ASKED_FORMS`]), or before them the one whose rays all miss, on a card that has none.
fn pick_switched_variant(file: &File) -> &File {
    without_rays(file, &Host::now()).unwrap_or_else(|| pick_title_form(pick_guard_variant(file), takes_its_own))
}

/// The build of `file` whose rays all miss, where `host` takes those.
fn without_rays<'a>(file: &'a File, host: &Host) -> Option<&'a File> {
    file.no_rays.as_deref().filter(|_| host.rays_miss)
}

/// `host` without the views of structures and of what stands beside them, which a build whose rays all miss does not
/// read: there is nothing to show at them.
fn no_structures(mut host: HostShader) -> HostShader {
    use crate::rt::{SLOT_INSTANCES, SLOT_POOL};
    host.root_srvs.retain(|&slot| !is_rtas_slot(slot));
    let beside = |slot: u8| (SLOT_INSTANCES..SLOT_INSTANCES + RTAS_VIEWS).contains(&slot) || slot == SLOT_POOL || slot == SLOT_RT_COUNTS;
    host.root_uavs.retain(|&slot| !beside(slot));
    host
}

/// Whether the replacement in use for program `hash` is a build whose rays all miss ([`NO_RAYS`]): it traces nothing.
pub(crate) fn rays_all_miss(hash: &str) -> bool {
    entry(hash, "compute").is_some_and(|file| without_rays(file, &Host::now()).is_some())
}

/// Tells the translator which programs have a replacement (`programs`, their hashes): it keeps those
/// alone in the form replacements are written for, a table list's word as the slot alone and the
/// lists read through one raw view (`leonida_shader::emit::set_replaced`), and the draw gives their
/// stages such lists (`crate::draw`, `write_words`). With `LEONIDA_REPLACE_OWN_FORM` (`asked`) at
/// `0`, every program is kept in that form, as before the switch
/// (`leonida_shader::emit::set_replacements_used`). Before the first translation.
fn keep_their_form(programs: Vec<u64>, asked: Option<&str>) {
    let theirs_alone = !asked.is_some_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no"));
    if theirs_alone {
        tracing::info!(
            programs = programs.len(),
            "shader replacements: the programs they stand in for keep the plain table lists, every other program its own \
             form (LEONIDA_REPLACE_OWN_FORM)"
        );
        leonida_shader::emit::set_replaced(programs);
    } else {
        tracing::info!("shader replacements: every program keeps the plain table lists (LEONIDA_REPLACE_OWN_FORM=0)");
        leonida_shader::emit::set_replacements_used();
    }
}

/// Reads the replacements' folder ([`folder`]), if there is one, once.
/// Called at the start of `leonida run` and `translate`, before any program
/// is translated; each stops on the error, which names the folder.
pub fn open() -> Result<(), String> {
    FOLDER
        .get_or_init(|| {
            let Some(dir) = folder() else {
                match missing() {
                    Some(dir) => tracing::warn!("shader replacements: {}", missing_said(&dir)),
                    None => tracing::info!(
                        "shader replacements: none (LEONIDA_SHADER_REPLACE switches them off), every shader is the \
                         translation's"
                    ),
                }
                return Ok(HashMap::new());
            };
            tracing::info!(folder = %dir.display(), "shader replacements: the folder taken");
            // Before the files load: an edit while reading changes this, so it fails closed.
            let _ = READ_IDENTITY.set(folder_identity(&dir));
            let _ = TITLE_IDENTITY.set(title_identity(&dir, |switch| switch == RAW_ATOMICS || steady(switch)));
            let _ = TYPED_IDENTITY.set(title_identity(&dir, |switch| switch != RAW_ATOMICS));
            let _ = EXACT_IDENTITY.set(exact_identity(&dir));
            let _ = SOUND_IDENTITY.set(sound_identity(&dir));
            let _ = NO_RAYS_IDENTITY.set(no_rays_identity(&dir));
            // The raw versions of the shadows' programs, only where they may be used.
            if crate::raw_shadows::mode() != crate::raw_shadows::Mode::Off {
                let _ = RAW.set(read_apart(&Made::of(&dir), &dir.join("raw"), "compute", "raw shadows"));
            }
            let mut files = read(&dir).map(compact)?;
            if leonida_core::switch::on("LEONIDA_OWN_MESHES") {
                let _ = MESHES_IDENTITY.set(identity_of(&dir, &[MESHES, "meshes/heap-2097152"]));
                let meshes = read_apart(&Made::of(&dir), &dir.join(MESHES), "mesh", "mesh programs of ours (LEONIDA_OWN_MESHES)");
                files.extend(meshes.into_iter().map(|(hash, file)| ((hash, "mesh"), file)));
            }
            if let Ok(asked) = std::env::var("LEONIDA_SHADER_REPLACE_SKIP") {
                let (out, unknown) = leave_out(&mut files, &asked);
                let names: Vec<String> = out.iter().map(|(hash, stage)| format!("{:016x}.{stage}", hash.0)).collect();
                tracing::info!(
                    left_out = %names.join(" "),
                    unknown = %unknown.join(" "),
                    "shader replacements: these programs run as translated (LEONIDA_SHADER_REPLACE_SKIP)"
                );
                let _ = LEFT_OUT.set(out);
            }
            for why in without_title_forms(files.values().flat_map(|f| &f.title).map(|t| t.0), steady) {
                tracing::warn!(folder = %dir.display(), "shader replacements: {why}");
            }
            // They take a table list's word as a slot alone, and their lists through one raw view.
            let programs = files.keys().map(|k| k.0).chain(RAW.get().into_iter().flat_map(|raw| raw.keys().copied()));
            keep_their_form(programs.map(|h| h.0).collect(), std::env::var("LEONIDA_REPLACE_OWN_FORM").ok().as_deref());
            Ok(files)
        })
        .as_ref()
        .map(|_| ())
        .map_err(Clone::clone)
}

/// The raw versions of the shadows' programs (`raw/` of the folder, `crate::raw_shadows`), by
/// hash: read by [`open`] only with `LEONIDA_RAW_SHADOWS` on.
static RAW: OnceLock<HashMap<ReplacementHash, File>> = OnceLock::new();

/// The usable containers of `stage` in `dir` (and their 2,097,152-slot builds beside them), by hash; `what` they are, for
/// the log.
fn read_apart(made: &Made, dir: &Path, stage: &str, what: &str) -> HashMap<ReplacementHash, File> {
    let mut found = HashMap::new();
    let mut refused = 0u64;
    let mut paths: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries.flatten().map(|e| e.path()).filter(|p| p.is_file() && made.has(p)).collect(),
        Err(e) => {
            tracing::warn!(folder = %dir.display(), "{what}: no programs ({e}); the title's go as before");
            return found;
        }
    };
    paths.sort();
    for path in paths {
        match load(&path) {
            Ok(((hash, its), mut file)) if its == stage => {
                let wide = dir.join("heap-2097152").join(path.file_name().expect("a file"));
                file.wide = load_variant(made, &wide, &file, "wide", &mut refused).map(Box::new);
                found.insert(ReplacementHash::parse(&hash).expect("key() validated the hash"), file);
            }
            Ok(_) => {
                refused += 1;
                tracing::warn!(file = %path.display(), "{what}: not a {stage} program, not used");
            }
            Err(why) => {
                refused += 1;
                tracing::warn!(file = %path.display(), "{what}: refused: {why}");
            }
        }
    }
    tracing::info!(folder = %dir.display(), usable = found.len(), refused, "{what}: programs read");
    found
}

/// Whether the raw programs were read ([`open`], with `LEONIDA_RAW_SHADOWS` on).
pub(crate) fn raw_read() -> bool {
    RAW.get().is_some_and(|raw| !raw.is_empty())
}

/// Whether every raw program of `group` was read.
pub(crate) fn raw_ready(group: crate::raw_shadows::Group) -> bool {
    RAW.get().is_some_and(|raw| {
        group.hashes().all(|hash| ReplacementHash::parse(hash).is_some_and(|h| raw.contains_key(&h)))
    })
}

/// The code of the raw version of program `hash` for a host pipeline whose stage binds what `host`
/// declares (with `promoted`, its replacement's promoted bindings): its container for the host's
/// view heap, or why it cannot run there (a binding the host does not declare, native 16-bit types
/// on a device without them).
pub(crate) fn raw_code(hash: &str, host: &HostShader, promoted: Option<&Promoted>) -> Result<&'static [u8], String> {
    let file = ReplacementHash::parse(hash)
        .and_then(|h| RAW.get()?.get(&h))
        .ok_or_else(|| "no raw program read".to_owned())?;
    let file = pick_heap_variant(file).ok_or_else(|| "no build of the raw program for this view heap".to_owned())?;
    if let Some(why) = device_refusal(file.native_16bit, crate::host::native_16bit_ops()) {
        return Err(why.to_owned());
    }
    let undeclared = file.bindings.iter().find(|b| {
        b.upper < b.lower || b.upper - b.lower >= 256 || (b.lower..=b.upper).any(|r| !declared(host, promoted, b, r))
    });
    if let Some(b) = undeclared {
        return Err(format!("it binds {b}, which the host does not declare ({})", interface(host)));
    }
    Ok(&file.bytes)
}

/// Whether a `LEONIDA_SHADER_REPLACE` value is an off value: `0`, `off` or
/// `none`, in any case, the spaces around it left out. (`OFF` was taken
/// for a folder of that name, and `leonida run` stopped at the start.)
fn off_value(value: &str) -> bool {
    let value = value.trim();
    ["0", "off", "none"].iter().any(|off| value.eq_ignore_ascii_case(off))
}

/// The folder a `LEONIDA_SHADER_REPLACE` value names, the spaces around it
/// left out: a cmd line's `set X=<folder> && ...` keeps the one before
/// `&&`, no Windows name ends in a space, and the folder with it could not
/// be read, which stopped `leonida run` at the start. The off values
/// ([`off_value`]) name none, and so do spaces alone.
fn named_folder(value: &std::ffi::OsStr) -> Option<PathBuf> {
    match value.to_str() {
        Some(text) => Some(text.trim()).filter(|t| !t.is_empty() && !off_value(t)).map(PathBuf::from),
        None => Some(PathBuf::from(value)),
    }
}

/// What a `LEONIDA_SHADER_REPLACE` value asks for: `None` when it is unset or
/// blank (the default folders, [`candidates`]), else the folder it names, or
/// none for an off value.
fn asked(value: Option<&std::ffi::OsStr>) -> Option<Option<PathBuf>> {
    let value = value?;
    if value.to_str().is_some_and(|text| text.trim().is_empty()) {
        return None;
    }
    Some(named_folder(value))
}

/// The replacements' folder: the one `LEONIDA_SHADER_REPLACE` names, none
/// when it is an off value, else the first of [`candidates`] that exists.
/// `None`: no shader is replaced.
fn folder() -> Option<PathBuf> {
    if let Some(named) = asked(std::env::var_os("LEONIDA_SHADER_REPLACE").as_deref()) {
        return named;
    }
    let exe = std::env::current_exe().ok()?;
    candidates(exe.parent()?).into_iter().find(|dir| dir.is_dir())
}

/// Where the replacements' folder should be when there is none although nothing switched it off
/// (`LEONIDA_SHADER_REPLACE` unset or blank, none of [`candidates`] exists): a package extracted in part or
/// copied without it. No error, the game runs as translated; but it is not the picture the package is made for.
pub fn missing() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    missing_beside(std::env::var_os("LEONIDA_SHADER_REPLACE").as_deref(), exe.parent()?)
}

/// [`missing`] for the variable's `value` and an executable in the folder `at`.
fn missing_beside(value: Option<&std::ffi::OsStr>, at: &Path) -> Option<PathBuf> {
    let dirs = candidates(at);
    if asked(value).is_some() || dirs.iter().any(|dir| dir.is_dir()) {
        return None;
    }
    dirs.into_iter().next()
}

/// What a start says of the folder [`missing`] from `dir`: what is lost without it, and how to have it back.
pub fn missing_said(dir: &Path) -> String {
    format!(
        "the shader-replace folder is missing ({}): every shader runs as translated, without what the replacements \
         mend, and slower. Extract the whole package again, so that the folder is beside leonida.exe",
        dir.display()
    )
}

/// Where the replacements' folder is looked for when no variable names one,
/// in order, from the executable's folder `at`: `shader-replace` beside the
/// executable (a release's layout), then the build tree's
/// `target\shader-replace` that `apps/leonida/build.rs` writes, when `at` is
/// `target\<profile>`. Nothing else: a test binary in `target\<profile>\deps`
/// takes no folder.
fn candidates(at: &Path) -> Vec<PathBuf> {
    let up = at.parent().filter(|d| d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("target")));
    [Some(at), up].into_iter().flatten().map(|d| d.join("shader-replace")).collect()
}

/// The usable files, read by [`open`] at the start.
fn files() -> &'static HashMap<(ReplacementHash, &'static str), File> {
    FOLDER.get().and_then(|f| f.as_ref().ok()).expect("shader_replace::open succeeded at the start")
}

/// Active replacements that cannot be used with the wide descriptor heap.
pub(super) fn missing_wide_variants() -> usize {
    FOLDER
        .get()
        .and_then(|folder| folder.as_ref().ok())
        .map_or(0, |files| files.values().filter(|file| pick_switched_variant(file).wide.is_none()).count())
}

include!("retired_shaders.rs");
include!("title_forms.rs");

/// Whether a file of a replacements' folder is for a retired replacement
/// ([`RETIRED`]): its container or a declaration beside it, the whole
/// `<hash>.<stage>` matched.
fn retired(name: &str) -> bool {
    RETIRED.iter().any(|r| name.strip_prefix(r).is_some_and(|rest| rest.starts_with('.')))
}

/// The programs that write or read the local shadow atlas
/// (`leonida_shader::emit::by_hash`, `SHADOW_ATLAS_LAYOUT`). The sources of
/// `shaders/replace` write and read it in the translations' layout,
/// `round(63 sqrt(v)) << 2 | min(class, 3)`, and the build puts [`ATLAS_MARK`]
/// beside them. The replacements of the packages before 2.1.0 wrote the
/// console's, `min(class, 3) << 6 | ...`, which beside the translations spoils
/// the picture: in a folder without the mark (such a package's, which its
/// scripts may still name) these programs' files are not used.
/// (Of the two atlases the one the lighting reads holds the plain visibility
/// since 2.2.3, `shaders/replace/shadow_atlas_byte.hlsli`.)
const OLD_SHADOW_ATLAS: [&str; 7] = [
    "002e93a6cc2aa355",
    "07c93bfb77fecebb",
    "0e64f14fae060d04",
    "96ccb14ef981fd85",
    "b1eb5db361c10621",
    "c07823591d4c66c0",
    "dbdbf36298727135",
];

/// The file `apps/leonida/build.rs` writes into the folder it compiles: the
/// folder's [`OLD_SHADOW_ATLAS`] programs write the translations' layout.
pub(crate) const ATLAS_MARK: &str = "shadow-atlas-layout";

/// The list `apps/leonida/build.rs` writes into the folder it compiles: the path of each file it
/// made there, one a line, `/` between folders.
pub(crate) const MADE_LIST: &str = "made-files";

/// The files of a replacements' folder this build made ([`MADE_LIST`]), or all of them in a
/// folder without the list. An update writes its files over the older ones and takes none out: a
/// player who had a package of 2.0.x still has the 2,097,152-slot build of a program that has no
/// such build any more, which reads other bindings than the one beside it.
struct Made<'a> {
    dir: &'a Path,
    list: Option<std::collections::HashSet<String>>,
}

impl<'a> Made<'a> {
    fn of(dir: &'a Path) -> Self {
        let list = std::fs::read_to_string(dir.join(MADE_LIST)).ok();
        Self { dir, list: list.map(|text| text.lines().map(str::to_owned).collect()) }
    }

    fn has(&self, path: &Path) -> bool {
        self.list.as_ref().is_none_or(|list| {
            path.strip_prefix(self.dir)
                .ok()
                .and_then(Path::to_str)
                .is_some_and(|name| list.contains(&name.replace('\\', "/")))
        })
    }
}

/// Whether a file of a replacements' folder is for a program of
/// [`OLD_SHADOW_ATLAS`] (its container, or a declaration beside it).
fn old_shadow_atlas(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    name.split_once('.').is_some_and(|(hash, _)| OLD_SHADOW_ATLAS.iter().any(|old| hash.eq_ignore_ascii_case(old)))
}

fn read(dir: &Path) -> Result<HashMap<(String, &'static str), File>, String> {
    let mut files = HashMap::new();
    let mut refused = 0u64;
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("the replacement shaders' folder {} cannot be read: {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    paths.sort();
    // The names as this pass saw them, for the warning below (no second listing).
    let names = file_names(&paths);
    let marked = paths.iter().any(|p| p.file_name().is_some_and(|n| n == ATLAS_MARK));
    let (gone, paths): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(retired));
    if !gone.is_empty() {
        tracing::info!(
            folder = %dir.display(),
            "shader replacements: {} files of retired replacements are not used ({}); the translations are",
            gone.len(),
            file_names(&gone).join(", ")
        );
    }
    let paths: Vec<PathBuf> =
        paths.into_iter().filter(|p| p.file_name().is_none_or(|n| n != ATLAS_MARK && n != MADE_LIST)).collect();
    let made = Made::of(dir);
    let (paths, others): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| made.has(p));
    if !others.is_empty() {
        tracing::warn!(
            folder = %dir.display(),
            "shader replacements: {} files this build did not make are not used ({}): an older package's, or your \
             own, which the game takes once {MADE_LIST} is out of the folder",
            others.len(),
            file_names(&others).join(", ")
        );
    }
    let (old, paths): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|p| !marked && old_shadow_atlas(p));
    if !old.is_empty() {
        tracing::warn!(
            folder = %dir.display(),
            "shader replacements: {} files of programs whose replacement may have the older layout of the shadow \
             atlas are not used ({}; the folder has no {ATLAS_MARK}); the translations are",
            old.len(),
            file_names(&old).join(", ")
        );
    }
    let (declarations, paths): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|p| p.extension().is_some_and(|e| e == "views"));
    let (interfaces, paths): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|p| p.extension().is_some_and(|e| e == "interface"));
    let (bound, paths): (Vec<PathBuf>, Vec<PathBuf>) = paths
        .into_iter()
        .partition(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| PROMOTED_FILES.contains(&e)));
    for path in paths {
        match load(&path) {
            Ok((key, file)) => {
                files.insert(key, file);
            }
            Err(why) => {
                refused += 1;
                tracing::warn!(file = %path.display(), "shader replacement refused: {why}; the translation is used");
            }
        }
    }
    for path in declarations {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let declared = key(name, ".views").ok_or_else(|| {
            "not named <16 lower-case hex digits>.<vertex|pixel|compute|mesh>.views".to_owned()
        });
        let declared = declared.and_then(|(hash, stage, _)| {
            let key = (hash, stage);
            if !files.contains_key(&key) {
                return Err(format!(
                    "a declaration of structure views with no usable {}.{}.dxil beside it",
                    key.0, key.1
                ));
            }
            let views = views(&path);
            match views {
                Ok((views, heap)) => {
                    let file = files.get_mut(&key).expect("checked above");
                    file.views = views;
                    file.heap = heap;
                    Ok(())
                }
                Err(why) => {
                    // The container was written to trace these views: without them it is not used.
                    let name = files.remove(&key).map(|f| f.path.display().to_string()).unwrap_or_default();
                    Err(format!("{why}; the replacement {name} beside it is not used"))
                }
            }
        });
        if let Err(why) = declared {
            refused += 1;
            tracing::warn!(file = %path.display(), "shader replacement refused: {why}; the translation is used");
        }
    }
    for path in interfaces {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let declared = key(name, ".interface")
            .ok_or_else(|| "not named <16 lower-case hex digits>.<vertex|pixel|compute|mesh>.interface".to_owned())
            .and_then(|(hash, stage, _)| {
                let key = (hash, stage);
                if !files.contains_key(&key) {
                    return Err(format!("an interface with no usable {}.{}.dxil beside it", key.0, key.1));
                }
                let interface = read_interface(&path)?;
                files.get_mut(&key).expect("checked above").interface = Some(interface);
                Ok(())
            });
        if let Err(why) = declared {
            refused += 1;
            tracing::warn!(file = %path.display(), "shader replacement interface refused: {why}");
        }
    }
    promote(&mut files, bound, &mut refused);
    attach_variants(&made, &mut files, &mut refused);
    REFUSED.fetch_add(refused, Relaxed);
    tracing::info!(
        folder = %dir.display(),
        usable = files.len(),
        with_structure_views = files.values().filter(|f| !f.views.is_empty()).count(),
        with_interface = files.values().filter(|f| f.interface.is_some()).count(),
        with_promoted_bindings = files.values().filter(|f| f.promoted.is_some()).count(),
        with_a_title_form = files.values().filter(|f| !f.title.is_empty()).count(),
        with_an_exact_build = files.values().filter(|f| f.exact.is_some()).count(),
        with_a_build_without_rays = files.values().filter(|f| f.no_rays.is_some()).count(),
        refused,
        "shader replacements: folder read"
    );
    if let Some(why) = nothing_usable(files.len(), &names) {
        tracing::warn!(folder = %dir.display(), "shader replacements: {why}");
    }
    Ok(files)
}

/// Gives the containers of `files` the promoted bindings the files `paths` beside them declare
/// ([`Promoted`]). A container whose files do not read, or declare what cannot be bound, is not
/// used: its code reads those views and nothing else binds them.
fn promote(files: &mut HashMap<(String, &'static str), File>, paths: Vec<PathBuf>, refused: &mut u64) {
    let mut found: HashMap<(String, &'static str), Result<Promoted, String>> = HashMap::new();
    let mut stray = Vec::new();
    // (by extension, in [`PROMOTED_FILES`]'s order: the table UAVs' fields follow the SRVs')
    for ext in PROMOTED_FILES {
        for path in paths.iter().filter(|p| p.extension().is_some_and(|e| e == ext)) {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let Some((hash, stage, _)) = key(name, &format!(".{ext}")) else {
                stray.push((path, "not named <16 lower-case hex digits>.<vertex|pixel|compute|mesh>.<extension>".to_owned()));
                continue;
            };
            if !files.contains_key(&(hash.clone(), stage)) {
                stray.push((path, format!("a declaration of bindings with no usable {hash}.{stage}.dxil beside it")));
                continue;
            }
            let promoted = found.entry((hash, stage)).or_insert_with(|| Ok(Promoted::default()));
            if let Ok(p) = promoted {
                let read = std::fs::read_to_string(path)
                    .map_err(|e| format!("unreadable: {e}"))
                    .and_then(|text| p.read(ext, &text));
                if let Err(why) = read {
                    *promoted = Err(format!("{name}: {why}"));
                }
            }
        }
    }
    for (path, why) in stray {
        *refused += 1;
        tracing::warn!(file = %path.display(), "shader replacement bindings refused: {why}");
    }
    for (key, promoted) in found {
        match promoted.and_then(|mut p| p.finish().map(|()| p)) {
            Ok(p) => {
                if let Some(file) = files.get_mut(&key) {
                    file.promoted = Some(p);
                }
            }
            Err(why) => {
                *refused += 1;
                let name = files.remove(&key).map(|f| f.path.display().to_string()).unwrap_or_default();
                tracing::warn!(
                    "shader replacement refused: its promoted bindings: {why}; the replacement {name} is not used, \
                     the translation is"
                );
            }
        }
    }
}

fn load_variant(made: &Made, path: &Path, base: &File, label: &str, refused: &mut u64) -> Option<File> {
    if !path.is_file() {
        return None;
    }
    if !made.has(path) {
        tracing::warn!(file = %path.display(), "{label} shader replacement not used: not of this build ({MADE_LIST})");
        return None;
    }
    match load(path) {
        Ok((_, mut variant)) => {
            variant.views.clone_from(&base.views);
            variant.interface.clone_from(&base.interface);
            variant.promoted.clone_from(&base.promoted);
            variant.heap = base.heap;
            Some(variant)
        }
        Err(why) => {
            *refused += 1;
            tracing::warn!(file = %path.display(), "{label} shader replacement refused: {why}");
            None
        }
    }
}

fn compact(
    files: HashMap<(String, &'static str), File>,
) -> HashMap<(ReplacementHash, &'static str), File> {
    files
        .into_iter()
        .map(|((hash, stage), file)| {
            let hash =
                ReplacementHash::parse(&hash).expect("key() validated the replacement hash");
            ((hash, stage), file)
        })
        .collect()
}

/// The `-Od` build of `base` in `dir` (`nvidia-od/`, its own `wide` beside it), if there is one.
fn load_od(
    made: &Made,
    dir: &Path,
    fname: &std::ffi::OsStr,
    base: &File,
    label: &str,
    refused: &mut u64,
) -> Option<Box<File>> {
    let dir = dir.join("nvidia-od");
    let mut od = load_variant(made, &dir.join(fname), base, label, refused)?;
    od.wide = load_variant(made, &dir.join("heap-2097152").join(fname), base, &format!("{label} wide"), refused)
        .map(Box::new);
    Some(Box::new(od))
}

/// The build of `base` in `dir` ([`SOUND`] or a folder in it, its own `wide` beside it) that gives the card sound rays alone, if
/// there is one.
fn load_sound(made: &Made, dir: &Path, fname: &std::ffi::OsStr, base: &File, refused: &mut u64) -> Option<Box<File>> {
    let mut sound = load_variant(made, &dir.join(fname), base, SOUND, refused)?;
    sound.wide = load_variant(made, &dir.join("heap-2097152").join(fname), base, "sound-rays wide", refused).map(Box::new);
    Some(Box::new(sound))
}

/// The build of `base` in `dir` ([`NO_RAYS`], its own `wide` beside it) whose rays all miss, if there is one: it has the
/// structures of `base` nowhere in it, so none is bound for it.
fn load_no_rays(made: &Made, dir: &Path, fname: &std::ffi::OsStr, base: &File, refused: &mut u64) -> Option<Box<File>> {
    let mut load = |path: PathBuf, label| {
        let mut file = load_variant(made, &path, base, label, refused)?;
        file.views.clear();
        file.heap = false;
        Some(file)
    };
    let mut file = load(dir.join(fname), NO_RAYS)?;
    file.wide = load(dir.join("heap-2097152").join(fname), "no-rays wide").map(Box::new);
    Some(Box::new(file))
}

/// A variant inherits the portable file's interface and structure views.
/// Only installed replacements qualify, so removing one also removes its variant.
fn attach_variants(made: &Made, files: &mut HashMap<(String, &'static str), File>, refused: &mut u64) {
    let dir = made.dir;
    for file in files.values_mut() {
        let fname = file
            .path
            .file_name()
            .expect("loaded from the folder")
            .to_owned();
        file.wide = load_variant(made, &dir.join("heap-2097152").join(&fname), file, "wide", refused).map(Box::new);
        file.od = load_od(made, dir, &fname, file, "-Od", refused);
        file.exact = load_variant(made, &dir.join(EXACT).join(&fname), file, EXACT, refused).map(Box::new);
        file.sound = load_sound(made, &dir.join(SOUND), &fname, file, refused);
        file.no_rays = load_no_rays(made, &dir.join(NO_RAYS), &fname, file, refused);
        let unguarded_dir = dir.join("committed-unguarded");
        if let Some(mut unguarded) = load_variant(made, &unguarded_dir.join(&fname), file, "unguarded", refused) {
            unguarded.wide =
                load_variant(made, &unguarded_dir.join("heap-2097152").join(&fname), file, "unguarded wide", refused)
                    .map(Box::new);
            file.unguarded = Some(Box::new(unguarded));
        }
        for &(switch, folder) in TITLE_FORMS.iter().chain(ASKED_FORMS) {
            let dir = dir.join(folder);
            let Some(mut title) = load_variant(made, &dir.join(&fname), file, folder, refused) else { continue };
            let wide = dir.join("heap-2097152").join(&fname);
            title.wide = load_variant(made, &wide, file, &format!("{folder} wide"), refused).map(Box::new);
            title.od = load_od(made, &dir, &fname, file, &format!("{folder} -Od"), refused);
            let exact = made.dir.join(EXACT).join(folder).join(&fname);
            title.exact = load_variant(made, &exact, file, &format!("{folder} {EXACT}"), refused).map(Box::new);
            title.sound = load_sound(made, &made.dir.join(SOUND).join(folder), &fname, file, refused);
            file.title.push((switch, Box::new(title)));
        }
    }
}

/// The file names of `paths` (those that are not valid Unicode left out).
fn file_names(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().filter_map(|p| p.file_name()?.to_str().map(str::to_owned)).collect()
}

/// Whether `name` is an HLSL source, by its extension in any case.
fn is_hlsl(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("hlsl"))
}

/// Why a folder that gave no usable replacement deserves a warning: every
/// program then runs as translated, without what the replacements mend and
/// save. (The rays stay: the 59 ray tracing programs, translated without a
/// replacement, all give theirs to the card.) The usual cause is
/// naming the HLSL sources (`shaders\replace`) in place of the compiled
/// folder the build writes (`target\shader-replace`). `None` when something
/// is usable.
fn nothing_usable(usable: usize, names: &[String]) -> Option<String> {
    if usable > 0 {
        return None;
    }
    let sources = names.iter().filter(|n| is_hlsl(n)).count();
    Some(if sources > 0 {
        format!(
            "no usable replacement: the folder holds {sources} HLSL sources (.hlsl), not compiled .dxil files; \
             name the compiled folder the build writes (target\\shader-replace, or bin\\shader-replace in the \
             package). Without them every program runs as translated: rays and all, but without what the \
             replacements mend, and slower"
        )
    } else {
        "no usable replacement in the folder: every program runs as translated, rays and all, but without what the \
         replacements mend, and slower (LEONIDA_SHADER_REPLACE=0 is the way to run without them on purpose)"
            .to_owned()
    })
}

#[cfg(test)]
#[test]
fn a_folder_of_sources_or_of_nothing_is_warned_about_and_a_usable_one_is_not() {
    let names = |list: &[&str]| list.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let sources = names(&["002e93a6cc2aa355.compute.hlsl", "002e93a6cc2aa355.compute.views"]);
    assert!(nothing_usable(0, &sources).is_some_and(|w| w.contains("1 HLSL sources") && w.contains("target\\shader-replace")));
    assert!(nothing_usable(0, &names(&[])).is_some_and(|w| w.contains("no usable replacement in the folder")));
    assert_eq!(nothing_usable(85, &sources), None);
    // Any case of the extension.
    assert!(nothing_usable(0, &names(&["002E93A6CC2AA355.COMPUTE.HLSL"])).is_some_and(|w| w.contains("1 HLSL sources")));
}

#[cfg(test)]
#[test]
fn a_folder_of_hlsl_sources_reads_as_nothing_usable_and_its_names_give_the_hint() {
    let dir = std::env::temp_dir().join(format!("leonida-shader-replace-sources-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["002e93a6cc2aa355.compute.hlsl", "02737aba304c298a.compute.HLSL", "002e93a6cc2aa355.compute.views"] {
        std::fs::write(dir.join(name), b"// source, not a container").unwrap();
    }
    let files = read(&dir).expect("a readable folder");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
    paths.sort();
    let warning = nothing_usable(files.len(), &file_names(&paths));
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(files.is_empty());
    assert!(warning.is_some_and(|w| w.contains("2 HLSL sources") && w.contains("target\\shader-replace")));
}

/// The (hash, stage name, stage) a file of the folder is for, by its name:
/// `<16 lower-case hex digits>.<stage><suffix>`.
fn key(name: &str, suffix: &str) -> Option<(String, &'static str, ShaderKind)> {
    name.strip_suffix(suffix)
        .and_then(|stem| stem.split_once('.'))
        .filter(|(hash, _)| ReplacementHash::parse(hash).is_some())
        .and_then(|(hash, stage)| STAGES.iter().find(|s| s.0 == stage).map(|s| (hash.to_owned(), s.0, s.1)))
}

/// The structure views a `.views` file declares: one per line, `<k> <root
/// parameter> <dword>` (decimal; `#` begins a comment), `k` below
/// `RTAS_VIEWS` and each at most once, the dword a multiple of 8 (a view
/// descriptor is 32 bytes), optionally followed by the word `positions`
/// ([`View`]); and a line `heap` for a replacement that also picks
/// structures from the view heap. Whether it has that line.
fn views(path: &Path) -> Result<(Vec<View>, bool), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("unreadable: {e}"))?;
    let mut views: Vec<View> = Vec::new();
    let mut heap = false;
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if line == "heap" {
            heap = true;
            continue;
        }
        let bad =
            |what: &str| format!("line {}: {what} (a line is `<k> <root parameter> <dword>` [positions])", n + 1);
        let mut words: Vec<&str> = line.split_whitespace().collect();
        let positions = words.len() == 4 && words[3] == "positions";
        if positions {
            words.pop();
        }
        let words: Vec<u32> = words
            .into_iter()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| bad("not three decimal numbers"))?;
        let &[k, slot, dword] = words.as_slice() else {
            return Err(bad("not three numbers"));
        };
        if k >= u32::from(RTAS_VIEWS) {
            return Err(bad(&format!("structure view {k}: there are {RTAS_VIEWS} (t{SLOT_RTAS}..)")));
        }
        let slot = u8::try_from(slot).map_err(|_| bad(&format!("root parameter {slot}")))?;
        if dword % 8 != 0 {
            return Err(bad(&format!("dword {dword} is not the start of a descriptor (a multiple of 8)")));
        }
        if views.iter().any(|v| u32::from(v.k) == k) {
            return Err(bad(&format!("structure view {k} declared twice")));
        }
        views.push(View { k: k as u8, slot, dword, positions });
    }
    if views.is_empty() {
        return Err("it declares no structure view".to_owned());
    }
    Ok((views, heap))
}

/// What an `.interface` file declares ([`Interface`]).
fn read_interface(path: &Path) -> Result<Interface, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("unreadable: {e}"))?;
    let mut f = Interface::default();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let bad = |what: &str| format!("line {}: {what}", n + 1);
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["user", index, "group-base"] => {
                let index = index.parse().map_err(|_| bad("not a decimal user-data dword"))?;
                if f.group_base.replace(index).is_some() {
                    return Err(bad("the group base declared twice"));
                }
            }
            ["strides"] => f.strides = true,
            ["sampler", at, w @ ..] if (4..=5).contains(&w.len()) => {
                let at: usize = at.parse().map_err(|_| bad("not a decimal sampler number"))?;
                if at != f.samplers.len() {
                    return Err(bad(&format!("sampler {at} where s{} comes next", f.samplers.len())));
                }
                let compare = match w.get(4) {
                    None => false,
                    Some(&"compare") => true,
                    Some(_) => return Err(bad("the word after the sampler's four is not `compare`")),
                };
                let mut words = [0u32; 4];
                for (k, word) in w[..4].iter().enumerate() {
                    words[k] = u32::from_str_radix(word.trim_start_matches("0x"), 16)
                        .map_err(|_| bad("a sampler word that is not hex"))?;
                }
                f.samplers.push((words, compare));
            }
            _ => {
                return Err(bad(
                    "not `user <index> group-base`, `strides` or `sampler <n> <four hex words> [compare]`",
                ));
            }
        }
    }
    Ok(f)
}

/// A file of the folder: its key (hash, stage) and contents, or why it is
/// refused.
fn load(path: &Path) -> Result<((String, &'static str), File), String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let Some((hash, stage, kind)) = key(name, ".dxil") else {
        return Err(
            "not named <16 lower-case hex digits>.<vertex|pixel|compute|mesh>.dxil (or .views, a declaration)".to_owned()
        );
    };
    let mut bytes = std::fs::read(path).map_err(|e| format!("unreadable: {e}"))?;
    let c = Container::parse(&bytes).map_err(|e| format!("its container does not parse ({e})"))?;
    if c.size != bytes.len() {
        return Err(format!("{} bytes, its container {}", bytes.len(), c.size));
    }
    let part = c.part(FourCC::DXIL).ok_or("a container without a DXIL part")?;
    let program = DxilProgram::parse(part.data).map_err(|e| format!("its DXIL part does not parse: {e}"))?;
    if program.kind != kind {
        return Err(format!("a {:?} program, named {stage}", program.kind));
    }
    if c.part(FourCC::RTS0).is_some() {
        return Err("it has a root signature of its own (RTS0); the host's is made from the translation".to_owned());
    }
    let bindings = bindings(&c)?;
    let native_16bit = uses_native_16bit(&c);
    let digest = leonida_shader::emit::container_digest(&bytes);
    let digest_set = bytes[4..20] != digest;
    if digest_set {
        bytes[4..20].copy_from_slice(&digest);
    }
    let file = File {
        path: path.to_owned(),
        bytes,
        digest_set,
        bindings,
        native_16bit,
        views: Vec::new(),
        heap: false,
        interface: None,
        promoted: None,
        wide: None,
        od: None,
        unguarded: None,
        title: Vec::new(),
        exact: None,
        sound: None,
        no_rays: None,
    };
    Ok(((hash, stage), file))
}

/// `SFI0`'s feature bit for native 16-bit (low precision) types, which dxc
/// sets for a program compiled with `-enable-16bit-types` that uses them
/// (`float16_t`, `uint16_t`).
const SFI0_NATIVE_LOW_PRECISION: u64 = 1 << 18;

/// Whether the container's program uses native 16-bit types (its `SFI0`
/// feature bits), which only a device with native 16-bit shader operations
/// runs.
fn uses_native_16bit(c: &Container) -> bool {
    c.part(FourCC::SFI0)
        .and_then(|p| p.data.get(..8))
        .is_some_and(|b| u64::from_le_bytes(b.try_into().expect("8 bytes")) & SFI0_NATIVE_LOW_PRECISION != 0)
}

/// Why a replacement cannot run on the host device, if it cannot: its
/// program uses native 16-bit types (`uses`) and the device reports no
/// native 16-bit shader operations (`device`, `crate::host::native_16bit_ops`).
/// An unknown answer (no host device yet, as offline, or a failed query)
/// refuses nothing: the pipeline's creation is then the test.
fn device_refusal(uses: bool, device: Option<bool>) -> Option<&'static str> {
    (uses && device == Some(false)).then_some(
        "it uses native 16-bit types (float16_t) and the host device has no native 16-bit shader operations",
    )
}

/// The resources a container binds by register (`PSV0`: the runtime
/// info's size and the info, the resource count, the record size, the
/// records, each starting type, space, lower and upper register, from
/// version 1 (24-byte records) then the resource kind and flags).
fn bindings(c: &Container) -> Result<Vec<Binding>, String> {
    let psv = c.part(FourCC::PSV0).ok_or("no PSV0 part: its bindings cannot be checked")?.data;
    let word = |at: usize| {
        psv.get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
            .ok_or_else(|| "a PSV0 part cut short".to_owned())
    };
    let info = word(0)? as usize;
    let count = word(4 + info)? as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    let stride = word(8 + info)? as usize;
    if stride < 16 {
        return Err(format!("PSV0 resource records of {stride} bytes"));
    }
    (0..count)
        .map(|i| {
            let at = 12 + info + i * stride;
            Ok(Binding {
                kind: word(at)?,
                space: word(at + 4)?,
                lower: word(at + 8)?,
                upper: word(at + 12)?,
                structure: stride >= 24 && word(at + 16)? == KIND_STRUCTURE,
                resource_kind: if stride >= 24 { Some(word(at + 16)?) } else { None },
            })
        })
        .collect()
}

/// Whether the host's root signature declares register `register` of
/// binding `b`'s kind for a stage translated as `host`
/// (`pipeline::host::HostPipeline::new`): user data as root constants at
/// `b0 space0`, root views at `b/t/u<root parameter> space1` (SRVs and UAVs
/// are raw views or, the layer's own, root descriptors), immediate samplers
/// at `s<n> space0`. A structure binds only at a host structure's slot
/// (`t<SLOT_RTAS + k>`), and nothing else does.
///
/// With `promoted` (the replacement's, [`Promoted`]): also its root views at `b/t<128+> space1`
/// and its table views in [`PROMOTED_TABLE_SPACE`], each of the shape it declares.
fn declared(host: &HostShader, promoted: Option<&Promoted>, b: &Binding, register: u32) -> bool {
    let root = |slots: &[u8]| b.space == ROOT_CBV_SPACE && u8::try_from(register).is_ok_and(|r| slots.contains(&r));
    let promoted_root = |views: fn(&Promoted) -> &[PromotedRoot]| {
        b.space == ROOT_CBV_SPACE
            && promoted.is_some_and(|p| views(p).iter().any(|v| u32::from(v.reg) == register))
    };
    let table = |uav: bool| {
        b.space == PROMOTED_TABLE_SPACE
            && promoted.is_some_and(|p| {
                p.tables.iter().any(|t| t.uav == uav && u32::from(t.reg) == register && b.has_shape(t.shape))
            })
    };
    match b.kind {
        2 => {
            (b.space == USER_DATA_SPACE && register == 0 && host.user_data_dwords() > 0)
                || root(&host.root_cbvs)
                || promoted_root(|p| &p.cbvs)
        }
        4 if b.space == PROMOTED_TABLE_SPACE => table(false),
        4 => {
            (root(&host.root_srvs) && u8::try_from(register).is_ok_and(is_rtas_slot) == b.structure)
                || (!b.structure && promoted_root(|p| &p.srvs))
        }
        3 => table(false),
        6 => table(true),
        7 if b.space == PROMOTED_TABLE_SPACE => table(true),
        7 => root(&host.root_uavs),
        1 => b.space == SAMPLER_SPACE && (register as usize) < host.static_samplers.len(),
        _ => false,
    }
}

/// What the host declares for a stage translated as `host`, for the log.
fn interface(host: &HostShader) -> String {
    let slots = |s: &[u8]| s.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
    let user = host
        .user_data
        .iter()
        .map(|u| format!("{}:{}/{:?}/{}", u.index, u.slot, u.root, u.dword))
        .collect::<Vec<_>>()
        .join(" ");
    let (structures, raw): (Vec<u8>, Vec<u8>) = host.root_srvs.iter().partition(|&&s| is_rtas_slot(s));
    format!(
        "user data b0 space0 {} dwords [dword:root parameter/type/dword {user}]; root CBVs b space1 [{}]; raw SRVs t \
         space1 [{}]; structures t space1 [{}]; raw UAVs u space1 [{}]; immediate samplers s0..s{} space0",
        host.user_data_dwords(),
        slots(&host.root_cbvs),
        slots(&raw),
        slots(&structures),
        slots(&host.root_uavs),
        host.static_samplers.len() as i64 - 1,
    )
}

/// The declared structure views, for the log: `t<slot>=<root parameter>/<dword>`, and
/// `+positions` for one declared with them.
fn views_text(views: &[View]) -> String {
    if views.is_empty() {
        return "none declared".to_owned();
    }
    let positions = |v: &View| {
        if v.positions {
            format!("+positions(u{},u{})", crate::rt::SLOT_INSTANCES + v.k, crate::rt::SLOT_POOL)
        } else {
            String::new()
        }
    };
    views
        .iter()
        .map(|v| format!("t{}={}/{}{}", SLOT_RTAS + v.k, v.slot, v.dword, positions(v)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a container binds the positions' pool (`u<SLOT_POOL> space1`).
fn reads_positions(file: &File) -> bool {
    file.bindings.iter().any(|b| {
        b.kind == 7 && b.space == ROOT_CBV_SPACE && (b.lower..=b.upper).contains(&u32::from(crate::rt::SLOT_POOL))
    })
}

/// vkd3d-proton's hash of a shader (`vkd3d_shader_hash`, FNV-1 over the
/// bytes): the name of its dumps (`VKD3D_SHADER_DUMP_PATH`).
fn fnv1(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| h.wrapping_mul(0x0000_0100_0000_01b3) ^ u64::from(b))
}

/// `host` with the structure views `views` declared as the translation of a
/// substituted walk declares them (`emit::sites`): root SRV `SLOT_RTAS + k`,
/// and a user-data dword of kind `USER_RTAS + k` naming the view's table and
/// dword, at the first dword after the translation's last (so the root
/// constants, `user_data_dwords`, cover it). A view the translation already
/// declares must be declared at the same place; why not otherwise.
fn with_views(host: &HostShader, views: &[View]) -> Result<HostShader, String> {
    let mut with = host.clone();
    for v in views {
        let root = RootType::Other(USER_RTAS + u32::from(v.k));
        if let Some(u) = host.user_data.iter().find(|u| u.root == root) {
            if (u.slot, u.dword) != (v.slot, v.dword) {
                return Err(format!(
                    "it declares structure view {} at root parameter {} dword {}, the translation at root parameter {} \
                     dword {}",
                    v.k, v.slot, v.dword, u.slot, u.dword
                ));
            }
        } else {
            let index = with.user_data.iter().map(|u| u.index + 1).max().unwrap_or(0);
            with.user_data.push(UserData { index, slot: v.slot, root, dword: v.dword });
        }
        let slot = SLOT_RTAS + v.k;
        if !with.root_srvs.contains(&slot) {
            with.root_srvs.push(slot);
        }
        if v.positions {
            for slot in [crate::rt::SLOT_INSTANCES + v.k, crate::rt::SLOT_POOL, SLOT_RT_COUNTS] {
                if !with.root_uavs.contains(&slot) {
                    with.root_uavs.push(slot);
                }
            }
        }
    }
    Ok(with)
}

/// `host` with the user-data dword of the shifts of `promoted`'s raw views
/// (`leonida_shader::emit::USER_PROMOTED_SHIFTS`), where it reads one: at the dword its files
/// name, which no dword of the translation's may be (the root constants then cover it).
fn with_shifts(mut host: HostShader, promoted: Option<&Promoted>) -> Result<HostShader, String> {
    let Some(dword) = promoted.and_then(|p| p.shift_dword) else {
        return Ok(host);
    };
    if let Some(u) = host.user_data.iter().find(|u| u.index == dword) {
        return Err(format!(
            "its dword of shifts {dword} is the translation's user data (root parameter {} {:?} dword {})",
            u.slot, u.root, u.dword
        ));
    }
    host.user_data.push(UserData {
        index: dword,
        slot: 0,
        root: RootType::Other(leonida_shader::emit::USER_PROMOTED_SHIFTS),
        dword: 0,
    });
    Ok(host)
}

/// `promoted`'s bindings, for the log (nothing without any).
fn promoted_text(promoted: Option<&Promoted>) -> String {
    let Some(p) = promoted else {
        return String::new();
    };
    let roots = |class: char, views: &[PromotedRoot]| {
        views.iter().map(|v| format!("{class}{}={}/{}", v.reg, v.table, v.entry)).collect::<Vec<_>>().join(",")
    };
    let tables = p
        .tables
        .iter()
        .map(|t| format!("{}{}={}/{}", if t.uav { 'u' } else { 't' }, t.reg, t.table, t.entry))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "; promoted: root CBVs space1 [{}], root SRVs space1 [{}], table views space{PROMOTED_TABLE_SPACE} [{tables}], \
         shifts at dword {:?}",
        roots('b', &p.cbvs),
        roots('t', &p.srvs),
        p.shift_dword
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NvidiaShadowPolicy {
    UseO3,
    UseOd,
    SkipByOverride,
    SkipMissingOd,
}

/// Selects how `191ecaed66eea3b1` (`CS_ShadowRenderTiledCascades`) is loaded:
/// - Only NVIDIA Blackwell (`RTX 50xx`) on `616.00..621.00` triggers `ptxas` OOM
///   (#249/#230/#520/#750); it automatically selects the `-Od` sidecar (falling back to
///   `SkipMissingOd` if `nvidia-od/` is absent).
/// - Ada/Ampere/Turing (`#1201`) keep the `-O3` replacement so blocky shadows do not regress.
/// - `LEONIDA_NVIDIA_SHADOW_REPLACE` overrides: `1`/`o3`/`on`, `od`, or `0`/`off`/`skip`.
fn nvidia_shadow_policy(
    hash: &str,
    stage: &str,
    env_override: Option<&str>,
    driver_version: Option<u32>,
    is_blackwell: bool,
    has_od: bool,
) -> NvidiaShadowPolicy {
    if stage != "compute" || hash != "191ecaed66eea3b1" {
        return NvidiaShadowPolicy::UseO3;
    }
    match env_override.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "o3" | "on") => return NvidiaShadowPolicy::UseO3,
        Some("od") => {
            return if has_od {
                NvidiaShadowPolicy::UseOd
            } else {
                NvidiaShadowPolicy::UseO3
            };
        }
        Some("0" | "off" | "skip") => return NvidiaShadowPolicy::SkipByOverride,
        _ => {}
    }
    if tires_the_compiler(driver_version, is_blackwell) {
        return if has_od {
            NvidiaShadowPolicy::UseOd
        } else {
            NvidiaShadowPolicy::SkipMissingOd
        };
    }
    NvidiaShadowPolicy::UseO3
}

/// Reads NVIDIA driver/Blackwell metadata only if the host D3D12 device is
/// already initialized. Offline `leonida translate` runs without a host device and
/// must not lazily initialize D3D12 here, because host creation mutates the
/// process-wide `HOST_MAX_WAVE` mid-run (#3238).
fn initialized_nvidia_shadow_info<T>(
    cell: &std::sync::OnceLock<Option<T>>,
    inspect: impl FnOnce(&T) -> (Option<u32>, bool),
) -> (Option<u32>, bool) {
    match crate::host::initialized(cell) {
        Some(host) => inspect(host),
        None => (None, false),
    }
}

/// Puts the replacement for program `hash` of `stage`, if the folder has a
/// usable one, in place of `host`'s code, with the structure views it
/// declares added to the interface. The file's path when it did.
pub fn apply(hash: &str, stage: &str, host: &mut HostShader) -> Option<&'static Path> {
    let base = pick_switched_variant(entry(hash, stage)?);
    let o3_variant = pick_heap_variant(base);
    let od_variant = base.od.as_deref().and_then(pick_heap_variant);
    let env = std::env::var("LEONIDA_NVIDIA_SHADOW_REPLACE").ok();
    let file = if stage == "compute" && hash == "191ecaed66eea3b1" {
        let (ver, blackwell) = initialized_nvidia_shadow_info(crate::host::host_cell(), |h| {
            (h.nvidia_driver_version(), h.is_nvidia_blackwell())
        });
        match nvidia_shadow_policy(hash, stage, env.as_deref(), ver, blackwell, od_variant.is_some()) {
            NvidiaShadowPolicy::SkipByOverride => {
                tracing::warn!(hash, "shader replacement skipped by LEONIDA_NVIDIA_SHADOW_REPLACE override");
                return None;
            }
            NvidiaShadowPolicy::SkipMissingOd => {
                if let Some(version) = ver {
                    tracing::warn!(
                        hash,
                        driver = format_args!("{}.{:02}", version / 100, version % 100),
                        "shader replacement skipped on NVIDIA Blackwell 616-620 driver (nvidia-od sidecar missing; set LEONIDA_NVIDIA_SHADOW_REPLACE=1 to force)"
                    );
                } else {
                    tracing::warn!(hash, "shader replacement skipped (nvidia-od sidecar missing)");
                }
                return None;
            }
            NvidiaShadowPolicy::UseOd => {
                let driver = ver.map_or_else(|| "override".to_owned(), |v| format!("{}.{:02}", v / 100, v % 100));
                tracing::info!(
                    hash,
                    driver = %driver,
                    "shader replacement using -Od variant for 191ecaed66eea3b1 on NVIDIA Blackwell 616-620 driver to avoid compiler OOM (#249) while keeping shadow fixes (#1201/#1215)"
                );
                od_variant?
            }
            NvidiaShadowPolicy::UseO3 => {
                if env
                    .as_deref()
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("od"))
                    && od_variant.is_none()
                {
                    tracing::warn!(
                        hash,
                        stage,
                        "LEONIDA_NVIDIA_SHADOW_REPLACE=od requested, but nvidia-od variant is missing; falling back to default replacement"
                    );
                }
                o3_variant?
            }
        }
    } else {
        o3_variant?
    };
    if let Some(why) = device_refusal(file.native_16bit, crate::host::native_16bit_ops()) {
        REFUSED.fetch_add(1, Relaxed);
        tracing::warn!(
            hash,
            stage,
            file = %file.path.display(),
            "shader replacement refused: {why}; the translation is used"
        );
        return None;
    }
    let with = match with_views(host, &file.views).and_then(|with| with_shifts(with, file.promoted.as_ref())) {
        Ok(with) => with,
        Err(why) => {
            REFUSED.fetch_add(1, Relaxed);
            tracing::warn!(
                hash,
                stage,
                file = %file.path.display(),
                "shader replacement refused: {why}; the translation is used"
            );
            return None;
        }
    };
    let with = if rays_all_miss(hash) { no_structures(with) } else { with };
    let undeclared = file.bindings.iter().find_map(|b| {
        let unbounded = b.upper < b.lower || b.upper - b.lower >= 256;
        (unbounded || (b.lower..=b.upper).any(|r| !declared(&with, file.promoted.as_ref(), b, r))).then_some(b)
    });
    if let Some(b) = undeclared {
        REFUSED.fetch_add(1, Relaxed);
        tracing::warn!(
            hash,
            stage,
            file = %file.path.display(),
            "shader replacement refused: it binds {b}, which the host does not declare for this program (it \
             declares: {}{}); the translation is used",
            interface(&with),
            promoted_text(file.promoted.as_ref()),
        );
        return None;
    }
    *host = with;
    host.dxil = file.bytes.clone();
    // The replacement's own code says how it reads its views: no place is
    // shown an unsigned twin for it (`crate::halves`).
    host.half_views.clear();
    host.half_accesses = 0;
    // And it takes every entry of its tables as a view's slot alone: none
    // is named by its bytes' place for it
    // (`leonida_shader::emit::BYTES_IN_HEAP`).
    host.slot_views = host
        .user_data
        .iter()
        .filter(|u| u.root == RootType::Table)
        .map(|u| (u.slot, leonida_shader::emit::EVERY_ENTRY))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    // (nor are the translation's meetings its)
    host.lds_meetings = [0; 2];
    REPLACED.fetch_add(1, Relaxed);
    if file.heap {
        let mut heap = HEAP.lock().unwrap_or_else(|e| e.into_inner());
        let hash = ReplacementHash::parse(hash).expect("entry validated the replacement hash");
        if !heap.contains(&hash) {
            heap.push(hash);
        }
    }
    tracing::info!(
        hash,
        stage,
        file = %file.path.display(),
        size = file.bytes.len(),
        blake3 = %&blake3::hash(&file.bytes).to_hex()[..16],
        vkd3d_hash = format_args!("{:016x}", fnv1(&file.bytes)),
        digest = if file.digest_set { "set (the file's did not match)" } else { "kept" },
        structure_views = %views_text(&file.views),
        heap_structures = file.heap,
        positions = if reads_positions(file) { "read" } else { "not read" },
        interface = %interface(host),
        promoted = %promoted_text(file.promoted.as_ref()),
        "shader replaced"
    );
    Some(&file.path)
}

/// Program `hash` of `stage` does not translate: said if the folder has a
/// replacement for it, which then is not used.
pub fn untranslated(hash: &str, stage: &str) {
    let Some(file) = file(hash, stage) else {
        return;
    };
    if file.interface.is_some() {
        // Its interface from the layout was refused: said there.
        return;
    }
    UNTRANSLATED.fetch_add(1, Relaxed);
    tracing::warn!(
        hash,
        stage,
        file = %file.path.display(),
        "shader replacement not used: the program does not translate, and its binding interface comes from the \
         translation"
    );
}

/// For program `hash` of `stage`, which does not translate, the interface
/// its replacement's `.interface` file asks for, if the folder has both: what
/// [`apply`] then puts the replacement in. Made from the console layout
/// `native`, as the translation binds the same parameters:
/// - user data for each `Constants` and `Table` parameter: dword `d` of the
///   parameter at index `user_data + d` (a parameter's ranges share it);
/// - the table lists `t<SLOT_TABLES>` when a table holds views;
/// - root descriptors (`Descriptor` parameters) as root views `b`, `t` or
///   `u<root parameter> space1` by the kind the used-resource list gives (a
///   root UAV gets no bias dword: the replacement reads it from its start);
/// - what the file adds ([`Interface`]).
///
/// A program with a spilled user-data table is refused (its parameters'
/// dwords are not where the layout says), as is a layout parameter of another
/// kind.
pub fn without_translation(hash: &str, stage: &str, native: &NativeProgram) -> Option<HostShader> {
    let file = file(hash, stage)?;
    let f = file.interface.as_ref()?;
    let refuse = |why: String| {
        REFUSED.fetch_add(1, Relaxed);
        tracing::warn!(hash, stage, file = %file.path.display(), "shader replacement refused: {why}");
        None
    };
    if leonida_shader::spill::is_spilled(native) {
        return refuse("the program does not translate and has a spilled user-data table".to_owned());
    }
    let mut host = HostShader {
        stage: native.stage,
        dxil: Vec::new(),
        user_data: Vec::new(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        table_lists: Vec::new(),
        root_constants: Vec::new(),
        root_srvs: Vec::new(),
        root_uavs: Vec::new(),
        root_indexed_views: Vec::new(),
        half_views: Vec::new(),
        half_accesses: 0,
        lds_meetings: [0; 2],
        constant_reads: Vec::new(),
        slot_views: Vec::new(),
        packed_outputs: false,
    };
    for p in &native.layout {
        match p.root {
            RootType::Constants | RootType::Table => {
                for dword in 0..p.sgprs.max(1) {
                    let index = u32::from(p.user_data) + dword;
                    if !host.user_data.iter().any(|u| u.index == index) {
                        host.user_data.push(UserData { index, slot: p.slot, root: p.root, dword });
                    }
                }
            }
            RootType::Descriptor => {
                let kinds: Vec<ResourceType> =
                    native.used.iter().filter(|u| u.slot == p.slot && u.root == p.root).map(|u| u.kind).collect();
                let list = match kinds.first() {
                    Some(ResourceType::Cbv) => &mut host.root_cbvs,
                    Some(ResourceType::Srv) => &mut host.root_srvs,
                    Some(ResourceType::Uav) => &mut host.root_uavs,
                    _ => return refuse(format!("root descriptor parameter {} is read as {kinds:?}", p.slot)),
                };
                if !list.contains(&p.slot) {
                    list.push(p.slot);
                }
            }
            RootType::ImmediateSampler | RootType::ResourceHeap | RootType::SamplerHeap => {}
            RootType::Other(n) => return refuse(format!("a layout parameter of kind {n}")),
        }
    }
    let views_in_tables =
        native.used.iter().any(|u| u.root == RootType::Table && !matches!(u.kind, ResourceType::Sampler));
    if views_in_tables {
        host.root_srvs.push(SLOT_TABLES);
    }
    if f.strides {
        host.root_srvs.push(SLOT_STRIDES);
    }
    // The bytes each raw buffer view of the heap begins early by, as the
    // translation binds them for a program that reads views from tables or
    // the heap.
    if views_in_tables || f.strides {
        host.root_srvs.push(SLOT_SHIFTS);
    }
    if let Some(index) = f.group_base {
        if host.user_data.iter().any(|u| u.index == index) {
            return refuse(format!("user-data dword {index} is the layout's and the group base's"));
        }
        host.user_data.push(UserData { index, slot: 0, root: RootType::Other(USER_GROUP_BASE), dword: 0 });
    }
    for &(words, compare) in &f.samplers {
        let mut s = StaticSampler::from_words(words);
        if compare {
            s.filter |= 0x80;
        }
        host.samplers.push(words);
        host.static_samplers.push(s);
    }
    host.user_data.sort_by_key(|u| u.index);
    WITHOUT.fetch_add(1, Relaxed);
    tracing::debug!(
        hash,
        stage,
        file = %file.path.display(),
        interface = %interface(&host),
        "shader replacement: the program does not translate, the replacement's interface is made from the console \
         layout and its .interface file"
    );
    Some(host)
}

/// Whether the replacement in use for program `hash` picks structures from
/// the view heap (its `.views` file's `heap` line).
pub fn heap_structures(hash: &str) -> bool {
    ReplacementHash::parse(hash).is_some_and(|hash| {
        HEAP.lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&hash)
    })
}

/// Programs replaced, files refused and files for programs that do not
/// translate (and have no interface of their own), since the start.
pub fn counts() -> [u64; 3] {
    [REPLACED.load(Relaxed), REFUSED.load(Relaxed), UNTRANSLATED.load(Relaxed)]
}

/// The diagnostics report's line.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    let [replaced, refused, untranslated] = counts();
    let without_translation = WITHOUT.load(Relaxed);
    tracing::debug!(
        replaced,
        without_translation,
        refused,
        untranslated,
        "shader replacements since the start: programs replaced, of which without a translation (an interface \
         from the layout), files refused (when the folder was read or at the program's first use), files for \
         programs that do not translate"
    );
}

#[cfg(test)]
mod promoted_tests {
    use super::{Binding, Promoted, PromotedRoot, SHAPE_RAW, declared, shape};

    fn read(files: &[(&str, &str)]) -> Result<Promoted, String> {
        let mut p = Promoted::default();
        for (ext, text) in files {
            p.read(ext, text)?;
        }
        p.finish()?;
        Ok(p)
    }

    /// The four files read into one set of views, the raw ones given their fields of the dword of
    /// shifts: root SRV t<128 + k> at k, raw table SRV t<n> at 15 - n, raw table UAV u<n> past
    /// the SRVs' (15 - (highest raw SRV + 1) - n).
    #[test]
    fn the_files_read_into_views_and_fields() {
        let p = read(&[
            ("cbvs", "# comment\n128 1 18\n130 0 3\n"),
            ("srvs", "shift 7\n128 1 3 96\n129 0 28 2048\n"),
            ("tsrvs", "0 0 35 raw\n1 0 33 raw\n2 1 1 buf\n3 0 86 tex2du\n"),
            ("tuavs", "0 1 11 tex2d\n1 1 12 raw\n"),
        ])
        .unwrap();
        assert_eq!(p.cbvs[1], PromotedRoot { reg: 130, table: 0, entry: 3, bytes: 0 });
        assert_eq!(p.srvs[0].bytes, 96);
        assert_eq!(p.shift_dword, Some(7));
        let fields: Vec<_> = p.tables.iter().map(|t| (t.uav, t.reg, t.shift_field)).collect();
        assert_eq!(
            fields,
            [(false, 0, Some(15)), (false, 1, Some(14)), (false, 2, None), (false, 3, None), (true, 0, None), (true, 1, Some(12))]
        );
        assert_eq!(p.tables[3].shape, 2 | 0x80);
    }

    /// The files of views beside the sources of `shaders/replace` are ones the loader takes, and
    /// every register they bind is one their source declares: a file and a source that no longer
    /// go together would run with a view left out, or not at all.
    #[test]
    fn the_shipped_files_of_views_name_what_their_sources_declare() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        let mut sources = 0;
        for source in std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()) {
            if source.extension().is_none_or(|e| e != "hlsl") {
                continue;
            }
            let files: Vec<(&str, String)> = (super::PROMOTED_FILES.iter())
                .filter_map(|ext| Some((*ext, std::fs::read_to_string(source.with_extension(ext)).ok()?)))
                .collect();
            if files.is_empty() {
                continue;
            }
            sources += 1;
            let files: Vec<(&str, &str)> = files.iter().map(|(ext, text)| (*ext, text.as_str())).collect();
            let views = read(&files).unwrap_or_else(|e| panic!("{}: {e}", source.display()));
            let mut text = std::fs::read_to_string(&source).unwrap();
            // (Two programs may share their body, in a file of its own.)
            let within: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("#include \"")?.strip_suffix('"')).collect();
            let within: String = within.iter().map(|name| std::fs::read_to_string(dir.join(name)).unwrap()).collect();
            text.push_str(&within);
            let text: String = text.split_whitespace().collect();
            let roots = [('b', &views.cbvs), ('t', &views.srvs)].map(|(kind, of)| of.iter().map(move |v| (kind, v.reg, 1)));
            let tables = views.tables.iter().map(|t| (if t.uav { 'u' } else { 't' }, t.reg, 2));
            for (kind, reg, space) in roots.into_iter().flatten().chain(tables) {
                assert!(text.contains(&format!("register({kind}{reg},space{space})")), "{}: {kind}{reg}", source.display());
            }
        }
        assert!(sources > 0);
    }

    /// What cannot be bound is refused: no dword of shifts for a raw view, two views on one field,
    /// a root view below t128, bytes out of range, a register twice, an unknown shape.
    #[test]
    fn what_cannot_be_bound_is_refused() {
        assert!(read(&[("srvs", "128 1 3 96\n")]).is_err());
        assert!(read(&[("tsrvs", "0 0 1 raw\n")]).is_err());
        assert!(read(&[("tsrvs", "0 0 1 tex2d\n")]).is_ok());
        assert!(read(&[("srvs", "shift 6\n143 1 3 96\n"), ("tsrvs", "0 0 1 raw\n")]).is_err());
        assert!(read(&[("srvs", "shift 6\n144 1 3 96\n")]).is_err());
        assert!(read(&[("cbvs", "127 1 3\n")]).is_err());
        assert!(read(&[("srvs", "shift 6\n128 1 3 8\n")]).is_err());
        assert!(read(&[("cbvs", "128 1 3\n128 1 4\n")]).is_err());
        assert!(read(&[("tsrvs", "0 0 1 cube9\n")]).is_err());
        assert!(read(&[("srvs", "shift 6\n128 1 3 96\n"), ("tsrvs", "shift 7\n0 0 1 tex2d\n")]).is_err());
        assert!(read(&[("cbvs", "# nothing\n")]).is_err());
        assert_eq!(shape("raw"), Some(SHAPE_RAW));
        assert_eq!(shape("bufu"), Some(10 | 0x80));
        assert_eq!(shape("rawu"), None);
    }

    /// A compute program that is given nothing.
    pub(super) fn no_shader() -> leonida_shader::emit::HostShader {
        leonida_shader::emit::HostShader {
            stage: leonida_shader::HwStage::Cs,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            table_lists: Vec::new(),
            root_constants: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            packed_outputs: false,
        }
    }

    /// A replacement's promoted registers count as declared only with its files, each table view
    /// of the shape it declares (raw against typed, and the dimension).
    #[test]
    fn promoted_registers_are_declared_by_the_files_alone() {
        let host = no_shader();
        let p = read(&[("cbvs", "128 1 3\n"), ("srvs", "shift 6\n129 0 2 64\n"), ("tsrvs", "0 0 4 tex2d\n1 0 5 raw\n")]).unwrap();
        let b = |kind, space, reg, resource_kind| Binding { kind, space, lower: reg, upper: reg, structure: false, resource_kind };
        assert!(declared(&host, Some(&p), &b(2, 1, 128, None), 128));
        assert!(!declared(&host, None, &b(2, 1, 128, None), 128));
        assert!(declared(&host, Some(&p), &b(4, 1, 129, Some(11)), 129));
        assert!(!declared(&host, Some(&p), &b(4, 1, 128, Some(11)), 128));
        assert!(declared(&host, Some(&p), &b(3, 2, 0, Some(2)), 0));
        assert!(!declared(&host, Some(&p), &b(3, 2, 0, Some(7)), 0), "another dimension");
        assert!(declared(&host, Some(&p), &b(4, 2, 1, Some(11)), 1));
        assert!(!declared(&host, Some(&p), &b(3, 2, 1, Some(10)), 1), "typed against raw");
        assert!(!declared(&host, Some(&p), &b(6, 2, 0, Some(2)), 0), "an SRV is no UAV");
    }
}

#[cfg(test)]
mod tests {
    use super::{NvidiaShadowPolicy, nvidia_shadow_policy};

    /// A container the reader takes: a compute program of no instruction and a `PSV0` of no binding.
    fn empty_compute() -> Vec<u8> {
        let words = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let dxil = words(&[0x5_0066, 7, u32::from_le_bytes(*b"DXIL"), 0x106, 16, 4, u32::from_le_bytes(*b"BC\xC0\xDE")]);
        let psv = words(&[0, 0]);
        let mut bytes = b"DXBC".to_vec();
        bytes.extend_from_slice(&[0; 16]);
        let first = 40u32;
        let second = first + 8 + dxil.len() as u32;
        bytes.extend_from_slice(&words(&[1, second + 8 + psv.len() as u32, 2, first, second]));
        for (name, part) in [(b"DXIL", &dxil), (b"PSV0", &psv)] {
            bytes.extend_from_slice(name);
            bytes.extend_from_slice(&words(&[part.len() as u32]));
            bytes.extend_from_slice(part);
        }
        bytes
    }

    /// The shadow atlas programs' files are left out of a folder without the build's mark (an older package's), and
    /// they alone; with the mark they are used.
    #[test]
    fn the_shadow_atlas_files_are_used_only_beside_the_mark() {
        let dir = tempfile::tempdir().unwrap();
        let container = empty_compute();
        let kept = "0000000000000001";
        for hash in super::OLD_SHADOW_ATLAS.into_iter().chain([kept]) {
            std::fs::write(dir.path().join(format!("{hash}.compute.dxil")), &container).unwrap();
        }
        // The container by itself is a usable one.
        super::load(&dir.path().join(format!("{}.compute.dxil", super::OLD_SHADOW_ATLAS[0]))).map(|_| ()).unwrap();
        let hashes = |files: std::collections::HashMap<(String, &'static str), super::File>| {
            let mut hashes: Vec<String> = files.into_keys().map(|(hash, _)| hash).collect();
            hashes.sort();
            hashes
        };
        assert_eq!(hashes(super::read(dir.path()).unwrap()), [kept]);
        assert!(super::old_shadow_atlas(std::path::Path::new("C07823591D4C66C0.compute.views")));
        std::fs::write(dir.path().join(super::ATLAS_MARK), b"marked\n").unwrap();
        let mut all: Vec<String> = super::OLD_SHADOW_ATLAS.iter().map(|h| (*h).to_owned()).collect();
        all.push(kept.to_owned());
        all.sort();
        assert_eq!(hashes(super::read(dir.path()).unwrap()), all, "the mark is no replacement of its own");
    }

    /// A player's folder keeps what older packages put there: beside the build's list, a program and a 2,097,152-slot
    /// build that are not in it are not used, and what is in it is, in every folder of variants.
    #[test]
    fn beside_the_builds_list_an_older_packages_files_are_not_used() {
        let dir = tempfile::tempdir().unwrap();
        let container = empty_compute();
        let (ours, both, theirs) = ("0000000000000001", "0000000000000002", "0000000000000003");
        let subs = ["", "heap-2097152", "nvidia-od", "nvidia-od/heap-2097152", "committed-unguarded"];
        for sub in subs {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
            for hash in [ours, both, theirs] {
                std::fs::write(dir.path().join(sub).join(format!("{hash}.compute.dxil")), &container).unwrap();
            }
        }
        let read = || {
            let files = super::read(dir.path()).unwrap();
            let mut found: Vec<(String, [bool; 4])> = files
                .into_iter()
                .map(|((hash, _), f)| {
                    let od_wide = f.od.as_ref().is_some_and(|od| od.wide.is_some());
                    (hash, [f.wide.is_some(), f.od.is_some(), od_wide, f.unguarded.is_some()])
                })
                .collect();
            found.sort();
            found
        };
        let all = [ours, both, theirs].map(|h| (h.to_owned(), [true; 4]));
        assert_eq!(read(), all, "a folder without the list is taken whole");
        let list = [
            format!("{ours}.compute.dxil"),
            format!("{both}.compute.dxil"),
            format!("heap-2097152/{both}.compute.dxil"),
            format!("nvidia-od/{both}.compute.dxil"),
        ];
        std::fs::write(dir.path().join(super::MADE_LIST), list.map(|l| l + "\n").concat()).unwrap();
        assert_eq!(read(), [(ours.to_owned(), [false; 4]), (both.to_owned(), [true, true, false, false])]);
    }

    /// A retired replacement's files are skipped by their whole `<hash>.<stage>`, in any folder.
    #[test]
    fn retired_replacements_are_skipped_by_their_whole_name() {
        assert!(super::retired("6539386abadf88c7.pixel.dxil"));
        assert!(super::retired("adc5c689b0552cc2.mesh.views"));
        assert!(super::retired("5630e9f88a7bf24d.pixel.cbvs"));
        assert!(!super::retired("6697dff15287e544.pixel.dxil"), "another stage of the same hash");
        assert!(!super::retired("adc5c689b0552cc2.meshx.dxil"));
        assert!(!super::retired("0000caed66eea3b1.compute.dxil"));
        let dir = tempfile::tempdir().unwrap();
        let container = empty_compute();
        for name in ["6697dff15287e544.compute.dxil", "0000000000000001.compute.dxil"] {
            std::fs::write(dir.path().join(name), &container).unwrap();
        }
        let files = super::read(dir.path()).unwrap();
        assert_eq!(files.keys().map(|(hash, _)| hash.as_str()).collect::<Vec<_>>(), ["0000000000000001"]);
    }

    /// The source of every retired replacement in `shaders/replace` is one the build leaves out, and the build's copy
    /// of the list is this one (it includes the same file).
    #[test]
    fn every_retired_name_is_a_hash_and_a_stage() {
        for name in super::RETIRED {
            let (hash, stage) = name.split_once('.').unwrap();
            assert!(super::ReplacementHash::parse(hash).is_some(), "{name}");
            assert!(super::STAGES.iter().any(|(s, _)| *s == stage), "{name}");
        }
    }

    /// Without a variable: `shader-replace` beside the executable, then the build tree's when the executable is in
    /// `target\<profile>`; a test binary in `deps` takes the folder beside it only.
    #[test]
    fn the_default_folders_are_beside_the_exe_then_the_build_trees() {
        use std::path::Path;
        let target = Path::new("repo").join("target");
        let release = target.join("release");
        assert_eq!(super::candidates(&release), vec![release.join("shader-replace"), target.join("shader-replace")]);
        let deps = release.join("deps");
        assert_eq!(super::candidates(&deps), vec![deps.join("shader-replace")]);
        let install = Path::new("D:\\Mandy");
        assert_eq!(super::candidates(install), vec![install.join("shader-replace")]);
    }

    /// The folder is missing only where nothing says to go without it: not with the variable off or naming another, nor
    /// with the folder there, beside the executable or in the build tree.
    #[test]
    fn a_folder_that_is_not_there_is_missing_unless_it_was_switched_off() {
        use std::ffi::OsStr;
        let temp = tempfile::tempdir().unwrap();
        let at = temp.path().join("target").join("release");
        std::fs::create_dir_all(&at).unwrap();
        let beside = at.join("shader-replace");
        assert_eq!(super::missing_beside(None, &at), Some(beside.clone()));
        assert_eq!(super::missing_beside(Some(OsStr::new(" ")), &at), Some(beside.clone()));
        for value in ["0", "off", "none", "D:\\mine"] {
            assert_eq!(super::missing_beside(Some(OsStr::new(value)), &at), None, "{value}");
        }
        let said = super::missing_said(&beside);
        assert!(said.contains(&beside.display().to_string()) && said.contains("without what the replacements mend"), "{said}");
        let tree = temp.path().join("target").join("shader-replace");
        std::fs::create_dir(&tree).unwrap();
        assert_eq!(super::missing_beside(None, &at), None, "the build tree's");
        std::fs::remove_dir(&tree).unwrap();
        std::fs::create_dir(&beside).unwrap();
        assert_eq!(super::missing_beside(None, &at), None);
    }

    /// The variable: unset or blank looks for the default folders, an off value reads none, any other value names the
    /// folder.
    #[test]
    fn the_variable_names_a_folder_switches_them_off_or_leaves_the_default() {
        use std::ffi::OsStr;
        use std::path::PathBuf;
        assert_eq!(super::asked(None), None);
        assert_eq!(super::asked(Some(OsStr::new(""))), None);
        assert_eq!(super::asked(Some(OsStr::new("   "))), None);
        for off in ["0", "off", " NONE "] {
            assert_eq!(super::asked(Some(OsStr::new(off))), Some(None), "{off:?}");
        }
        assert_eq!(super::asked(Some(OsStr::new(r"D:\x "))), Some(Some(PathBuf::from(r"D:\x"))));
    }

    /// The host gates: the waves of 32 where the host has none that wide, the rig's program on AMD under Wine with
    /// waves of 64 and the narrow heap only; other stages and programs everywhere.
    #[test]
    fn the_host_gates_keep_the_translation_where_a_replacement_cannot_run() {
        use super::{FACE_RIG, Host, WAVE32_ONLY, host_allows};
        let host = |amd, wine, max_wave, null_slot| Host {
            amd,
            nvidia: !amd,
            intel: false,
            wine,
            max_wave,
            null_slot,
            shadows_asked: false,
            exact_asked: true,
            sound_asked: true,
            tired_compiler: false,
            rays_miss: false,
        };
        let nvidia = host(false, false, 32, 999_999);
        let arc = host(false, false, 16, 999_999);
        let radv = host(true, true, 64, 999_999);
        let w32 = WAVE32_ONLY[0];
        assert!(host_allows(w32, "compute", &nvidia));
        assert!(host_allows(w32, "compute", &radv));
        assert!(!host_allows(w32, "compute", &arc));
        assert!(host_allows(w32, "compute", &host(false, false, 0, 999_999)), "unknown width: the pipeline decides");
        assert!(host_allows(w32, "pixel", &arc), "the list is of compute programs");
        assert!(host_allows(1, "compute", &arc));
        assert!(host_allows(FACE_RIG, "compute", &radv));
        for other in [nvidia, arc, host(true, false, 64, 999_999), host(true, true, 32, 999_999), host(true, true, 64, 2_097_151)] {
            assert!(!host_allows(FACE_RIG, "compute", &other), "{other:?}");
        }
        let intel = Host { nvidia: false, ..host(false, false, 32, 999_999) };
        for hash in super::NVIDIA_ONLY {
            assert!(host_allows(hash, "compute", &nvidia), "{hash:016x}");
            for other in [&radv, &host(true, false, 64, 999_999), &intel] {
                assert!(!host_allows(hash, "compute", other), "{hash:016x} on {other:?}");
            }
        }
        // The sun's shadows: their translation on a Radeon under Windows, unless the replacement is asked for.
        let radeon = host(true, false, 64, 999_999);
        assert!(!host_allows(super::SUN_SHADOWS, "compute", &radeon));
        assert!(host_allows(super::SUN_SHADOWS, "compute", &Host { shadows_asked: true, ..radeon }));
        for other in [nvidia, arc, radv, intel] {
            assert!(host_allows(super::SUN_SHADOWS, "compute", &other), "{other:?}");
        }
        assert!(host_allows(super::SUN_SHADOWS + 1, "compute", &radeon));
        // Their two siblings drawn a pixel in two: the translation where NVIDIA's compiler does not get to the end of the
        // replacement, on an RTX 50 with the drivers 616 to 620, and nowhere else.
        let tired = Host { tired_compiler: true, ..nvidia };
        for hash in super::SUN_SHADOWS_IN_TWO {
            assert!(!host_allows(hash, "compute", &tired), "{hash:016x}");
            // (Not `arc`: with waves of 16 neither runs, whatever the driver.)
            for other in [nvidia, radv, intel, radeon] {
                assert!(host_allows(hash, "compute", &other), "{hash:016x} on {other:?}");
            }
        }
        assert!(host_allows(super::SUN_SHADOWS, "compute", &tired), "that one has a build of its own for them");
        for driver in [61600, 61687, 62099] {
            assert!(super::tires_the_compiler(Some(driver), true) && !super::tires_the_compiler(Some(driver), false));
        }
        assert!([Some(61599), Some(62100), Some(62147), None].iter().all(|&d| !super::tires_the_compiler(d, true)));
        assert!(["1", " O3 ", "on"].iter().all(|v| super::sun_shadows_forced(Some(v))));
        assert!([None, Some("od"), Some("0"), Some("auto")].iter().all(|&v| !super::sun_shadows_forced(v)));
        // The builds without the `fast` flag: a Radeon's under Windows, unless they are turned off; and the list of the
        // programs that have none is of those no such card runs, all of them.
        assert!(super::takes_exact(&radeon) && !super::takes_exact(&Host { exact_asked: false, ..radeon }));
        for other in [nvidia, arc, radv, intel] {
            assert!(!super::takes_exact(&other), "{other:?}");
        }
        let mut never: Vec<u64> = [FACE_RIG, super::SUN_SHADOWS].into_iter().chain(super::NVIDIA_ONLY).collect();
        never.sort_unstable();
        assert!(never.iter().all(|&hash| !host_allows(hash, "compute", &radeon)));
        let mut listed = super::NOT_ON_A_RADEON.map(|name| u64::from_str_radix(name.strip_suffix(".compute").unwrap(), 16).unwrap());
        listed.sort_unstable();
        assert_eq!(listed[..], never[..]);
    }

    /// The bent cones' neighbour without a normal: the inverse of its length is infinite, and times its zero components no
    /// number, whatever its weight; with the guard its share is nothing, and every other neighbour's share is what it was.
    /// (The source is not run here: that it has the guard, and reads its depths at the places the title does, is read.)
    #[test]
    fn a_neighbour_without_a_normal_adds_no_direction() {
        let share = |guarded: bool, w: f32, n: f32, l2: f32| {
            let inverse = if guarded && !(l2 > 0.0) { 0.0 } else { w * (1.0 / l2.sqrt()) };
            inverse.mul_add(n, 0.25)
        };
        for w in [0.0, 1e-30, 0.5, 1.0] {
            assert!(share(false, w, 0.0, 0.0).is_nan());
            assert_eq!(share(true, w, 0.0, 0.0), 0.25);
            for (n, l2) in [(0.6, 1.0), (0.01, 1e-4), (-1e-19, 1e-38)] {
                assert_eq!(share(true, w, n, l2).to_bits(), share(false, w, n, l2).to_bits());
            }
        }
        let source = include_str!("../../../shaders/replace/117143a278e9a631.compute.hlsl");
        let has = |text: &str| assert_eq!(source.matches(text).count(), 1, "{text}");
        has("f.dir = mad(select(l2 > 0, w * rsqrt(l2), 0.0f), n, f.dir);");
        has("uint2(sizes.xy * (screen.zw * float2(pixel)))");
        has("uint(sizes.x * (screen.z * float(pair.x)))");
        // What the title's order gives, step by step in 32 bits: a point is a tile of the mask further left where it falls
        // short at a tile's edge, whose neighbours are then those without a normal.
        let short = |half: u32| {
            let (size, inverse) = ((2 * half) as f32, 1.0 / half as f32);
            (0..half).filter(|&x| (size * (inverse * x as f32)) as u32 != 2 * x).collect::<Vec<_>>()
        };
        assert_eq!([640, 720, 960, 1280].map(|half| short(half).len()), [0; 4]);
        let at_853 = short(853);
        assert_eq!((at_853.len(), at_853.iter().filter(|x| *x % 8 == 0).count()), (301, 40));
    }

    /// The probes' filter takes the inverse length of a normal of three bytes with no guard: none of a byte's values is
    /// decoded to 0, so no such normal is without a length.
    #[test]
    fn a_probes_normal_always_has_a_length() {
        let source = include_str!("../../../shaders/replace/8cb27ccf2d50c606.compute.hlsl");
        assert!(source.contains("static const float K2_255 = asfloat(0x3c008081u);"));
        let least = (0..256u32).map(|b| f32::from_bits(0x3c00_8081).mul_add(b as f32, -1.0).abs()).fold(1.0, f32::min);
        let unfused = (0..256u32).map(|b| (f32::from_bits(0x3c00_8081) * b as f32 - 1.0).abs()).fold(1.0, f32::min);
        assert!(least > 0.0039 && unfused > 0.0039, "{least} {unfused}");
    }

    /// Only a build of the replacement by its name asks for it: neither its own switch at `auto` nor at `0`.
    #[test]
    fn the_suns_shadows_replacement_is_asked_for_by_name() {
        for named in ["1", "o3", " ON ", "od"] {
            assert!(super::sun_shadows_asked(Some(named)), "{named:?}");
        }
        for other in [None, Some(""), Some("auto"), Some("0"), Some("off"), Some("skip")] {
            assert!(!super::sun_shadows_asked(other), "{other:?}");
        }
    }

    /// The hand-written programs that have a screen effect or the vignette give way to their translation, each while its
    /// own is left out, and none by itself.
    #[test]
    fn only_a_screen_effect_left_out_puts_a_replacement_aside() {
        use super::{DEPTH_OF_FIELD_PROGRAM, HEAT_HAZE_PROGRAM, Left, VIGNETTE_PROGRAMS, left_to_translation};
        use leonida_shader::emit::postfx::Strips;
        let of = |hash| {
            [(false, false, false), (true, false, false), (false, true, false), (false, false, true)].map(
                |(dof, heat_haze, vignette)| left_to_translation(hash, Left { strips: Strips { dof, heat_haze }, vignette }),
            )
        };
        assert_eq!(of(DEPTH_OF_FIELD_PROGRAM), [false, true, false, false]);
        assert_eq!(of(HEAT_HAZE_PROGRAM), [false, false, true, false]);
        for hash in VIGNETTE_PROGRAMS {
            assert_eq!(of(hash), [false, false, false, true], "{hash:016x}");
        }
        assert_eq!(of(0x191e_caed_66ee_a3b1), [false; 4]);
    }

    /// A hand-written pixel program that draws a vignette is one the `no_vignette` option sets aside: without that the
    /// option changes a translation nobody runs, and the picture keeps its dark corners.
    #[test]
    fn every_source_with_a_vignette_is_set_aside_by_the_option() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        let mut with: Vec<u64> = std::fs::read_dir(&folder)
            .expect("shaders/replace")
            .flatten()
            .filter_map(|file| {
                let name = file.file_name().to_string_lossy().into_owned();
                let hash = name.strip_suffix(".hlsl")?.split('.').next()?.to_owned();
                let source = std::fs::read_to_string(file.path()).ok()?;
                source.to_ascii_lowercase().contains("vignette").then(|| u64::from_str_radix(&hash, 16).expect("a hash"))
            })
            .collect();
        with.sort_unstable();
        assert_eq!(with, super::VIGNETTE_PROGRAMS);
    }

    /// The mesh programs of `shaders/replace/meshes` are taken on request alone, so they are no part of the folder's own
    /// programs; each is named as one, has a build for both heaps, and asks for the words of the draw by a row an NVIDIA
    /// driver cannot know (`leonida_shader::emit::USER_ZERO`).
    #[test]
    fn the_mesh_programs_asked_for_are_apart_and_safe_from_mixed_up_rows() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        let read = |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let mut found = 0;
        for entry in std::fs::read_dir(folder.join(super::MESHES)).expect("the folder").flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let text = read(&entry.path());
            if !name.ends_with(".hlsli") {
                let (_, stage, _) = super::key(&name, ".hlsl").unwrap_or_else(|| panic!("{name}: no program's name"));
                assert_eq!(stage, "mesh", "{name}");
                assert!(text.contains("#include \"../view_heap_layout.hlsli\""), "{name}: no build for the large heap");
                let retired = super::retired(&name);
                assert!(retired || !folder.join(&name).exists(), "{name}: the folder has one in use as well");
                found += 1;
            }
            if name != "words.hlsli" {
                assert!(!text.contains("roots["), "{name}: reads the draw's words by a row of its own");
            }
        }
        assert!(found > 0);
        assert!(read(&folder.join("meshes/words.hlsli")).contains("#define c_(row) roots[(row) + roots[4].y]"));
    }

    /// What a program of `shaders/replace` reads in group shared memory was waited for: a barrier of that memory
    /// (`GroupMemoryBarrier*`, `AllMemoryBarrier*`; `DeviceMemoryBarrier*` is of another) stands between the first write
    /// of an array and the last read of it. The lanes of a host wave promise no order without one, and a lane reads a
    /// place before the lane that fills it. In the text's order: enough to see that the wait was forgotten, not that it
    /// stands where it must.
    #[test]
    fn what_a_group_shares_is_waited_for_before_it_is_read() {
        use std::path::{Path, PathBuf};

        /// Their waits, or what they share, are in functions of their own: the text's order says nothing.
        const IN_FUNCTIONS: [&str; 4] = ["6871d6e4b3ac9a10", "6f225b641c5b0708", "a10179ab7eda0dc3", "df11dcd012cd7382"];

        /// A source with its includes in it and no comments.
        fn code(path: &Path, seen: &mut Vec<PathBuf>) -> String {
            let path = path.canonicalize().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            if seen.contains(&path) {
                return String::new();
            }
            seen.push(path.clone());
            let mut out = String::new();
            for line in std::fs::read_to_string(&path).unwrap().lines() {
                let line = line.split("//").next().unwrap_or_default();
                match line.trim().strip_prefix("#include \"").and_then(|rest| rest.strip_suffix('"')) {
                    Some(name) => out.push_str(&code(&path.parent().unwrap().join(name), seen)),
                    None => out.push_str(line),
                }
                out.push('\n');
            }
            out
        }

        /// The uses of the array `name`: where, and whether each writes and reads it.
        fn uses(code: &str, name: &str) -> Vec<(usize, bool, bool)> {
            let in_word = |c: char| c.is_alphanumeric() || c == '_';
            let mut found = Vec::new();
            for (at, _) in code.match_indices(name) {
                let (before, mut after) = (&code[..at], &code[at + name.len()..]);
                let declared = before.rsplit([';', '{', '}']).next().is_some_and(|s| s.contains("groupshared"));
                if before.ends_with(in_word) || after.starts_with(in_word) || declared {
                    continue;
                }
                // Past its index and its member, to what is done with it.
                while let Some(index) = after.trim_start().strip_prefix('[') {
                    let mut depth = 1;
                    let end = index.find(|c: char| {
                        depth += i32::from(c == '[') - i32::from(c == ']');
                        depth == 0
                    });
                    after = &index[end.expect("a closed index") + 1..];
                }
                after = after.trim_start();
                if let Some(member) = after.strip_prefix('.') {
                    after = member.trim_start_matches(in_word).trim_start();
                }
                let set = after.starts_with('=') && !after.starts_with("==");
                let both = after.len() > 1 && after.is_char_boundary(2) && ["+=", "-=", "|=", "&=", "^=", "*="].contains(&&after[..2]);
                let call = before.trim_end().strip_suffix('(').and_then(|b| b.rsplit(|c: char| !in_word(c)).next());
                let joins = both || call.is_some_and(|f| f.starts_with("Interlocked"));
                found.push((at, set || joins, !set || joins));
            }
            found
        }

        let mut folders = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace")];
        let (mut programs, mut bare) = (0, Vec::new());
        while let Some(folder) = folders.pop() {
            for path in std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()) {
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "hlsl") {
                    continue;
                }
                let file = path.file_name().unwrap().to_str().unwrap();
                let code = code(&path, &mut Vec::new());
                let waits: Vec<usize> = ["GroupMemoryBarrier", "AllMemoryBarrier"]
                    .iter()
                    .flat_map(|name| code.match_indices(name))
                    .map(|(at, _)| at)
                    .collect();
                let mut shares = false;
                for declared in code.split("groupshared ").skip(1) {
                    let name = declared.split(['[', ';']).next().and_then(|d| d.split_whitespace().last()).unwrap();
                    let uses = uses(&code, name);
                    let first = uses.iter().filter(|u| u.1).map(|u| u.0).min();
                    let last = uses.iter().filter(|u| u.2).map(|u| u.0).max();
                    let (Some(first), Some(last)) = (first, last) else { continue };
                    shares = true;
                    let anywhere = first > last || IN_FUNCTIONS.iter().any(|hash| file.starts_with(hash));
                    if !waits.iter().any(|&at| anywhere || first < at && at < last) {
                        bare.push(format!("{file}: {name}"));
                    }
                }
                programs += usize::from(shares);
            }
        }
        assert!(programs > 20, "the sources that share are found: {programs}");
        assert!(bare.is_empty(), "read with no wait: {bare:?}");
    }

    /// `WAVE32_ONLY` is the compute sources of `shaders/replace` the build compiles whose code, or an include's,
    /// declares `[WaveSize(32)]`, and no other.
    #[test]
    fn the_wave32_list_is_the_sources_that_declare_it() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        fn declares(dir: &std::path::Path, name: &str, seen: &mut Vec<String>) -> bool {
            if seen.iter().any(|s| s == name) {
                return false;
            }
            seen.push(name.to_owned());
            let Ok(text) = std::fs::read_to_string(dir.join(name)) else { return false };
            text.lines().map(|l| l.split("//").next().unwrap_or_default().trim()).any(|code| {
                code.contains("[WaveSize(32)]")
                    || code
                        .strip_prefix("#include \"")
                        .and_then(|rest| rest.strip_suffix('"'))
                        .is_some_and(|inc| declares(dir, inc, seen))
            })
        }
        let mut found = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let Some(stem) = name.strip_suffix(".compute.hlsl") else { continue };
            if super::retired(&name) || !declares(&dir, &name, &mut Vec::new()) {
                continue;
            }
            found.push(super::ReplacementHash::parse(stem).unwrap().0);
        }
        found.sort_unstable();
        let mut listed = super::WAVE32_ONLY.to_vec();
        listed.sort_unstable();
        assert_eq!(found, listed);
    }

    /// The two local shadow denoisers store the mean of a fresh pixel's nine visibilities: their sum
    /// runs to 9 and overflows the six bits of the atlas byte into its class.
    #[test]
    fn the_local_shadow_denoisers_average_the_nine_samples() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        for (hash, last, sum) in [("b1eb5db361c10621", "_5309", "_5303"), ("c07823591d4c66c0", "_5311", "_5305")] {
            let source = std::fs::read_to_string(dir.join(format!("{hash}.compute.hlsl"))).expect(hash);
            let mean = format!("(asfloat({last}) + asfloat({sum})) * (1.0f / 9.0f);");
            assert_eq!(source.matches(&mean).count(), 1, "{hash}");
            assert!(!source.contains(&format!("= asfloat({last}) + asfloat({sum});")), "{hash}: the sum is stored");
        }
    }

    /// The G-buffer's specular colour is stored so that `x^2 * (2 - x^2)` gives it back: the
    /// material masks and ray reconstruction's guides (`crate::rr`) read the same texture.
    #[test]
    fn the_material_masks_decode_the_specular_colour_as_the_title_does() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let masks = std::fs::read_to_string(dir.join("../../shaders/replace/f0c91b4d2578f5bf.compute.hlsl")).unwrap();
        for line in ["float3 specSq  = gbSpec.xyz * gbSpec.xyz;", "float3 baseAlb = specSq * (2.0f - specSq);"] {
            assert_eq!(masks.matches(line).count(), 1, "{line}");
        }
        assert!(!masks.contains("(2.0f - gbSpec"), "the colour is not squared first");
        let guides = std::fs::read_to_string(dir.join("src/rr/decode.rs")).unwrap();
        assert!(guides.contains("float3 f0 = e2 * (2.0 - e2);"));
    }

    /// `LEONIDA_HLSL_COMMITTED_GUARD`: on unset and on any value but the off ones.
    #[test]
    fn the_committed_guard_switch_is_on_unless_turned_off() {
        for on in [None, Some("1"), Some("on"), Some(""), Some(" 2 ")] {
            assert!(super::committed_guard_from(on), "{on:?}");
        }
        for off in ["0", " 0 ", "off", "OFF", "false", "False"] {
            assert!(!super::committed_guard_from(Some(off)), "{off:?}");
        }
    }

    /// A program with a `committed-unguarded/` build (and its wide one) takes it with the guard
    /// off, the folder's own with it on; a program without one takes the folder's either way.
    /// Those files count in the folder's identity, so a change of them makes the list again.
    #[test]
    fn the_unguarded_build_is_taken_only_with_the_guard_off() {
        let dir = tempfile::tempdir().unwrap();
        let container = empty_compute();
        let (guarded, plain) = ("0000000000000001.compute.dxil", "0000000000000002.compute.dxil");
        let unguarded = dir.path().join("committed-unguarded");
        std::fs::create_dir_all(unguarded.join("heap-2097152")).unwrap();
        std::fs::create_dir_all(dir.path().join("heap-2097152")).unwrap();
        for at in [dir.path(), &dir.path().join("heap-2097152")] {
            std::fs::write(at.join(guarded), &container).unwrap();
            std::fs::write(at.join(plain), &container).unwrap();
        }
        std::fs::write(unguarded.join(guarded), &container).unwrap();
        let before = super::folder_identity(dir.path());
        std::fs::write(unguarded.join("heap-2097152").join(guarded), &container).unwrap();
        assert_ne!(super::folder_identity(dir.path()), before, "an unguarded file counts in the identity");
        let files = super::read(dir.path()).unwrap();
        let get = |name: &str| &files[&(name.split('.').next().unwrap().to_owned(), "compute")];
        let (with, without) = (get(guarded), get(plain));
        let on = super::pick_guard_variant_for(with, true);
        let off = super::pick_guard_variant_for(with, false);
        assert_eq!(on.path, dir.path().join(guarded));
        assert_eq!(off.path, unguarded.join(guarded));
        assert_eq!(off.wide.as_ref().unwrap().path, unguarded.join("heap-2097152").join(guarded));
        assert_eq!(on.wide.as_ref().unwrap().path, dir.path().join("heap-2097152").join(guarded));
        for guard in [true, false] {
            assert_eq!(super::pick_guard_variant_for(without, guard).path, dir.path().join(plain));
        }
    }

    /// `LEONIDA_SHADER_REPLACE_SKIP`: the programs it names, however parted, go; the rest of the folder stays; a word that
    /// names none is told.
    #[test]
    fn a_program_named_to_be_left_out_loses_its_replacement_alone() {
        let container = empty_compute();
        let dir = tempfile::tempdir().unwrap();
        for hash in ["0000000000000001", "00000000000000ab", "0000000000000003"] {
            std::fs::write(dir.path().join(format!("{hash}.compute.dxil")), &container).unwrap();
        }
        let files = || super::compact(super::read(dir.path()).unwrap());
        let key = |hash: u64| (super::ReplacementHash(hash), "compute");
        let mut some = files();
        let asked = " 00000000000000AB, 0000000000000001;nonsense 0000000000000009 ";
        let (out, unknown) = super::leave_out(&mut some, asked);
        assert_eq!(out, [key(1), key(0xab)]);
        assert_eq!(unknown, ["nonsense", "0000000000000009"]);
        assert!(some.len() == 1 && some.contains_key(&key(3)));
        let mut all = files();
        assert_eq!(super::leave_out(&mut all, ""), (Vec::new(), Vec::new()));
        assert_eq!(all.len(), 3);
    }

    /// The switches of `TITLE_FORMS`: on unset and on any value but the off ones.
    #[test]
    fn what_we_add_to_the_titles_is_on_unless_turned_off() {
        for on in [None, Some("1"), Some("on"), Some(""), Some(" 2 ")] {
            assert!(super::steady_from(on), "{on:?}");
        }
        for off in ["0", " 0 ", "off", "OFF", "false", "No"] {
            assert!(!super::steady_from(Some(off)), "{off:?}");
            assert!(!super::steady_if_asked(Some(off)), "{off:?}");
        }
        // The indirect light's is the title's own unless it is asked for.
        assert!(!super::steady_if_asked(None) && !super::steady_if_asked(Some(" ")) && super::steady_if_asked(Some("1")));
        assert!(super::TITLE_FORMS.iter().any(|(switch, _)| *switch == super::STEADY_AMBIENT));
    }

    /// A program with a build without its switch takes it with that switch off alone, in every folder (the wide heap's and
    /// the `-Od` one's too); one without it, and every program with the switches on, takes the folder's own. Those files
    /// count in the folder's identity, and are taken only where the build's list has them.
    #[test]
    fn the_titles_form_is_taken_only_with_its_switch_off() {
        let container = empty_compute();
        let (both, plain) = ("0000000000000001", "0000000000000002");
        for &(switch, folder) in super::TITLE_FORMS {
            let dir = tempfile::tempdir().unwrap();
            let name = |hash: &str| format!("{hash}.compute.dxil");
            let within = ["", "heap-2097152", "nvidia-od", "nvidia-od/heap-2097152"];
            for sub in within {
                std::fs::create_dir_all(dir.path().join(sub)).unwrap();
                std::fs::create_dir_all(dir.path().join(folder).join(sub)).unwrap();
                for hash in [both, plain] {
                    std::fs::write(dir.path().join(sub).join(name(hash)), &container).unwrap();
                }
            }
            std::fs::write(dir.path().join(format!("{both}.compute.cbvs")), "128 1 7\n").unwrap();
            let (everyones, off) = (super::folder_identity(dir.path()), |name: &str| name != switch);
            let mut id = super::title_identity(dir.path(), off);
            let on = super::title_identity(dir.path(), |_| true);
            for sub in within {
                std::fs::write(dir.path().join(folder).join(sub).join(name(both)), &container).unwrap();
                let with = super::title_identity(dir.path(), off);
                assert_ne!(with, id, "{folder}/{sub} counts where it is taken");
                id = with;
            }
            assert_eq!(super::folder_identity(dir.path()), everyones, "and there alone");
            assert_eq!(super::title_identity(dir.path(), |_| true), on, "and there alone");
            let files = super::read(dir.path()).unwrap();
            let taken = |hash: &str, on: bool| {
                let file = super::pick_title_form(&files[&(hash.to_owned(), "compute")], |name| on || name != switch);
                let at = |file: &super::File| file.path.strip_prefix(dir.path()).unwrap().parent().unwrap().to_owned();
                let od = file.od.as_deref().unwrap();
                assert_eq!(file.promoted.is_some(), hash == both, "the files beside it are its too");
                [at(file), at(file.wide.as_deref().unwrap()), at(od), at(od.wide.as_deref().unwrap())]
            };
            let own = within.map(std::path::PathBuf::from);
            let titles = within.map(|sub| if sub.is_empty() { folder.into() } else { std::path::Path::new(folder).join(sub) });
            assert_eq!((taken(both, true), taken(both, false)), (own.clone(), titles));
            assert_eq!((taken(plain, true), taken(plain, false)), (own.clone(), own));

            let list = [both, plain].map(|hash| name(hash) + "\n").concat();
            std::fs::write(dir.path().join(super::MADE_LIST), list).unwrap();
            let files = super::read(dir.path()).unwrap();
            assert!(files.values().all(|f| f.title.is_empty()), "an older package's are not taken");
            // Which is said, where it is asked for alone.
            let said = super::without_title_forms(std::iter::empty(), off);
            assert!(said.len() == 1 && said[0].contains(switch) && said[0].contains(folder), "{said:?}");
            assert!(super::without_title_forms(std::iter::once(switch), off).is_empty());
            assert!(super::without_title_forms(std::iter::empty(), |_| true).is_empty());
        }
    }

    /// The build without the `fast` flag (`exact/`): taken where it is asked for, with the files beside the folder's own,
    /// a switch's too; every other card takes what it took, and goes over nothing again when those builds come or change.
    #[test]
    fn the_exact_build_is_a_radeons_alone() {
        let container = empty_compute();
        let (both, plain) = ("0000000000000001", "0000000000000002");
        let name = |hash: &str| format!("{hash}.compute.dxil");
        let dir = tempfile::tempdir().unwrap();
        for sub in ["", "heap-2097152", "title-ambient", "exact/title-ambient"] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        for (sub, hash) in [("", both), ("", plain), ("heap-2097152", both), ("title-ambient", both)] {
            std::fs::write(dir.path().join(sub).join(name(hash)), &container).unwrap();
        }
        std::fs::write(dir.path().join(format!("{both}.compute.cbvs")), "128 1 7\n").unwrap();
        let everyones = || {
            let off = super::title_identity(dir.path(), |_| false);
            (super::folder_identity(dir.path()), off, super::title_identity(dir.path(), |_| true))
        };
        let (before, mut id) = (everyones(), super::exact_identity(dir.path()));
        for sub in ["exact", "exact/title-ambient"] {
            for bytes in [&b"another"[..], &container] {
                std::fs::write(dir.path().join(sub).join(name(both)), bytes).unwrap();
                let with = super::exact_identity(dir.path());
                assert_ne!(with, id, "{sub} counts for a Radeon");
                id = with;
            }
        }
        assert_eq!(everyones(), before, "and for no other card");
        let files = super::read(dir.path()).unwrap();
        let taken = |hash: &str, on: bool, null_slot: u32, exact: bool| {
            let file = super::pick_title_form(&files[&(hash.to_owned(), "compute")], |_| on);
            let file = super::pick_heap_variant_for(file, null_slot, exact)?;
            assert_eq!(file.promoted.is_some(), hash == both, "the files beside it are its too");
            Some(file.path.parent().unwrap().strip_prefix(dir.path()).unwrap().to_str().unwrap().replace('\\', "/"))
        };
        let (portable, large) = (999_999, (1 << 21) - 1);
        assert_eq!(taken(both, true, portable, true).as_deref(), Some("exact"));
        assert_eq!(taken(both, true, portable, false).as_deref(), Some(""));
        assert_eq!(taken(both, false, portable, true).as_deref(), Some("exact/title-ambient"));
        assert_eq!(taken(both, false, portable, false).as_deref(), Some("title-ambient"));
        assert_eq!(taken(plain, true, portable, true).as_deref(), Some(""), "none: the folder's own");
        assert_eq!(taken(both, true, large, true).as_deref(), Some("heap-2097152"), "none for the large heap");
    }

    /// On a card without ray queries the programs whose walks become some are translated for their replacements, and the
    /// driver would refuse the translation itself: each of them has a source that traces, so a build whose rays all miss.
    /// That one is bound no structure, and nothing that stands beside one.
    #[test]
    fn every_program_that_traces_has_a_build_without_rays_and_no_structure_there() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let sources = root.join("../shaders/replace");
        let text = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap_or_default();
        let traces = |source: &str| {
            let headers = source.lines().filter_map(|line| line.trim().strip_prefix("#include \"")?.strip_suffix('"'));
            source.contains("RayQuery<") || headers.map(|name| text(sources.join(name))).any(|header| header.contains("RayQuery<"))
        };
        let mut listed = 0;
        for file in std::fs::read_dir(root.join("leonida-shader/src/emit/sites/table")).unwrap().flatten() {
            for word in text(file.path()).split("hash: 0x").skip(1) {
                let hash: String = word.chars().filter(|c| *c != '_').take_while(char::is_ascii_hexdigit).collect();
                assert!(leonida_shader::emit::sites::listed(u64::from_str_radix(&hash, 16).unwrap()), "{hash}");
                assert!(traces(&text(sources.join(format!("{hash:0>16}.compute.hlsl")))), "{hash}: no source that traces");
                listed += 1;
            }
        }
        assert!(listed > 50, "{listed}");

        let mut host = super::promoted_tests::no_shader();
        host.root_srvs = vec![252, 253, 248, 255, 249];
        host.root_uavs = vec![3, 248, 249, 252, 254];
        let without = super::no_structures(host);
        assert_eq!((without.root_srvs, without.root_uavs), (vec![252, 253, 255], vec![3]));
    }

    /// The build whose rays all miss (`no-rays/`): a card without ray queries takes it, for either view heap and before any
    /// switch's, and has no structure to bind for it. Every card that has them takes what it took, and goes over nothing
    /// again when those builds come or change.
    #[test]
    fn the_build_without_rays_is_for_the_cards_that_have_none() {
        use super::Host;
        let container = empty_compute();
        let (traces, plain) = ("0000000000000001", "0000000000000002");
        let name = |hash: &str| format!("{hash}.compute.dxil");
        let dir = tempfile::tempdir().unwrap();
        for sub in ["heap-2097152", "exact", "typed-atomics", "whole-places", "no-rays/heap-2097152"] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        let put = |sub: &str, hash: &str, bytes: &[u8]| std::fs::write(dir.path().join(sub).join(name(hash)), bytes).unwrap();
        for sub in ["", "heap-2097152", "exact", "whole-places", "typed-atomics"] {
            put(sub, traces, &container);
        }
        put("", plain, &container);
        std::fs::write(dir.path().join(format!("{traces}.compute.views")), "0 1 0\nheap\n").unwrap();
        let everyones = || {
            let forms = [false, true].map(|on| super::title_identity(dir.path(), |_| on));
            (super::folder_identity(dir.path()), forms, super::exact_identity(dir.path()))
        };
        let (before, mut id) = (everyones(), super::no_rays_identity(dir.path()));
        for sub in ["no-rays", "no-rays/heap-2097152"] {
            put(sub, traces, &container);
            let with = super::no_rays_identity(dir.path());
            assert_ne!(with, id, "{sub} counts for a card without ray queries");
            id = with;
        }
        assert_eq!(everyones(), before, "and for no other card");
        let list: &[u8] = b"a.dxil\nno-rays/a.dxil\nno-rays/heap-2097152/a.dxil\n";
        assert_eq!(super::without_typed(list), b"a.dxil\n", "nor does the list of what was made");

        let files = super::read(dir.path()).unwrap();
        let file = |hash: &str| &files[&(hash.to_owned(), "compute")];
        let with = Host { amd: false, nvidia: true, intel: false, sound_asked: true, wine: false, max_wave: 32, null_slot: 999_999, shadows_asked: false,
            exact_asked: true, tired_compiler: false, rays_miss: false };
        let without = Host { rays_miss: true, ..with };
        for hash in [traces, plain] {
            assert!(super::without_rays(file(hash), &with).is_none(), "{hash}: a card that traces");
        }
        assert!(super::without_rays(file(plain), &without).is_none(), "one that traces nothing has none");
        assert!(!file(traces).views.is_empty() && file(traces).heap, "the folder's own has its structures");
        let taken = super::without_rays(file(traces), &without).expect("its build");
        for (null_slot, sub) in [(999_999, "no-rays"), ((1 << 21) - 1, "no-rays/heap-2097152")] {
            for exact in [false, true] {
                let taken = super::pick_heap_variant_for(taken, null_slot, exact).expect("one for each heap");
                assert_eq!(taken.path, dir.path().join(sub).join(name(traces)));
                assert!(taken.views.is_empty() && !taken.heap, "no structure is bound for it");
            }
        }
    }

    /// The builds that give the card sound rays alone (`sound-rays/`): an Intel card takes them, its typed atomics' too and for
    /// either view heap, and a Radeon under Wine. NVIDIA's cards and a Radeon under Windows take what they took, and go over
    /// nothing again when those builds come or change.
    #[test]
    fn the_builds_with_sound_rays_are_intels_and_a_radeons_under_wine() {
        use super::Host;
        let container = empty_compute();
        let (typed, traces, plain) = ("0000000000000001", "0000000000000002", "0000000000000003");
        let name = |hash: &str| format!("{hash}.compute.dxil");
        let dir = tempfile::tempdir().unwrap();
        let put = |sub: &str, hash: &str, bytes: &[u8]| {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
            std::fs::write(dir.path().join(sub).join(name(hash)), bytes).unwrap();
        };
        for sub in ["", "heap-2097152", "exact"] {
            for hash in [typed, traces, plain] {
                put(sub, hash, &container);
            }
        }
        for sub in ["typed-atomics", "typed-atomics/heap-2097152"] {
            put(sub, typed, &container);
        }
        std::fs::write(dir.path().join(format!("{traces}.compute.views")), "0 1 0\nheap\n").unwrap();
        let everyones = || {
            let forms = [false, true].map(|on| super::title_identity(dir.path(), |_| on));
            (super::folder_identity(dir.path()), forms, super::exact_identity(dir.path()), super::no_rays_identity(dir.path()))
        };
        let (before, mut id) = (everyones(), super::sound_identity(dir.path()));
        let builds = [("sound-rays", typed), ("sound-rays", traces), ("sound-rays/heap-2097152", traces), ("sound-rays/typed-atomics", typed),
            ("sound-rays/typed-atomics/heap-2097152", typed)];
        for (sub, hash) in builds {
            for bytes in [&b"another"[..], &container] {
                put(sub, hash, bytes);
                let with = super::sound_identity(dir.path());
                assert_ne!(with, id, "{sub} counts for a card that takes them");
                id = with;
            }
        }
        assert_eq!(everyones(), before, "and for no other card");
        let list: &[u8] = b"a.dxil\nsound-rays/a.dxil\nsound-rays/typed-atomics/heap-2097152/a.dxil\n";
        assert_eq!(super::without_typed(list), b"a.dxil\n", "nor does the list of what was made");

        let files = super::read(dir.path()).unwrap();
        let taken = |hash: &str, host: &Host| {
            let own = &files[&(hash.to_owned(), "compute")];
            // (Its atomics are typed on an Intel card alone: `steady`.)
            let file = super::pick_title_form(own, |switch| switch != super::RAW_ATOMICS || !host.intel);
            let file = super::build_for(file, host).expect("a build");
            assert_eq!((file.views.is_empty(), file.heap), (hash != traces, hash == traces), "the files beside it are its too");
            file.path.parent().unwrap().strip_prefix(dir.path()).unwrap().to_str().unwrap().replace('\\', "/")
        };
        let nvidia = Host { amd: false, nvidia: true, intel: false, sound_asked: true, wine: false, max_wave: 32, null_slot: 999_999, shadows_asked: false,
            exact_asked: true, tired_compiler: false, rays_miss: false };
        let intel = Host { nvidia: false, intel: true, ..nvidia };
        let radeon = Host { nvidia: false, amd: true, ..nvidia };
        let large = |host: Host| Host { null_slot: (1 << 21) - 1, ..host };
        let of = |host: Host| [typed, traces, plain].map(|hash| taken(hash, &host));
        assert_eq!(of(intel), ["sound-rays/typed-atomics", "sound-rays", ""]);
        assert_eq!(of(large(intel)), ["sound-rays/typed-atomics/heap-2097152", "sound-rays/heap-2097152", "heap-2097152"]);
        let under_wine = Host { wine: true, ..radeon };
        assert_eq!(of(under_wine), ["sound-rays", "sound-rays", ""]);
        assert_eq!(of(large(under_wine)), ["heap-2097152", "sound-rays/heap-2097152", "heap-2097152"], "one that has no such build for it");
        assert_eq!(of(nvidia), [""; 3]);
        assert_eq!(of(large(nvidia)), ["heap-2097152"; 3]);
        assert_eq!(of(Host { wine: true, ..nvidia }), [""; 3]);
        assert_eq!(of(radeon), ["exact"; 3], "a Radeon under Windows");
        // The switch, for a comparison.
        assert_eq!(of(Host { sound_asked: false, ..intel }), ["typed-atomics", "", ""]);
        // (They look at the rays' ends too. Nothing in the compiled code says so: the build tells the compiler.)
        let build = include_str!("../../../apps/leonida/build.rs").replace("\r\n", "\n");
        assert!(build.contains("if form == Form::Sound {\n        command.arg(SOUND_ENDS);\n") && build.contains("const SOUND_ENDS: &str = \"-DSOUND_ENDS\";"));
        assert_eq!(of(Host { sound_asked: false, ..under_wine }), [""; 3]);
    }

    /// A source with a switch of `TITLE_FORMS` says what it is without it: the switch is 1 in it unless the build says
    /// otherwise, no source has two, nothing the program is bound to stands within its `#if`s, and there is no switch of
    /// that kind the build does not know of.
    #[test]
    fn a_source_with_a_switch_binds_the_same_without_it() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        let mut found: Vec<(String, String)> = Vec::new();
        for path in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
            if path.extension().is_none_or(|e| e != "hlsl") {
                continue;
            }
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
            let known = |s: &&str| s.starts_with("LEONIDA_STEADY_") || *s == super::RAW_ATOMICS;
            let switches: Vec<&str> = lines.iter().filter_map(|l| l.strip_prefix("#ifndef ")).filter(known).collect();
            let [switch] = switches[..] else {
                assert!(switches.is_empty(), "{name}: {switches:?}");
                continue;
            };
            assert!(super::TITLE_FORMS.iter().any(|(known, _)| *known == switch), "{name}: {switch}");
            let at = lines.iter().position(|l| *l == format!("#ifndef {switch}")).unwrap();
            assert_eq!(lines[at + 1..at + 3], [&format!("#define {switch} 1")[..], "#endif"], "{name}");
            // Its own lines and those of what it includes.
            let mut rest: Vec<String> = lines[at + 3..].iter().map(|l| (*l).to_owned()).collect();
            for within in lines.iter().filter_map(|l| l.strip_prefix("#include \"")?.strip_suffix('"')) {
                rest.extend(std::fs::read_to_string(dir.join(within)).unwrap().lines().map(|l| l.trim_end().to_owned()));
            }
            // (Whether each open `#if` is of the switch.)
            let (mut open, mut blocks) = (Vec::new(), 0);
            for line in &rest {
                if line.starts_with("#if") {
                    open.push(*line == format!("#if {switch}"));
                    blocks += usize::from(open.ends_with(&[true]));
                } else if line.starts_with("#endif") {
                    open.pop().expect("an #if");
                } else if open.contains(&true) {
                    let bound = ["register(", "[numthreads", "[WaveSize", "groupshared "].iter().any(|w| line.contains(w));
                    assert!(!bound, "{name}: {line}");
                }
            }
            assert!(open.is_empty() && blocks > 0, "{name}");
            found.push((switch.to_owned(), name));
        }
        found.sort();
        let named = |switch: &str| found.iter().filter(|(s, _)| s == switch).map(|(_, n)| &n[..16]).collect::<Vec<_>>();
        assert_eq!(named("LEONIDA_STEADY_AMBIENT"), ["2fc5d11ece80c884", "34fb51b8a0312e82"]);
        assert_eq!(named(super::RAW_ATOMICS).len(), 28);
        assert!(super::TITLE_FORMS.iter().all(|(switch, _)| !named(switch).is_empty()));
    }

    /// The reflections' programs that count the places of their words in floats have a build that counts in whole
    /// numbers, all of them (one that did not would write where no other reads), taken with the option alone.
    #[test]
    fn every_program_that_counts_places_has_its_build_in_whole_numbers() {
        use leonida_shader::emit::raw_reflections::{COUNTING, PROGRAMS, places_whole};
        let [(switch, folder)] = super::ASKED_FORMS else { panic!("one option") };
        assert_eq!((*switch, *folder), ("LEONIDA_COUNT_IN_FLOATS", "whole-places"));
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        let source = |hash: u64| std::fs::read_to_string(dir.join(format!("{hash:016x}.compute.hlsl"))).ok();
        let mut found = 0;
        for text in COUNTING.into_iter().filter(|hash| !PROGRAMS.contains(hash)).filter_map(source) {
            let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
            let at = lines.iter().position(|l| *l == format!("#ifndef {switch}")).expect("a source with the switch");
            assert_eq!(lines[at + 1..at + 3], [&format!("#define {switch} 1")[..], "#endif"]);
            let ifs = lines.iter().filter(|l| **l == format!("#if {switch}")).count();
            assert!((1..=2).contains(&ifs), "{ifs}");
            assert_eq!(text.matches("= 3u * uint(").count() + text.matches("= min(3u * uint(").count(), 1);
            // (An Intel card's typed atomics are another build of some of them: never both, as no such card has Ray
            // Reconstruction.)
            assert!(!text.contains("LEONIDA_STEADY_") && !text.contains("LEONIDA_HLSL_COMMITTED_GUARD"), "one switch a source");
            found += 1;
        }
        assert_eq!(found, 12);
        // The materials' masks have a hand-written program, and the option's own translation beside the title's.
        assert!(source(0xf0c9_1b4d_2578_f5bf).is_some());
        assert!(!places_whole() && super::takes_its_own(switch) && !super::has_second_way(0xf0c9_1b4d_2578_f5bf));
        // (No other start goes over its list again for a folder it does not take.)
        let empty = tempfile::tempdir().unwrap();
        let before = (super::folder_identity(empty.path()), super::title_identity(empty.path(), |_| false));
        std::fs::create_dir_all(empty.path().join(folder)).unwrap();
        std::fs::write(empty.path().join(folder).join("0000000000000001.compute.dxil"), b"another").unwrap();
        assert_eq!((super::folder_identity(empty.path()), super::title_identity(empty.path(), |_| false)), before);
    }

    /// No replacement takes an atomic of the view heap's from a raw view alone, which an Intel card loses where the title's
    /// view is typed: it goes through `HEAP_ATOMICS`. Three programs' buffers are raw ones in the title (`PSV0`), and
    /// the counts of `rt_counts` are our own root view's.
    #[test]
    fn the_atomics_of_the_view_heap_have_a_typed_build() {
        const RAW_IN_THE_TITLE: [&str; 3] = ["1aa247ed3653b616", "d3c330847c597f3c", "ecbdc68c0c21db6f"];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        let mut sites = 0;
        for path in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if !name.ends_with(".hlsl") || RAW_IN_THE_TITLE.contains(&&name[..16]) {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for line in text.lines().filter(|l| l.contains(".Interlocked")) {
                let on = line.split(".Interlocked").next().unwrap().trim_start();
                let kept = || text.contains(&format!("HEAP_ATOMICS_VIEW {on} = HEAP_ATOMICS("));
                assert!(on == "rt_counts" || on.starts_with("HEAP_ATOMICS(") || kept(), "{name}: {line}");
                sites += usize::from(on != "rt_counts");
            }
        }
        assert_eq!(sites, 58);
    }

    /// The list of the files made counts for every card without those of an Intel card's own builds.
    #[test]
    fn the_typed_builds_are_no_other_cards_concern() {
        let list = "0.compute.dxil\ntitle-ambient/0.compute.dxil\n";
        let with = "0.compute.dxil\ntitle-ambient/0.compute.dxil\ntyped-atomics/0.compute.dxil\ntyped-atomics/heap-2097152/0.compute.dxil\n";
        assert_eq!(super::without_typed(with.as_bytes()), list.as_bytes());
        assert_eq!(super::without_typed(list.as_bytes()), list.as_bytes());
        assert_eq!(super::without_typed(b"typed-atomics-of-another\n"), b"typed-atomics-of-another\n");
        // Nor a Radeon's.
        assert_eq!(super::without_typed(b"a.dxil\nexact/a.dxil\nexact/title-ambient/a.dxil\nexactly\n"), b"a.dxil\nexactly\n");
        // Nor those of an option that is asked for at the start.
        assert_eq!(super::without_typed(b"a.dxil\nwhole-places/a.dxil\nwhole-places/heap-2097152/a.dxil\n"), b"a.dxil\n");
        // Nor for the mesh programs a switch asks for.
        assert_eq!(super::without_typed(b"a.dxil\nmeshes/a.dxil\nmeshes/heap-2097152/a.dxil\n"), b"a.dxil\n");
    }

    #[test]
    fn replacement_hash_uses_inline_u64_and_preserves_filename_format() {
        assert_eq!(
            std::mem::size_of::<super::ReplacementHash>(),
            std::mem::size_of::<u64>()
        );
        let hash = super::ReplacementHash::parse("191ecaed66eea3b1").unwrap();
        assert_eq!(hash.0, 0x191ecaed66eea3b1);

        assert!(super::ReplacementHash::parse("191ECAED66EEA3B1").is_none());
        assert!(super::ReplacementHash::parse("191ecaed66eea3").is_none());
        assert!(super::ReplacementHash::parse("191ecaed66eea3bZ").is_none());
        let (parsed, stage, _) = super::key("191ecaed66eea3b1.compute.dxil", ".dxil").unwrap();
        assert_eq!(super::ReplacementHash::parse(&parsed), Some(hash));
        assert_eq!(stage, "compute");
        assert!(super::key("191ECAED66EEA3B1.compute.dxil", ".dxil").is_none());
    }

    #[test]
    fn nvidia_shadow_policy_scopes_oom_workaround_to_blackwell_and_selects_od() {
        const H: &str = "191ecaed66eea3b1";
        assert_eq!(nvidia_shadow_policy(H, "compute", None, Some(61742), false, true), NvidiaShadowPolicy::UseO3);
        assert_eq!(nvidia_shadow_policy(H, "compute", None, Some(61692), false, false), NvidiaShadowPolicy::UseO3);

        for drv in [61656, 61664, 61692, 61714] {
            assert_eq!(nvidia_shadow_policy(H, "compute", None, Some(drv), true, true), NvidiaShadowPolicy::UseOd);
            assert_eq!(
                nvidia_shadow_policy(H, "compute", None, Some(drv), true, false),
                NvidiaShadowPolicy::SkipMissingOd
            );
        }

        assert_eq!(nvidia_shadow_policy(H, "compute", None, Some(62147), true, true), NvidiaShadowPolicy::UseO3);
        assert_eq!(nvidia_shadow_policy(H, "compute", None, None, true, true), NvidiaShadowPolicy::UseO3);

        assert_eq!(nvidia_shadow_policy(H, "compute", Some("1"), Some(61664), true, true), NvidiaShadowPolicy::UseO3);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("o3"), Some(61664), true, true), NvidiaShadowPolicy::UseO3);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("od"), Some(61742), false, true), NvidiaShadowPolicy::UseOd);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("od"), Some(61742), false, false), NvidiaShadowPolicy::UseO3);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("0"), Some(61742), false, true), NvidiaShadowPolicy::SkipByOverride);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("off"), Some(62147), true, true), NvidiaShadowPolicy::SkipByOverride);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("0"), Some(62147), true, true), NvidiaShadowPolicy::SkipByOverride);
        assert_eq!(nvidia_shadow_policy("07c93bfb77fecebb", "compute", Some("0"), Some(61664), true, true), NvidiaShadowPolicy::UseO3);
    }

    #[test]
    fn nvidia_shadow_info_skips_uninitialized_host_without_creating_device() {
        use std::sync::OnceLock;
        const H: &str = "191ecaed66eea3b1";

        let uninitialized: OnceLock<Option<(Option<u32>, bool)>> = OnceLock::new();
        let mut called = false;
        let (ver, blackwell) = super::initialized_nvidia_shadow_info(&uninitialized, |&(v, b)| {
            called = true;
            (v, b)
        });
        assert!(!called);
        assert!(uninitialized.get().is_none());
        assert_eq!((ver, blackwell), (None, false));
        assert_eq!(
            nvidia_shadow_policy(H, "compute", None, ver, blackwell, true),
            NvidiaShadowPolicy::UseO3
        );
        assert_eq!(
            nvidia_shadow_policy(H, "compute", Some("od"), ver, blackwell, true),
            NvidiaShadowPolicy::UseOd
        );

        let initialized: OnceLock<Option<(Option<u32>, bool)>> = OnceLock::new();
        let _ = initialized.set(Some((Some(61714), true)));
        let (ver, blackwell) = super::initialized_nvidia_shadow_info(&initialized, |&(v, b)| (v, b));
        assert_eq!((ver, blackwell), (Some(61714), true));
        assert_eq!(
            nvidia_shadow_policy(H, "compute", None, ver, blackwell, true),
            NvidiaShadowPolicy::UseOd
        );
    }
}

#[cfg(test)]
mod native_16bit_tests {
    use super::{Container, device_refusal, uses_native_16bit};

    /// A container of one `SFI0` part holding `flags`.
    fn with_features(flags: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"DXBC");
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&52u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&36u32.to_le_bytes());
        bytes.extend_from_slice(b"SFI0");
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&flags.to_le_bytes());
        bytes
    }

    #[test]
    fn the_native_low_precision_feature_bit_is_read_from_sfi0() {
        // What dxc 1.10 writes for a cs_6_6 program using float16_t with
        // -enable-16bit-types (0x40000), alone and with other feature bits beside it.
        for flags in [0x4_0000, 0x4_0000 | 0x4000 | 0x2] {
            let bytes = with_features(flags);
            assert!(uses_native_16bit(&Container::parse(&bytes).unwrap()), "{flags:#x}");
        }
        for flags in [0, 0x4000 | 0x2, 0x10] {
            let bytes = with_features(flags);
            assert!(!uses_native_16bit(&Container::parse(&bytes).unwrap()), "{flags:#x}");
        }
        // No SFI0 part: nothing is required.
        let mut none = with_features(0);
        none.truncate(32);
        none[24..28].copy_from_slice(&32u32.to_le_bytes());
        none[28..32].copy_from_slice(&0u32.to_le_bytes());
        assert!(!uses_native_16bit(&Container::parse(&none).unwrap()));
    }

    #[test]
    fn only_a_device_known_to_lack_native_16bit_ops_refuses_a_16bit_replacement() {
        assert!(device_refusal(true, Some(false)).is_some_and(|why| why.contains("16-bit")));
        assert_eq!(device_refusal(true, Some(true)), None);
        // Unknown (no host device yet, offline translate, failed query): not refused here.
        assert_eq!(device_refusal(true, None), None);
        for device in [Some(false), Some(true), None] {
            assert_eq!(device_refusal(false, device), None);
        }
    }
}

#[cfg(test)]
mod env_tests {
    use super::{named_folder, off_value};
    use std::ffi::OsStr;
    use std::path::PathBuf;

    #[test]
    fn the_off_values_are_read_whatever_their_case_and_spaces() {
        for v in ["0", "off", "none", "OFF", "Off", " None ", "0 "] {
            assert!(off_value(v), "{v:?} turns the replacements off");
        }
        for v in ["1", r"D:\shaders", "offline"] {
            assert!(!off_value(v), "{v:?} is not an off value");
        }
    }

    #[test]
    fn a_named_folder_is_taken_without_the_spaces_around_it() {
        // `set LEONIDA_SHADER_REPLACE=D:\x && leonida ...` in cmd keeps the space
        // before `&&`; Windows names never end in a space.
        assert_eq!(named_folder(OsStr::new(r"D:\leonida\shader-replace ")), Some(PathBuf::from(r"D:\leonida\shader-replace")));
        assert_eq!(named_folder(OsStr::new(r"D:\leonida\shader-replace")), Some(PathBuf::from(r"D:\leonida\shader-replace")));
        // Only spaces, or an off value: as if unset, no shader is replaced.
        for none in ["  ", "", "0", " OFF ", "none"] {
            assert_eq!(named_folder(OsStr::new(none)), None, "{none:?}");
        }
    }
}
