//! Diagnostics: the run's numbers on the picture (`LEONIDA_PANEL=1`; off by
//! default; F3 shows and hides it while our window has the focus): in the
//! upper left corner of what is shown, so that a screenshot carries them,
//! with what it costs itself on the submitting thread. Leonida: in the
//! launcher's look, F3's level 2 (`super::hud`, `leonida_menu::hud`), its
//! sections over a "Details" part with every number of the old panel; with
//! `LEONIDA_PANEL_STYLE=classic` (or when the look cannot be drawn) white
//! text on a black box. Made again twice a second from the counters of
//! the frame-rate line, memory and textures; a frame itself only copies the
//! box out of a buffer in the card's memory. Copied onto the swap chain's
//! buffer, behind the title's picture: saved frames and the frame recorder
//! see the title's own.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use leonida_menu::hud::{self as look, Graph, Line, PanelData, Section, Tile};
use leonida_menu::i18n::{tr, trf};
use leonida_menu::style::colour;

use super::font::{colours, glyph};
use super::{Host, HostList, facts, hud, transition, trainer};

/// How often the numbers change.
const EVERY: Duration = Duration::from_millis(500);

/// A character's dots, and with the space beside and below it.
const GLYPH: (u32, u32) = (5, 7);
const CELL: (u32, u32) = (6, 9);
/// Characters in a line, lines, and the box's rim in dots.
const COLUMNS: u32 = 40;
const LINES: u32 = 14;
const RIM: u32 = 3;

/// The texts are put into one of these in turn: the card reads the others,
/// at most half a second old.
const UPLOADS: usize = 4;

/// The box's size in pixels, a dot being `scale` of them each way.
const fn size(scale: u32) -> (u32, u32) {
    ((COLUMNS * CELL.0 + 2 * RIM) * scale, (LINES * CELL.1 + 2 * RIM) * scale)
}

/// Pixels to a dot for a picture that high: a 720-line screenshot of it
/// shows one and a third.
fn scale(height: u32) -> u32 {
    (height / 540).max(1)
}

/// Leonida: the right edge and the bottom of the box in a picture `height`
/// lines high while it is shown ((0, 0) while hidden), for what stands
/// beside or below it (the trainer menu, `super::trainer`).
pub(super) fn taken(height: u32) -> (u32, u32) {
    if hud::classic() {
        if hud::panel_shown() { size(scale(height)) } else { (0, 0) }
    } else {
        hud::taken()
    }
}

/// Whether a dot of the picture of `lines` is white.
fn lit(lines: &[String], x: u32, y: u32) -> bool {
    let (Some(x), Some(y)) = (x.checked_sub(RIM), y.checked_sub(RIM)) else {
        return false;
    };
    if x % CELL.0 >= GLYPH.0 || y % CELL.1 >= GLYPH.1 || x / CELL.0 >= COLUMNS {
        return false;
    }
    let Some(&c) = lines.get((y / CELL.1) as usize).and_then(|l| l.as_bytes().get((x / CELL.0) as usize)) else {
        return false;
    };
    (glyph(c.to_ascii_uppercase())[(y % CELL.1) as usize] >> (GLYPH.0 - 1 - x % CELL.0)) & 1 != 0
}

/// The box as rows of `pitch` bytes.
fn painted(lines: &[String], scale: u32, colours: [&[u8]; 2], pitch: usize) -> Vec<u8> {
    let (width, height) = size(scale);
    let bytes = colours[0].len();
    let mut out = vec![0; pitch * height as usize];
    for y in 0..height / scale {
        let top = pitch * (y * scale) as usize;
        for x in 0..width / scale {
            let colour = colours[usize::from(lit(lines, x, y))];
            for i in 0..scale {
                let at = top + (x * scale + i) as usize * bytes;
                out[at..at + bytes].copy_from_slice(colour);
            }
        }
        for i in 1..scale as usize {
            out.copy_within(top..top + pitch, top + i * pitch);
        }
    }
    out
}

