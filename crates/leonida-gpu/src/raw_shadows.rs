//! The sun's and the lamps' shadows left raw for DLSS Ray Reconstruction while it upscales
//! (`LEONIDA_RAW_SHADOWS`, off by default).
//!
//! Ray Reconstruction averages one-ray-a-pixel noise over the frames itself, and takes what a
//! filter ahead of it has smeared for detail of the scene. So while it upscales, the programs that
//! make these two shadows can run in raw versions (`shaders/replace/raw`, compiled into `raw/` of
//! the replacements' folder, `crate::shader_replace::raw_code`): traces with no history and no
//! spatial filter that write the final shadow words, the blurs passing them on, and the helper
//! passes between them left out before they are bound ([`Chains::skip_pipeline`]). Whenever Ray
//! Reconstruction does not upscale the frame being recorded (off in the settings, Super
//! Resolution in its place, another upscaler), every program runs as before.
//!
//! The title makes each shadow with a chain of compute programs in one list: traces first, then
//! helpers and one or two blurs ([`Group`], [`Part`]). What one program leaves for the next differs
//! between the two ways, so the first trace of a chain decides for all of it ([`Chain`]), each
//! group for itself. A raw pipeline is made under the host pipeline's own root signature, on a
//! thread of its own, the first time that host pipeline is bound once Ray Reconstruction has
//! upscaled a frame ([`armed`]); until its group's pipelines are made the chains go as before.
//!
//! `LEONIDA_RAW_SHADOWS`: unset, empty, `0`, `off`, `false` or `no`, never raw (nothing is read,
//! made or bound: a compute bind reads one relaxed flag); `sun`, the sun's only; anything else,
//! both. `LEONIDA_SUN_LEAF_SHADOWS=0` keeps the raw sun traces taking near foliage as solid
//! instead of testing its alpha by its vertex coordinates.
//!
//! Adapted from a GPL-3.0 port, itself adapted from NEAT v0.2.0 (see docs/credits.md).

use std::sync::atomic::{
    AtomicBool, AtomicU8, AtomicU32, AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMPUTE_PIPELINE_STATE_DESC, D3D12_SHADER_BYTECODE, ID3D12Device, ID3D12PipelineState,
    ID3D12RootSignature,
};

use crate::pipeline::host::HostPipeline;

/// What `LEONIDA_RAW_SHADOWS` asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Off,
    Sun,
    Both,
}

impl Mode {
    fn of(value: Option<&str>) -> Mode {
        match value.map(str::trim) {
            None => Mode::Off,
            Some(v) if v.is_empty() || ["0", "off", "false", "no"].iter().any(|w| v.eq_ignore_ascii_case(w)) => {
                Mode::Off
            }
            Some(v) if v.eq_ignore_ascii_case("sun") => Mode::Sun,
            Some(_) => Mode::Both,
        }
    }

    fn covers(self, group: Group) -> bool {
        match self {
            Mode::Off => false,
            Mode::Sun => group == Group::Sun,
            Mode::Both => true,
        }
    }
}

/// `LEONIDA_RAW_SHADOWS`, read once (at the start, where the replacements' folder is read).
pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = Mode::of(std::env::var("LEONIDA_RAW_SHADOWS").ok().as_deref());
        match mode {
            Mode::Off => {}
            Mode::Sun => tracing::info!("raw shadows: the sun's raw while Ray Reconstruction upscales"),
            Mode::Both => tracing::info!("raw shadows: the sun's and the lamps' raw while Ray Reconstruction upscales"),
        }
        mode
    })
}

/// `LEONIDA_SUN_LEAF_SHADOWS`: off with `0` or `off`.
fn leaf_of(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), Some(v) if v == "0" || v.eq_ignore_ascii_case("off"))
}

/// Whether the raw sun traces test near foliage's alpha by its vertex coordinates (user-data dword 0
/// of the three traces, which they read for nothing else).
pub(crate) fn sun_leaf_shadows() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leaf_of(std::env::var("LEONIDA_SUN_LEAF_SHADOWS").ok().as_deref()))
}

/// Ray Reconstruction upscaled a frame in this run with the mode on: `crate::draw` looks the
/// shadows' programs up from then on.
static ARMED: AtomicBool = AtomicBool::new(false);
/// The frame Ray Reconstruction last upscaled (`crate::queue::presented() + 1`), 0 since Super
/// Resolution did or Ray Reconstruction stopped.
static LAST_FRAME: AtomicU64 = AtomicU64::new(0);

