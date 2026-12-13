//! The census of the card's time (`LEONIDA_CARD_TIMES_FILE`, with
//! `LEONIDA_CARD_TIMES` on; [`super::census()`]): what the sums by kind
//! (`super::report`) leave undivided, divided.
//!
//! - The file ([`tsv`], [`write`]): at each report a line `#`, the time in
//!   ms since 1970, the frames, the graphics and compute queues' sums in ms
//!   a frame; then every kind of both queues, the heaviest first, as the
//!   list of the heaviest forty has them (ms a frame, stretches a frame,
//!   longest stretch in ms, name), tab-separated. The names hold program
//!   hashes: the file stays on the machine.
//! - Three lines at info per queue ([`lines`]), with no program named: the
//!   queue's time by the command that made it ([`Type`]: a pipeline's kind
//!   by what was noted as its name was made, [`noted`]; the layer's and the
//!   census's own marks by their names), the time between lists with the
//!   lists' read-backs of their timestamps taken out, the ray-query
//!   programs summed, and how many kinds make half, four fifths and
//!   nineteen twentieths of the queue's time ([`curve`]); the same time by
//!   the title's render phase it was recorded in ([`Phased`]); and whether
//!   the parts add up to the time the queue's timestamps span ([`AddUp`]).

use super::{Mark, PROBE_EVERY, Sum};
use std::collections::HashMap;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a kind of work is, by the command that made it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Type {
    /// Draws of a pipeline with a mesh stage.
    MeshDraws,
    /// Draws of a pipeline with a vertex stage.
    VertexDraws,
    /// Dispatches of a compute pipeline.
    Dispatches,
    /// The title's copies and resolves on the card ([`super::COPIES`]).
    Copies,
    /// The title's clears of targets and depth ([`super::CLEARS`]).
    Clears,
    /// The layer's ray-tracing structure builds and the position copies
    /// they read (`crate::rt`).
    Builds,
    /// The rest of the layer's own work: DLSS, FSR, frame generation's
    /// inputs, the layer's own lists.
    Layer,
    /// What the title records before its first draw or dispatch in a list
    /// and behind its upscaler dispatch, and any kind not known otherwise.
    Other,
}

impl Type {
    const ALL: [Type; 8] = [
        Type::MeshDraws,
        Type::VertexDraws,
        Type::Dispatches,
        Type::Copies,
        Type::Clears,
        Type::Builds,
        Type::Layer,
        Type::Other,
    ];

    fn label(self) -> &'static str {
        match self {
            Type::MeshDraws => "mesh draws",
            Type::VertexDraws => "vertex draws",
            Type::Dispatches => "dispatches",
            Type::Copies => "the title's copies",
            Type::Clears => "the title's clears",
            Type::Builds => "ray-tracing structure builds",
            Type::Layer => "the layer's own work (DLSS among it)",
            Type::Other => "other title work (list starts, work behind the upscaler)",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Type::MeshDraws => "mesh draws",
            Type::VertexDraws => "vertex draws",
            Type::Dispatches => "dispatches",
            Type::Copies => "copies",
            Type::Clears => "clears",
            Type::Builds => "RT builds",
            Type::Layer => "layer",
            Type::Other => "other",
        }
    }
}

/// A pipeline's kind of work: its [`Type`], and whether one of its
/// programs traces rays by a host ray query.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Pipeline {
    pub(super) ty: Type,
    pub(super) rays: bool,
}

impl Pipeline {
    /// A compute pipeline's (dispatches), a mesh pipeline's or another
    /// graphics pipeline's (vertex draws); `rays`: a program of it queries
    /// a host ray-tracing structure.
    pub(super) fn of(compute: bool, mesh: bool, rays: bool) -> Pipeline {
        let ty = if compute {
            Type::Dispatches
        } else if mesh {
            Type::MeshDraws
        } else {
            Type::VertexDraws
        };
        Pipeline { ty, rays }
    }
}