/// Leonida: whether this build has the diagnostics, whose counters (the recorder's time, the pipeline waits) only
/// it measures; a release build shows the panel without those lines.
const DIAGNOSTICS: bool = cfg!(feature = "diagnostics");

/// The panel's counters that only a diagnostics build keeps.
#[derive(Clone, Copy)]
enum DiagCounter {
    Recording,
    PipelineWait,
}

/// A diagnostics-only counter (`copystat`), 0 in a release build: its line is left out there.
fn diag_counter(which: DiagCounter) -> u64 {
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, peek};
        match which {
            DiagCounter::Recording => peek(C::RecordNs),
            DiagCounter::PipelineWait => peek(C::PipelineWaitUs),
        }
    }
    #[cfg(not(feature = "diagnostics"))]
    {
        let _ = which;
        0
    }
}

/// The process's memory in bytes: in physical memory (working set), and committed (private bytes). Read from
/// Windows in every build (the diagnostics' `copystat` reads it the same way).
fn process_memory() -> (u64, u64) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (c.WorkingSetSize as u64, c.PagefileUsage as u64)
}

/// The counters read for it. They grow, and go back to 0 with the frame-rate
/// line (right behind a look of ours).
#[derive(Clone, Copy, Default)]
struct Counters([u64; COUNTERS]);

const COUNTERS: usize = 12;

impl Counters {
    fn now() -> Counters {
        use super::{CARD_CLOCK_US, COPY_BACK, PREPARING};
        let get = |a: &std::sync::atomic::AtomicU64| a.load(Ordering::Relaxed);
        Counters([
            super::worked(),
            get(&CARD_CLOCK_US[0]),
            get(&CARD_CLOCK_US[1]),
            get(&CARD_CLOCK_US[2]),
            get(&PREPARING[3]),
            get(&COPY_BACK[0]),
            get(&COPY_BACK[1]),
            get(&crate::shadow::CARD_STATS[0]),
            // (Those not meant: what is left out on purpose is no fault.)
            crate::drops::totals().1,
            diag_counter(DiagCounter::Recording),
            crate::draw::drawn(),
            diag_counter(DiagCounter::PipelineWait),
        ])
    }

    /// What came since `before`, per frame.
    fn since(self, before: Counters, frames: f64) -> [f64; COUNTERS] {
        let mut out = [0.0; COUNTERS];
        for (i, out) in out.iter_mut().enumerate() {
            let (was, is) = (before.0[i], self.0[i]);
            *out = if is >= was { is - was } else { is } as f64 / frames;
        }
        out
    }
}

/// The text. `c`: [`Counters`] per frame, `ms` a frame's time, `worst` the
/// longest frame's, `cost` what this takes of a frame, in microseconds.
fn text(c: &[f64; COUNTERS], ms: f64, worst: f64, cost: f64, host: &Host) -> Vec<String> {
    let gb = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
    let (working, private) = process_memory();
    let [budget, used, _, shared] = host.video_memory().unwrap_or_default();
    let idle = (c[1] / 1e3).min(ms);
    // The frame-time line's last numbers (every five seconds), once there is one.
    let stalls = super::frametime::LAST.lock().ok().and_then(|last| *last);
    let mut lines = vec![
        // LOCAL (11/26): with frame generation, the frames shown beside those rendered.
        match crate::fg::shown_per_frame() {
            1 => format!("FPS {:.1}  FRAME {ms:.1} MS", 1e3 / ms.max(0.001)),
            n => format!("FPS {:.1}  FG {:.1}  FRAME {ms:.1} MS", 1e3 / ms.max(0.001), f64::from(n) * 1e3 / ms.max(0.001)),
        },
        format!("DRAWS {:.0}  DROPPED {:.0}  LONGEST {worst:.0}", c[10], c[8]),
        format!("SUBMIT BUSY {:.1}  WAITS FOR GPU {:.1}", c[0] / 1e3, c[3] / 1e3),
        format!("GPU BUSY {:.1}  IDLE BEHIND US {:.1}", ms - idle, c[2] / 1e3),
        if DIAGNOSTICS {
            format!("RECORDING {:.0} MS  COPY BACK {:.1}", c[9] / 1e6, c[5] / 1e3)
        } else {
            format!("COPY BACK {:.1}", c[5] / 1e3)
        },
        format!("MB UP {:.0}  TEXTURES {:.0}  BACK {:.0}", c[7] / 1e6, c[4] / 1e6, c[6] / 1e6),
        format!("RAM {:.1} GB  IN MEMORY {:.1}", gb(private), gb(working)),
        format!("VRAM {:.1}/{:.1} GB  SHARED {:.1}", gb(used), gb(budget), gb(shared)),
        format!("THIS PANEL {:.0} US A FRAME", cost),
    ];
    // FidelityFX frame generation: AMD's version of the generator in use (4.0.2: FSR 4; 3.1.x: FSR 3.1).
    if crate::fsr::live_swap_chain() {
        let on = if crate::fsr::shown_per_frame().is_some() { "ON" } else { "OFF" };
        lines.push(match crate::fsr::generator_version() {
            Some(v) => format!("FSR FRAME GEN {on}  PROVIDER {v}"),
            None => format!("FSR FRAME GEN {on}"),
        });
    }
    if let Some(s) = stalls {
        lines.extend(super::frametime::panel_lines(&s, DIAGNOSTICS.then(|| c[11] / 1e3)));
    }
    lines
}