/// Whether `crate::draw` has anything to do here: false for all of a run without Ray
/// Reconstruction or with the mode off.
#[inline(always)]
pub(crate) fn armed() -> bool {
    ARMED.load(Relaxed)
}

/// DLSS upscaled the frame now presented (`crate::dlss`): with Ray Reconstruction (`rr`) or Super
/// Resolution.
pub(crate) fn took(rr: bool) {
    LAST_FRAME.store(if rr { crate::queue::presented() + 1 } else { 0 }, Relaxed);
    if rr && !ARMED.load(Relaxed) && mode() != Mode::Off && crate::shader_replace::raw_read() {
        ARMED.store(true, Relaxed);
        tracing::info!("raw shadows: Ray Reconstruction upscales, the raw programs are made as they are bound");
    }
}

/// Ray Reconstruction stopped (`crate::dlss`): no chain begins raw until it upscales again.
pub(crate) fn stopped() {
    LAST_FRAME.store(0, Relaxed);
}

/// Whether Ray Reconstruction is to upscale the frame recorded now, as far as can be known before:
/// it upscaled one of the two frames before (a frame's lists may be recorded before the one ahead
/// is presented) and is still wanted. In doubt, not: raw shadows through Super Resolution are grain.
fn cleans() -> bool {
    crate::rr::wanted() && recent(crate::queue::presented() + 1, LAST_FRAME.load(Relaxed))
}

fn recent(now: u64, last: u64) -> bool {
    last != 0 && now.saturating_sub(last) <= 2
}

/// The two shadows, each made by a chain of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Group {
    Sun,
    Lamps,
}

/// The place of a program in its group's chain.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    /// A trace with a raw version: begins a chain.
    Trace,
    /// The lamps' packed trace (no raw version): its chain keeps every helper pass.
    Packed,
    /// A helper pass left out of a raw chain.
    Skip,
    /// The sun's first blur (raw version: passes the words on): the way it went is kept for
    /// [`Part::Last`], so the two blurs of a frame never go two ways.
    First,
    /// A last blur left out of a raw chain (its raw version kept for a chain that keeps helpers).
    SkipLast,
    /// A last blur run in its raw version in a raw chain.
    Last,
    /// A clean-up pass after a last blur, left out of a raw chain.
    SkipAfter,
}

impl Part {
    fn skippable(self) -> bool {
        matches!(self, Part::Skip | Part::SkipLast | Part::SkipAfter)
    }
}

/// The sun's programs with a raw version: three traces (half, quarter and eighth rate) and its two
/// blurs. Their order gives their bits in [`Run::made`].
const SUN: [(&str, Part); 5] = [
    ("ffd9788ba9fec033", Part::Trace),
    ("693d1d787d4a22eb", Part::Trace),
    ("7ec122fc9eedf367", Part::Trace),
    ("c256ba4a5ae07ebe", Part::First),
    ("58eaf4a171102e0a", Part::Last),
];
/// The bits of the sun's two blurs: a sun chain goes raw only with both made.
const SUN_BLURS: u8 = 1 << 3 | 1 << 4;
/// The sun's passes without a raw version left out of a raw chain: its dilate.
const SUN_OTHERS: [(&str, Part); 1] = [("7f2808ba4a8ce8ad", Part::Skip)];
/// The lamps' programs with a raw version: four traces (eighth to full rate), and their blur in
/// its two forms (unpacked, packed).
const LAMPS: [(&str, Part); 6] = [
    ("96ccb14ef981fd85", Part::Trace),
    ("0e64f14fae060d04", Part::Trace),
    ("002e93a6cc2aa355", Part::Trace),
    ("dbdbf36298727135", Part::Trace),
    ("b1eb5db361c10621", Part::SkipLast),
    ("c07823591d4c66c0", Part::Last),
];
/// The lamps' passes without a raw version: the packed trace, and the helpers left out of a raw
/// unpacked chain (a copy, a dilate, a copy, and the clear after the blur).
const LAMP_OTHERS: [(&str, Part); 5] = [
    ("07c93bfb77fecebb", Part::Packed),
    ("2818f3c910f74e70", Part::Skip),
    ("03546d9c50d82518", Part::Skip),
    ("2f0101814913d7df", Part::Skip),
    ("16a299aaa23d8bfb", Part::SkipAfter),
];

