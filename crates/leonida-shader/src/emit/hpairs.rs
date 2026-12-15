//! The console's 16-bit attribute pairs kept packed between stages (`LEONIDA_HALF_PAIRS`).
//!
//! The console exports a vertex or mesh program's 16-bit attributes two per dword of a parameter
//! (`VsOutput::pack2`, laid out as `lower.rs` `packed_layout` says), and its pixel programs read
//! them so. The host signature otherwise declares every 16-bit value a 32-bit component of its own:
//! the export splits each dword and widens each half, the pixel narrows it back. A mesh program's
//! output storage on the card is taken per component (as measured on an RTX 5070 Ti), so its 16-bit
//! outputs take twice the room they would packed. Packed, the median frame took 2.25 ms less on an
//! RTX 3090 and 1.05 ms less on an RTX 5070 Ti at a 1080p render to 4K (DLSS Performance), on
//! earlier builds of this change, not re-measured since (`docs/design.md` says how).
//!
//! On by default where the host's card is NVIDIA's, any NVIDIA card (measured faster on two), and
//! it does not run under Wine or Proton (not measured there: vkd3d-proton gives the barycentrics
//! and the vertices' values through its own path), off elsewhere until it is measured there
//! ([`level`], [`default_on`], [`NVIDIA_DEFAULT_ON`]); `1`, `on`, `true` or `yes` turns it on and
//! `0`, `off`, `false` or `no` off on any host, in any case; any other value is the default, with a
//! warning at the start.
//! On, such a parameter travels as it is: one u32 component per console dword, in one element
//! named after the element at the parameter's first dword, at the parameter's first row, declared
//! constant (nointerpolation); the other rows of the parameter are left out of the signature. The
//! export stores the dword's bits. The pixel reads a whole dword flat (`v_interp_mov_f32` P0) as it
//! is, bit-exact, from the provoking vertex as before; it
//! interpolates a half from the three vertices' dwords (`attributeAtVertex`), each half widened as
//! the console widens it, weighed by the barycentrics of the console's own read (`SV_Barycentrics`
//! of its mode: perspective or not, center, centroid or sample), and rounds the sum to 16 bits as
//! before. DXIL takes one barycentrics element of each kind, so a second mode of the same kind
//! reads the first one's element: the same on a target of one sample a pixel, not under MSAA (where
//! a sample read folded into a center element no longer makes the program run per sample). This
//! holds for every barycentrics read of a translation with the switch on (`lower.rs`
//! `barycentric`); off, the barycentrics are chosen as before the switch (a second mode of one
//! kind takes an element of its own, which DXIL refuses). Its values then depend on the driver's
//! barycentrics and per-vertex reads: on an RTX 3090 they are the host's own interpolation to the
//! bit; WARP's barycentrics are wrong at a slant. On a line the third barycentric is 0 and the DXC
//! docs do not say what `attributeAtVertex(2)` gives there (on a point, vertices 1 and 2): a
//! pipeline that draws lines or points runs both stages unpacked ([`unpacked_stages`],
//! [`Primitive`]). A read of a packed dword the pixel path does not take (a vertex difference,
//! `v_interp_p1ll_f16` P10/P20, or a flat read of a high half) fails the program's translation;
//! the book has none.
//!
//! Both sides decide from their own console signature and stage data, the same way ([`packed`]): a
//! parameter packs when it holds whole rows of 16-bit values and nothing else (each of its rows is
//! wholly in it, so the rows it leaves out are empty). Not from the interpolation modes, which each
//! program's PSV0 declares for itself and D3D12 does not require to match: the pixel weighs each
//! read as that read asks. The two sides agree when both declare the same elements in the
//! parameter's rows and nothing from another row goes into it. A producer declaring an element
//! there that its pixel does not (legal on the console, which reads the dwords alike) packs nothing
//! where the pixel packs, and their pipeline does not link with the switch on; the same holds the
//! other way round (a pixel declaring a barycentrics element there, for one). On a book of the
//! title's pipelines none does: every one links packed as it does unpacked
//! (`tests/half_pairs_book.rs`, the guard). A pixel program replaced by hand-written code
//! (`leonida-gpu` `shader_replace`) declares the unpacked layout: its pipeline's first stage runs
//! its program's translation unpacked where that translation packs (`emit::translate_unpacked`,
//! [`with_level`]; its translation says so, `HostShader::packed_outputs`), so the two link; a
//! translated pixel beside a replaced vertex or mesh program runs unpacked, whether or not that
//! program's translation packs. A pipeline of the console's rectangle lists, lines or points whose
//! first stage packs runs both stages unpacked: the geometry stage that makes each rectangle's
//! fourth corner (`rect_list_gs`) continues float outputs and copies integer ones, which a packed
//! dword is, and a line or a point has fewer than three vertices to interpolate from
//! ([`unpacked_stages`]; `leonida-gpu` `pipeline/host.rs` `stage_forms`, from the pipeline's
//! topology type).
//! The pixel also leaves out the 16-bit inputs its signature declares but no read of its stage data
//! reaches ([`unread`]), which a producer may have packed into another element.
//!
//! The setting is one of the translator's switches (`crate::SWITCHES`): the level it gives on the
//! host is part of the key of every kept translation (`crate::switch_key`), so the values that
//! give one level share their translations. Plan: on AMD and Intel cards once measured there; the
//! switch goes once the rare events are explained.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::container::SigElement;
use crate::native::StageIo;