/// Samples kept for the history graphs (half a minute at two a second).
const HISTORY: usize = 60;

/// The graphs' samples: frame rate, the game's CPU share, its RAM and the card's memory in use.
#[derive(Default)]
struct History([VecDeque<f32>; 4]);

impl History {
    fn push(&mut self, values: [f32; 4]) {
        for (line, v) in self.0.iter_mut().zip(values) {
            if line.len() == HISTORY {
                line.pop_front();
            }
            line.push_back(v);
        }
    }
}

/// DLSS's mode for an upscale from `render` lines to `output` (`crate::list::dlss_mode`'s ratios).
fn dlss_mode_name(render: u32, output: u32) -> &'static str {
    match crate::list::dlss_mode(render, output) {
        5 => "DLAA",
        2 => tr("Quality"),
        1 => tr("Balanced"),
        0 => tr("Performance"),
        _ => tr("Ultra performance"),
    }
}

/// `n` with thousands separated by commas.
fn thousands(n: f64) -> String {
    let digits = format!("{:.0}", n.max(0.0));
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// What the panel in the launcher's look shows: `c` [`Counters`] per frame,
/// `ms` a frame's time, `worst` the longest frame's, `cost` what the panel
/// takes of a frame (us), `paint` what painting it took on its own thread
/// (ms), `cpu` this process's and the PC's CPU shares, `output` the picture's size.
#[allow(clippy::too_many_arguments)]
fn styled(
    c: &[f64; COUNTERS],
    ms: f64,
    worst: f64,
    (cost, paint): (f64, f64),
    cpu: Option<(f64, f64)>,
    output: (u32, u32),
    history: &mut History,
    host: &Host,
) -> PanelData {
    let gb = facts::gb;
    let (working, private) = process_memory();
    let [budget, used, _, shared] = host.video_memory().unwrap_or_default();
    let idle = (c[1] / 1e3).min(ms);
    let fps = 1e3 / ms.max(0.001);
    let per = crate::fg::shown_per_frame();
    let stalls = super::frametime::LAST.lock().ok().and_then(|last| *last);
    let row = |label: &str, value: String, ink| Line::Row(tr(label).to_owned(), vec![(value, ink)]);
    let (t, m) = (colour::TEXT, colour::MUTED);

    let mut tiles = vec![Tile {
        value: format!("{fps:.1}"),
        unit: "fps".into(),
        label: if per > 1 {
            trf("{n} shown \u{b7} worst {worst} ms", &[("n", &format!("{:.0}", fps * f64::from(per))), ("worst", &format!("{worst:.0}"))])
        } else {
            trf("{ms} ms \u{b7} worst {worst} ms", &[("ms", &format!("{ms:.1}")), ("worst", &format!("{worst:.0}"))])
        },
        colour: look::fps_colour(fps),
    }];
    tiles.push(Tile { value: format!("{:.1}", ms - idle), unit: "ms".into(), label: tr("GPU busy").into(), colour: t });
    tiles.push(Tile { value: format!("{:.1}", c[3] / 1e3), unit: "ms".into(), label: tr("waits for GPU").into(), colour: t });

    // Picture.
    let console = match crate::console::current() {
        crate::console::Console::SeriesX => "Series X",
        crate::console::Console::SeriesS => "Series S",
    };
    let mut picture = vec![row("Console", console.into(), t)];
    let size = |s: [u32; 2]| format!("{}\u{d7}{}", s[0], s[1]);
    let upscale = facts::upscale();
    // Leonida: while the swap chain shows HDR, the peak the title was told (`super::hdr`), after TrustNo1/Darner's
    // "HDR N NITS" (GPL-3.0-or-later).
    let hdr = super::hdr::shown_peak()
        .map(|n| format!(" \u{b7} {}", trf("HDR {n} nits", &[("n", &n.to_string())])))
        .unwrap_or_default();
    picture.push(match upscale {
        Some((_, scene, out)) => row("Scene \u{2192} output", format!("{} \u{2192} {}{hdr}", size(scene), size(out)), t),
        None => row("Output", format!("{}{hdr}", size([output.0, output.1])), t),
    });
    let fg = hud::frame_generation();
    // What made the picture (`hud::upscaler`): the upscaler's name, then DLSS's mode and model, or the FSR provider.
    let lang = leonida_menu::i18n::current();
    let up = hud::upscaler();
    let badges = look::badges(up.as_ref(), &fg, lang);
    let name = up.as_ref().map_or_else(|| tr("the game's own").to_owned(), |u| u.name(false, lang));
    let upscaler = match (&up, upscale) {
        (Some(look::Up::Dlss(..)), Some((_, scene, out))) => {
            let preset = std::env::var("LEONIDA_DLSS_PRESET").ok().filter(|p| !p.trim().is_empty());
            let preset = preset.map_or_else(|| tr("default model").to_owned(), |p| trf("preset {p}", &[("p", p.trim())]));
            row("Upscaler", format!("{name} \u{b7} {} \u{b7} {preset}", dlss_mode_name(scene[1], out[1])), colour::PINK)
        }
        (Some(look::Up::Fsr(v)), _) => {
            let provider = v.map(|v| format!(" \u{b7} {}.{}.{}", v[0], v[1], v[2])).unwrap_or_default();
            row("Upscaler", format!("{name}{provider}"), colour::PINK)
        }
        (Some(look::Up::Simple), _) => row("Upscaler", name, t),
        _ => row("Upscaler", name, m),
    };
    picture.push(upscaler);
    let fg_text = match (fg.running.name(), &fg.off_reason) {
        (Some(name), _) => (name, colour::TEXT),
        (None, Some(r)) => (trf("off: {reason}", &[("reason", tr(r))]), colour::WARN),
        (None, None) => (tr("off").to_owned(), colour::TEXT),
    };
    let on = |var: &str| std::env::var_os(var).is_some_and(|v| v == "1");
    let rt = if on("LEONIDA_HW_RT") {
        tr("hardware")
    } else if on("LEONIDA_BVH_BUILDER") {
        tr("on")
    } else {
        tr("off")
    };
    picture.push(Line::Row("Frame gen \u{b7} ray tracing".into(), vec![fg_text, (format!(" \u{b7} {rt}"), t)]));
    if !badges.is_empty() {
        let warn = badges.iter().any(|(_, k)| *k == look::Chip::Warn);
        picture.push(row("Badge", hud::badge_text(&badges), if warn { colour::WARN } else { t }));
    }
    picture.push(row("Draws \u{b7} dropped", format!("{} \u{b7} {:.0}", thousands(c[10]), c[8]), t));

    // Memory.
    let (vram, vram_budget) = (gb(used), gb(budget));
    let vram_ink = look::budget_colour(vram, vram_budget);
    let mut memory = vec![row("VRAM", format!("{vram:.1} / {vram_budget:.1} GB"), vram_ink)];
    if budget > 0 {
        let bar = if vram_ink == colour::TEXT { colour::VIOLET } else { vram_ink };
        memory.push(Line::Bar((vram / vram_budget) as f32, bar));
    }
    // What the game really holds in the PC's memory (its working set): the figure that fills a 16-32 GB PC. What it
    // has reserved (private bytes) and the PC memory the card reads stay in the details.
    memory.push(row("Game RAM", format!("{:.1} GB", gb(working)), t));
    if let Some([total, free, commit]) = facts::memory() {
        memory.push(row("Free RAM", format!("{:.1} / {:.0} GB", gb(free), gb(total)), t));
        // Last line: what Windows can still promise (RAM and page file); under 2 GB the game may be closed by it.
        memory.push(row("RAM + page file left", format!("{:.1} GB", gb(commit)), if gb(commit) < 2.0 { colour::WARN } else { t }));
    }

    // CPU and shaders.
    let mut cpu_lines = Vec::new();
    if let Some((ours, all)) = cpu {
        cpu_lines.push(row("CPU game \u{b7} PC", format!("{:.0}% \u{b7} {:.0}%", ours * 100.0, all * 100.0), t));
    }
    cpu_lines.push(match crate::pipeline::compiling() {
        _ if crate::pipeline::precompile_progress().is_some() => {
            let (made, of) = crate::pipeline::precompile_progress().unwrap_or_default();
            row("Shaders", trf("{made} / {of} precompiled", &[("made", &made.to_string()), ("of", &of.to_string())]), colour::WARN)
        }
        0 => row("Shaders", tr("ready").into(), colour::OK),
        n => row("Shaders", trf("{n} compiling", &[("n", &n.to_string())]), colour::WARN),
    });

    history.push([fps as f32, cpu.map_or(0.0, |c| c.0 as f32 * 100.0), gb(working) as f32, vram as f32]);
    let graph = |i: usize, label: &str, ink, range| Graph {
        label: label.into(),
        values: history.0[i].iter().copied().collect(),
        colour: ink,
        range,
    };
    let graphs = vec![
        graph(0, "FPS", colour::OK, None),
        graph(1, "CPU", colour::GRAPH, Some((0.0, 100.0))),
        graph(2, "RAM", colour::GRAPH, None),
        graph(3, "VRAM", colour::GRAPH, (budget > 0).then_some((0.0, vram_budget as f32))),
    ];

    let mut hardware = Vec::new();
    if let Some((name, threads)) = facts::processor() {
        hardware.push(format!("{name} \u{b7} {}", trf("{n} threads", &[("n", &threads.to_string())])));
    }
    let ram = facts::memory().map(|[total, ..]| format!("{:.0} GB RAM", gb(total)));
    let card = host.adapter_name().map(|(name, mem)| format!("{name} {:.0} GB", gb(mem)));
    let line: Vec<String> = [ram, card].into_iter().flatten().collect();
    if !line.is_empty() {
        hardware.push(line.join(" \u{b7} "));
    }

    // Every number of the classic panel not shown above.
    let mut details = vec![
        ("Frame".to_owned(), format!("{ms:.1} ms")),
        ("Longest".to_owned(), format!("{worst:.0} ms")),
        ("Submit busy".to_owned(), format!("{:.1} ms", c[0] / 1e3)),
        ("Idle behind us".to_owned(), format!("{:.1} ms", c[2] / 1e3)),
        ("Copy back".to_owned(), format!("{:.1} ms", c[5] / 1e3)),
        ("MB up".to_owned(), format!("{:.0}", c[7] / 1e6)),
        ("Textures \u{b7} back MB".to_owned(), format!("{:.0} \u{b7} {:.0}", c[4] / 1e6, c[6] / 1e6)),
        ("Reserved RAM".to_owned(), format!("{:.1} GB", gb(private))),
        ("Shared with card".to_owned(), format!("{:.1} GB", gb(shared))),
    ];
    if DIAGNOSTICS {
        // Diagnostics builds only: the recorder's time and the pipeline waits are measured there alone.
        details.insert(4, ("Recording".to_owned(), format!("{:.0} ms", c[9] / 1e6)));
        details.push(("Waits pipes".to_owned(), format!("{:.1} ms", c[11] / 1e3)));
    }
    if per > 1 {
        details.push(("FG fps".to_owned(), format!("{:.1}", fps * f64::from(per))));
    }
    if let Some(s) = stalls {
        let tm = &s.times;
        details.extend([
            ("P50 \u{b7} P95".to_owned(), format!("{:.0} \u{b7} {:.0} ms", tm.p50, tm.p95)),
            ("P99 \u{b7} max".to_owned(), format!("{:.0} \u{b7} {:.0} ms", tm.p99, tm.longest)),
            ("Over 100 ms \u{b7} 1 s".to_owned(), format!("{} \u{b7} {}", tm.over_100, tm.over_1s)),
            ("Pipes pending \u{b7} made/s".to_owned(), format!("{} \u{b7} {:.1}", s.queued, s.made_per_s)),
            ("Resident waits".to_owned(), format!("{:.1} ms", s.resident_ms)),
            ("Commit left".to_owned(), format!("{:.1} GB", s.commit_left_gb)),
        ]);
    }
    details.push(("This panel".to_owned(), format!("{cost:.0} us a frame")));
    details.push(("Painting it".to_owned(), format!("{paint:.1} ms, own thread")));

    PanelData {
        title: "Mandy".into(),
        build: format!("F3 \u{b7} {}", facts::build()),
        tiles,
        sections: vec![
            Section { title: tr("Picture").into(), lines: picture },
            Section { title: tr("Memory").into(), lines: memory },
            Section { title: tr("CPU and shaders").into(), lines: cpu_lines },
        ],
        graphs,
        hardware,
        details,
        lang: leonida_menu::i18n::current(),
    }
}

/// The buffers of a box that size and format.
struct Buffers {
    format: DXGI_FORMAT,
    scale: u32,
    pitch: u32,
    uploads: Vec<(ID3D12Resource, *mut u8)>,
    card: ID3D12Resource,
    /// The upload written last.
    turn: usize,
    /// It is not in the card's buffer yet.
    fresh: bool,
}

// SAFETY: free-threaded resources, and memory only written under the presenter's lock.
unsafe impl Send for Buffers {}

impl Buffers {
    fn new(host: &Host, format: DXGI_FORMAT, scale: u32) -> Option<Buffers> {
        let (width, height) = size(scale);
        let pitch = (width * colours(format)?[0].len() as u32).next_multiple_of(256);
        let bytes = u64::from(pitch) * u64::from(height);
        let uploads = (0..UPLOADS).map(|_| host.upload_buffer(bytes)).collect::<Option<Vec<_>>>()?;
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut card: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a buffer.
        unsafe {
            host.device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut card)
                .ok()?;
        }
        Some(Buffers { format, scale, pitch, uploads, card: card?, turn: 0, fresh: false })
    }

    fn write(&mut self, lines: &[String]) {
        let Some(colours) = colours(self.format) else { return };
        let picture = painted(lines, self.scale, colours, self.pitch as usize);
        self.turn = (self.turn + 1) % UPLOADS;
        // SAFETY: a mapped upload buffer of the picture's size, which the card read a second or more ago.
        unsafe { std::ptr::copy_nonoverlapping(picture.as_ptr(), self.uploads[self.turn].1, picture.len()) };
        self.fresh = true;
    }
}