/// The pipelines' kinds of work by the names their work goes under, noted
/// as the names are made (`super::pipeline`).
static PIPELINES: Mutex<Option<HashMap<&'static str, Pipeline>>> = Mutex::new(None);

/// The work of a pipeline goes under `name`.
pub(super) fn noted(name: &'static str, pipeline: Pipeline) {
    PIPELINES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(name, pipeline);
}

/// What [`noted`] noted so far.
pub(super) fn pipelines() -> HashMap<&'static str, Pipeline> {
    PIPELINES.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

/// What the names of the layer's own work start with.
const LAYER: &str = "layer: ";

/// The type of the kind named `name`: a pipeline's as [`noted`]
/// (`pipelines`), else by the names of the census's and the layer's own
/// marks; anything else (the list start, the title's work behind its
/// upscaler) is other title work. A pipeline's name is never read for its
/// stages: a program's name from `LEONIDA_SHADER_NAMES` may say anything.
pub(super) fn classify(name: &str, pipelines: &HashMap<&'static str, Pipeline>) -> Pipeline {
    if let Some(&pipeline) = pipelines.get(name) {
        return pipeline;
    }
    let ty = match name {
        super::COPIES => Type::Copies,
        super::CLEARS => Type::Clears,
        crate::rt::CARD_BUILDS | crate::rt::CARD_POSITION_COPIES => Type::Builds,
        _ if name.starts_with(LAYER) => Type::Layer,
        _ => Type::Other,
    };
    Pipeline { ty, rays: false }
}

/// The stretches of landed lists by the title's render phase they were
/// recorded in (`None`: none named) and by their mark's name.
pub(super) type Phased = HashMap<Option<&'static str>, HashMap<String, Sum>>;

/// Adds a landed list's stretches to `phased`, as `super::sum_into` adds
/// them to the sums by name.
pub(super) fn add_phased(phased: &mut Phased, marks: &[Mark], t: &[u64]) {
    for (k, mark) in marks.iter().enumerate() {
        let ticks = t[k + 1].saturating_sub(t[k]);
        let names = phased.entry(mark.scope).or_default();
        let s = match names.get_mut(mark.name.as_ref()) {
            Some(s) => s,
            None => names.entry(mark.name.as_ref().to_owned()).or_default(),
        };
        s.stretches += 1;
        s.ticks += ticks;
        s.longest = s.longest.max(ticks);
    }
}

/// The shares of a queue's time [`curve`] counts kinds for, in percent.
const SHARES: [u128; 3] = [50, 80, 95];

/// How many of the kinds whose times are `ticks` make 50, 80 and 95 % of
/// their sum, the heaviest first (a kind that reaches a share exactly
/// counts); none for a sum of 0.
pub(super) fn curve(ticks: &[u64]) -> [usize; 3] {
    let mut sorted = ticks.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let total: u128 = sorted.iter().map(|&t| u128::from(t)).sum();
    SHARES.map(|share| {
        if total == 0 {
            return 0;
        }
        let mut run = 0u128;
        for (k, &t) in sorted.iter().enumerate() {
            run += u128::from(t);
            if run * 100 >= total * share {
                return k + 1;
            }
        }
        sorted.len()
    })
}

/// The sums add up within this much of the time the queue spans.
pub(super) const TOLERANCE_PERCENT: f64 = 1.0;

/// The check that the parts of a queue's time add up to the time its
/// timestamps span (`super::Gaps::elapsed`). Every stretch of a list is
/// between two of its timestamps, and the time from one list's end to the
/// next one's start is between lists, the read-backs of the lists that did
/// not measure theirs in it; a list that measured its read-back ends behind
/// it (`super::span_of`), so the measured read-backs are the third part.
/// What makes the parts more than the time spanned: lists of one queue that
/// overlap, a list landed after a later one's report (its time counted
/// once between lists and again as its kinds), timestamps out of order.
pub(super) struct AddUp {
    pub(super) parts: u64,
    pub(super) elapsed: u64,
}