impl Group {
    pub(crate) const ALL: [Group; 2] = [Group::Sun, Group::Lamps];

    fn programs(self) -> &'static [(&'static str, Part)] {
        match self {
            Group::Sun => &SUN,
            Group::Lamps => &LAMPS,
        }
    }

    fn others(self) -> &'static [(&'static str, Part)] {
        match self {
            Group::Sun => &SUN_OTHERS,
            Group::Lamps => &LAMP_OTHERS,
        }
    }

    /// The programs with a raw version (`raw/` of the replacements' folder).
    pub(crate) fn hashes(self) -> impl Iterator<Item = &'static str> {
        self.programs().iter().map(|&(hash, _)| hash)
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Group::Sun => "sun shadows",
            Group::Lamps => "lamp shadows",
        }
    }

    fn run(self) -> &'static Run {
        &RUN[self as usize]
    }
}

/// The group, place and bit in [`Run::made`] (0 without a raw version) of compute program `hash`.
fn part_of(hash: &str) -> Option<(Group, Part, u8)> {
    Group::ALL.into_iter().find_map(|group| {
        if let Some(at) = group.programs().iter().position(|&(h, _)| h == hash) {
            return Some((group, group.programs()[at].1, 1 << at));
        }
        group.others().iter().find(|&&(h, _)| h == hash).map(|&(_, part)| (group, part, 0))
    })
}

/// A chain's way, as [`Run::last`] and [`Run::pinned`] keep it.
const AS_BEFORE: u8 = 1;
const RAW: u8 = 2;
const RAW_KEEPING: u8 = 3;

fn encode(raw: bool, skip_helpers: bool) -> u8 {
    match (raw, skip_helpers) {
        (false, _) => AS_BEFORE,
        (true, true) => RAW,
        (true, false) => RAW_KEEPING,
    }
}

fn decode(way: u8) -> (bool, bool) {
    match way {
        RAW => (true, true),
        RAW_KEEPING => (true, false),
        _ => (false, false),
    }
}

/// What one group's programs did in this run.
struct Run {
    /// The raw pipelines made, a bit each ([`SUN`], [`LAMPS`]).
    made: AtomicU8,
    /// Raw pipelines being made: no chain of the group begins raw meanwhile.
    pending: AtomicU32,
    /// One could not be made: the group goes as before for the run.
    refused: AtomicBool,
    /// How its last chain went (0 before the first).
    last: AtomicU8,
    /// The way of the last [`Part::First`] not yet followed by its [`Part::Last`] (0: none).
    pinned: AtomicU8,
    /// Changes of way, for the log.
    changes: AtomicU64,
}

impl Run {
    const fn new() -> Run {
        Run {
            made: AtomicU8::new(0),
            pending: AtomicU32::new(0),
            refused: AtomicBool::new(false),
            last: AtomicU8::new(0),
            pinned: AtomicU8::new(0),
            changes: AtomicU64::new(0),
        }
    }

    fn built(&self, bit: u8, ok: bool) {
        if ok {
            self.made.fetch_or(bit, Release);
        } else {
            self.refused.store(true, Release);
        }
    }

    fn allowed(&self, group: Group) -> bool {
        !self.refused.load(Acquire) && self.pending.load(Acquire) == 0 && ready(group, self.made.load(Acquire))
    }

    /// The way a pass with no trace of its group before it in its list goes: as the group's last
    /// chain did, or for a last blur as the first blur of its pair.
    fn last_for(&self, part: Part) -> (bool, bool) {
        if part == Part::Last {
            let pinned = self.pinned.load(Acquire);
            if pinned != 0 {
                return decode(pinned);
            }
        }
        decode(self.last.load(Relaxed))
    }
}

static RUN: [Run; 2] = [Run::new(), Run::new()];

/// Whether the made pipelines `made` let a chain of `group` go raw: the sun's once both its blurs
/// are made (a trace of a rate the title never runs would hold it otherwise); the lamps' at once (at
/// some settings one of their programs is never bound). A trace bound and not yet made is held by
/// [`Run::pending`].
fn ready(group: Group, made: u8) -> bool {
    match group {
        Group::Sun => made & SUN_BLURS == SUN_BLURS,
        Group::Lamps => true,
    }
}

/// A raw pipeline, kept for the run.
#[derive(Clone)]
pub(crate) struct Made(pub(crate) ID3D12PipelineState);

// SAFETY: a D3D12 pipeline state is free-threaded.
unsafe impl Send for Made {}
unsafe impl Sync for Made {}

