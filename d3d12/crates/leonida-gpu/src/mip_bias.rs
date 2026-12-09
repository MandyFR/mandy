//! `LEONIDA_MIP_BIAS`: a texture LOD bias added to the samplers the title makes (`CreateSamplerX`, the console samplers
//! of [`crate::sampler::console`]), off by default. Unset, empty or `0`: the title's own bias, the descriptor untouched.
//!
//! Ported from the Darner fork (tyr0nsur/Darner, GPL-3.0-or-later as this tree, commit `1b45773`, its `mip_bias.rs`),
//! fitted to this tree's DLSS (`crate::dlss`, which hands over the render and output widths of its last upscale) and
//! with the on switch `1` this tree's other switches have.
//!
//! - `1` or `auto`: NVIDIA's advice for DLSS (Programming Guide 3.5, `DlssMipLevelBias = NativeBias +
//!   log2(render width / display width) - 1.0`): the title's bias plus `log2(ratio) - 1`, only with DLSS
//!   (else nothing). At 720 lines to 1080, 1440, 2160: -1.585, -2.0, -2.585.
//! - `auto-soft`: `log2(ratio)` only (the guide's bound when `auto` flickers): -0.585, -1.0, -1.585.
//! - any other number (`-1.5`, `0.5`): that offset, with or without DLSS.
//!
//! The offset is added to the title's own bias and the sum clamped to the D3D12 range. Kept as the title made them:
//! comparison samplers, minimum and maximum reduction samplers, samplers whose LOD range is flat (no mip filter, or
//! `min_lod >= max_lod`) and point samplers (point minification and magnification, not anisotropic).
//!
//! The ratio: that of the last DLSS upscale once there was one ("measured"); before it, the one the settings ask for
//! ("expected from settings", [`expected_ratio`]) when they select DLSS, as Darner does from its Streamline plan's
//! asked mode (tyr0nsur/Darner `75441c1`, `streamline::render_ratio`). The title makes its samplers at load, before the
//! first upscale, and a sampler's descriptor is written once: without the expected ratio they all kept the title's
//! bias. The expected ratio follows the upscaler settings as leonida-loader's `hooks.rs` and `series_s_output.rs`
//! decide them (see [`expected_ratio`]); if DLSS does not start, nothing more is biased by the ratio.
//!
//! Descriptors are not rewritten: a sampler made at another ratio (the expected one when the measured one differs,
//! or before dynamic resolution moved) keeps its bias until the title makes it again; one INFO line says so when the
//! first measured ratio is not the expected one. Static samplers of root signatures are not touched. One INFO line
//! says the mode and the ratio's source; once, after 30 s (looked at when a sampler is made or DLSS upscales) or 256
//! samplers, a second gives the histogram of the title's own biases, how many were changed or kept, and why, and by
//! which ratio's source.
//!
//! Not played: nothing here says what it does to the picture (see `docs/findings.md`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

/// Samplers seen after which the summary is logged (or [`SUMMARY_AFTER`]).
const SUMMARY_SAMPLERS: u64 = 256;
const SUMMARY_AFTER: Duration = Duration::from_secs(30);
/// The most an offset can be (the D3D12 range's size).
const MAX_OFFSET: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Off,
    Auto,
    AutoSoft,
    Offset(f32),
}

/// The mode a value names; anything unreadable is off.
fn parse(value: &str) -> Mode {
    let value = value.trim();
    if value == "1" || value.eq_ignore_ascii_case("auto") {
        return Mode::Auto;
    }
    if value.eq_ignore_ascii_case("auto-soft") {
        return Mode::AutoSoft;
    }
    match value.parse::<f32>() {
        Ok(v) if v.is_finite() && v != 0.0 => Mode::Offset(v.clamp(-MAX_OFFSET, MAX_OFFSET)),
        _ => Mode::Off,
    }
}

/// The mode now: the switch as it was at the start; in the diagnostics build, one named in `LEONIDA_AB` follows the
/// phase (on: the switch's own mode, `auto` where it is off).
fn mode() -> Mode {
    static ASKED: OnceLock<Mode> = OnceLock::new();
    let asked =
        *ASKED.get_or_init(|| std::env::var("LEONIDA_MIP_BIAS").map_or(Mode::Off, |v| parse(&v)));
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("LEONIDA_MIP_BIAS") {
        return match (on, asked) {
            (false, _) => Mode::Off,
            (true, Mode::Off) => Mode::Auto,
            (true, asked) => asked,
        };
    }
    asked
}