impl AddUp {
    pub(super) fn new(kinds: u64, between: u64, measured: u64, elapsed: u64) -> AddUp {
        AddUp { parts: kinds + between + measured, elapsed }
    }

    /// The parts less the time spanned, in percent of it.
    fn percent(&self) -> f64 {
        let difference = self.parts as f64 - self.elapsed as f64;
        if self.elapsed == 0 {
            if self.parts == 0 { 0.0 } else { f64::INFINITY }
        } else {
            difference * 100.0 / self.elapsed as f64
        }
    }

    /// Within [`TOLERANCE_PERCENT`] of the time spanned, either way.
    pub(super) fn holds(&self) -> bool {
        self.parts.abs_diff(self.elapsed) as f64 * 100.0 <= TOLERANCE_PERCENT * self.elapsed as f64
    }
}

/// The file's text for one report: the head line and `rows` (ms a frame,
/// stretches a frame, longest stretch in ms, name) in their order, a tab
/// or a line break in a name made a space.
pub(super) fn tsv(unix_ms: u128, frames: f64, queues: [f64; 2], rows: &[(f64, f64, f64, String)]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(80 * (rows.len() + 1));
    let _ = writeln!(text, "#\t{unix_ms}\t{frames:.0}\t{:.4}\t{:.4}", queues[0], queues[1]);
    for (ms, stretches, longest, name) in rows {
        let name: String = name.chars().map(|c| if matches!(c, '\t' | '\n' | '\r') { ' ' } else { c }).collect();
        let _ = writeln!(text, "{ms:.4}\t{stretches:.3}\t{longest:.4}\t{name}");
    }
    text
}

/// Adds `text` to the file at `path`, made if it is not there.
pub(super) fn append(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    std::fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(text.as_bytes())
}

/// [`append`] on a thread of its own, off the thread that reports; the
/// first failure is said once.
pub(super) fn write(path: &'static std::path::Path, text: String) {
    static ONE: Mutex<()> = Mutex::new(());
    let spawned = std::thread::Builder::new().name("card time census".to_owned()).spawn(move || {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(error) = append(path, &text) {
            not_written(path, &error);
        }
    });
    if let Err(error) = spawned {
        not_written(path, &error);
    }
}

fn not_written(path: &std::path::Path, error: &std::io::Error) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        tracing::warn!(%error, "the card's time census: its file {} could not be written (said once)", path.display());
    }
}

/// One host queue's sums at a report, for [`lines`]: the queue, its
/// clock's ticks a second, the sums by kind and by phase, all the time
/// between lists, the time its lists span and the read-backs measured.
pub(super) struct Queue<'a> {
    pub(super) queue: usize,
    pub(super) hz: u64,
    pub(super) sums: &'a HashMap<String, Sum>,
    pub(super) phased: Option<&'a Phased>,
    pub(super) between: Sum,
    pub(super) elapsed: u64,
    pub(super) measured: Sum,
}

/// The heaviest kinds the census sets apart from the others: as many as
/// the heaviest list of the report names.
const TOP: usize = 40;

/// What the phase line says when no work was recorded inside a phase.
const NONE_NAMED: &str = " (no work was recorded inside a named phase: the hook on the title's phase calls has no entry \
                          for this build, or the title called none)";