/// One of the shadows' programs, as a host pipeline of it is bound.
pub(crate) struct Program {
    hash: &'static str,
    group: Group,
    part: Part,
    /// Its raw pipeline, under the host pipeline's root signature, once made.
    raw: OnceLock<Made>,
}

/// A program met: its hash and the root signature of its host pipeline (held, so that its address
/// names no other while the entry lives).
struct Entry {
    hash: &'static str,
    root: ID3D12RootSignature,
    program: Arc<Program>,
}

// SAFETY: a root signature is free-threaded; the entries live behind a mutex.
unsafe impl Send for Entry {}

/// The programs met since [`armed`]: a handful.
static PROGRAMS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

/// The program of the shadows compute pipeline `p` runs, if it is one and its group goes raw in this
/// mode with its raw versions read. Met the first time, its raw pipeline is begun on a thread of its
/// own. Only once [`armed`].
fn program(p: &HostPipeline) -> Option<Arc<Program>> {
    let stage = p.stages.first()?;
    let (group, part, bit) = part_of(&stage.shader.hash)?;
    if !mode().covers(group) || !crate::shader_replace::raw_ready(group) {
        return None;
    }
    let hash = group.programs().iter().chain(group.others()).find(|&&(h, _)| h == stage.shader.hash)?.0;
    let mut programs = PROGRAMS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = programs.iter().find(|e| e.hash == hash && e.root == p.root) {
        return Some(entry.program.clone());
    }
    let program = Arc::new(Program { hash, group, part, raw: OnceLock::new() });
    programs.push(Entry { hash, root: p.root.clone(), program: program.clone() });
    drop(programs);
    if bit == 0 {
        return Some(program);
    }
    let run = group.run();
    // Pending before another list can meet the entry: no chain begins raw without it.
    run.pending.fetch_add(1, AcqRel);
    let t = stage.translated();
    let promoted = stage.promoted.as_ref().map(|p| p.promoted);
    match crate::shader_replace::raw_code(hash, &t.host, promoted) {
        Err(why) => refuse(&program, bit, &why),
        Ok(code) => {
            let root = p.root.clone();
            let made = program.clone();
            // SAFETY: a root signature is free-threaded.
            let root = SendRoot(root);
            let spawned = std::thread::Builder::new().name(format!("raw shadows {hash}")).spawn(move || {
                let root = root;
                match make(&root.0, code) {
                    Ok(pso) => {
                        let _ = made.raw.set(Made(pso));
                        let run = made.group.run();
                        run.built(bit, true);
                        run.pending.fetch_sub(1, AcqRel);
                        tracing::info!(hash = made.hash, "{}: raw pipeline made", made.group.name());
                    }
                    Err(e) => refuse(&made, bit, &e.to_string()),
                }
            });
            if let Err(e) = spawned {
                refuse(&program, bit, &format!("no thread to make it on ({e})"));
            }
        }
    }
    Some(program)
}

struct SendRoot(ID3D12RootSignature);
// SAFETY: a root signature is free-threaded.
unsafe impl Send for SendRoot {}

/// `program`'s raw version is not usable: its group goes as before for the run.
fn refuse(program: &Program, bit: u8, why: &str) {
    let run = program.group.run();
    run.built(bit, false);
    run.pending.fetch_sub(1, AcqRel);
    tracing::warn!(hash = program.hash, "{}: never raw in this run, a raw program is not usable: {why}", program.group.name());
}

/// A compute pipeline of `code` under `root`.
pub(crate) fn make(root: &ID3D12RootSignature, code: &[u8]) -> windows::core::Result<ID3D12PipelineState> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: a live root signature.
    unsafe { root.GetDevice(&mut device) }?;
    let device = device.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))?;
    let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        // SAFETY: a borrowed pointer the description never releases.
        pRootSignature: unsafe { std::mem::transmute_copy(root) },
        CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
        ..Default::default()
    };
    // SAFETY: the description points at live data for the call.
    unsafe { device.CreateComputePipelineState(&desc) }
}

/// How the shadows a list makes now go: each group's chain, apart.
#[derive(Default)]
pub(crate) struct Chains {
    chains: [Chain; 2],
    /// The last host pipeline looked up (by its pipeline state) and its program: a dispatch looks
    /// its pipeline up twice, and the title runs one many times in a row.
    seen: Option<(usize, Option<Arc<Program>>)>,
}