/// The render width over the output width of the last DLSS upscale, as bits (0: none yet).
static RENDER_RATIO: AtomicU32 = AtomicU32::new(0);

/// DLSS did not start, or stopped for good (`crate::dlss`): no ratio from then on.
static NO_DLSS: AtomicBool = AtomicBool::new(false);

/// A DLSS upscale was recorded from a render `render` pixels wide to an output `output` wide (`crate::dlss`).
#[cfg_attr(not(feature = "dlss"), allow(dead_code))]
pub(crate) fn note_upscale(render: u32, output: u32) {
    if render == 0 || output == 0 {
        return;
    }
    let ratio = render as f32 / output as f32;
    let before = RENDER_RATIO.swap(ratio.to_bits(), Relaxed);
    let mode = mode();
    if mode == Mode::Off {
        return;
    }
    if before == 0 {
        let expected = expected();
        tracing::info!(
            "LEONIDA_MIP_BIAS: first DLSS upscale, render/display {ratio:.3} measured (expected from settings {}); \
             samplers made from now are biased by it{}",
            expected.map_or("none".to_string(), |e| format!("{e:.3}")),
            match expected {
                Some(e) if (e - ratio).abs() > 0.01 => format!(
                    "; those made before keep the expected one's offset {:+.3} (measured {:+.3})",
                    offset(mode, Some(e)),
                    offset(mode, Some(ratio))
                ),
                _ => String::new(),
            }
        );
    }
    // The summary is due after 30 s even when no more samplers are made (the title makes its ~43 at load); one
    // atomic load a frame once it is logged.
    static SUMMARISED: AtomicBool = AtomicBool::new(false);
    if !SUMMARISED.load(Relaxed) {
        let mut stats = stats().lock().unwrap_or_else(|e| e.into_inner());
        summarise_if_due(&mut stats);
        if stats.summarised {
            SUMMARISED.store(true, Relaxed);
        }
    }
}

/// DLSS did not start or stopped for good (`crate::dlss`): no offset by the ratio from then on.
#[cfg_attr(not(feature = "dlss"), allow(dead_code))]
pub(crate) fn note_no_dlss() {
    if !NO_DLSS.swap(true, Relaxed) && mode() != Mode::Off {
        tracing::info!("LEONIDA_MIP_BIAS: DLSS is not available; samplers made from now get no offset by the ratio");
    }
}

/// Where a ratio comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// From the settings, before the first DLSS upscale ([`expected_ratio`]).
    Expected,
    /// That of the last DLSS upscale.
    Measured,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Expected => "expected from settings",
            Source::Measured => "measured",
        }
    }
}

/// The settings DLSS's ratio is expected from, as the environment holds them (`None`: unset).
#[derive(Default, Clone, Copy)]
struct Settings<'a> {
    /// A build with the `dlss` feature.
    dlss_build: bool,
    /// The Series S profile (`crate::console`).
    series_s: bool,
    /// The upscaler asked for.
    upscale: Option<&'a str>,
    /// The title's own upscaler asked for.
    own_upscaler: Option<&'a str>,
    /// The loader's FidelityFX upscaler asked for (Series X).
    fsr_upscaler: Option<&'a str>,
    /// The render scale asked for.
    render_scale: Option<&'a str>,
    /// The larger Series S output asked for (the older switch).
    series_s_output: Option<&'a str>,
    /// The output size asked for (`LEONIDA_RESOLUTION`, `WxH`), which wins over the older switch.
    resolution: Option<&'a str>,
}

/// The scales leonida-loader can pin the title's FidelityFX upscaler to (`hooks.rs`' `FSR_SCALES`); another render
/// scale leaves FidelityFX its own.
const FSR_SCALES: [f32; 8] = [0.5, 0.4, 1.0 / 3.0, 0.75, 2.0 / 3.0, 1.0, 0.6, 0.58];
/// DLSS's scene scales for a larger Series S output, largest first (leonida-loader's `series_s_output::DLSS_SCALES`),
/// and the largest scene the Series S title has room for (`MOST_SCENE`).
const SERIES_S_SCALES: [f32; 4] = [2.0 / 3.0, 0.6, 0.5, 1.0 / 3.0];
const MOST_SCENE: (u32, u32) = (1280, 720);