/// The census's lines for one host queue, over `frames` frames: by type,
/// by phase, and whether the parts add up. No program is named in them.
pub(super) fn lines(q: &Queue, frames: f64, pipelines: &HashMap<&'static str, Pipeline>) -> Vec<String> {
    let ms = |ticks: u64| ticks as f64 * 1e3 / q.hz.max(1) as f64 / frames;
    let per_frame = |n: u64| n as f64 / frames;
    let which = ["graphics queue", "compute queue"][q.queue.min(1)];
    let mut types = [(Sum::default(), 0usize); 8];
    let (mut rays, mut ray_kinds) = (0u64, 0usize);
    let mut ticks: Vec<u64> = Vec::with_capacity(q.sums.len());
    for (name, s) in q.sums {
        let pipeline = classify(name, pipelines);
        let (sum, kinds) = &mut types[pipeline.ty as usize];
        sum.ticks += s.ticks;
        sum.stretches += s.stretches;
        *kinds += 1;
        if pipeline.rays {
            rays += s.ticks;
            ray_kinds += 1;
        }
        ticks.push(s.ticks);
    }
    let (n, total) = (ticks.len(), ticks.iter().sum::<u64>());
    let [half, most, nearly] = curve(&ticks);
    ticks.sort_unstable_by(|a, b| b.cmp(a));
    let top: u64 = ticks.iter().take(TOP).sum();
    // All the lists' read-backs, by those measured; the measured ones are
    // behind their lists' ends, the others in the time between lists.
    let read_backs = q.measured.ticks * PROBE_EVERY;
    let between = q.between.ticks.saturating_sub(read_backs - q.measured.ticks);
    let by_type: Vec<String> = Type::ALL
        .iter()
        .map(|&t| {
            let (s, kinds) = types[t as usize];
            format!("{} {:.3} ms ({kinds} kinds, {:.1} stretches)", t.label(), ms(s.ticks), per_frame(s.stretches))
        })
        .collect();
    let first = format!(
        "the card's time census (LEONIDA_CARD_TIMES_FILE), {which}, per frame over {frames:.0} frames: {:.3} ms in {n} kinds; \
         by the command that made them: {}; between lists {:.3} ms ({:.1} stretches) with the lists' read-backs of their \
         timestamps taken out, the read-backs {:.3} ms (scaled from one in {PROBE_EVERY} measured); ray-query programs \
         {:.3} ms in {ray_kinds} kinds (in their types above too); the kinds that make 50 / 80 / 95 % of the queue's time: \
         {half} / {most} / {nearly} of {n}; the heaviest {} {:.3} ms, the other {} {:.3} ms",
        ms(total),
        by_type.join(", "),
        ms(between),
        per_frame(q.between.stretches),
        ms(read_backs),
        ms(rays),
        n.min(TOP),
        ms(top),
        n.saturating_sub(TOP),
        ms(total - top),
    );
    let second = match q.phased {
        None => format!("the card's time census by the title's render phase the work was recorded in, {which}: nothing summed"),
        Some(phased) => {
            let mut rows: Vec<(Option<&str>, u64, [u64; 8])> = phased
                .iter()
                .map(|(&phase, names)| {
                    let mut by = [0u64; 8];
                    for (name, s) in names {
                        by[classify(name, pipelines).ty as usize] += s.ticks;
                    }
                    (phase, by.iter().sum(), by)
                })
                .collect();
            rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let named = rows.iter().any(|r| r.0.is_some());
            let rows: Vec<String> = rows
                .iter()
                .map(|(phase, all, by)| {
                    let parts: Vec<String> = Type::ALL
                        .iter()
                        .filter(|&&t| by[t as usize] > 0)
                        .map(|&t| format!("{} {:.3}", t.short(), ms(by[t as usize])))
                        .collect();
                    format!("{} {:.3} ms ({})", phase.unwrap_or("phase unknown"), ms(*all), parts.join(", "))
                })
                .collect();
            format!(
                "the card's time census by the title's render phase the work was recorded in, {which}, ms a frame over \
                 {frames:.0} frames{}: {}",
                if named { "" } else { NONE_NAMED },
                rows.join("; ")
            )
        }
    };
    let add = AddUp::new(total, q.between.ticks, q.measured.ticks, q.elapsed);
    let third = format!(
        "the card's time census, do the parts add up? {which}, per frame over {frames:.0} frames: kinds {:.3} + between lists \
         {:.3} + the measured read-backs behind their lists' last timestamps {:.3} = {:.3} ms, against {:.3} ms that the \
         queue's timestamps span (from where the lists before reached, or the first list's start, to the furthest list's \
         end): {:+.3} ms ({:+.2} %): {}",
        ms(total),
        ms(q.between.ticks),
        ms(q.measured.ticks),
        ms(add.parts),
        ms(add.elapsed),
        (add.parts as f64 - add.elapsed as f64) * 1e3 / q.hz.max(1) as f64 / frames,
        add.percent(),
        if add.holds() {
            format!("they add up (within {TOLERANCE_PERCENT} %)")
        } else {
            format!("they do NOT add up (more than {TOLERANCE_PERCENT} % apart)")
        },
    );
    vec![first, second, third]
}