/// Which 16-bit pairs travel packed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// None: every 16-bit value a 32-bit component of its own (as before).
    Off,
    /// Every parameter of whole 16-bit rows.
    On,
}

/// The level `LEONIDA_HALF_PAIRS` gives on this host ([`level_of`]): the variable is read once, the
/// host's default ([`default_on`]) each time, from what the host said of itself so far. A process
/// that makes a host says it (`super::set_host_nvidia`, [`set_wine`]) before it translates
/// anything: the game, `leonida shaders` and the first start make it first (`leonida-gpu`
/// `pipeline::translate` and `shader_cache::precompile` ask for it), so their translations and
/// their key ([`crate::switch_key`] of [`default_on`]) take one level. A tool that makes no host
/// (`leonida translate`) takes the facts' defaults: not NVIDIA's unless it says so, not Wine.
pub fn level() -> Level {
    static ASKED: OnceLock<Option<Level>> = OnceLock::new();
    let asked = *ASKED.get_or_init(|| asked(std::env::var("LEONIDA_HALF_PAIRS").ok().as_deref()));
    level_of_asked(asked, default_on())
}

/// What a value of `LEONIDA_HALF_PAIRS` asks for: `0`, `off`, `false` or `no` off, `1`, `on`,
/// `true` or `yes` on, in any case, the spaces around it left out; unset, or any other value (a
/// value that is no UTF-8 reads as unset), nothing: the host's default.
fn asked(value: Option<&str>) -> Option<Level> {
    let value = value?.trim();
    let is = |words: [&str; 4]| words.iter().any(|w| value.eq_ignore_ascii_case(w));
    if is(["0", "off", "false", "no"]) {
        Some(Level::Off)
    } else if is(["1", "on", "true", "yes"]) {
        Some(Level::On)
    } else {
        None
    }
}

/// The level `value` gives on a host where the pairs are on by default or not ([`asked`], else
/// that default: [`default_on`]).
pub(crate) fn level_of(value: Option<&str>, default_on: bool) -> Level {
    level_of_asked(asked(value), default_on)
}

/// The level asked for (`asked`), else the host's default.
fn level_of_asked(asked: Option<Level>, default_on: bool) -> Level {
    asked.unwrap_or(if default_on { Level::On } else { Level::Off })
}