/// The render width over the display width DLSS will upscale by, from the settings alone; `None` when they do not
/// select DLSS. They do with the upscaler set to DLSS in a build with DLSS, the title upscaling through FidelityFX
/// (Series S, or Series X with the loader's FidelityFX upscaler) and not with its own upscaler. The scale: the larger
/// Series S output's scene scale, else the render scale asked for when FidelityFX can be pinned to it, else the
/// title's own (Series S 2/3, Series X 1). Mirrors the loader's decisions (`run.rs`' `take`, `hooks.rs`' levers,
/// `series_s_output::plan`); the title's dynamic resolution, if any, is not foreseen.
fn expected_ratio(s: &Settings<'_>) -> Option<f32> {
    if !s.dlss_build || s.upscale != Some("dlss") {
        return None;
    }
    // The title's own upscaler: DLSS never sees an upscale.
    if s.own_upscaler.is_some_and(|v| v != "0") {
        return None;
    }
    // Series X upscales through FidelityFX, which DLSS takes over, only when the loader makes it.
    if !s.series_s && s.fsr_upscaler != Some("1") {
        return None;
    }
    let asked = s
        .render_scale
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .and_then(|t| t.parse::<f32>().ok())
        .filter(|v| (0.2..=1.0).contains(v));
    if s.series_s {
        // leonida-loader's `resolution::plan`: a size above Series S' 1080 lines pins the scene with DLSS.
        let asked_size = s.resolution.map(str::trim).filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("native"));
        let output = match asked_size {
            Some(text) => text
                .split_once(['x', 'X'])
                .and_then(|(w, h)| Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?))),
            None => match s.series_s_output.map(str::trim) {
                Some("1440") => Some((2560u32, 1440u32)),
                Some("2160") => Some((3840, 2160)),
                _ => None,
            },
        }
        .filter(|&(_, h)| h > 1080);
        if let Some(output) = output {
            let fits = |scale: f32| {
                let at = |v: u32| (v as f32 * scale).round() as u32;
                at(output.0) <= MOST_SCENE.0 && at(output.1) <= MOST_SCENE.1
            };
            let asked = asked
                .and_then(|a| SERIES_S_SCALES.into_iter().find(|s| (s - a).abs() < 1e-3))
                .filter(|&s| fits(s));
            return Some(asked.or_else(|| SERIES_S_SCALES.into_iter().find(|&s| fits(s))).unwrap_or(1.0 / 3.0));
        }
    }
    if let Some(scale) = asked.and_then(|a| FSR_SCALES.into_iter().find(|s| (s - a).abs() < 1e-3)) {
        return Some(scale);
    }
    // FidelityFX's own scale (`hooks.rs`' `FSR_SCALE_S` and `FSR_SCALE_OTHER`).
    Some(if s.series_s { 2.0 / 3.0 } else { 1.0 })
}

/// [`expected_ratio`] of this process's settings, read once (after the console is set: at the first sampler).
fn expected() -> Option<f32> {
    static EXPECTED: OnceLock<Option<f32>> = OnceLock::new();
    *EXPECTED.get_or_init(|| {
        let var = |name: &str| std::env::var(name).ok();
        // Unset or `auto`: the size leonida.exe found for the screen (`LEONIDA_RESOLUTION_AUTO`, leonida-loader's
        // `resolution::for_screen`), unless the older Series S switch asks for one.
        let resolution = var("LEONIDA_RESOLUTION")
            .filter(|v| !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("auto"))
            .or_else(|| var("LEONIDA_SERIES_S_OUTPUT").filter(|v| !v.trim().is_empty()).map_or_else(|| var("LEONIDA_RESOLUTION_AUTO"), |_| None));
        let (upscale, own, fsr, scale, output) = (
            var("LEONIDA_UPSCALE"),
            var("LEONIDA_OWN_UPSCALER"),
            var("LEONIDA_FSR_UPSCALER"),
            var("LEONIDA_RENDER_SCALE"),
            var("LEONIDA_SERIES_S_OUTPUT"),
        );
        expected_ratio(&Settings {
            dlss_build: cfg!(feature = "dlss"),
            series_s: crate::console::current() == crate::console::Console::SeriesS,
            upscale: upscale.as_deref(),
            own_upscaler: own.as_deref(),
            fsr_upscaler: fsr.as_deref(),
            render_scale: scale.as_deref(),
            series_s_output: output.as_deref(),
            resolution: resolution.as_deref(),
        })
    })
}

