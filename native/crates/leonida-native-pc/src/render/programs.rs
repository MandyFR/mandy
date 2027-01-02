//! The pipelines of the engine's pipeline objects ([`super::pipelines`] has them by description).
//!
//! The engine draws with an object of its device's; what it described when it created the object was written down then
//! ([`super::device::described`]). An object's address is used again when it is gone, so the description decides: another one at the same address
//! is another pipeline.
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use super::ahead::{Drawn, Wanted, may_fade};
use super::card::{self, Radeon};
use super::created;
use super::desc::{Pipeline, Stage};
use super::fast::Map;
use super::leave_out::LeaveOut;
use super::light;
use super::list_bias;
use super::pipelines::{KEPT, Made, Pipelines};
use super::slow::{self, On};
use super::submit::lock;

/// So many of the pipelines that will never be there are named in every line of the log.
const NAMED: usize = 3;

/// After so many turns what was drawn with in them is written down ([`Drawn::lately`]).
const LATELY: u32 = 120;

/// Waits up to `most` with `wait`, which says whether the state is there: whether it is by then. One that `failed` never will be, and nobody waits on for
/// it. (What the driver compiles behind the game is not held back meanwhile: [`super::driver_aside`].)
fn comes(most: Duration, wait: impl Fn(Duration) -> bool, failed: impl Fn() -> bool) -> bool {
    super::driver_aside::while_waiting(most, |most| wait(most) || failed()) && !failed()
}

/// What the engine's object stands for.
pub(crate) struct Program {
    of: Pipeline,
    /// The engine's words for it.
    words: Arc<[u8]>,
    /// As drawn as a rule, and the form that leaves out pixels of each four ([`super::engine::quad_pixels`]).
    whole: Arc<Made>,
    quad: OnceLock<Arc<Made>>,
    /// The raw form of a dispatch behind the reflections ([`super::rr::raw`]).
    raw: Option<Arc<Made>>,
    pub(crate) samples: u32,
    pub(crate) sample_mask: u32,
    /// Its depth bias, where the list is to set that ([`list_bias`]).
    pub(super) bias: Option<list_bias::Bias>,
    /// Which of the passes a player can leave out it is of ([`light::part_of`]).
    light: u8,
    /// One of its programs is among those somebody has left out ([`leave_out`](super::leave_out)).
    unwanted: bool,
    /// We leave its pixel program out on this card ([`pipelines::on_purpose`](super::pipelines::on_purpose)).
    on_purpose: bool,
    /// What of ours follows it while rays find nothing.
    pub(crate) role: Option<super::recorder::estimate::Role>,
    /// It adds to what the dispatch right before it has cleared ([`adds_up`]).
    pub(crate) adds_up: bool,
    /// Its dispatches are held to what a card may be given ([`super::runaway`]).
    pub(crate) bounded: bool,
    /// Its dispatches of too many groups in y are folded into z ([`super::folded`]).
    pub(crate) folds: bool,
    /// The calls it makes are held to limits ([`super::hits`]).
    pub(crate) makes_calls: bool,
    /// Each of its dispatches stands between two full barriers ([`super::rays::far`]).
    pub(crate) alone: bool,
    /// Whether its draws wait for the ones before them ([`in_turn`]).
    pub(crate) in_turn: InTurn,
    /// Its dispatches are left out while what they fill stands ([`super::again`]).
    pub(super) fills: Option<&'static super::again::Fills>,
}

/// The program that adds up how much of the picture is how bright, from which the exposure is measured. The engine clears its two buffers with one dispatch
/// and adds to them with the next, and says no barrier between the two. A console runs them one behind the other all the same; Direct3D promises that
/// on no card. Where they ran side by side the exposure ran away, and everything but the interface was white, mostly from a cut of the camera on. So a
/// wait stands there on every card, as in the usual engine. (It was seen on Intel's.)
const ADDS_UP: u64 = 0x214c_ae4f_6e1e_f745;
/// The one that measures the exposure from them: Intel's newer cards stopped there with the engine's own barrier, which names nobody who waits.
const MEASURES: u64 = 0xe622_b718_b6d9_b057;