#[cfg(test)]
mod tests {
    use super::super::{AFTER_UPSCALER, CLEARS, COPIES, START, Sending, Span, Spans, between_in, span_of, sum_into};
    use super::*;
    use std::borrow::Cow;

    fn sum(stretches: u64, ticks: u64) -> Sum {
        Sum { stretches, ticks, longest: ticks / stretches.max(1) }
    }

    #[test]
    fn the_file_holds_a_head_line_then_every_kind_on_a_line_of_its_own() {
        let rows = vec![
            (1.5, 2.0, 1.0, "draws: mesh aa + pixel bb".to_owned()),
            (0.25, 0.5, 0.5, "between lists".to_owned()),
            (0.00004, 0.01, 0.00012, "cc (compute queue)".to_owned()),
        ];
        let text = tsv(1_765_000_000_123, 120.0, [40.875, 0.5], &rows);
        assert_eq!(
            text,
            "#\t1765000000123\t120\t40.8750\t0.5000\n\
             1.5000\t2.000\t1.0000\tdraws: mesh aa + pixel bb\n\
             0.2500\t0.500\t0.5000\tbetween lists\n\
             0.0000\t0.010\t0.0001\tcc (compute queue)\n"
        );
    }

    #[test]
    fn a_name_with_a_tab_or_a_line_break_stays_one_line_of_four_columns() {
        let text = tsv(1, 1.0, [0.0, 0.0], &[(1.0, 1.0, 1.0, "a\tb\nc\rd".to_owned())]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines, ["#\t1\t1\t0.0000\t0.0000", "1.0000\t1.000\t1.0000\ta b c d"]);
    }

    #[test]
    fn the_file_is_made_at_the_first_report_and_added_to_at_each_next() {
        let dir = std::env::temp_dir().join(format!("leonida-census-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kinds.tsv");
        let _ = std::fs::remove_file(&path);
        append(&path, "#\t1\t1\t0.0000\t0.0000\n").unwrap();
        append(&path, "#\t2\t1\t0.0000\t0.0000\n").unwrap();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(text, "#\t1\t1\t0.0000\t0.0000\n#\t2\t1\t0.0000\t0.0000\n");
    }

    #[test]
    fn kinds_are_typed_by_their_pipeline_or_by_the_names_of_the_layers_and_the_census_marks() {
        let mesh = "draws: mesh m1 + pixel p1";
        let vertex = "draws: vertex v1 + pixel p2";
        let traced = "compute c1";
        let pipelines: HashMap<&'static str, Pipeline> = [
            (mesh, Pipeline::of(false, true, false)),
            (vertex, Pipeline::of(false, false, true)),
            (traced, Pipeline::of(true, false, true)),
        ]
        .into_iter()
        .collect();
        let t = |name: &str| classify(name, &pipelines);
        assert_eq!(t(mesh), Pipeline { ty: Type::MeshDraws, rays: false });
        assert_eq!(t(vertex), Pipeline { ty: Type::VertexDraws, rays: true });
        assert_eq!(t(traced), Pipeline { ty: Type::Dispatches, rays: true });
        // A compute pipeline is dispatches whatever else it says.
        assert_eq!(Pipeline::of(true, true, false).ty, Type::Dispatches);
        assert_eq!(t(COPIES).ty, Type::Copies);
        assert_eq!(t(CLEARS).ty, Type::Clears);
        assert_eq!(t(crate::rt::CARD_BUILDS).ty, Type::Builds);
        assert_eq!(t(crate::rt::CARD_POSITION_COPIES).ty, Type::Builds);
        assert_eq!(t(crate::dlss::CARD_UPSCALING).ty, Type::Layer);
        assert_eq!(t("layer: the present's copy").ty, Type::Layer);
        assert_eq!(t(START).ty, Type::Other);
        assert_eq!(t(AFTER_UPSCALER).ty, Type::Other);
        // A pipeline's name not noted is not guessed from its text.
        assert_eq!(t("draws: mesh m9 + pixel p9"), Pipeline { ty: Type::Other, rays: false });
        // No name of the layer's or the census's is the name of another type.
        assert!(!pipelines.contains_key(COPIES));
    }