/// The ratio to use: none once DLSS is known to be unavailable, else the measured one, else the expected one.
fn pick_ratio(measured: Option<f32>, no_dlss: bool, expected: Option<f32>) -> Option<(f32, Source)> {
    if no_dlss {
        return None;
    }
    measured
        .map(|r| (r, Source::Measured))
        .or_else(|| expected.map(|r| (r, Source::Expected)))
}

/// The scene's width over the display's DLSS upscales by, and where that came from; `None` without DLSS.
fn render_ratio() -> Option<(f32, Source)> {
    let measured = f32::from_bits(RENDER_RATIO.load(Relaxed));
    pick_ratio((measured > 0.0).then_some(measured), NO_DLSS.load(Relaxed), expected())
}

fn describe(mode: Mode) -> String {
    match mode {
        Mode::Off => "off, the title's own bias".into(),
        Mode::Auto => "auto, log2(render/display) - 1 with DLSS (expected from settings until the first upscale), else 0".into(),
        Mode::AutoSoft => "auto-soft, log2(render/display) with DLSS (expected from settings until the first upscale), else 0".into(),
        Mode::Offset(v) => format!("offset {v:+.3}"),
    }
}

/// The offset to add for `mode`, given the scene's width over the display's (`None`: no DLSS upscale yet). Always
/// finite.
fn offset(mode: Mode, ratio: Option<f32>) -> f32 {
    let log = |ratio: Option<f32>| ratio.filter(|r| r.is_finite() && *r > 0.0).map(f32::log2);
    let v = match mode {
        Mode::Off => 0.0,
        Mode::Auto => log(ratio).map_or(0.0, |l| l - 1.0),
        Mode::AutoSoft => log(ratio).unwrap_or(0.0),
        Mode::Offset(v) => v,
    };
    if v.is_finite() {
        v.clamp(-MAX_OFFSET, MAX_OFFSET)
    } else {
        0.0
    }
}

/// What became of one sampler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Changed,
    /// The offset was 0 or the sum clamped back to the same bias.
    Same,
    Comparison,
    Reduction,
    FlatLod,
    Point,
}

/// `desc` with `offset` added to its bias, or as it was when it is one of the kinds kept.
fn apply(mut desc: D3D12_SAMPLER_DESC, offset: f32) -> (D3D12_SAMPLER_DESC, Verdict) {
    let filter = desc.Filter.0;
    let reduction = (filter >> 7) & 3;
    let verdict = if reduction == 1 || desc.ComparisonFunc != D3D12_COMPARISON_FUNC_NEVER {
        Verdict::Comparison
    } else if reduction != 0 {
        Verdict::Reduction
    } else if desc.MinLOD >= desc.MaxLOD {
        Verdict::FlatLod
    } else if filter & 0x40 == 0 && filter & 0x14 == 0 {
        // Neither minification nor magnification is linear, and it is not anisotropic.
        Verdict::Point
    } else {
        let bias = if desc.MipLODBias.is_nan() {
            0.0
        } else {
            desc.MipLODBias
        };
        let new = (bias + offset).clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX);
        if new == desc.MipLODBias {
            Verdict::Same
        } else {
            desc.MipLODBias = new;
            Verdict::Changed
        }
    };
    (desc, verdict)
}

/// Bucket edges of the title's own biases (upper bounds, the last open).
const EDGES: [f32; 6] = [-1.0, -0.5, -0.01, 0.01, 0.5, 1.0];
const LABELS: [&str; 7] = ["<-1", "-1..-0.5", "-0.5..0", "0", "0..0.5", "0.5..1", ">1"];

#[derive(Default)]
struct Stats {
    first: Option<Instant>,
    announced: bool,
    summarised: bool,
    total: u64,
    buckets: [u64; 7],
    changed: u64,
    same: u64,
    kept: [u64; 4],
    /// Samplers made with no ratio, the expected one, the measured one.
    sources: [u64; 3],
}

impl Stats {
    fn add(&mut self, own: f32, verdict: Verdict, source: Option<Source>) {
        self.total += 1;
        self.sources[match source {
            None => 0,
            Some(Source::Expected) => 1,
            Some(Source::Measured) => 2,
        }] += 1;
        let own = if own.is_nan() { 0.0 } else { own };
        self.buckets[EDGES.iter().position(|&e| own < e).unwrap_or(EDGES.len())] += 1;
        match verdict {
            Verdict::Changed => self.changed += 1,
            Verdict::Same => self.same += 1,
            Verdict::Comparison => self.kept[0] += 1,
            Verdict::Reduction => self.kept[1] += 1,
            Verdict::FlatLod => self.kept[2] += 1,
            Verdict::Point => self.kept[3] += 1,
        }
    }