/// The panel of a presenter.
pub(super) struct Panel {
    since: Instant,
    frames: u32,
    last: Instant,
    worst: f64,
    /// What this took since the last text.
    cost: Duration,
    before: Counters,
    lines: Vec<String>,
    changed: bool,
    buffers: Option<Buffers>,
    failed: bool,
    /// Leonida: the launcher's look (`super::hud`): its painter, overlay,
    /// CPU sampler, graphs and the picture's size last drawn on.
    painter: hud::Painter,
    overlay: trainer::Overlay,
    cpu: facts::Cpu,
    history: History,
    output: (u32, u32),
}

// SAFETY: as `trainer::Overlay`: free-threaded objects, used under the presenter's lock.
unsafe impl Send for Panel {}

impl Panel {
    pub(super) fn new() -> Panel {
        let now = Instant::now();
        Panel {
            since: now,
            frames: 0,
            last: now,
            worst: 0.0,
            cost: Duration::ZERO,
            before: Counters::default(),
            lines: Vec::new(),
            changed: false,
            buffers: None,
            failed: false,
            painter: hud::Painter::new("F3 panel painter"),
            overlay: trainer::Overlay::idle(),
            cpu: facts::Cpu::default(),
            history: History::default(),
            output: (1920, 1080),
        }
    }