/// Whether the host runs under Wine or Proton, as `leonida-gpu` says when it makes the host.
static WINE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Says whether the host runs under Wine or Proton.
pub fn set_wine(wine: bool) {
    WINE.store(wine, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the host runs under Wine or Proton, as [`set_wine`] said.
pub fn wine() -> bool {
    WINE.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: the host's facts the default reads, (NVIDIA's card, Wine or
    /// Proton), whatever `super::set_host_nvidia` and [`set_wine`] said.
    static TEST_HOST: std::cell::Cell<Option<(bool, bool)>> = const { std::cell::Cell::new(None) };
    /// For tests on this thread: whether the card is NVIDIA's, whatever `super::set_host_nvidia`
    /// said; Wine as [`set_wine`] said.
    static TEST_NVIDIA: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the pairs are on by default on this host, from what it said of itself so far
/// ([`default_on_for`]).
pub fn default_on() -> bool {
    let (nvidia, wine) = host_facts();
    default_on_for(nvidia, wine)
}

/// (The host's card is NVIDIA's, it runs under Wine or Proton), as said so far.
fn host_facts() -> (bool, bool) {
    #[cfg(test)]
    if let Some(facts) = TEST_HOST.get() {
        return facts;
    }
    #[cfg(test)]
    let nvidia = TEST_NVIDIA.get().unwrap_or_else(super::host_nvidia);
    #[cfg(not(test))]
    let nvidia = super::host_nvidia();
    (nvidia, wine())
}

/// Whether the measured default is in force: on where the host's card is NVIDIA's and it does not
/// run under Wine or Proton ([`default_on_for`]); held off (`false`), off on every host. In force,
/// by the maintainers' decision, although the rare translator events seen over the title's book at
/// on and not off (access violations and panics, 4 in 100 passes against 0 in 114 through
/// 2026-12-15) are not explained, nor an access violation once in a tree without half-pairs code
/// (`docs/design.md`, "Rare translator events"); `0` turns it off. Holding it off again changes its
/// tests (`on_by_default_on_an_nvidia_card_outside_wine_as_set`, and `leonida`'s
/// `the_half_pairs_level_keys_the_fingerprint_on_this_host`) and the docs.
const NVIDIA_DEFAULT_ON: bool = true;

#[cfg(test)]
thread_local! {
    /// For tests on this thread: [`NVIDIA_DEFAULT_ON`] as a test sets it (`Some`), whatever it is.
    static TEST_RULE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// [`NVIDIA_DEFAULT_ON`], or what a test on this thread made it.
fn rule_on() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST_RULE.get() {
        return on;
    }
    NVIDIA_DEFAULT_ON
}

/// The default: on where the host's card is NVIDIA's, any NVIDIA card (the gain was measured on an
/// RTX 3090 and an RTX 5070 Ti, both under Windows); off on other cards, and under Wine or Proton
/// whatever the card, until it is measured there; off on every host where [`NVIDIA_DEFAULT_ON`] is
/// held off.
fn default_on_for(nvidia: bool, wine: bool) -> bool {
    rule_on() && nvidia && !wine
}

/// What a pipeline draws, as far as packed pairs go ([`unpacked_stages`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primitive {
    /// Triangles (the console's quads too, which the host draws as triangles): a packed half is
    /// interpolated from the three vertices' dwords.
    Triangles,
    /// The console's rectangle lists: a geometry stage makes each rectangle's fourth corner from
    /// three vertices' outputs (`rect_list_gs`); it continues floats and copies the first vertex's
    /// integer outputs, so a packed dword would carry the first vertex's two values.
    Rectangles,
    /// Lines: the third barycentric is 0 and `attributeAtVertex(2)` is not defined there.
    Lines,
    /// Points: `attributeAtVertex(1)` and `(2)` are not defined there.
    Points,
}

/// Which stages of a pipeline run their program's translation with the pairs unpacked
/// (`translate_unpacked`): (the first stage, the pixel stage), from whether the first stage's
/// translation exports pairs packed (`HostShader::packed_outputs`), whether its code is a
/// replacement's (which declares them unpacked), whether the pipeline has a pixel program and its
/// code is a replacement's (`Some(replaced)`; `None` without one: nothing reads the pairs), and
/// what it draws ([`Primitive`]). The first stage runs unpacked beside a replaced pixel; a
/// translated pixel runs unpacked beside a replaced first stage, whatever that stage's translation
/// says (a replacement made without a translation has none), which costs a translation more where
/// the pixel packs nothing; both run unpacked for rectangle lists, lines and points, where a packed
/// half would not be its value.
pub fn unpacked_stages(
    first_packs: bool,
    first_replaced: bool,
    pixel: Option<bool>,
    primitive: Primitive,
) -> (bool, bool) {
    if first_replaced {
        return (false, pixel == Some(false));
    }
    if !first_packs {
        return (false, false);
    }
    match pixel {
        Some(true) => (true, false),
        Some(false) if primitive != Primitive::Triangles => (true, true),
        _ => (false, false),
    }
}

/// The line for the log at the start, which says the level and why (the value, or the host's
/// card and whether it runs under Wine or Proton): whether it is a warning (a value that is no
/// setting), and the line.
pub fn summary() -> (bool, String) {
    let (nvidia, wine) = host_facts();
    summary_of_host(
        std::env::var("LEONIDA_HALF_PAIRS").ok().as_deref(),
        nvidia,
        wine,
    )
}

/// What the start line says of each level.
const ON: &str = "the 16-bit attribute pairs travel packed, one u32 per console dword; the pixel interpolates them from their vertices";
const OFF: &str =
    "each 16-bit attribute a 32-bit component of its own, as before the pairs were packed";

/// [`summary`] of the switch's value on a host that is NVIDIA's or not, under Wine or Proton or
/// not: by the card's vendor, off under Wine or Proton on an NVIDIA card, and the line says why;
/// where [`NVIDIA_DEFAULT_ON`] is held off, off on every card.
fn summary_of_host(value: Option<&str>, nvidia: bool, wine: bool) -> (bool, String) {
    let value = value.map(str::trim);
    if asked(value).is_some() {
        return summary_of(value, nvidia);
    }
    if !rule_on() {
        return match value {
            None => (
                false,
                format!(
                    "LEONIDA_HALF_PAIRS unset: off (the default for now, on every card; 1 turns it on): {OFF}"
                ),
            ),
            Some(other) => (
                true,
                format!(
                    "LEONIDA_HALF_PAIRS={other}: not a setting (0: off, 1: on); off, the default for now, on every card: {OFF}"
                ),
            ),
        };
    }
    if !(nvidia && wine) {
        return summary_of(value, nvidia);
    }
    match value {
        None => (
            false,
            format!(
                "LEONIDA_HALF_PAIRS unset: off (the default under Wine or Proton, where it was not measured; 1 turns it on): {OFF}"
            ),
        ),
        Some(other) => (
            true,
            format!(
                "LEONIDA_HALF_PAIRS={other}: not a setting (0: off, 1: on); off, the default under Wine or Proton (not measured there; 1 turns it on): {OFF}"
            ),
        ),
    }
}

/// [`summary`] of the switch's value on a host that is NVIDIA's or not (not under Wine or Proton).
fn summary_of(value: Option<&str>, nvidia: bool) -> (bool, String) {
    let default = if nvidia {
        format!("on, the default on an NVIDIA card (where it was measured; 0 turns it off): {ON}")
    } else {
        format!(
            "off, the default on a card that is not NVIDIA's (not measured there; 1 turns it on): {OFF}"
        )
    };
    match value.map(str::trim) {
        None if nvidia => (
            false,
            format!(
                "LEONIDA_HALF_PAIRS unset: on (the default on an NVIDIA card, where it was measured; 0 turns it off): {ON}"
            ),
        ),
        None => (
            false,
            format!(
                "LEONIDA_HALF_PAIRS unset: off (the default on a card that is not NVIDIA's, where it was not measured; 1 turns it on): {OFF}"
            ),
        ),
        Some(on) if asked(Some(on)) == Some(Level::On) => {
            (false, format!("LEONIDA_HALF_PAIRS={on}: on: {ON}"))
        }
        Some(off) if asked(Some(off)) == Some(Level::Off) => {
            (false, format!("LEONIDA_HALF_PAIRS={off}: off: {OFF}"))
        }
        Some(other) => (
            true,
            format!("LEONIDA_HALF_PAIRS={other}: not a setting (0: off, 1: on); {default}"),
        ),
    }
}

thread_local! {
    /// The level of the translations on this thread, whatever the process's is: set by
    /// [`with_level`].
    static ON_THREAD: std::cell::Cell<Option<Level>> = const { std::cell::Cell::new(None) };
}

/// `f`, every translation on this thread in it at `level` whatever `LEONIDA_HALF_PAIRS` and
/// [`translate_with`] say (`emit::translate_unpacked`; tests, here and in other crates); the
/// thread's level as it was after, also when `f` unwinds. A kept translation's key does not take
/// the thread's level (`leonida-gpu` `shader_cache`): outside tests, only a translator whose kept
/// entries have a name of their own may use it (`translate_unpacked`,
/// `translate_quad_masked_unpacked`).
#[doc(hidden)]
pub fn with_level<T>(level: Level, f: impl FnOnce() -> T) -> T {
    crate::ir::scoped(&ON_THREAD, Some(level), f)
}

/// The level every translation of this process takes, set by [`translate_with`] (0: none).
static FORCED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// For offline translation only (tests over a book of programs): every translation of this
/// process at `level`, whatever `LEONIDA_HALF_PAIRS` says. A run never calls it: its shader cache
/// is keyed by the level the variable gives, not by this.
#[doc(hidden)]
pub fn translate_with(level: Level) {
    let forced = match level {
        Level::Off => 1,
        Level::On => 2,
    };
    FORCED.store(forced, std::sync::atomic::Ordering::Relaxed);
}

/// The level for the program being translated: the thread's ([`with_level`]), else the process's
/// ([`translate_with`], else `LEONIDA_HALF_PAIRS`).
pub(super) fn current() -> Level {
    current_of(
        ON_THREAD.get(),
        FORCED.load(std::sync::atomic::Ordering::Relaxed),
    )
}

/// [`current`] of the thread's level (`thread`) and the process's (`forced`, as [`FORCED`]
/// keeps it).
fn current_of(thread: Option<Level>, forced: u8) -> Level {
    if let Some(level) = thread {
        return level;
    }
    match forced {
        1 => Level::Off,
        2 => Level::On,
        _ => level(),
    }
}

/// A console parameter of 16-bit pairs that travels packed: one u32 element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Packed {
    /// Its first row (its stage-data entry's): the host element's row.
    pub row: u8,
    /// The console dwords it uses: the host element's columns, from column 0.
    pub dwords: u8,
    /// The console signature's elements it holds (indices), the one at dword 0 first: it names
    /// the host element.
    pub elements: Vec<usize>,
}

/// The parameters of `console` (a stage's console signature: a producer's outputs, a pixel's
/// inputs) that travel packed at `level`.
pub(super) fn packed(io: &StageIo, console: &[SigElement], level: Level) -> Vec<Packed> {
    if level == Level::Off {
        return Vec::new();
    }
    let packs: Vec<(u8, Option<u8>)> = match io {
        StageIo::Vs { .. } | StageIo::Ms(_) => super::lower::half_outputs(io, console)
            .into_iter()
            .filter(|(_, h)| h.0)
            .map(|(r, h)| (r, h.1))
            .collect(),
        StageIo::Ps { .. } => super::lower::input_packs(io, console),
        _ => return Vec::new(),
    };
    // One partner per first row, as `packed_layout` takes it.
    let mut packs = packs;
    packs.sort_unstable();
    packs.dedup_by_key(|p| p.0);
    let at = |r: u8, col: u8| {
        console
            .iter()
            .position(|e| e.row == Some(u32::from(r)) && e.col == col)
    };
    let mut out = Vec::new();
    for (a, mut of) in super::lower::packed_layout(console, &packs) {
        // Its rows: the first and the partner the metadata pairs with it.
        let b = packs.iter().find(|p| p.0 == a).and_then(|p| p.1);
        let own = |r: Option<u32>| {
            r.is_some_and(|r| r == u32::from(a) || b.is_some_and(|b| r == u32::from(b)))
        };
        of.sort_by_key(|p| p.0);
        let Some(elements) = of
            .iter()
            .map(|&(_, r, col, _)| at(r, col))
            .collect::<Option<Vec<usize>>>()
        else {
            continue;
        };
        // Whole rows of 16-bit values and nothing else: each element a 16-bit value of one of
        // its rows, and every element of those rows in it.
        let whole = !elements.is_empty()
            && elements
                .iter()
                .all(|&i| console[i].half && console[i].kind == 0 && own(console[i].row))
            && (0..console.len()).all(|i| !own(console[i].row) || elements.contains(&i));
        // Not the interpolation modes: each program's PSV0 declares its own, and D3D12 does not
        // require them to match (the pixel weighs each read as that read asks).
        if whole {
            let dwords = of
                .iter()
                .map(|&(d, _, _, cols)| d + cols.div_ceil(2))
                .max()
                .unwrap_or(0);
            out.push(Packed {
                row: a,
                dwords,
                elements,
            });
        }
    }
    out
}

/// A pixel program's 16-bit inputs that no read of its stage data reaches (`console`, its
/// console signature: rows no entry names, elements no parameter's layout places), indices. With
/// the pairs packed they are left out of its signature: the producer may pack them into an
/// element named after another, and a pixel input no producer output gives does not link.
pub(super) fn unread(io: &StageIo, console: &[SigElement]) -> Vec<usize> {
    let StageIo::Ps { inputs, .. } = io else {
        return Vec::new();
    };
    let layout = super::lower::packed_layout(console, &super::lower::input_packs(io, console));
    let at = |e: &SigElement, r: u8| e.row == Some(u32::from(r));
    let read = |e: &SigElement| {
        inputs.iter().any(|i| at(e, i.row))
            || layout
                .iter()
                .flat_map(|p| &p.1)
                .any(|&(_, r, col, _)| at(e, r) && e.col == col)
    };
    (0..console.len())
        .filter(|&i| {
            console[i].half
                && console[i].kind == 0
                && console[i].row.is_some()
                && !read(&console[i])
        })
        .collect()
}

/// The host signature of `console` with each of `packed` one u32 element (its rows' elements
/// left out) and the elements `unread` left out, and where each packed one is: by first row,
/// (element index, dwords).
pub(super) fn host_signature(
    console: &[SigElement],
    packed: &[Packed],
    unread: &[usize],
) -> (Vec<SigElement>, HashMap<u8, (usize, u8)>) {
    let gone: Vec<usize> = packed
        .iter()
        .flat_map(|p| p.elements.iter().copied())
        .chain(unread.iter().copied())
        .collect();
    let mut out: Vec<SigElement> = (0..console.len())
        .filter(|i| !gone.contains(i))
        .map(|i| console[i].clone())
        .collect();
    let mut at = HashMap::new();
    for p in packed {
        let lead = &console[p.elements[0]];
        at.insert(p.row, (out.len(), p.dwords));
        out.push(SigElement {
            name: lead.name.clone(),
            index: lead.index,
            kind: 0,
            comp: 5,
            interp: 1,
            row: Some(u32::from(p.row)),
            col: 0,
            cols: p.dwords,
            usage: 0,
            half: false,
        });
    }
    (out, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sets a test hook of this thread ([`TEST_RULE`], [`TEST_HOST`]) and puts it back when
    /// dropped, also when an assert fails.
    struct Hook<T: Copy + 'static>(&'static std::thread::LocalKey<std::cell::Cell<Option<T>>>);
    impl<T: Copy + 'static> Hook<T> {
        fn set(key: &'static std::thread::LocalKey<std::cell::Cell<Option<T>>>, value: T) -> Self {
            key.set(Some(value));
            Hook(key)
        }
    }
    impl<T: Copy + 'static> Drop for Hook<T> {
        fn drop(&mut self) {
            self.0.set(None);
        }
    }

    /// `0` is off and `1` on whatever the host's default; unset, or a value that is no setting, is
    /// that default (`default_on`).
    #[test]
    fn values_read_as_documented() {
        for default_on in [true, false] {
            assert_eq!(
                level_of(Some("0"), default_on),
                Level::Off,
                "default on {default_on}"
            );
            assert_eq!(
                level_of(Some(" 0 "), default_on),
                Level::Off,
                "default on {default_on}"
            );
            assert_eq!(
                level_of(Some("1"), default_on),
                Level::On,
                "default on {default_on}"
            );
            assert_eq!(
                level_of(Some(" 1 "), default_on),
                Level::On,
                "default on {default_on}"
            );
            let default = if default_on { Level::On } else { Level::Off };
            assert_eq!(
                level_of(None, default_on),
                default,
                "default on {default_on}"
            );
            for off in ["off", "OFF", " Off ", "false", "False", "no", "NO"] {
                assert_eq!(level_of(Some(off), default_on), Level::Off, "{off:?}");
            }
            for on in ["on", "ON", " On ", "true", "TRUE", "yes", "Yes"] {
                assert_eq!(level_of(Some(on), default_on), Level::On, "{on:?}");
            }
            for other in ["", "2", "00", "maybe", "enabled", "of"] {
                assert_eq!(
                    level_of(Some(other), default_on),
                    default,
                    "{other:?}, default on {default_on}"
                );
            }
        }
    }

    /// With the measured rule in force (the test hook, as [`NVIDIA_DEFAULT_ON`] has it):
    /// on by default on an NVIDIA host, where the gain was measured; off under Wine or Proton on
    /// any card and on every other vendor's card; `0` off and `1` on on any host; a value that is
    /// no setting takes the default, with one warning. The start line says the level and why.
    #[test]
    fn on_by_default_on_an_nvidia_host_outside_wine() {
        let _rule = Hook::set(&TEST_RULE, true);
        assert!(default_on_for(true, false), "NVIDIA");
        assert!(!default_on_for(true, true), "NVIDIA under Wine or Proton");
        assert!(!default_on_for(false, false), "another vendor");
        assert!(
            !default_on_for(false, true),
            "another vendor under Wine or Proton"
        );
        let (warn, line) = summary_of_host(None, true, false);
        assert!(
            !warn
                && line.starts_with("LEONIDA_HALF_PAIRS unset: on (the default on an NVIDIA card"),
            "{line}"
        );
        let (warn, line) = summary_of_host(Some("2"), true, false);
        assert!(warn && line.starts_with("LEONIDA_HALF_PAIRS=2: not a setting (0: off, 1: on); on, the default on an NVIDIA card"), "{line}");
        let (warn, line) = summary_of_host(None, true, true);
        assert!(
            !warn
                && line
                    .starts_with("LEONIDA_HALF_PAIRS unset: off (the default under Wine or Proton"),
            "{line}"
        );
        let (warn, line) = summary_of_host(None, false, false);
        assert!(
            !warn
                && line.starts_with(
                    "LEONIDA_HALF_PAIRS unset: off (the default on a card that is not NVIDIA's"
                ),
            "{line}"
        );
        assert!(
            summary_of_host(Some("off"), true, false)
                .1
                .starts_with("LEONIDA_HALF_PAIRS=off: off:")
        );
        assert!(
            summary_of_host(Some("Yes"), true, true)
                .1
                .starts_with("LEONIDA_HALF_PAIRS=Yes: on:")
        );
        for (nvidia, wine) in [(true, false), (true, true), (false, false), (false, true)] {
            assert!(
                summary_of_host(Some("1"), nvidia, wine)
                    .1
                    .starts_with("LEONIDA_HALF_PAIRS=1: on:")
            );
            assert!(
                summary_of_host(Some("0"), nvidia, wine)
                    .1
                    .starts_with("LEONIDA_HALF_PAIRS=0: off:")
            );
        }
        if std::env::var_os("LEONIDA_HALF_PAIRS").is_none() {
            for (host, want) in [
                ((true, false), Level::On),
                ((true, true), Level::Off),
                ((false, false), Level::Off),
            ] {
                let _host = Hook::set(&TEST_HOST, host);
                assert_eq!(
                    (level(), default_on()),
                    (want, want == Level::On),
                    "{host:?}"
                );
            }
        }
    }

    /// With the measured rule in force (the test hook): what [`set_wine`] says reaches the
    /// default, the level and the start line: on an NVIDIA card (here the test override), off
    /// under Wine or Proton and on outside. (`set_wine` sets the process's fact; the other tests
    /// take the host's facts from their own thread.) It flips the process-global Wine fact while
    /// other tests run: safe only while no shader-lib test sets the NVIDIA host globally
    /// (`set_host_nvidia`).
    #[test]
    fn what_set_wine_says_reaches_the_default() {
        if std::env::var_os("LEONIDA_HALF_PAIRS").is_some() {
            eprintln!("LEONIDA_HALF_PAIRS is set: skipped");
            return;
        }
        let _rule = Hook::set(&TEST_RULE, true);
        let _nvidia = Hook::set(&TEST_NVIDIA, true);
        let before = wine();
        set_wine(true);
        let under = (wine(), default_on(), level(), summary().1);
        set_wine(false);
        let outside = (wine(), default_on(), level(), summary().1);
        set_wine(before);
        assert!(under.0 && !under.1 && under.2 == Level::Off, "{under:?}");
        assert!(
            under
                .3
                .starts_with("LEONIDA_HALF_PAIRS unset: off (the default under Wine or Proton"),
            "{under:?}"
        );
        assert!(
            !outside.0 && outside.1 && outside.2 == Level::On,
            "{outside:?}"
        );
        assert!(
            outside
                .3
                .starts_with("LEONIDA_HALF_PAIRS unset: on (the default on an NVIDIA card"),
            "{outside:?}"
        );
    }

    /// As the default is set ([`NVIDIA_DEFAULT_ON`], no test hook): on by default on an NVIDIA card
    /// outside Wine or Proton; off under Wine or Proton, and on a card that is not NVIDIA's (AMD's,
    /// Intel's); `1` on and `0` off on every host. The start line says the level and why.
    #[test]
    fn on_by_default_on_an_nvidia_card_outside_wine_as_set() {
        for ((nvidia, wine), on, what) in [
            ((true, false), true, "NVIDIA"),
            ((true, true), false, "NVIDIA under Wine or Proton"),
            ((false, false), false, "AMD or Intel"),
            ((false, true), false, "AMD or Intel under Wine or Proton"),
        ] {
            assert_eq!(default_on_for(nvidia, wine), on, "{what}");
            let unset = if on {
                "LEONIDA_HALF_PAIRS unset: on ("
            } else {
                "LEONIDA_HALF_PAIRS unset: off ("
            };
            let (warn, line) = summary_of_host(None, nvidia, wine);
            assert!(
                !warn && line.starts_with(unset) && !line.contains("for now"),
                "{what}: {line}"
            );
            for (value, level) in [("1", Level::On), ("0", Level::Off)] {
                assert_eq!(level_of(Some(value), on), level, "{what}: {value}");
                let line = summary_of_host(Some(value), nvidia, wine).1;
                let said = if level == Level::On { "on" } else { "off" };
                assert!(
                    line.starts_with(&format!("LEONIDA_HALF_PAIRS={value}: {said}:")),
                    "{what}: {line}"
                );
            }
        }
        if std::env::var_os("LEONIDA_HALF_PAIRS").is_none() {
            for (host, want) in [
                ((true, false), Level::On),
                ((true, true), Level::Off),
                ((false, false), Level::Off),
            ] {
                let _host = Hook::set(&TEST_HOST, host);
                assert_eq!(
                    (level(), default_on()),
                    (want, want == Level::On),
                    "{host:?}"
                );
            }
        }
    }

    /// Held off (the test hook; [`NVIDIA_DEFAULT_ON`] as it was until it was put in force): the
    /// pairs are off by default on every host, NVIDIA's too, under Wine or not: unset (or a value
    /// that is no setting) is off, `1` on, `0` off, and the start line says so.
    #[test]
    fn held_off_it_is_off_by_default_on_every_host() {
        let _rule = Hook::set(&TEST_RULE, false);
        for (nvidia, wine) in [(true, false), (true, true), (false, false), (false, true)] {
            assert!(!default_on_for(nvidia, wine), "{:?}", (nvidia, wine));
            let (warn, line) = summary_of_host(None, nvidia, wine);
            assert!(!warn && line.starts_with("LEONIDA_HALF_PAIRS unset: off (the default for now, on every card; 1 turns it on)"), "{line}");
            let (warn, line) = summary_of_host(Some("2"), nvidia, wine);
            assert!(
                warn && line.starts_with(
                    "LEONIDA_HALF_PAIRS=2: not a setting (0: off, 1: on); off, the default for now"
                ),
                "{line}"
            );
            assert!(
                summary_of_host(Some("1"), nvidia, wine)
                    .1
                    .starts_with("LEONIDA_HALF_PAIRS=1: on:")
            );
            assert!(
                summary_of_host(Some("0"), nvidia, wine)
                    .1
                    .starts_with("LEONIDA_HALF_PAIRS=0: off:")
            );
        }
        if std::env::var_os("LEONIDA_HALF_PAIRS").is_none() {
            for host in [(true, false), (false, false), (true, true)] {
                let _host = Hook::set(&TEST_HOST, host);
                assert_eq!((level(), default_on()), (Level::Off, false), "{host:?}");
            }
        }
    }

    /// With the measured default in force: the start line says the level and why: unset (the
    /// default, by the card's vendor), asked (`0`, `1`), or a value that is no setting, named in a
    /// warning with the default it takes.
    #[test]
    fn the_start_line_says_the_level_and_why() {
        let (warn, line) = summary_of(None, true);
        assert!(
            !warn
                && line.starts_with("LEONIDA_HALF_PAIRS unset: on (the default on an NVIDIA card"),
            "{line}"
        );
        assert!(
            line.contains("0 turns it off") && line.contains("travel packed"),
            "{line}"
        );
        let (warn, line) = summary_of(None, false);
        assert!(
            !warn
                && line.starts_with(
                    "LEONIDA_HALF_PAIRS unset: off (the default on a card that is not NVIDIA's"
                ),
            "{line}"
        );
        assert!(
            line.contains("1 turns it on") && line.contains("a 32-bit component of its own"),
            "{line}"
        );
        for nvidia in [true, false] {
            let (warn, line) = summary_of(Some("1"), nvidia);
            assert!(
                !warn
                    && line.starts_with("LEONIDA_HALF_PAIRS=1: on:")
                    && line.contains("travel packed"),
                "{line}"
            );
            for off in ["0", " 0 "] {
                let (warn, line) = summary_of(Some(off), nvidia);
                assert!(
                    !warn && line.starts_with("LEONIDA_HALF_PAIRS=0: off:"),
                    "{off:?}: {line}"
                );
            }
            let default = if nvidia {
                "on, the default on an NVIDIA card"
            } else {
                "off, the default on a card that is not NVIDIA's"
            };
            for (word, level) in [
                ("off", "off"),
                ("False", "off"),
                ("no", "off"),
                ("ON", "on"),
                ("true", "on"),
                ("Yes", "on"),
            ] {
                let (warn, line) = summary_of(Some(word), nvidia);
                assert!(
                    !warn && line.starts_with(&format!("LEONIDA_HALF_PAIRS={word}: {level}:")),
                    "{word:?}: {line}"
                );
            }
            for other in ["2", "maybe", ""] {
                let (warn, line) = summary_of(Some(other), nvidia);
                assert!(warn, "{other:?}: {line}");
                assert!(
                    line.starts_with(&format!(
                        "LEONIDA_HALF_PAIRS={other}: not a setting (0: off, 1: on); {default}"
                    )),
                    "{line}"
                );
            }
        }
    }

    /// With the measured default in force: the start line under Wine or Proton on an NVIDIA
    /// card says off by default, and why.
    #[test]
    fn the_start_line_says_why_under_wine() {
        let _rule = Hook::set(&TEST_RULE, true);
        let (warn, line) = summary_of_host(None, true, true);
        assert!(
            !warn
                && line
                    .starts_with("LEONIDA_HALF_PAIRS unset: off (the default under Wine or Proton"),
            "{line}"
        );
        assert!(line.contains("1 turns it on"), "{line}");
        let (warn, line) = summary_of_host(Some("2"), true, true);
        assert!(
            warn && line.contains("off, the default under Wine or Proton"),
            "{line}"
        );
        assert_eq!(
            summary_of_host(Some("1"), true, true),
            summary_of(Some("1"), true)
        );
        assert_eq!(summary_of_host(None, true, false), summary_of(None, true));
        assert_eq!(summary_of_host(None, false, true), summary_of(None, false));
    }

    /// With the measured default in force: [`level`] and [`summary`] take the host's facts as
    /// they are when asked, not as they were at their first call (the host is made, and says its
    /// vendor, before the first translation; a tool that translates without a host keeps the
    /// facts' defaults). Only where the process does not set `LEONIDA_HALF_PAIRS`.
    #[test]
    fn the_default_follows_the_host_when_asked() {
        if std::env::var_os("LEONIDA_HALF_PAIRS").is_some() {
            eprintln!("LEONIDA_HALF_PAIRS is set: skipped");
            return;
        }
        let _rule = Hook::set(&TEST_RULE, true);
        for (host, want) in [
            ((false, false), Level::Off),
            ((true, false), Level::On),
            ((true, true), Level::Off),
            ((true, false), Level::On),
        ] {
            let _host = Hook::set(&TEST_HOST, host);
            assert_eq!(level(), want, "{host:?}");
            assert_eq!(default_on(), want == Level::On, "{host:?}");
            let line = summary().1;
            assert!(
                line.contains(if want == Level::On {
                    "unset: on"
                } else {
                    "unset: off"
                }),
                "{host:?}: {line}"
            );
        }
    }

    /// The thread's level ([`with_level`]) comes before the process's ([`translate_with`]), which
    /// comes before the switch's ([`level`]). (On the parts, not the process's own setting, which
    /// would reach the translations of the tests running beside this one.)
    #[test]
    fn the_thread_level_comes_before_the_process_level() {
        assert_eq!(current_of(Some(Level::On), 1), Level::On);
        assert_eq!(current_of(Some(Level::Off), 2), Level::Off);
        assert_eq!(current_of(None, 1), Level::Off);
        assert_eq!(current_of(None, 2), Level::On);
        assert_eq!(current_of(None, 0), level());
    }

    /// A translation that panics under [`with_level`] (a caller that catches it goes on with the
    /// next program on the thread) leaves the thread's level as it was.
    #[test]
    fn the_thread_level_is_back_after_a_panic() {
        let _ =
            std::panic::catch_unwind(|| with_level(Level::Off, || panic!("a translation panics")));
        assert_eq!(ON_THREAD.get(), None);
        with_level(Level::On, || {
            let _ = std::panic::catch_unwind(|| {
                with_level(Level::Off, || panic!("a translation panics"))
            });
            assert_eq!(ON_THREAD.get(), Some(Level::On));
        });
    }

    /// Which stages of a pipeline run their program's translation with the pairs unpacked, for each
    /// kind of primitive and each (first stage packs, first stage replaced, pixel program: none,
    /// translated or replaced): beside a first stage that is a replacement (its code declares them
    /// unpacked), the pixel where it is translated, whatever the primitive and whether the first
    /// stage's translation packs; none where the first stage packs nothing; the first stage where
    /// the pixel program is a replacement, whatever the primitive; both where the pixel is
    /// translated and the pipeline draws the console's rectangle lists (a geometry stage makes the
    /// fourth corner from three vertices' outputs: a packed dword copied from the first vertex is
    /// not continued as two 16-bit values), lines (the third barycentric is 0 and
    /// `attributeAtVertex(2)` is not defined) or points (vertices 1 and 2 are not defined); none
    /// for triangles with a translated pixel, and none for a pipeline without a pixel program
    /// (nothing reads the pairs).
    #[test]
    fn stages_run_unpacked_where_packed_pairs_would_not_hold() {
        use Primitive::*;
        for primitive in [Triangles, Rectangles, Lines, Points] {
            // Both stages unpacked beside a translated pixel: all but triangles.
            let both = primitive != Triangles;
            // (first packs, first replaced, pixel: Some(replaced)) -> (first, pixel)
            let cases = [
                ((true, false, Some(false)), (both, both)),
                ((true, false, Some(true)), (true, false)),
                ((true, false, None), (false, false)),
                ((false, false, Some(false)), (false, false)),
                ((false, false, Some(true)), (false, false)),
                ((false, false, None), (false, false)),
                ((true, true, Some(false)), (false, true)),
                ((true, true, Some(true)), (false, false)),
                ((true, true, None), (false, false)),
                ((false, true, Some(false)), (false, true)),
                ((false, true, Some(true)), (false, false)),
                ((false, true, None), (false, false)),
            ];
            for ((packs, replaced, pixel), want) in cases {
                assert_eq!(
                    unpacked_stages(packs, replaced, pixel, primitive),
                    want,
                    "{:?}",
                    (packs, replaced, pixel, primitive)
                );
            }
        }
    }
}