    fn summary(&self) -> String {
        let hist = LABELS
            .iter()
            .zip(self.buckets)
            .map(|(l, n)| format!("{l}: {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "LEONIDA_MIP_BIAS: {} samplers; the title's own biases {hist}; changed {}, unchanged by the sum {}, kept: comparison {}, min/max {}, flat LOD range {}, point {}; render/display ratio: expected from settings {}, measured {}, none {}",
            self.total,
            self.changed,
            self.same,
            self.kept[0],
            self.kept[1],
            self.kept[2],
            self.kept[3],
            self.sources[1],
            self.sources[2],
            self.sources[0]
        )
    }
}

fn stats() -> &'static Mutex<Stats> {
    static STATS: OnceLock<Mutex<Stats>> = OnceLock::new();
    STATS.get_or_init(Mutex::default)
}

/// The sampler the title made, with the switch's offset on its bias. Off (the default): `desc` as it came, at the
/// cost of one `OnceLock` read.
pub(crate) fn adjust(desc: D3D12_SAMPLER_DESC) -> D3D12_SAMPLER_DESC {
    let mode = mode();
    if mode == Mode::Off {
        return desc;
    }
    adjust_with(mode, render_ratio(), desc, stats())
}

/// [`adjust`] for a mode that is on, with its ratio and its statistics. Once the summary is logged nothing more is
/// counted (the 30 s are looked at when a sampler is made, not by a timer).
fn adjust_with(
    mode: Mode,
    ratio: Option<(f32, Source)>,
    desc: D3D12_SAMPLER_DESC,
    stats: &Mutex<Stats>,
) -> D3D12_SAMPLER_DESC {
    let (value, source) = (ratio.map(|r| r.0), ratio.map(|r| r.1));
    let (out, verdict) = apply(desc, offset(mode, value));
    let mut stats = stats.lock().unwrap_or_else(|e| e.into_inner());
    if stats.summarised {
        return out;
    }
    let first = *stats.first.get_or_insert_with(Instant::now);
    if !stats.announced {
        stats.announced = true;
        tracing::info!(
            "LEONIDA_MIP_BIAS: {}; offset now {:+.3} (render/display {})",
            describe(mode),
            offset(mode, value),
            ratio.map_or(
                "n/a: DLSS not selected by the settings (LEONIDA_UPSCALE=dlss) or not available".to_string(),
                |(r, source)| format!("{r:.3}, {}", source.name())
            )
        );
    }
    stats.add(desc.MipLODBias, verdict, source);
    if stats.total >= SUMMARY_SAMPLERS || first.elapsed() >= SUMMARY_AFTER {
        stats.summarised = true;
        tracing::info!("{}", stats.summary());
    }
    out
}