    #[test]
    fn the_curve_counts_the_heaviest_kinds_that_make_half_four_fifths_and_nineteen_twentieths() {
        // 50; 50 + 30 = 80; 50 + 30 + 10 + 5 = 95 (of 100).
        assert_eq!(curve(&[5, 30, 1, 50, 10, 4]), [1, 2, 4]);
        // A share reached exactly by a kind counts that kind.
        assert_eq!(curve(&[50, 50]), [1, 2, 2]);
        assert_eq!(curve(&[1, 1, 1, 1]), [2, 4, 4]);
        assert_eq!(curve(&[]), [0, 0, 0]);
        assert_eq!(curve(&[0, 0]), [0, 0, 0]);
    }

    #[test]
    fn each_stretch_goes_to_the_phase_it_was_recorded_in() {
        let gbuffer = Some("phase 35: g-buffer");
        let mark = |scope, name: &'static str| Mark { scope, name: Cow::Borrowed(name) };
        let marks = [mark(gbuffer, "a"), mark(gbuffer, "b"), mark(None, "a")];
        let mut phased = Phased::new();
        add_phased(&mut phased, &marks, &[0, 10, 30, 60]);
        add_phased(&mut phased, &marks[..1], &[100, 105]);
        let got = |phase: Option<&'static str>, name: &str| phased.get(&phase).and_then(|n| n.get(name)).map(|s| (s.stretches, s.ticks, s.longest));
        assert_eq!(got(gbuffer, "a"), Some((2, 15, 10)));
        assert_eq!(got(gbuffer, "b"), Some((1, 20, 20)));
        assert_eq!(got(None, "a"), Some((1, 30, 30)));
        assert_eq!(got(None, "b"), None);
    }