/// `LEONIDA_EXPOSURE_WAIT=0`: the engine's own barriers alone, as for the usual engine.
fn adds_up(of: &Pipeline) -> bool {
    static WAITS: OnceLock<bool> = OnceLock::new();
    let intels = || super::figures::card_ids().is_some_and(|(vendor, ..)| vendor == 0x8086);
    (of.compute == Some(ADDS_UP) || of.compute == Some(MEASURES) && intels()) && *WAITS.get_or_init(|| waits(std::env::var("LEONIDA_EXPOSURE_WAIT").ok().as_deref()))
}

/// The mesh program of the plants a car throws up in a field.
const PLANTS_THROWN_UP: u64 = 0xb092_3317_5cb8_6373;

/// The mesh program of the shadows lamps give to power cables.
const CABLES_SHADOWS: u64 = 0x32c5_e0e6_2380_b489;

/// Which draws of a program wait for the ones before them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InTurn {
    No,
    Every,
    /// Of those on a list of ours the first [`SOME`], then one in as many. (A wait at every draw of the cables themselves is reported to cost 7 % of the
    /// frames on an RX 7900 XT, one at every eighth less than 1 %.)
    Some,
}

/// See [`InTurn::Some`].
const SOME: u32 = 8;

impl InTurn {
    /// Whether the draw at hand waits. `drawn`: how many of the third kind the list has so far.
    pub(crate) fn waits(self, drawn: &mut u32) -> bool {
        match self {
            Self::No => false,
            Self::Every => true,
            Self::Some => {
                let n = std::mem::replace(drawn, drawn.wrapping_add(1));
                n < SOME || n.is_multiple_of(SOME)
            }
        }
    }
}

/// Whether the draws of `of` go one after the other: those of [`PLANTS_THROWN_UP`] and [`CABLES_SHADOWS`] on an RX 7000 under Windows, where the first are
/// reported to have stopped an RX 7900 XT, and the cables themselves too. The picture is the same. `LEONIDA_NATIVE_PLANTS_IN_TURN`: `0` never, `1` on any
/// card. (origin: NOTICE.md)
fn in_turn(of: &Pipeline) -> InTurn {
    let turn = match of.mesh {
        Some(PLANTS_THROWN_UP) => InTurn::Every,
        Some(CABLES_SHADOWS) => InTurn::Some,
        _ => return InTurn::No,
    };
    static SWITCH: OnceLock<Option<bool>> = OnceLock::new();
    let asked = *SWITCH.get_or_init(|| match std::env::var("LEONIDA_NATIVE_PLANTS_IN_TURN").ok()?.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    });
    if asked.unwrap_or_else(|| card::radeon() == Some(Radeon::Rdna3) && !crate::panels::on_wine()) { turn } else { InTurn::No }
}

