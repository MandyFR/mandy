//! `LEONIDA_POINT_ROUNDING`: every point sample through an immediate sampler that rounds.
//!
//! A console sampler whose truncation bit is clear (`SQ_IMG_SAMP` word 0, bit 27) takes a point
//! sample at the texel its scaled coordinate rounds to on a grid of 1/256 texel (read back on PC
//! RDNA2; the console's own grid is not measured), where D3D12 hosts truncate: a coordinate a
//! hair below a texel edge reads the texel before it there. `lower` moves the spatial coordinates
//! of such a sample up by 1/512 of a texel of the level it reads (`lower::point_rounds` tells the
//! sampler, `Lower::image` moves them). The programs of `by_hash::ROUNDED_POINT_SAMPLES` have it
//! for their `image_sample_l`/`_lz` always; with the switch on (`1`, `on`; off by default) every
//! point sample (`image_sample*` but gathers, cubes and unnormalized coordinates) of every program
//! has it, where the sampler is an immediate one: a sampler of the heap is not known when the
//! program is translated.
//!
//! The switch is not among the translator's switches (`crate::SWITCHES`): only the cache keys of
//! the programs it changes take it ([`keyed`]), so turning it on translates those again and no
//! other.

use crate::dxbc::Container;
use crate::gfx10::Fields;
use crate::native::NativeProgram;
use crate::resource::{self, Role, Source};
use std::collections::HashMap;
use std::sync::Mutex;

/// The variable.
pub const VARIABLE: &str = "LEONIDA_POINT_ROUNDING";

#[cfg(test)]
thread_local! {
    /// For tests on this thread: [`on`] as if the variable said so.
    pub(super) static TEST_ON: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the variable's value `v` turns the switch on: `1` or `on` (any case).
fn switch_on(v: Option<&str>) -> bool {
    v.is_some_and(|v| {
        let v = v.trim();
        v == "1" || v.eq_ignore_ascii_case("on")
    })
}

/// Whether the switch is on for this run.
pub fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST_ON.get() {
        return on;
    }
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| switch_on(std::env::var(VARIABLE).ok().as_deref()))
}

/// Whether a sample instruction named `name` is one the switch moves when its sampler rounds:
/// the samples `Lower::image` takes, but the gathers and `image_get_lod`.
pub(super) fn moved_sample(name: &str) -> bool {
    matches!(
        name,
        "image_sample"
            | "image_sample_o"
            | "image_sample_cl"
            | "image_sample_lz"
            | "image_sample_l"
            | "image_sample_lz_o"
            | "image_sample_b"
            | "image_sample_b_cl"
            | "image_sample_c_lz"
            | "image_sample_d"
            | "image_sample_d_cl"
            | "image_sample_c"
            | "image_sample_c_cl"
    )
}

/// The point samples of `p` the switch moves: the [`moved_sample`]s with normalized
/// coordinates, not of a cube, whose sampler is an immediate one that rounds
/// (`lower::point_rounds`). By the descriptors `res` traced.
fn moved_in(p: &crate::ir::Program, res: &resource::Resources) -> usize {
    moved_names(p, res).len()
}

/// The instruction names of [`moved_in`]'s samples, one per sample.
fn moved_names<'a>(p: &'a crate::ir::Program, res: &resource::Resources) -> Vec<&'a str> {
    let samplers: HashMap<resource::Site, &Source> = res
        .descriptors
        .iter()
        .filter(|d| d.role == Role::Sampler)
        .map(|d| (d.site, &d.source))
        .collect();
    let mut n = Vec::new();
    for (b, block) in p.blocks.iter().enumerate() {
        for (i, inst) in block.insts.iter().enumerate() {
            let Fields::Image { dim, unorm, .. } = &inst.fields else {
                continue;
            };
            if *unorm || *dim == 3 || !moved_sample(inst.name()) {
                continue;
            }
            if let Some(Source::Constant(w)) = samplers.get(&(b, i))
                && let [w0, _, w2, ..] = w[..]
                && super::lower::point_rounds(w0, w2)
            {
                n.push(inst.name());
            }
        }
    }
    n
}

/// [`moved_in`] of `native` as the translation builds it; `None` where it does not build or its
/// descriptors are not traced (the translation fails there too).
pub(crate) fn moved_by(native: &NativeProgram) -> Option<usize> {
    let p = crate::spill::build(native).ok()?;
    let st = crate::structure::structure(&p);
    let res = resource::track(&p, &native.layout, native.stage, st.as_ref().ok()).ok()?;
    Some(moved_in(&p, &res))
}

/// The point samples the switch moves in each program met so far, by hash (`by_hash::hash`):
/// counted once per program.
static MET: Mutex<Option<HashMap<u64, usize>>> = Mutex::new(None);