    /// A list landing as `super::super::landed_on` lands one: its stretches
    /// into `sums`, its span into `spans`, a measured read-back into `read`.
    fn land(
        sums: &mut HashMap<String, Sum>,
        spans: &mut Spans,
        read: &mut Sum,
        names: &[&'static str],
        t: &[u64],
        probed: bool,
        submission: u64,
    ) {
        let marks: Vec<Mark> = names.iter().map(|n| Mark { scope: None, name: Cow::Borrowed(*n) }).collect();
        let closed = marks.len() + 1;
        assert_eq!(t.len(), closed + usize::from(probed));
        sum_into(sums, &marks, t);
        let sent = Sending { submission, clock: 0, behind: 0 };
        let (span, measured) = span_of(t, closed, probed, sent, marks[marks.len() - 1].name.clone());
        if let Some(measured) = measured {
            read.add(measured);
        }
        spans.spans.push(span);
    }

    fn total(sums: &HashMap<String, Sum>) -> u64 {
        sums.values().map(|s| s.ticks).sum()
    }

    #[test]
    fn the_kinds_the_time_between_lists_and_the_measured_read_backs_add_up_to_the_time_the_queue_spans() {
        let mut spans = Spans { spans: Vec::new(), reach: 0, last: Cow::Borrowed(""), submission: 0 };
        let (mut sums, mut read) = (HashMap::new(), Sum::default());
        // Three lists of two submissions; the second's close measured its
        // read-back (40 ticks behind its last timestamp).
        land(&mut sums, &mut spans, &mut read, &["a", "b"], &[100, 400, 1000], false, 1);
        land(&mut sums, &mut spans, &mut read, &["c"], &[1500, 2500, 2540], true, 1);
        land(&mut sums, &mut spans, &mut read, &["a"], &[3000, 3700], false, 2);
        let gaps = between_in(&mut spans, 1000);
        assert_eq!((total(&sums), gaps.all.ticks, read.ticks), (2600, 960, 40));
        // The first report spans from the first list's start.
        assert_eq!(gaps.elapsed, 3600);
        let add = AddUp::new(total(&sums), gaps.all.ticks, read.ticks, gaps.elapsed);
        assert_eq!((add.parts, add.elapsed), (3600, 3600));
        assert!(add.holds());

        // The next report spans from where the last one's lists reached.
        let (mut sums, mut read) = (HashMap::new(), Sum::default());
        land(&mut sums, &mut spans, &mut read, &["d"], &[4000, 4100], false, 3);
        let gaps = between_in(&mut spans, 1000);
        assert_eq!((total(&sums), gaps.all.ticks, gaps.elapsed), (100, 300, 400));
        assert!(AddUp::new(total(&sums), gaps.all.ticks, read.ticks, gaps.elapsed).holds());

        // A list that lands after a report took the time it ran in as time
        // between lists is counted twice: the parts no longer add up.
        let (mut sums, mut read) = (HashMap::new(), Sum::default());
        land(&mut sums, &mut spans, &mut read, &["e"], &[3800, 3900], false, 4);
        let gaps = between_in(&mut spans, 1000);
        assert_eq!((total(&sums), gaps.all.ticks, gaps.elapsed), (100, 0, 0));
        assert!(!AddUp::new(total(&sums), gaps.all.ticks, read.ticks, gaps.elapsed).holds());
    }

    #[test]
    fn the_parts_add_up_within_one_percent_of_the_time_spanned_either_way() {
        assert_eq!(TOLERANCE_PERCENT, 1.0);
        assert!(AddUp::new(900, 100, 10, 1000).holds());
        assert!(!AddUp::new(900, 100, 11, 1000).holds());
        assert!(AddUp::new(890, 100, 0, 1000).holds());
        assert!(!AddUp::new(889, 100, 0, 1000).holds());
        // Nothing landed: nothing to add up.
        assert!(AddUp::new(0, 0, 0, 0).holds());
        assert!(!AddUp::new(1, 0, 0, 0).holds());
    }

    #[test]
    fn the_census_lines_sum_by_type_by_phase_and_the_ray_queries_and_name_no_program() {
        let mesh = "draws: mesh 0123456789abcdef + pixel fedcba9876543210";
        let traced = "compute 00112233aabbccdd";
        let plain = "compute 99887766554433ff";
        let hashes = ["0123456789abcdef", "fedcba9876543210", "00112233aabbccdd", "99887766554433ff"];
        let pipelines: HashMap<&'static str, Pipeline> = [
            (mesh, Pipeline::of(false, true, false)),
            (traced, Pipeline::of(true, false, true)),
            (plain, Pipeline::of(true, false, false)),
        ]
        .into_iter()
        .collect();
        // A tick a microsecond, two frames: 12,000 ticks are 6 ms a frame.
        let kinds = [
            (mesh, sum(4, 8000)),
            (traced, sum(2, 1000)),
            (plain, sum(2, 600)),
            (COPIES, sum(2, 200)),
            (crate::dlss::CARD_UPSCALING, sum(2, 2000)),
            (START, sum(2, 200)),
        ];
        let sums: HashMap<String, Sum> = kinds.iter().map(|(n, s)| ((*n).to_owned(), *s)).collect();
        let mut phased = Phased::new();
        phased.insert(Some("phase 35: g-buffer"), [(mesh.to_owned(), sum(4, 8000))].into_iter().collect());
        phased.insert(None, kinds[1..].iter().map(|(n, s)| ((*n).to_owned(), *s)).collect());
        // Between lists 900 ticks; one read-back in eight measured at 20, so
        // 160 for all of them, 140 of which are in the time between lists.
        let q = Queue {
            queue: 0,
            hz: 1_000_000,
            sums: &sums,
            phased: Some(&phased),
            between: sum(4, 900),
            elapsed: 12_000 + 900 + 20,
            measured: sum(1, 20),
        };
        let lines = lines(&q, 2.0, &pipelines);
        assert_eq!(lines.len(), 3, "{lines:#?}");
        for line in &lines {
            for hash in hashes {
                assert!(!line.contains(hash), "{line}");
            }
        }
        let has = |i: usize, text: &str| assert!(lines[i].contains(text), "line {i} has no {text:?}: {}", lines[i]);
        has(0, "graphics queue, per frame over 2 frames: 6.000 ms in 6 kinds");
        has(0, "mesh draws 4.000 ms (1 kinds, 2.0 stretches)");
        has(0, "vertex draws 0.000 ms (0 kinds, 0.0 stretches)");
        has(0, "dispatches 0.800 ms (2 kinds, 2.0 stretches)");
        has(0, "the title's copies 0.100 ms (1 kinds, 1.0 stretches)");
        has(0, "the layer's own work (DLSS among it) 1.000 ms (1 kinds, 1.0 stretches)");
        has(0, "between lists 0.380 ms (2.0 stretches) with the lists' read-backs of their timestamps taken out, the read-backs 0.080 ms");
        has(0, "ray-query programs 0.500 ms in 1 kinds");
        has(0, "the kinds that make 50 / 80 / 95 % of the queue's time: 1 / 2 / 4 of 6");
        has(1, "phase 35: g-buffer 4.000 ms (mesh draws 4.000)");
        has(1, "phase unknown 2.000 ms (dispatches 0.800, copies 0.100, layer 1.000, other 0.100)");
        has(2, "kinds 6.000 + between lists 0.450 + the measured read-backs behind their lists' last timestamps 0.010 = 6.460 ms, against 6.460 ms");
        has(2, "they add up");
    }

