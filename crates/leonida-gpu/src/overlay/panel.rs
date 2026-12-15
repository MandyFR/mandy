//! F3's second size: the full panel in the launcher's look
//! (`leonida_menu::hud::paint_panel`), in the upper left corner: big tiles
//! (frame rate, the card's busy time, the waits for it), the picture (console,
//! sizes, HDR, upscaler and its mode, frame generation and ray tracing,
//! badges, draws), memory, CPU and shaders, graphs of the last half minute,
//! the hardware, and the details: every other number, with the frame times'
//! percentiles of the last five-second line (`super::frametime`).
//!
//! Twice a second a present gathers the numbers ([`frame`]) and hands them to
//! a thread of its own that paints the panel; the overlay lays it over the
//! output (straight alpha), so a present pays for gathering the numbers
//! alone.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use leonida_menu::hud::{self as look, Graph, Line, PanelData, Section, Tile};
use leonida_menu::i18n::{tr, trf};
use leonida_menu::style::{Type, colour};

use super::perf::Size;
use super::{facts, pill};

/// How often the numbers change.
const EVERY: Duration = Duration::from_millis(500);

/// Samples kept for the history graphs (half a minute at two a second).
const HISTORY: usize = 60;

/// The panel's distance from the output's edges on an output `height` lines
/// high, as the launcher's look puts it.
pub(super) fn margin(height: u32) -> u32 {
    (look::panel::MARGIN * look::scale(height)).round().max(0.0) as u32
}

/// The counters the panel reads, by their place in [`Counters`].
mod at {
    /// The submitting thread's work, µs (`crate::host::worked`).
    pub(super) const WORKED: usize = 0;
    /// The card's clock (`crate::host::CARD_CLOCK_US`), µs: nothing of ours
    /// queued, of that while the submitting thread worked, and that thread
    /// standing at a wait for the card.
    pub(super) const IDLE: usize = 1;
    pub(super) const BEHIND: usize = 2;
    pub(super) const STOOD: usize = 3;
    /// The copy back into title memory (`crate::host::COPY_BACK`): µs, bytes.
    pub(super) const BACK_US: usize = 4;
    pub(super) const BACK_BYTES: usize = 5;
    /// Bytes copied to card sides (`crate::shadow::CARD_STATS`).
    pub(super) const UP_BYTES: usize = 6;
    /// Draws and dispatches dropped (`crate::draw::dropped_now`).
    pub(super) const DROPPED: usize = 7;
    /// Draws run on the host (`crate::draw::drawn`).
    pub(super) const DRAWS: usize = 8;
    /// Diagnostics builds: the recorder's time (ns) and the waits for
    /// pipelines (µs), `crate::copystat`.
    pub(super) const RECORD_NS: usize = 9;
    pub(super) const PIPE_WAIT_US: usize = 10;
}

const COUNTERS: usize = 11;

/// Of [`Counters`], those the frame line takes back to 0 each second
/// (`crate::host`'s meter, right after [`frame`] is called with `line`).
const RESET_BY_LINE: [bool; COUNTERS] = {
    let mut r = [false; COUNTERS];
    r[at::IDLE] = true;
    r[at::BEHIND] = true;
    r[at::STOOD] = true;
    r[at::BACK_US] = true;
    r[at::BACK_BYTES] = true;
    r[at::UP_BYTES] = true;
    r[at::DROPPED] = true;
    r
};

/// Of [`Counters`], those only the logged report (every 5 s at most, with a
/// frame line) takes back to 0: the diagnostics' `copystat::log`.
const RESET_BY_REPORT: [bool; COUNTERS] = {
    let mut r = [false; COUNTERS];
    r[at::RECORD_NS] = true;
    r[at::PIPE_WAIT_US] = true;
    r
};

/// Whether this build has the diagnostics, whose counters (the recorder's
/// time, the pipeline waits) only it measures; a release build shows the
/// panel without those lines.
const DIAGNOSTICS: bool = cfg!(feature = "diagnostics");