/// What a bind of a host pipeline takes from [`Chains::bind_pipeline`].
#[derive(Default)]
pub(crate) struct Bound {
    /// The raw pipeline to bind in place of its own.
    pub(crate) pso: Option<Made>,
    /// A raw sun trace: user-data dword 0 carries [`sun_leaf_shadows`].
    pub(crate) leaf: bool,
}

impl Chains {
    fn program_of(&mut self, p: &HostPipeline) -> Option<Arc<Program>> {
        use windows::core::Interface;
        let pso = p.pso.as_raw() as usize;
        if let Some((at, program)) = &self.seen
            && *at == pso
        {
            return program.clone();
        }
        let program = program(p);
        self.seen = Some((pso, program.clone()));
        program
    }

    /// Whether a dispatch of compute pipeline `p` is left out: a helper pass of a raw chain.
    pub(crate) fn skip_pipeline(&mut self, p: &HostPipeline) -> bool {
        let Some(program) = self.program_of(p) else { return false };
        let run = program.group.run();
        let chain = &mut self.chains[program.group as usize];
        let (next, skipped) = chain.try_skip(program.part, || run.last_for(program.part));
        *chain = next;
        skipped
    }

    /// The bind of compute pipeline `p`: its group's chain moved on once, and the raw pipeline to
    /// bind where it goes raw and the program has one made.
    pub(crate) fn bind_pipeline(&mut self, p: &HostPipeline) -> Bound {
        let Some(program) = self.program_of(p) else { return Bound::default() };
        let (group, part) = (program.group, program.part);
        let run = group.run();
        let chain = &mut self.chains[group as usize];
        let (next, raw) = chain.step(part, || decide(group, part != Part::Packed), || run.last_for(part));
        *chain = next;
        if part == Part::Packed && raw {
            let _ = run.last.compare_exchange(RAW, RAW_KEEPING, Relaxed, Relaxed);
        }
        match part {
            Part::First => {
                let skip = matches!(next, Chain::Runs { skip_helpers: true, .. });
                run.pinned.store(encode(raw, skip), Release);
            }
            Part::Last => run.pinned.store(0, Release),
            _ => {}
        }
        let pso = if raw { program.raw.get().cloned() } else { None };
        let leaf = pso.is_some() && group == Group::Sun && part == Part::Trace;
        Bound { pso, leaf }
    }
}

/// How one group's chain goes in a list.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Chain {
    /// None of its programs ran yet.
    #[default]
    Before,
    /// Under way: raw or not, and whether its helpers are left out.
    Runs { raw: bool, skip_helpers: bool },
    /// Its last blur ran or was left out.
    Over { raw: bool, skip_helpers: bool },
}

impl Chain {
    /// Whether `part` is left out, and the chain after it; unchanged when it is not, so that
    /// [`Chain::step`] at the bind moves it on once.
    fn try_skip(self, part: Part, last: impl FnOnce() -> (bool, bool)) -> (Chain, bool) {
        if !part.skippable() {
            return (self, false);
        }
        let (raw, skip_helpers) = match (self, part) {
            (Chain::Runs { raw, skip_helpers }, _) => (raw, skip_helpers),
            (Chain::Over { raw, skip_helpers }, Part::SkipLast | Part::SkipAfter) => (raw, skip_helpers),
            _ => last(),
        };
        if !(raw && skip_helpers) {
            return (self, false);
        }
        let next = if matches!(part, Part::SkipLast | Part::SkipAfter) {
            Chain::Over { raw: true, skip_helpers: true }
        } else {
            Chain::Runs { raw: true, skip_helpers: true }
        };
        (next, true)
    }

    /// The chain once `part` is bound, and whether it goes raw: a trace that begins a chain asks
    /// `decide`; a pass with no trace before it in the list goes as `last` says; a last pass bound
    /// again after the last keeps the way.
    fn step(self, part: Part, decide: impl FnOnce() -> bool, last: impl FnOnce() -> (bool, bool)) -> (Chain, bool) {
        let (raw, skip_helpers) = match (self, part) {
            (Chain::Runs { raw, .. }, Part::Packed) => (raw, false),
            (_, Part::Packed) => (decide(), false),
            (Chain::Runs { raw, skip_helpers }, _) => (raw, skip_helpers),
            (Chain::Over { raw, skip_helpers }, Part::Last | Part::SkipLast | Part::SkipAfter) => (raw, skip_helpers),
            (_, Part::Trace) => (decide(), true),
            _ => last(),
        };
        let next = if matches!(part, Part::Last | Part::SkipLast | Part::SkipAfter) {
            Chain::Over { raw, skip_helpers }
        } else {
            Chain::Runs { raw, skip_helpers }
        };
        (next, raw)
    }
}