    /// Whether the launcher's look is drawn (not asked off, and it can be).
    fn styled(&self) -> bool {
        !hud::classic() && !self.overlay.failed()
    }

    /// A frame was presented; `line`: the counters go back to 0 right behind
    /// this call. (Not shown it asks for the key's state and no more.)
    pub(super) fn frame(&mut self, line: bool) {
        // (In the launcher's look F3 is `super::hud`'s.)
        if hud::classic() && hud::f3_pressed() {
            hud::show_panel(!hud::panel_shown());
        }
        if !hud::panel_shown() {
            if self.frames != 0 {
                self.painter.clear();
            }
            self.frames = 0;
            return;
        }
        let now = Instant::now();
        if self.frames == 0 && now - self.last > 2 * EVERY {
            // (Shown from here on.)
            (self.since, self.last, self.worst, self.before) = (now, now, 0.0, Counters::now());
            self.frames = 0;
        }
        self.frames += 1;
        self.worst = self.worst.max((now - self.last).as_secs_f64() * 1e3);
        self.last = now;
        let elapsed = now - self.since;
        if elapsed < EVERY && !(line && elapsed * 2 >= EVERY) {
            return;
        }
        let Some(host) = super::host() else { return };
        let frames = f64::from(self.frames);
        let counters = Counters::now();
        let c = counters.since(self.before, frames);
        self.before = counters;
        let cost = self.cost.as_secs_f64() * 1e6 / frames;
        let ms = elapsed.as_secs_f64() * 1e3 / frames;
        self.lines = text(&c, ms, self.worst, cost, host);
        self.changed = true;
        if self.styled() {
            let paint = self.painter.paint_time().as_secs_f64() * 1e3;
            let cpu = self.cpu.sample();
            let data = styled(&c, ms, self.worst, (cost, paint), cpu, self.output, &mut self.history, host);
            let height = self.output.1;
            self.painter.submit(Box::new(move |fonts| look::layers(look::paint_panel(&data, height, fonts), look::scale(height))));
        }
        (self.since, self.frames, self.worst) = (now, 0, 0.0);
        self.cost = now.elapsed();
    }