    #[test]
    fn without_a_named_phase_the_phase_line_says_why_and_that_all_is_phase_unknown() {
        let sums: HashMap<String, Sum> = [(START.to_owned(), sum(1, 1000))].into_iter().collect();
        let phased: Phased = [(None, sums.clone())].into_iter().collect();
        let q = Queue { queue: 1, hz: 1000, sums: &sums, phased: Some(&phased), between: Sum::default(), elapsed: 1000, measured: Sum::default() };
        let lines = lines(&q, 1.0, &HashMap::new());
        assert!(lines[0].contains("compute queue"), "{}", lines[0]);
        assert!(lines[1].contains("no work was recorded inside a named phase"), "{}", lines[1]);
        assert!(lines[1].contains("phase unknown 1000.000 ms"), "{}", lines[1]);
    }

    #[test]
    fn the_span_of_a_list_ends_behind_a_measured_read_back() {
        let sent = Sending::default();
        let (span, read) = span_of(&[10, 20, 30], 3, false, sent, Cow::Borrowed("x"));
        assert_eq!((span.start, span.end, read), (10, 30, None));
        let (span, read) = span_of(&[10, 20, 30, 34], 3, true, sent, Cow::Borrowed("x"));
        assert_eq!((span.start, span.end, read), (10, 34, Some(4)));
        let _: &Span = &span;
    }
}