fn waits(said: Option<&str>) -> bool {
    !said.is_some_and(|said| matches!(said.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// The words the engine described an object with.
pub(crate) type Describe = Box<dyn Fn(usize) -> Option<Arc<[u8]>> + Send + Sync>;

/// The pipeline of a dispatch's raw form ([`super::pack::Pack::with_raw`]).
fn raw_form(of: &Pipeline) -> Pipeline {
    Pipeline { compute: of.compute.map(super::pack::raw_of), ..of.clone() }
}

type Known = (Arc<[u8]>, Option<Arc<Program>>);

pub(crate) struct Programs {
    pub(crate) pipelines: Pipelines,
    /// Whether a compute program has a raw form.
    has_raw: Box<dyn Fn(u64) -> bool + Send + Sync>,
    describe: Describe,
    by_object: RwLock<Map<usize, Known>>,
    /// Draws wait this long for a pipeline that is not made yet; then they are left out.
    wait: Duration,
    /// The list of what is drawn with, for the next start.
    drawn: Option<Drawn>,
    pub(crate) counts: Counts,
    failed: Mutex<Vec<String>>,
    leave_out: Arc<LeaveOut>,
}

#[derive(Default)]
pub(crate) struct Counts {
    objects: AtomicU64,
    /// Objects nobody described, or whose description says something new.
    unknown: AtomicU64,
    /// Draws and dispatches left out because their pipeline was not there yet, and because there never will be one.
    pub(crate) late: AtomicU64,
    pub(crate) without: AtomicU64,
    /// Those of [`Program::on_purpose`], which are none of the others.
    on_purpose: AtomicU64,
    waited_us: AtomicU64,
}

impl Program {
    /// Its programs' hashes, those of all four stages.
    fn all(of: &Pipeline) -> [Option<u64>; 4] {
        [of.compute, of.mesh, of.vertex, of.pixel]
    }

    /// Its programs' hashes: compute, vertex, pixel.
    pub(super) fn hashes(&self) -> [Option<u64>; 3] {
        [self.of.compute, self.of.vertex, self.of.pixel]
    }

    /// The hash of its program for a stage, if it has one.
    pub(super) fn of_stage(&self, stage: Stage) -> Option<u64> {
        match stage {
            Stage::Compute => self.of.compute,
            Stage::Mesh => self.of.mesh,
            Stage::Vertex => self.of.vertex,
            Stage::Pixel => self.of.pixel,
            Stage::Quad => None,
        }
    }

    /// Its programs' hashes, for people.
    pub(crate) fn names(&self) -> String {
        let of = &self.of;
        let mut names: Vec<String> = Vec::new();
        for (stage, hash) in [("cs", of.compute), ("ms", of.mesh), ("vs", of.vertex), ("ps", of.pixel)] {
            names.extend(hash.map(|h| format!("{stage}={h:016x}")));
        }
        names.join(" ")
    }
}

impl Programs {
    pub(crate) fn new(pipelines: Pipelines, describe: Describe, wait: Duration) -> Programs {
        let leave_out = pipelines.leave_out();
        Programs { pipelines, has_raw: Box::new(|_| false), describe, by_object: RwLock::default(), wait, drawn: None, counts: Counts::default(), failed: Mutex::default(), leave_out }
    }

    /// Whether these read one word of a triangle beside a structure for rays, and not its corners ([`super::pack::Pack::keeps_faces`]).
    pub(super) fn keeps_faces(&self) -> bool {
        self.pipelines.pack().keeps_faces()
    }

    /// With the raw forms of `pack`.
    pub(crate) fn with_raw_of(self, pack: Arc<super::pack::Pack>) -> Programs {
        Programs { has_raw: Box::new(move |hash| pack.has_raw(hash, super::desc::Stage::Compute)), ..self }
    }

    /// Without the programs of `list`.
    #[cfg(test)]
    pub(super) fn without(self, list: Arc<LeaveOut>) -> Programs {
        Programs { leave_out: list, ..self }
    }

    /// Writes down from now on what is drawn with.
    pub(crate) fn noted_in(self, drawn: Option<Drawn>) -> Programs {
        Programs { drawn, ..self }
    }

    /// Makes what was drawn with in earlier runs, the first of `before` first, and leaves room for what is new. (Behind what a draw waits for.)
    pub(crate) fn ahead(&self, before: &[Wanted]) {
        before.iter().take(self.pipelines.most() * 3 / 4).for_each(|(of, quad)| drop(self.pipelines.prepare(of, *quad)));
    }

    /// Makes what runs usually draw with ([`super::usual`]), as far as the room of [`Self::ahead`] goes, behind the `before` of this PC's own runs.
    /// Those.
    pub(crate) fn usual(&self, lists: &[std::path::PathBuf], before: &[Wanted]) -> Vec<Wanted> {
        let room = (self.pipelines.most() * 3 / 4).saturating_sub(before.len());
        let mut all = super::usual::wanted(lists, before);
        // (One that is not on disk would be compiled beside the game. That is for the step before play.)
        all.retain(|(of, quad)| self.pipelines.missing(of, *quad).is_ok_and(|(what, _)| what == super::pipelines::Missing::Nothing));
        all.truncate(room);
        all.iter().for_each(|(of, quad)| drop(self.pipelines.prepare(of, *quad)));
        all
    }

    /// Makes the forms that those fade with which [`Self::ahead`] and [`Self::usual`] just asked for, where no list has them ([`super::ahead::fades`]), in the room that is
    /// left for what is new. Else the first draw that fades stands still for each. Those. (Origin: NOTICE.md.) `LEONIDA_NATIVE_FADES_FIRST=0`: none.
    pub(crate) fn fades(&self, before: &[Wanted], usual: &[Wanted]) -> Vec<Wanted> {
        const MOST: usize = 512;
        // (The smallest kind of PC stays as it is: its few places are for what it draws with.)
        if self.pipelines.most() <= KEPT || !super::stays_on("LEONIDA_NATIVE_FADES_FIRST") {
            return Vec::new();
        }
        let made = before.iter().take(self.pipelines.most() * 3 / 4).chain(usual);
        let mut all = super::ahead::fades(&made.cloned().collect::<Vec<_>>(), MOST);
        all.retain(|(of, quad)| self.pipelines.missing(of, *quad).is_ok_and(|(what, _)| what == super::pipelines::Missing::Nothing));
        all.iter().for_each(|(of, quad)| drop(self.pipelines.prepare(of, *quad)));
        all
    }

    /// The engine has just created what no list knows ([`super::met`]): made now, not when a draw stands still for it.
    pub(crate) fn soon(&self, of: &Pipeline) {
        // (Not behind the thousands a start makes ahead: it is drawn with in the next frames, and takes up to half a second.)
        if self.pipelines.most() > KEPT && may_fade(of) {
            drop(self.pipelines.prepare_next(of, true));
        }
        drop(self.pipelines.prepare_next(of, false));
        let named = [("compute", of.compute), ("mesh", of.mesh), ("vertex", of.vertex), ("pixel", of.pixel)];
        let named: Vec<_> = named.iter().filter_map(|(stage, hash)| hash.map(|h| format!("{stage} {h:016x}"))).collect();
        tracing::info!("PC renderer: a pipeline no list has is made as soon as it was created: {}", named.join(" with "));
    }

    /// Has the driver compile what is in this PC's own list ([`super::met`]) and not kept yet: some pipelines more after each run. How many that were.
    pub(crate) fn keep(&self, list: &Path) -> usize {
        let all = created::pipelines(list).unwrap_or_default();
        all.iter().filter(|of| self.pipelines.keep(of, false) == Ok(true)).count()
    }

    /// A turn of the pipelines is over ([`Pipelines::turn`]). Now and then it is written down what was drawn with lately.
    ///
    /// # Safety
    /// As there.
    pub(crate) unsafe fn turn(&self, through: &dyn Fn(Instant) -> bool) {
        // SAFETY: the caller's.
        let now = unsafe { self.pipelines.turn(through) };
        if now.is_multiple_of(LATELY)
            && let Some(d) = &self.drawn
        {
            d.lately(&self.pipelines.wanted_since(now - LATELY));
        }
    }

    fn note(&self, of: &Pipeline, quad: bool, words: &[u8]) {
        if let Some(d) = &self.drawn {
            d.note(of, quad, words);
        }
    }

    /// What an API object of the engine's draws with. `None`: nobody knows it.
    pub(crate) fn of(&self, object: usize) -> Option<Arc<Program>> {
        let words = (self.describe)(object)?;
        if let Some((w, p)) = self.by_object.read().unwrap_or_else(|e| e.into_inner()).get(&object)
            && Arc::ptr_eq(w, &words)
        {
            return p.clone();
        }
        let program = match created::pipeline(&words) {
            Ok(of) => {
                let whole = self.pipelines.get(&of, false);
                self.note(&of, false, &words);
                let unwanted = self.leave_out.has(&Program::all(&of));
                // (Not noted: the list is of what the engine described.)
                let raw = of.compute.filter(|&hash| !unwanted && (self.has_raw)(hash)).map(|_| self.pipelines.get(&raw_form(&of), false));
                let (samples, sample_mask) = of.graphics.as_ref().map_or((1, 1), |g| (g.samples.Count.max(1), g.sample_mask));
                self.counts.objects.fetch_add(1, Relaxed);
                let light = light::part_of(&of);
                Some(Arc::new(Program { light, bias: of.graphics.as_ref().and_then(list_bias::of), unwanted, on_purpose: of.pixel.is_some_and(super::pipelines::on_purpose), role: super::recorder::estimate::role_of(&of), adds_up: adds_up(&of), bounded: super::runaway::bounds(of.compute), folds: super::folded::folds(of.compute), makes_calls: super::hits::makes_calls(of.compute), alone: super::rays::far::gathers(of.compute), in_turn: in_turn(&of), fills: super::again::fills(of.compute), of, words: words.clone(), whole, quad: OnceLock::new(), raw, samples, sample_mask }))
            }
            Err(why) => {
                self.counts.unknown.fetch_add(1, Relaxed);
                self.say(&format!("a pipeline's description: {why}"));
                None
            }
        };
        self.by_object.write().unwrap_or_else(|e| e.into_inner()).insert(object, (words, program.clone()));
        program
    }

    /// The pipeline to draw with now. `None`: not yet, or never (counted), or the player or whoever looks for
    /// something ([`leave_out`](super::leave_out)) wants none of it.
    pub(crate) fn ready<'a>(&self, p: &'a Program, quad: bool) -> Option<&'a Arc<Made>> {
        if light::left_out(p.light) {
            return None;
        }
        if p.unwanted {
            self.leave_out.count(&Program::all(&p.of));
            return None;
        }
        // (Until it is made, and if it never is, the usual one goes on.)
        if let Some(raw) = p.raw.as_ref().filter(|_| super::rr::raw()) {
            if self.pipelines.want(raw) {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| tracing::info!("Ray Reconstruction: the programs behind the reflections run in their raw forms"));
                return Some(raw);
            }
            if raw.failed().is_none() {
                // (Its state may have gone while nobody wanted it.)
                let _ = self.pipelines.get(&raw_form(&p.of), false);
            }
        }
        let with_mask = || {
            self.note(&p.of, true, &p.words);
            self.pipelines.get(&p.of, true)
        };
        let made = if quad { p.quad.get_or_init(with_mask) } else { &p.whole };
        if self.pipelines.want(made) {
            return Some(made);
        }
        if p.on_purpose {
            self.counts.on_purpose.fetch_add(1, Relaxed);
            return None;
        }
        if let Some(why) = made.failed() {
            self.counts.without.fetch_add(1, Relaxed);
            self.say(why);
            return None;
        }
        // (It may only have been asked for ahead of its time, or its state went because nobody wanted it for long: now it is wanted.)
        let _ = self.pipelines.get(&p.of, quad);
        if let Some(of) = made.stuck() {
            self.counts.late.fetch_add(1, Relaxed);
            self.say(&format!("{of}: the driver has been compiling it for more than half a minute; what it draws is left out until it is there"));
            return None;
        }
        // (The driver refused it for now, and is asked again later: nobody waits for that.)
        if made.is_put_off() {
            self.counts.late.fetch_add(1, Relaxed);
            return None;
        }
        let began = Instant::now();
        let there = !self.wait.is_zero() && comes(self.wait, |most| made.wait(most).is_some(), || made.failed().is_some() || made.is_put_off());
        self.counts.waited_us.fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        slow::spent(On::Programs, began);
        if !there {
            // (Whoever asks only once would else never hear why.)
            made.failed().inspect(|why| self.say(why));
            self.counts.late.fetch_add(1, Relaxed);
        }
        there.then_some(made)
    }

    fn say(&self, why: &str) {
        let mut f = lock(&self.failed);
        if f.len() < 40 && !f.iter().any(|w| w == why) {
            tracing::warn!(why, "PC renderer: a pipeline that will not draw");
            f.push(why.to_owned());
        }
    }

    pub(crate) fn waiting(&self) -> u64 {
        self.pipelines.stats().waiting
    }

    /// Draws left out until their pipeline was there, and pipelines made.
    pub(super) fn late(&self) -> u64 {
        self.counts.late.load(Relaxed)
    }

    pub(super) fn made(&self) -> u64 {
        self.pipelines.stats().made
    }

    /// Those of the engine's it was asked for so far.
    pub(super) fn met(&self) -> u64 {
        self.counts.objects.load(Relaxed)
    }

    pub(crate) fn line(&self) -> String {
        let (c, s) = (&self.counts, self.pipelines.stats());
        let n = |v: &AtomicU64| v.load(Relaxed);
        let on_purpose = match n(&c.on_purpose) {
            0 => String::new(),
            draws => format!(" (and {draws} we leave out on this kind of card on purpose, whose pipelines count as failed)"),
        };
        // (A player's log is cut in its middle, where each was told of once.)
        let never: String = lock(&self.failed).iter().take(NAMED).map(|why| format!("; never made: {}", why.chars().take(160).collect::<String>())).collect();
        format!(
            "pipelines: {} objects of the engine's ({} not understood), {} made in {:.0} ms of threads (longest {:.0} ms), {} of them from disk in {:.0} ms, {} gone again ({} \
             may stay), {} waiting, {} failed; \
             {} draws left out until theirs is there, {} for good{on_purpose}; waited {} ms, {} of them were being made ahead, {}; {} root signatures; {}; {} drawn with so far, in all runs{}{never}",
            n(&c.objects),
            n(&c.unknown),
            s.made,
            s.milliseconds,
            s.longest_milliseconds,
            s.from_disk,
            s.from_disk_milliseconds,
            s.gone,
            self.pipelines.most(),
            s.waiting,
            s.failed,
            n(&c.late),
            n(&c.without),
            n(&c.waited_us) / 1000,
            s.raised,
            super::driver_aside::line(),
            s.signatures,
            self.pipelines.kept(),
            self.drawn.as_ref().map_or(0, Drawn::len),
            self.leave_out.line()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A draw that waits is known to whoever keeps the driver's threads aside, and one whose program was refused does not go on waiting.
    #[test]
    fn a_draw_waits_where_the_drivers_threads_are_let_go() {
        let long = Duration::from_secs(20);
        let (began, asked) = (Instant::now(), std::cell::Cell::new(0));
        let wait = |most: Duration| {
            asked.set(asked.get() + 1);
            std::thread::sleep(most.min(Duration::from_millis(5)));
            asked.get() == 3
        };
        assert!(comes(long, wait, || false) && asked.get() == 3);
        assert!(super::super::driver_aside::line().contains(" waited longer than 4 ms, and "), "{}", super::super::driver_aside::line());
        // Refused before, and refused while it waits.
        assert!(!comes(long, |_| false, || true));
        asked.set(0);
        assert!(!comes(long, |_| { asked.set(asked.get() + 1); false }, || asked.get() > 1) && asked.get() == 2);
        assert!(!comes(Duration::from_millis(30), |most| { std::thread::sleep(most); false }, || false), "it is not there in time");
        assert!(began.elapsed() < long / 2);
    }

    /// The draws of two mesh programs wait on an RX 7000 alone: all of the plants', and of the cables' shadows the first eight of a list, then one in eight.
    #[test]
    fn plants_and_cables_shadows_are_drawn_in_turn_on_an_rx_7000() {
        if std::env::var_os("LEONIDA_NATIVE_PLANTS_IN_TURN").is_some() || crate::panels::on_wine() {
            return;
        }
        let of = |mesh| Pipeline { compute: None, mesh: Some(mesh), vertex: None, pixel: None, graphics: None };
        let said = |card| {
            card::TEST_RADEON.set(card);
            let said = [PLANTS_THROWN_UP, CABLES_SHADOWS, 1].map(|mesh| in_turn(&of(mesh)));
            card::TEST_RADEON.set(None);
            said
        };
        for card in [Some(Radeon::Rdna2), Some(Radeon::Later)] {
            assert_eq!(said(card), [InTurn::No; 3], "{card:?}");
        }
        assert_eq!(said(Some(Radeon::Rdna3)), [InTurn::Every, InTurn::Some, InTurn::No]);
        let mut drawn = 0;
        for n in 0..40 {
            // (Others in between do not count.)
            assert!(InTurn::Every.waits(&mut drawn) && !InTurn::No.waits(&mut drawn));
            assert_eq!(InTurn::Some.waits(&mut drawn), n < 8 || n % 8 == 0, "draw {n}");
        }
    }
}