    /// Records the copy of the box onto `back`, a buffer of the swap chain of
    /// that size and format in the state to be copied into.
    pub(super) fn draw(
        &mut self,
        host: &Host,
        list: &HostList,
        back: &ID3D12Resource,
        (width, height): (u32, u32),
        format: DXGI_FORMAT,
    ) {
        if !hud::panel_shown() || self.lines.is_empty() || self.failed {
            return;
        }
        self.output = (width, height);
        if self.styled() {
            let began = Instant::now();
            if let Some((version, layers)) = self.painter.latest() {
                let m = (look::panel::MARGIN * look::scale(height)).round() as i32;
                hud::set_taken(m as u32 + layers.width, m as u32 + layers.height);
                self.overlay.draw_picture(host, list, back, (width, height), format, version, layers, (m, m));
            }
            self.cost += began.elapsed();
            if !self.overlay.failed() {
                return;
            }
        }
        // (The classic box is copied in the buffer's own format: not onto our overlays' layer, `super::ui_layer`.)
        // SAFETY: a live resource.
        if unsafe { back.GetDesc() }.Format != format {
            return;
        }
        let began = Instant::now();
        // Not the title's: the frame recorder (diagnostics builds) leaves it out.
        #[cfg(feature = "diagnostics")]
        let _ours = crate::replay::record::unrecorded();
        let scale = scale(height);
        if self.buffers.as_ref().is_none_or(|b| (b.format, b.scale) != (format, scale)) {
            // (What the card may still read stays: a picture's size changes once or twice in a run.)
            std::mem::forget(self.buffers.take());
            self.buffers = Buffers::new(host, format, scale);
            self.failed = self.buffers.is_none();
            self.changed = true;
        }
        let Some(buffers) = &mut self.buffers else { return };
        if std::mem::take(&mut self.changed) {
            buffers.write(&self.lines);
        }
        let (w, h) = size(scale);
        let list = &list.list;
        // SAFETY: an open list and live resources; the box lies within both.
        unsafe {
            if std::mem::take(&mut buffers.fresh) {
                list.CopyResource(&buffers.card, &buffers.uploads[buffers.turn].0);
                list.ResourceBarrier(&[transition(
                    &buffers.card,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
            }
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&buffers.card),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: format,
                            Width: w,
                            Height: h,
                            Depth: 1,
                            RowPitch: buffers.pitch,
                        },
                    },
                },
            };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(back),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let part = D3D12_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: w.min(width),
                bottom: h.min(height),
                back: 1,
            };
            list.CopyTextureRegion(&to, 0, 0, 0, &from, Some(&part));
        }
        self.cost += began.elapsed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character the lines use has its own picture, and no two look
    /// alike.
    #[test]
    fn characters_differ() {
        let used: Vec<u8> = (b'0'..=b'9').chain(b'A'..=b'Z').chain(*b"./- ").collect();
        for (i, a) in used.iter().enumerate() {
            assert_ne!(glyph(*a), glyph(b'#'), "{} has a picture", *a as char);
            assert!(glyph(*a).iter().all(|row| row >> GLYPH.0 == 0));
            for b in &used[i + 1..] {
                assert_ne!(glyph(*a), glyph(*b), "{} {}", *a as char, *b as char);
            }
        }
    }

    #[test]
    fn a_box_is_painted() {
        let lines = vec!["I".to_owned(), " i".to_owned()];
        for scale in [1, 2, 4] {
            let (width, height) = size(scale);
            let pitch = (width * 4).next_multiple_of(256) as usize;
            let colours = colours(DXGI_FORMAT_R10G10B10A2_UNORM).unwrap();
            let picture = painted(&lines, scale, colours, pitch);
            assert_eq!(picture.len(), pitch * height as usize);
            let at = |x: u32, y: u32| &picture[y as usize * pitch + x as usize * 4..][..4];
            // The rim is black, the first letter's top row lit in its middle.
            assert_eq!(at(0, 0), colours[0]);
            assert_eq!(at((RIM + 2) * scale, RIM * scale), colours[1]);
            assert_eq!(at((RIM + 2) * scale + scale - 1, RIM * scale + scale - 1), colours[1]);
            assert_eq!(at(RIM * scale, RIM * scale), colours[0]);
            // Small letters are shown as capitals, a line and a cell on.
            assert_eq!(at((RIM + CELL.0 + 2) * scale, (RIM + CELL.1) * scale), colours[1]);
            // Nothing past a line's end.
            assert_eq!(at((RIM + CELL.0 * 2 + 2) * scale, (RIM + CELL.1) * scale), colours[0]);
        }
    }

    #[test]
    fn counters_that_went_back_to_nothing_count_from_there() {
        let (mut a, mut b) = (Counters::default(), Counters::default());
        (a.0[0], b.0[0]) = (10, 30);
        (a.0[1], b.0[1]) = (50, 20);
        let c = b.since(a, 10.0);
        assert_eq!((c[0], c[1]), (2.0, 2.0));
    }
}