/// The counters read for the panel. They grow, and some go back to 0 with
/// the frame line ([`RESET_BY_LINE`]) or the logged report
/// ([`RESET_BY_REPORT`]).
#[derive(Clone, Copy, Default)]
struct Counters([u64; COUNTERS]);

impl Counters {
    fn now() -> Counters {
        let get = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let mut c = [0; COUNTERS];
        c[at::WORKED] = crate::host::worked();
        c[at::IDLE] = get(&crate::host::CARD_CLOCK_US[0]);
        c[at::BEHIND] = get(&crate::host::CARD_CLOCK_US[1]);
        c[at::STOOD] = get(&crate::host::CARD_CLOCK_US[2]);
        c[at::BACK_US] = get(&crate::host::COPY_BACK[0]);
        c[at::BACK_BYTES] = get(&crate::host::COPY_BACK[1]);
        c[at::UP_BYTES] = get(&crate::shadow::CARD_STATS[0]);
        c[at::DROPPED] = crate::draw::dropped_now();
        c[at::DRAWS] = crate::draw::drawn();
        #[cfg(feature = "diagnostics")]
        {
            use crate::copystat::{C, count};
            c[at::RECORD_NS] = count(C::RecordNs);
            c[at::PIPE_WAIT_US] = count(C::PipelineWaitUs);
        }
        Counters(c)
    }

    /// What came since `before` (a counter that went back to 0 counts from
    /// there).
    fn since(self, before: Counters) -> Counters {
        Counters(std::array::from_fn(|i| {
            let (was, is) = (before.0[i], self.0[i]);
            if is >= was { is - was } else { is }
        }))
    }

    /// These counts and `other`'s together.
    fn plus(self, other: Counters) -> Counters {
        Counters(std::array::from_fn(|i| {
            self.0[i].saturating_add(other.0[i])
        }))
    }

    /// These counts per frame, over `frames` frames.
    fn per(self, frames: f64) -> [f64; COUNTERS] {
        self.0.map(|n| n as f64 / frames)
    }

    /// These counters as the frame line leaves them, right behind a reading
    /// made as it is due: those it takes back to 0 at 0, and with the logged
    /// `report`, those it takes back too.
    fn after_line(mut self, report: bool) -> Counters {
        for (i, c) in self.0.iter_mut().enumerate() {
            if RESET_BY_LINE[i] || (report && RESET_BY_REPORT[i]) {
                *c = 0;
            }
        }
        self
    }
}

/// The graphs' samples: frame rate, the game's CPU share, its RAM and the
/// card's memory in use.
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