/// The point samples the switch moves in the program of hash `h` in `c` ([`moved_by`]), counted
/// once per program; 0 with the switch off.
pub(super) fn moved_of(c: &Container, h: u64, program: Option<&NativeProgram>) -> usize {
    if !on() {
        return 0;
    }
    let known = MET.lock().ok().and_then(|m| m.as_ref().and_then(|m| m.get(&h).copied()));
    if let Some(n) = known {
        return n;
    }
    let n = match program {
        Some(p) => moved_by(p),
        None => super::translated_program(c).ok().as_ref().and_then(moved_by),
    }
    .unwrap_or(0);
    if let Ok(mut met) = MET.lock() {
        met.get_or_insert_with(HashMap::new).insert(h, n);
    }
    n
}

/// The programs met so far whose point samples the switch moves, and those samples: for the
/// log's summary line.
pub fn totals() -> (usize, usize) {
    MET.lock()
        .ok()
        .and_then(|m| {
            m.as_ref()
                .map(|m| m.values().filter(|&&n| n > 0).fold((0, 0), |(p, s), &n| (p + 1, s + n)))
        })
        .unwrap_or((0, 0))
}

/// The cache's rules digest `rules` of a program whose point samples the switch moves `moved` of
/// ([`moved_of`]): another one only where it moves some, so that every other key stays as it was.
pub(super) fn keyed(rules: [u8; 32], moved: usize) -> [u8; 32] {
    if moved == 0 {
        return rules;
    }
    let mut h = blake3::Hasher::new();
    h.update(&rules);
    h.update(VARIABLE.as_bytes());
    h.update(b"=1");
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_and_on_turn_it_on() {
        for v in ["1", "on", "ON", " 1 "] {
            assert!(switch_on(Some(v)), "{v}");
        }
        for v in [None, Some(""), Some("0"), Some("off"), Some("2"), Some("yes")] {
            assert!(!switch_on(v), "{v:?}");
        }
    }

    #[test]
    fn a_key_changes_only_where_samples_are_moved() {
        let rules = [7; 32];
        assert_eq!(keyed(rules, 0), rules);
        assert_ne!(keyed(rules, 1), rules);
        // (the number moved is not in the key: one translation per program and setting)
        assert_eq!(keyed(rules, 1), keyed(rules, 9));
        assert_ne!(keyed(super::super::by_hash::NO_RULES, 1), super::super::by_hash::NO_RULES);
    }

    /// The count over a folder of carved containers (`*.dxbc`, the work folder's
    /// `shaders/dxbc`), named by `LEONIDA_POINT_ROUND_CORPUS`: the programs with point samples
    /// the switch moves, those samples, and the programs that do not build or trace. Reads the
    /// user's own files; nothing of them is kept.
    #[test]
    #[ignore = "reads a work folder"]
    fn corpus_count() {
        let Ok(dir) = std::env::var("LEONIDA_POINT_ROUND_CORPUS") else {
            return;
        };
        let (mut files, mut programs, mut samples, mut failed) = (0, 0, 0, 0);
        let mut by_name: std::collections::BTreeMap<String, usize> = Default::default();
        for entry in std::fs::read_dir(dir).expect("corpus folder").flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "dxbc") {
                continue;
            }
            files += 1;
            let bytes = std::fs::read(&path).expect("container");
            let Ok(c) = Container::parse(&bytes) else {
                failed += 1;
                continue;
            };
            let Some(native) = super::super::translated_program(&c).ok() else {
                failed += 1;
                continue;
            };
            let Ok(p) = crate::spill::build(&native) else {
                failed += 1;
                continue;
            };
            let st = crate::structure::structure(&p);
            let Ok(res) = resource::track(&p, &native.layout, native.stage, st.as_ref().ok()) else {
                failed += 1;
                continue;
            };
            let names = moved_names(&p, &res);
            if !names.is_empty() {
                programs += 1;
                samples += names.len();
                for name in names {
                    *by_name.entry(name.to_string()).or_default() += 1;
                }
            }
        }
        println!("files {files}, programs moved {programs}, samples moved {samples}, not built/traced {failed}");
        println!("by instruction: {by_name:?}");
    }

    #[test]
    fn gathers_and_lod_queries_are_not_moved() {
        for name in ["image_sample", "image_sample_lz", "image_sample_c_lz", "image_sample_d_cl"] {
            assert!(moved_sample(name), "{name}");
        }
        for name in ["image_gather4", "image_gather4_lz", "image_get_lod", "image_load", "image_sample_c_lz_o"] {
            assert!(!moved_sample(name), "{name}");
        }
    }
}