/// Logs the summary once [`SUMMARY_AFTER`] has passed since the first sampler: called at each DLSS upscale, for a
/// title that makes no more samplers after its load.
fn summarise_if_due(stats: &mut Stats) {
    if !stats.summarised && stats.first.is_some_and(|f| f.elapsed() >= SUMMARY_AFTER) {
        stats.summarised = true;
        tracing::info!("{}", stats.summary());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(words: impl FnOnce(&mut [u32; 27])) -> D3D12_SAMPLER_DESC {
        let mut w = [0u32; 27];
        w[1] = 1; // bilinear
        w[2] = 1;
        w[3] = 2; // linear mips
        w[10] = 1000.0f32.to_bits();
        words(&mut w);
        crate::sampler::console(&w, true)
    }

    #[test]
    fn the_switch_parses() {
        assert_eq!(parse(""), Mode::Off);
        assert_eq!(parse("0"), Mode::Off);
        assert_eq!(parse("nonsense"), Mode::Off);
        assert_eq!(parse("NaN"), Mode::Off);
        assert_eq!(parse("inf"), Mode::Off);
        assert_eq!(parse("1"), Mode::Auto);
        assert_eq!(parse(" auto "), Mode::Auto);
        assert_eq!(parse("AUTO-SOFT"), Mode::AutoSoft);
        assert_eq!(parse("-1.5"), Mode::Offset(-1.5));
        assert_eq!(parse("0.5"), Mode::Offset(0.5));
        // `1` alone is the on switch; a +1 offset is `1.0`.
        assert_eq!(parse("1.0"), Mode::Offset(1.0));
        assert_eq!(parse("-99"), Mode::Offset(-MAX_OFFSET));
    }

    #[test]
    fn the_offsets_follow_the_guide() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let r = |render: f32, display: f32| Some(render / display);
        assert!(close(offset(Mode::Auto, r(720.0, 1080.0)), -1.585));
        assert!(close(offset(Mode::Auto, r(720.0, 1440.0)), -2.0));
        assert!(close(offset(Mode::Auto, r(720.0, 2160.0)), -2.585));
        assert!(close(offset(Mode::AutoSoft, r(720.0, 1080.0)), -0.585));
        assert!(close(offset(Mode::AutoSoft, r(720.0, 1440.0)), -1.0));
        assert!(close(offset(Mode::AutoSoft, r(720.0, 2160.0)), -1.585));
        // Native resolution: log2(1) - 1.
        assert!(close(offset(Mode::Auto, Some(1.0)), -1.0));
        // Without a DLSS upscale, or an unusable ratio: nothing.
        for ratio in [
            None,
            Some(0.0),
            Some(-1.0),
            Some(f32::NAN),
            Some(f32::INFINITY),
        ] {
            assert_eq!(offset(Mode::Auto, ratio), 0.0, "{ratio:?}");
            assert_eq!(offset(Mode::AutoSoft, ratio), 0.0, "{ratio:?}");
        }
        assert_eq!(offset(Mode::Offset(0.5), None), 0.5);
        assert_eq!(offset(Mode::Offset(f32::NAN), None), 0.0);
        assert_eq!(offset(Mode::Off, r(720.0, 1080.0)), 0.0);
    }

    #[test]
    fn the_offset_adds_to_the_titles_bias_and_clamps() {
        let own = desc(|w| w[11] = (-0.5f32).to_bits());
        let (d, v) = apply(own, -1.5);
        assert_eq!((d.MipLODBias, v), (-2.0, Verdict::Changed));
        // Everything else is as it was.
        let mut back = d;
        back.MipLODBias = own.MipLODBias;
        assert_eq!(format!("{back:?}"), format!("{own:?}"));
        let (d, _) = apply(own, -100.0);
        assert_eq!(d.MipLODBias, D3D12_MIP_LOD_BIAS_MIN);
        let (d, _) = apply(own, 100.0);
        assert_eq!(d.MipLODBias, D3D12_MIP_LOD_BIAS_MAX);
        let (d, v) = apply(own, 0.0);
        assert_eq!((d.MipLODBias, v), (-0.5, Verdict::Same));
        // A bias already at the end the offset pushes towards stays.
        let at_min = desc(|w| w[11] = (-16.0f32).to_bits());
        assert_eq!(apply(at_min, -1.0).1, Verdict::Same);
    }

    #[test]
    fn the_kinds_kept_keep_the_titles_bias() {
        let bias = 0.25f32.to_bits();
        let kept = |d: D3D12_SAMPLER_DESC, why: Verdict| {
            let (out, v) = apply(d, -2.0);
            assert_eq!(v, why);
            assert_eq!(out.MipLODBias, 0.25);
        };
        kept(desc(|w| (w[11], w[16]) = (bias, 4)), Verdict::Comparison);
        kept(desc(|w| (w[11], w[5]) = (bias, 1)), Verdict::Reduction);
        kept(desc(|w| (w[11], w[5]) = (bias, 2)), Verdict::Reduction);
        kept(desc(|w| (w[11], w[3]) = (bias, 0)), Verdict::FlatLod);
        kept(
            desc(|w| (w[11], w[9], w[10]) = (bias, 3.0f32.to_bits(), 3.0f32.to_bits())),
            Verdict::FlatLod,
        );
        kept(desc(|w| (w[11], w[1], w[2]) = (bias, 0, 0)), Verdict::Point);
        // Point magnification alone, or anisotropic, are biased.
        assert_eq!(
            apply(desc(|w| (w[11], w[1], w[2]) = (bias, 0, 1)), -2.0).1,
            Verdict::Changed
        );
        assert_eq!(
            apply(desc(|w| (w[11], w[1], w[2], w[13]) = (bias, 3, 3, 8)), -2.0).1,
            Verdict::Changed
        );
    }

    /// Off (the default) hands the description back as it came.
    #[test]
    fn unset_leaves_the_descriptor_alone() {
        if mode() != Mode::Off {
            return; // the environment sets it
        }
        for d in [
            desc(|w| w[11] = (-0.75f32).to_bits()),
            desc(|w| w[16] = 4),
            desc(|w| w[3] = 0),
        ] {
            assert_eq!(format!("{:?}", adjust(d)), format!("{d:?}"));
        }
        assert_eq!(stats().lock().unwrap_or_else(|e| e.into_inner()).total, 0);
    }

    /// A mode that is on: the offset is added, the first sampler announces, the summary comes once after 256
    /// samplers and counting stops with it.
    #[test]
    fn a_mode_that_is_on_changes_counts_and_stops_counting() {
        let stats = Mutex::default();
        let own = desc(|w| w[11] = (-0.5f32).to_bits());
        assert_eq!(
            adjust_with(Mode::Auto, Some((0.5, Source::Measured)), own, &stats).MipLODBias,
            -2.5
        );
        // No DLSS upscale yet: the title's bias, counted as unchanged by the sum.
        assert_eq!(adjust_with(Mode::Auto, None, own, &stats).MipLODBias, -0.5);
        for _ in 2..SUMMARY_SAMPLERS {
            adjust_with(Mode::Offset(-1.0), None, own, &stats);
        }
        {
            let s = stats.lock().unwrap();
            assert!(s.announced && s.summarised);
            assert_eq!(
                (s.total, s.changed, s.same),
                (SUMMARY_SAMPLERS, SUMMARY_SAMPLERS - 1, 1)
            );
        }
        adjust_with(Mode::Offset(-1.0), None, own, &stats);
        assert_eq!(stats.lock().unwrap().total, SUMMARY_SAMPLERS);
    }

    #[test]
    fn an_upscale_sets_the_ratio() {
        // (Only this test writes it.)
        note_upscale(0, 1920);
        note_upscale(1280, 0);
        note_upscale(1280, 2560);
        assert_eq!(render_ratio(), Some((0.5, Source::Measured)));
        assert!((offset(Mode::Auto, render_ratio().map(|r| r.0)) + 2.0).abs() < 1e-3);
    }

    #[test]
    fn the_histogram_buckets_the_titles_biases() {
        let mut s = Stats::default();
        for (own, v) in [
            (-2.0, Verdict::Changed),
            (-1.0, Verdict::Changed),
            (0.0, Verdict::Same),
            (0.0, Verdict::Point),
            (0.4, Verdict::Comparison),
            (7.0, Verdict::Reduction),
            (f32::NAN, Verdict::FlatLod),
        ] {
            s.add(own, v, Some(Source::Expected));
        }
        assert_eq!(s.buckets, [1, 1, 0, 3, 1, 0, 1]);
        assert_eq!(
            (s.total, s.changed, s.same, s.kept),
            (7, 2, 1, [1, 1, 1, 1])
        );
        assert!(s.summary().contains("7 samplers"));
        s.add(0.0, Verdict::Same, None);
        s.add(0.0, Verdict::Changed, Some(Source::Measured));
        assert_eq!(s.sources, [1, 7, 1]);
        assert!(s.summary().contains("render/display ratio: expected from settings 7, measured 1, none 1"));
    }

    /// The settings of a run that selects DLSS on Series S at the title's own scale.
    fn dlss_on_s() -> Settings<'static> {
        Settings { dlss_build: true, series_s: true, upscale: Some("dlss"), ..Settings::default() }
    }

    #[test]
    fn the_ratio_is_expected_from_the_settings() {
        let close = |a: Option<f32>, b: f32| a.is_some_and(|a| (a - b).abs() < 1e-4);
        // Series S: FidelityFX's own 2/3, or the render scale the loader can pin it to.
        assert!(close(expected_ratio(&dlss_on_s()), 2.0 / 3.0));
        for (scale, want) in [("0.5", 0.5), (" 0.6 ", 0.6), ("0.3333", 1.0 / 3.0), ("1", 1.0), ("0.75", 0.75)] {
            assert!(close(expected_ratio(&Settings { render_scale: Some(scale), ..dlss_on_s() }), want), "{scale}");
        }
        // A scale FidelityFX has no constant for, or out of range, or unreadable: its own.
        for scale in ["0.42", "0.1", "1.5", "x", ""] {
            assert!(close(expected_ratio(&Settings { render_scale: Some(scale), ..dlss_on_s() }), 2.0 / 3.0), "{scale}");
        }
        // A larger Series S output: its scene of 1280x720 at most.
        let out = |o, scale| expected_ratio(&Settings { series_s_output: Some(o), render_scale: scale, ..dlss_on_s() });
        assert!(close(out("1440", None), 0.5));
        assert!(close(out("1440", Some("0.3333")), 1.0 / 3.0));
        assert!(close(out("1440", Some("0.6667")), 0.5));
        assert!(close(out("2160", None), 1.0 / 3.0));
        assert!(close(out("1080", Some("0.5")), 0.5));
        // The output size switch, which wins over it: the same scene above 1080 lines, the render scale below.
        let size = |r, o| expected_ratio(&Settings { resolution: Some(r), series_s_output: o, ..dlss_on_s() });
        assert!(close(size("2560x1440", None), 0.5));
        assert!(close(size("3840x2160", Some("1440")), 1.0 / 3.0));
        assert!(close(size("1664x936", Some("2160")), 2.0 / 3.0));
        assert!(close(size("native", Some("1440")), 0.5));
        // Series X: only with the loader's FidelityFX upscaler, at its own 1 unless pinned.
        let x = Settings { series_s: false, ..dlss_on_s() };
        assert_eq!(expected_ratio(&x), None);
        assert!(close(expected_ratio(&Settings { fsr_upscaler: Some("1"), ..x }), 1.0));
        assert!(close(expected_ratio(&Settings { fsr_upscaler: Some("1"), render_scale: Some("0.6667"), ..x }), 2.0 / 3.0));
        // The Series S output switch is the Series S profile's only.
        assert!(close(expected_ratio(&Settings { fsr_upscaler: Some("1"), series_s_output: Some("1440"), ..x }), 1.0));
    }

    #[test]
    fn no_ratio_is_expected_without_dlss() {
        for not in [
            Settings { dlss_build: false, ..dlss_on_s() },
            Settings { upscale: None, ..dlss_on_s() },
            Settings { upscale: Some("stretch"), ..dlss_on_s() },
            Settings { upscale: Some("fsr4"), ..dlss_on_s() },
            Settings { own_upscaler: Some("1"), ..dlss_on_s() },
            Settings { own_upscaler: Some(""), ..dlss_on_s() },
            Settings { series_s: false, fsr_upscaler: Some("0"), ..dlss_on_s() },
        ] {
            assert_eq!(expected_ratio(&not), None);
        }
        assert!(expected_ratio(&Settings { own_upscaler: Some("0"), ..dlss_on_s() }).is_some());
    }

    #[test]
    fn the_measured_ratio_wins_and_none_once_dlss_is_unavailable() {
        assert_eq!(pick_ratio(None, false, Some(0.5)), Some((0.5, Source::Expected)));
        assert_eq!(pick_ratio(Some(0.6), false, Some(0.5)), Some((0.6, Source::Measured)));
        assert_eq!(pick_ratio(Some(0.6), false, None), Some((0.6, Source::Measured)));
        assert_eq!(pick_ratio(None, false, None), None);
        assert_eq!(pick_ratio(Some(0.6), true, Some(0.5)), None);
    }

    /// The samplers the title makes at load, before the first DLSS upscale: biased when the settings select DLSS,
    /// untouched when they do not.
    #[test]
    fn samplers_made_before_the_first_upscale_follow_the_settings() {
        let own = desc(|w| w[11] = (-0.25f32).to_bits());
        let before_upscale = |s: Settings<'_>| pick_ratio(None, false, expected_ratio(&s));
        let dlss = before_upscale(Settings { render_scale: Some("0.5"), ..dlss_on_s() });
        let stats = Mutex::default();
        // 0.5: log2 - 1 = -2 (auto), log2 = -1 (auto-soft).
        assert_eq!(adjust_with(Mode::Auto, dlss, own, &stats).MipLODBias, -2.25);
        assert_eq!(adjust_with(Mode::AutoSoft, dlss, own, &stats).MipLODBias, -1.25);
        for not in [
            Settings { upscale: Some("stretch"), ..dlss_on_s() },
            Settings { dlss_build: false, ..dlss_on_s() },
            Settings { series_s: false, ..dlss_on_s() },
        ] {
            let ratio = before_upscale(not);
            assert_eq!(ratio, None);
            assert_eq!(adjust_with(Mode::Auto, ratio, own, &stats).MipLODBias, -0.25);
            assert_eq!(adjust_with(Mode::AutoSoft, ratio, own, &stats).MipLODBias, -0.25);
        }
        let s = stats.lock().unwrap();
        assert_eq!((s.changed, s.same, s.sources), (2, 6, [6, 2, 0]));
    }
}