/// DLSS's mode by its perf-quality value (`crate::dlss`'s feature).
fn dlss_mode_name(quality: i32) -> &'static str {
    match quality {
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

/// The badges as one line.
fn badge_text(badges: &[(String, look::Chip)]) -> String {
    badges
        .iter()
        .map(|(t, _)| t.as_str())
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// What one gathering reads besides the counters.
struct Reading {
    /// A frame's time and the longest frame's, ms.
    ms: f64,
    worst: f64,
    /// What the panel takes of a frame (µs), and what painting it took on
    /// its own thread (ms).
    cost: f64,
    paint: f64,
    /// This process's and the PC's CPU shares.
    cpu: Option<(f64, f64)>,
    /// The picture's size.
    output: (u32, u32),
}

/// What the panel shows: `c` [`Counters`] per frame.
fn styled(
    c: &[f64; COUNTERS],
    r: &Reading,
    history: &mut History,
    host: &crate::host::Host,
) -> PanelData {
    let gb = facts::gb;
    let Reading {
        ms,
        worst,
        cost,
        paint,
        cpu,
        output,
    } = *r;
    let (working, private) = crate::host::process_memory();
    let [budget, used, _, shared] = host.video_memory().unwrap_or_default();
    let idle = (c[at::IDLE] / 1e3).min(ms);
    let fps = 1e3 / ms.max(0.001);
    let generating = pill::Generating::now();
    let per = generating.per.max(1);
    let stalls = super::frametime::last();
    let row = |label: &str, value: String, ink| Line::Row(tr(label).to_owned(), vec![(value, ink)]);
    let (t, m) = (colour::TEXT, colour::MUTED);

    let mut tiles = vec![Tile {
        value: format!("{fps:.1}"),
        unit: "fps".into(),
        label: if per > 1 {
            trf(
                "{n} shown \u{b7} worst {worst} ms",
                &[
                    ("n", &format!("{:.0}", fps * f64::from(per))),
                    ("worst", &format!("{worst:.0}")),
                ],
            )
        } else {
            trf(
                "{ms} ms \u{b7} worst {worst} ms",
                &[
                    ("ms", &format!("{ms:.1}")),
                    ("worst", &format!("{worst:.0}")),
                ],
            )
        },
        colour: look::fps_colour(fps),
    }];
    tiles.push(Tile {
        value: format!("{:.1}", ms - idle),
        unit: "ms".into(),
        label: tr("GPU busy").into(),
        colour: t,
    });
    tiles.push(Tile {
        value: format!("{:.1}", c[at::STOOD] / 1e3),
        unit: "ms".into(),
        label: tr("waits for GPU").into(),
        colour: t,
    });

    // Picture.
    let console = match crate::console::current() {
        crate::console::Console::SeriesX => "Series X",
        crate::console::Console::SeriesS => "Series S",
    };
    let mut picture = vec![row("Console", console.into(), t)];
    let size = |s: [u32; 2]| format!("{}\u{d7}{}", s[0], s[1]);
    // While the swap chain shows HDR, the display's peak.
    let hdr = crate::hdr::hdr_active()
        .then(crate::hdr::display_info)
        .flatten()
        .map(|[_, peak, _]| {
            format!(
                " \u{b7} {}",
                trf("HDR {n} nits", &[("n", &format!("{peak:.0}"))])
            )
        })
        .unwrap_or_default();
    let lang = leonida_menu::i18n::current();
    let up = pill::upscaler();
    let fg = pill::frame_generation(&generating);
    // The same badges as the pill's, "DLSS 5" included.
    let mut badges = look::badges(Some(&up), &fg, lang);
    pill::with_neural(&mut badges, &up, pill::neural(&up), lang);
    let name = up.name(false, lang);
    // DLSS's sizes, mode and preset, of the feature it made last.
    let feature = matches!(up, look::Up::Dlss(..))
        .then(crate::dlss::last_feature)
        .flatten();
    picture.push(match &feature {
        Some(f) => row(
            "Scene \u{2192} output",
            format!("{} \u{2192} {}{hdr}", size(f.render), size(f.output)),
            t,
        ),
        None => row("Output", format!("{}{hdr}", size([output.0, output.1])), t),
    });
    let mut upscaler = match (&up, &feature) {
        (look::Up::Dlss(..), Some(f)) => {
            // (Preset 0 is NGX's default for the mode.)
            let preset = if f.preset == "0" {
                tr("default model").to_owned()
            } else {
                trf("preset {p}", &[("p", &f.preset)])
            };
            row(
                "Upscaler",
                format!(
                    "{name} \u{b7} {} \u{b7} {preset}",
                    dlss_mode_name(f.quality)
                ),
                colour::PINK,
            )
        }
        (look::Up::Dlss(..), None) => row("Upscaler", name, colour::PINK),
        (look::Up::Fsr(v), _) => {
            let provider = v
                .map(|v| format!(" \u{b7} {}.{}.{}", v[0], v[1], v[2]))
                .unwrap_or_default();
            row("Upscaler", format!("{name}{provider}"), colour::PINK)
        }
        (look::Up::Simple | look::Up::Other(_), _) => row("Upscaler", name, t),
        _ => row("Upscaler", name, m),
    };
    // Neural rendering works over the upscaler's picture: the pill's badge of
    // it ends the line (why it is off is in the F1 menu).
    if let (Line::Row(_, runs), Some((text, chip))) =
        (&mut upscaler, pill::neural_badge(pill::neural(&up), lang))
    {
        let ink = if chip == look::Chip::Warn {
            colour::WARN
        } else {
            colour::OK
        };
        runs.push((format!(" \u{b7} {text}"), ink));
    }
    picture.push(upscaler);
    let fg_text = match (fg.running.name(), &fg.off_reason) {
        (Some(name), _) => (name, colour::TEXT),
        (None, Some(r)) => (trf("off: {reason}", &[("reason", tr(r))]), colour::WARN),
        (None, None) => (tr("off").to_owned(), colour::TEXT),
    };
    let rt = if crate::rt::running() {
        tr("hardware")
    } else {
        tr("off")
    };
    picture.push(Line::Row(
        "Frame gen \u{b7} ray tracing".to_owned(),
        vec![fg_text, (format!(" \u{b7} {rt}"), t)],
    ));
    if !badges.is_empty() {
        let warn = badges.iter().any(|(_, k)| *k == look::Chip::Warn);
        picture.push(row(
            "Badge",
            badge_text(&badges),
            if warn { colour::WARN } else { t },
        ));
    }
    picture.push(row(
        "Draws \u{b7} dropped",
        format!("{} \u{b7} {:.0}", thousands(c[at::DRAWS]), c[at::DROPPED]),
        t,
    ));

    // Memory.
    let (vram, vram_budget) = (gb(used), gb(budget));
    let vram_ink = look::budget_colour(vram, vram_budget);
    let mut memory = vec![row(
        "VRAM",
        format!("{vram:.1} / {vram_budget:.1} GB"),
        vram_ink,
    )];
    if budget > 0 {
        let bar = if vram_ink == colour::TEXT {
            colour::VIOLET
        } else {
            vram_ink
        };
        memory.push(Line::Bar((vram / vram_budget) as f32, bar));
    }
    // What the game holds in the PC's memory (its working set): the figure
    // that fills a 16-32 GB PC. What it has reserved (private bytes) and the
    // PC memory the card reads stay in the details.
    memory.push(row("Game RAM", format!("{:.1} GB", gb(working)), t));
    if let Some([total, free, commit]) = facts::memory() {
        memory.push(row(
            "Free RAM",
            format!("{:.1} / {:.0} GB", gb(free), gb(total)),
            t,
        ));
        // What Windows can still promise (RAM and page file); under 2 GB the
        // game may be closed by it.
        memory.push(row(
            "RAM + page file left",
            format!("{:.1} GB", gb(commit)),
            if gb(commit) < 2.0 { colour::WARN } else { t },
        ));
    }

    // CPU and shaders.
    let mut cpu_lines = Vec::new();
    if let Some((ours, all)) = cpu {
        cpu_lines.push(row(
            "CPU game \u{b7} PC",
            format!("{:.0}% \u{b7} {:.0}%", ours * 100.0, all * 100.0),
            t,
        ));
    }
    cpu_lines.push(match crate::pipeline::compiling() {
        0 => row("Shaders", tr("ready").into(), colour::OK),
        n => row(
            "Shaders",
            trf("{n} compiling", &[("n", &n.to_string())]),
            colour::WARN,
        ),
    });

    history.push([
        fps as f32,
        cpu.map_or(0.0, |c| c.0 as f32 * 100.0),
        gb(working) as f32,
        vram as f32,
    ]);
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
        graph(
            3,
            "VRAM",
            colour::GRAPH,
            (budget > 0).then_some((0.0, vram_budget as f32)),
        ),
    ];

    let mut hardware = Vec::new();
    if let Some((name, threads)) = facts::processor() {
        hardware.push(format!(
            "{name} \u{b7} {}",
            trf("{n} threads", &[("n", &threads.to_string())])
        ));
    }
    let ram = facts::memory().map(|[total, ..]| format!("{:.0} GB RAM", gb(total)));
    let card = host
        .adapter_name()
        .map(|(name, mem)| format!("{name} {:.0} GB", gb(mem)));
    let line: Vec<String> = [ram, card].into_iter().flatten().collect();
    if !line.is_empty() {
        hardware.push(line.join(" \u{b7} "));
    }

    // Every other number.
    let mut details = vec![
        ("Frame".to_owned(), format!("{ms:.1} ms")),
        ("Longest".to_owned(), format!("{worst:.0} ms")),
        (
            "Submit busy".to_owned(),
            format!("{:.1} ms", c[at::WORKED] / 1e3),
        ),
        (
            "Idle behind us".to_owned(),
            format!("{:.1} ms", c[at::BEHIND] / 1e3),
        ),
        (
            "Copy back".to_owned(),
            format!("{:.1} ms", c[at::BACK_US] / 1e3),
        ),
        ("MB up".to_owned(), format!("{:.0}", c[at::UP_BYTES] / 1e6)),
        (
            "Back MB".to_owned(),
            format!("{:.0}", c[at::BACK_BYTES] / 1e6),
        ),
        ("Reserved RAM".to_owned(), format!("{:.1} GB", gb(private))),
        (
            "Shared with card".to_owned(),
            format!("{:.1} GB", gb(shared)),
        ),
    ];
    if DIAGNOSTICS {
        // Diagnostics builds only: the recorder's time and the pipeline waits
        // are measured there alone.
        details.insert(
            4,
            (
                "Recording".to_owned(),
                format!("{:.0} ms", c[at::RECORD_NS] / 1e6),
            ),
        );
        details.push((
            "Waits pipes".to_owned(),
            format!("{:.1} ms", c[at::PIPE_WAIT_US] / 1e3),
        ));
    }
    if per > 1 {
        details.push(("FG fps".to_owned(), format!("{:.1}", fps * f64::from(per))));
    }
    if let Some(s) = stalls {
        let tm = &s.times;
        details.extend([
            (
                "P50 \u{b7} P95".to_owned(),
                format!("{:.0} \u{b7} {:.0} ms", tm.p50, tm.p95),
            ),
            (
                "P99 \u{b7} max".to_owned(),
                format!("{:.0} \u{b7} {:.0} ms", tm.p99, tm.longest),
            ),
            (
                "Over 100 ms \u{b7} 1 s".to_owned(),
                format!("{} \u{b7} {}", tm.over_100, tm.over_1s),
            ),
            (
                "Pipes pending \u{b7} made/s".to_owned(),
                format!("{} \u{b7} {:.1}", s.queued, s.made_per_s),
            ),
            (
                "Commit left".to_owned(),
                format!("{:.1} GB", s.commit_left_gb),
            ),
        ]);
    }
    details.push(("This panel".to_owned(), format!("{cost:.0} us a frame")));
    details.push((
        "Painting it".to_owned(),
        format!("{paint:.1} ms, own thread"),
    ));

    PanelData {
        title: "Mandy".into(),
        build: format!("F3 \u{b7} {}", crate::host::build_name()),
        tiles,
        sections: vec![
            Section {
                title: tr("Picture").into(),
                lines: picture,
            },
            Section {
                title: tr("Memory").into(),
                lines: memory,
            },
            Section {
                title: tr("CPU and shaders").into(),
                lines: cpu_lines,
            },
        ],
        graphs,
        hardware,
        details,
        lang,
    }
}

/// While the panel shows: what the next numbers are counted from, and its
/// painter.
struct Shown {
    since: Instant,
    frames: u32,
    last: Instant,
    worst: f64,
    /// What gathering took since the last numbers.
    cost: Duration,
    before: Counters,
    /// What came between `before` and a frame line that came before the next
    /// numbers were due (the counters it took back to 0 lost it).
    carried: Counters,
    cpu: facts::Cpu,
    history: History,
    /// One more each time the panel shows: its painter shows only its own
    /// session's pictures.
    session: u64,
    to_paint: Sender<(PanelData, u32)>,
}

static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

/// Sessions of the panel so far.
static SESSIONS: AtomicU64 = AtomicU64::new(0);

/// How long the painting thread took to paint the last panel, µs.
static PAINT_US: AtomicU64 = AtomicU64::new(0);

/// One of the title's frames reached the host's present, while the panel
/// shows; `line`: the frame line is due right behind this call (its counters
/// go back to 0 then); `report`: the logged report comes with it (and takes
/// the diagnostics' counters back to 0 too).
pub(super) fn frame(line: bool, report: bool) {
    let began = Instant::now();
    let mut held = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    // The size is read again under the lock that hiding the panel takes: a
    // present that read it before F3 turned the panel off must not make a
    // painter anew.
    if super::perf::size() != Size::Medium {
        return;
    }
    let s = held.get_or_insert_with(|| {
        let mut cpu = facts::Cpu::default();
        // (The first CPU sample is the start of the shares.)
        let _ = cpu.sample();
        let session = SESSIONS.fetch_add(1, Ordering::Relaxed) + 1;
        Shown {
            since: began,
            frames: 0,
            last: began,
            worst: 0.0,
            cost: Duration::ZERO,
            before: Counters::now(),
            carried: Counters::default(),
            cpu,
            history: History::default(),
            session,
            to_paint: painter(session),
        }
    });
    s.frames += 1;
    s.worst = s
        .worst
        .max(began.saturating_duration_since(s.last).as_secs_f64() * 1e3);
    s.last = began;
    let elapsed = began.saturating_duration_since(s.since);
    if elapsed < EVERY && !(line && elapsed * 2 >= EVERY) {
        if line {
            // The numbers are not due yet: what the line (and the report)
            // is about to take back to 0 is kept for them.
            let counters = Counters::now();
            s.carried = s.carried.plus(counters.since(s.before));
            s.before = counters.after_line(report);
        }
        s.cost += began.elapsed();
        return;
    }
    let Some(host) = crate::host::host() else {
        return;
    };
    let frames = f64::from(s.frames);
    let counters = Counters::now();
    let c = std::mem::take(&mut s.carried)
        .plus(counters.since(s.before))
        .per(frames);
    s.before = if line {
        counters.after_line(report)
    } else {
        counters
    };
    let reading = Reading {
        ms: elapsed.as_secs_f64() * 1e3 / frames,
        worst: s.worst,
        cost: s.cost.as_secs_f64() * 1e6 / frames,
        paint: PAINT_US.load(Ordering::Relaxed) as f64 / 1e3,
        cpu: s.cpu.sample(),
        output: pill::output(),
    };
    let data = styled(&c, &reading, &mut s.history, host);
    let height = reading.output.1;
    if let Err(lost) = s.to_paint.send((data, height)) {
        // The painting thread is gone (it could not start, or a paint
        // panicked): a new one, at most once a sample.
        s.to_paint = painter(s.session);
        let _ = s.to_paint.send(lost.0);
    }
    (s.since, s.frames, s.worst) = (began, 0, 0.0);
    s.cost = began.elapsed();
}

/// F3 changed the size to `size`: the painter goes with the panel.
pub(super) fn sized(size: Size) {
    // Under the panel's lock, which the painting thread takes to show a
    // picture: what it paints for the size left is not shown after this.
    let mut held = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if size != Size::Medium {
        *held = None;
    }
}

/// Starts the painting thread of the panel's `session`; it ends when the
/// panel (the sender) goes.
fn painter(session: u64) -> Sender<(PanelData, u32)> {
    let (to, from) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("F3 panel painter".into())
        .spawn(move || paint_loop(from, session));
    to
}

fn paint_loop(from: Receiver<(PanelData, u32)>, session: u64) {
    let mut fonts = Type::new(Box::new(leonida_menu::gdi::GdiSmooth));
    while let Ok(mut job) = from.recv() {
        // Only the newest.
        while let Ok(newer) = from.try_recv() {
            job = newer;
        }
        let (data, height) = job;
        let began = Instant::now();
        let canvas = look::paint_panel(&data, height, &mut fonts);
        let strip = std::sync::Arc::new((
            canvas.w.max(0) as u32,
            canvas.h.max(0) as u32,
            pill::straight(&canvas.px),
        ));
        PAINT_US.store(began.elapsed().as_micros() as u64, Ordering::Relaxed);
        // Under the panel's lock, which a change of size takes: a picture
        // made as the panel is hidden is not shown after, nor in a later
        // session of it.
        let held = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
        if held.as_ref().is_some_and(|s| s.session == session)
            && super::perf::size() == Size::Medium
        {
            super::show_painted_in_corner(pill::shows(strip, height));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_that_went_back_to_nothing_count_from_there() {
        let (mut a, mut b) = (Counters::default(), Counters::default());
        (a.0[0], b.0[0]) = (10, 30);
        (a.0[1], b.0[1]) = (50, 20);
        let c = b.since(a).per(10.0);
        assert_eq!((c[0], c[1]), (2.0, 2.0));
    }

    #[test]
    fn what_came_before_an_early_frame_line_is_carried_to_the_numbers() {
        // Read at 10, the line comes at 25 and takes the counter back to 0;
        // the numbers are due at 7 after it: 15 + 7.
        let mut before = Counters::default();
        before.0[at::STOOD] = 10;
        let mut at_line = before;
        at_line.0[at::STOOD] = 25;
        let carried = Counters::default().plus(at_line.since(before));
        let after = at_line.after_line(false);
        let mut due = after;
        due.0[at::STOOD] = 7;
        assert_eq!(carried.plus(due.since(after)).0[at::STOOD], 22);
    }

    #[test]
    fn the_report_takes_the_diagnostics_counters_back_too() {
        // The frame line alone leaves the recorder's time and the pipeline
        // waits; the five-second report (`copystat::log`) takes them to 0.
        let second = Counters([7; COUNTERS]).after_line(false);
        let report = Counters([7; COUNTERS]).after_line(true);
        for i in [at::RECORD_NS, at::PIPE_WAIT_US] {
            assert_eq!((second.0[i], report.0[i]), (7, 0), "counter {i}");
        }
        for i in 0..COUNTERS {
            if RESET_BY_LINE[i] {
                assert_eq!(report.0[i], 0, "counter {i}");
            }
        }
        assert_eq!(report.0[at::WORKED], 7);
    }

    #[test]
    fn what_came_before_an_early_report_is_carried_to_the_numbers() {
        // Waits read at 10, the report comes at 25 and takes them to 0; the
        // numbers are due at 30 after it: 15 + 30 (not 15 + 5, as if they had
        // grown on from 25).
        let mut before = Counters::default();
        before.0[at::PIPE_WAIT_US] = 10;
        let mut at_report = before;
        at_report.0[at::PIPE_WAIT_US] = 25;
        let carried = Counters::default().plus(at_report.since(before));
        let after = at_report.after_line(true);
        let mut due = after;
        due.0[at::PIPE_WAIT_US] = 30;
        assert_eq!(carried.plus(due.since(after)).0[at::PIPE_WAIT_US], 45);
    }

    #[test]
    fn after_the_frame_line_its_counters_start_from_nothing() {
        let after = Counters([7; COUNTERS]).after_line(false);
        for i in 0..COUNTERS {
            assert_eq!(
                after.0[i],
                if RESET_BY_LINE[i] { 0 } else { 7 },
                "counter {i}"
            );
        }
        // The submitting thread's work and the draws run grow for the whole
        // run: the line does not take them back.
        assert!(!RESET_BY_LINE[at::WORKED] && !RESET_BY_LINE[at::DRAWS]);
        // A counter the line took back, read again later, counts from 0.
        let mut later = after;
        later.0[at::STOOD] = 5;
        assert_eq!(later.since(after).0[at::STOOD], 5);
    }

    #[test]
    fn thousands_are_separated() {
        assert_eq!(thousands(0.0), "0");
        assert_eq!(thousands(999.0), "999");
        assert_eq!(thousands(1000.0), "1,000");
        assert_eq!(thousands(1_234_567.4), "1,234,567");
    }

    #[test]
    fn dlss_modes_are_named_by_their_value() {
        assert_eq!(dlss_mode_name(5), "DLAA");
        assert_eq!(dlss_mode_name(2), tr("Quality"));
        assert_eq!(dlss_mode_name(1), tr("Balanced"));
        assert_eq!(dlss_mode_name(0), tr("Performance"));
        assert_eq!(dlss_mode_name(3), tr("Ultra performance"));
    }

    #[test]
    fn the_panel_stands_where_the_launchers_look_puts_it() {
        assert_eq!(margin(1080), 28);
        assert_eq!(margin(2160), 56);
    }
}