/// Whether a chain of `group` that begins now goes raw: Ray Reconstruction cleans the frame
/// ([`cleans`]) and the group's pipelines allow it. Logs the changes of way.
fn decide(group: Group, skip_helpers: bool) -> bool {
    let run = group.run();
    let raw = run.allowed(group) && cleans();
    let before = run.last.swap(encode(raw, skip_helpers), Relaxed);
    if before == 0 || (before != AS_BEFORE) != raw {
        let changes = run.changes.fetch_add(1, Relaxed) + 1;
        if changes <= 10 || changes.is_multiple_of(100) {
            let way = if raw { "raw, Ray Reconstruction cleans them" } else { "as before" };
            tracing::info!(changes, "{}: {way}", group.name());
        }
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::{Chain, Group, Mode, Part, SUN_BLURS, leaf_of, part_of, ready, recent};

    #[test]
    fn the_variable_is_off_unless_set_and_sun_takes_the_sun_alone() {
        for off in [None, Some(""), Some("0"), Some(" off "), Some("FALSE"), Some("no")] {
            assert_eq!(Mode::of(off), Mode::Off, "{off:?}");
        }
        assert_eq!(Mode::of(Some("sun")), Mode::Sun);
        assert_eq!(Mode::of(Some("1")), Mode::Both);
        assert!(Mode::Sun.covers(Group::Sun) && !Mode::Sun.covers(Group::Lamps));
        assert!(!Mode::Off.covers(Group::Sun));
        assert!(leaf_of(None) && !leaf_of(Some("0")) && !leaf_of(Some("OFF")) && leaf_of(Some("1")));
    }

    #[test]
    fn every_program_has_its_group_part_and_bit() {
        let bits = |group: Group| group.hashes().map(|h| part_of(h).unwrap().2).fold(0u8, |a, b| a | b);
        assert_eq!(bits(Group::Sun), 0x1f);
        assert_eq!(bits(Group::Lamps), 0x3f);
        assert_eq!(part_of("c256ba4a5ae07ebe").unwrap().2 | part_of("58eaf4a171102e0a").unwrap().2, SUN_BLURS);
        assert_eq!(part_of("07c93bfb77fecebb"), Some((Group::Lamps, Part::Packed, 0)));
        assert_eq!(part_of("7f2808ba4a8ce8ad"), Some((Group::Sun, Part::Skip, 0)));
        assert!(part_of("191ecaed66eea3b1").is_none());
        assert!(ready(Group::Sun, SUN_BLURS) && !ready(Group::Sun, 0x07) && ready(Group::Lamps, 0));
    }

    #[test]
    fn ray_reconstruction_counts_for_two_frames() {
        assert!(recent(10, 10) && recent(12, 10) && !recent(13, 10) && !recent(5, 0));
    }

    /// One list of a group's passes: left out, or bound raw or not.
    fn run(parts: &[Part], decide: bool, last: (bool, bool)) -> Vec<Option<bool>> {
        let mut chain = Chain::default();
        parts
            .iter()
            .map(|&part| {
                let (next, skipped) = chain.try_skip(part, || last);
                chain = next;
                if skipped {
                    return None;
                }
                let (next, raw) = chain.step(part, || decide, || last);
                chain = next;
                Some(raw)
            })
            .collect()
    }

    #[test]
    fn a_raw_chain_leaves_its_helpers_out_and_one_as_before_runs_them_all() {
        use Part::*;
        let lamps = [Trace, Skip, Skip, SkipLast, SkipAfter];
        assert_eq!(run(&lamps, true, (false, false)), [Some(true), None, None, None, None]);
        assert_eq!(run(&lamps, false, (true, true)), [Some(false); 5]);
        // The packed trace keeps every helper, raw or not.
        assert_eq!(run(&[Packed, Skip, Last], true, (false, false)), [Some(true), Some(true), Some(true)]);
        // A blur with no trace before it goes as the last chain did.
        assert_eq!(run(&[First, Last], false, (true, true)), [Some(true), Some(true)]);
        assert_eq!(run(&[First, Last], true, (false, false)), [Some(false), Some(false)]);
    }
}
