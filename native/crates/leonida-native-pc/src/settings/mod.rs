//! What the player set (`docs/PC_SYSTEM.md`, "Settings"), and what comes of it.
//!
//! It stands in Mandy's own files, which both engines' menus and the launcher write: they are read at every start, and what they say counts
//! (`leonida_native_menu::given`). This engine has a file beside them, `native-settings.ini`, for what only it has an option for.
//!
//! An option is one of three kinds. Most are the engine's: fields of its own settings, for which the console's version has no menu. They go into
//! every block of settings the engine is about to make current ([`applying`]), so that already the first one has them. Some are ours, and who hears
//! of those stands in [`tell`]. The rest are options of the program that ran this game before: there is nothing for them here yet. They stay in the
//! file as they are, and the log names those that would change something.
//!
//! The file is the player's: a key is only ever replaced in its line, when the player changes it here. An environment variable that says the same
//! wins over it.
mod controller;
mod file;
mod shape;

pub use controller::{bind_pad, keep_macro};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use leonida_native_core::patience::Patience;
use leonida_native_game::hooks::SettingsManager;
use leonida_native_game::settings::{BLOCK_SIZE, Kind, Light, Ours, SETTINGS, ScreenEffect, Setting, Target, When, anothers_key, short_size, size, size_of};

use leonida_native_menu::does;

use crate::engine;

/// The options that size the work of the rays, whose first choice is the least of it; and whether rays find nothing in this run.
const RAYS_WORK: [&str; 2] = ["global_illumination_quality", "reflection_quality"];
static WITHOUT_RAYS: AtomicBool = AtomicBool::new(false);

/// Ray tracing is off in this run: [`RAYS_WORK`] is the least where the player has not chosen, as with the usual engine. Before the game has its first
/// settings; no file is written.
pub(crate) fn without_rays() {
    WITHOUT_RAYS.store(true, Relaxed);
    tracing::info!("settings: ray tracing off: {} at their least, where nothing was chosen", RAYS_WORK.join(", "));
}

/// Whether the player chose how bright the lights of an HDR picture get; none: somebody is at the settings this moment.
pub(crate) fn peak_is_chosen() -> Option<bool> {
    let state = STATE.try_lock().ok()?;
    Some(state.as_ref().is_some_and(|s| s.opts.iter().any(|o| o.def.key == "hdr_peak_brightness" && o.value().is_some())))
}

/// An option, and what the player wants of it.
struct Opt {
    def: &'static Setting,
    /// Which of its choices stands in the file; none: as the engine has it, or we.
    pick: Option<usize>,
    /// What an environment variable says.
    env: Option<f64>,
    /// The engine's own value, as its first settings have it.
    own: Option<f64>,
    /// What went into the engine's first settings for it (`Some(None)`: nothing did).
    first: Option<Option<f64>>,
    /// The engine gets no more than this of it on this card ([`hold`]); none: as much as is asked.
    most: Option<f64>,
    /// The log has said that it got less than was wanted.
    said: bool,
}

/// Whether this run's card is of the kind that was lost with the sun's ray-traced shadows above low, and the player does not let them through all the same.
pub(crate) fn keeps_the_sun_low() -> bool {
    does::keeps_the_sun_low(|name| std::env::var(name).ok(), crate::panels::on_wine())
}

/// What such a card (`low`: it is one) gets no more of than low: [`does::most_where_the_sun_stays_low`]; why: [`does::keeps_the_sun_low`].
fn hold(opts: &mut [Opt], low: bool) {
    opts.iter_mut().for_each(|o| o.most = does::most_where_the_sun_stays_low(o.def.key).filter(|_| low));
}

/// Whether the engine makes work for its compute queue. That queue is off with the recording threads we add (`engine/threads.rs`: its contexts are theirs).
/// Left on then, as the console has it, the engine changes the state of more textures, all on the one queue there is. So it goes to the engine as off,
/// whatever anybody says. With the engine's own five threads the queue is there, and the player chooses.
/// (origin: NOTICE.md)
const OFF_HERE: &str = "async_compute_enabled";

impl Opt {
    fn value(&self) -> Option<f64> {
        let least = || (WITHOUT_RAYS.load(Relaxed) && RAYS_WORK.contains(&self.def.key)).then(|| self.def.choices.first().map(|c| c.value)).flatten();
        self.env.or_else(|| self.pick.map(|i| self.def.choices[i].value)).or_else(least)
    }

    /// The value the engine is to have; none: its own stays. Without its temporal anti-aliasing the engine stops counting its pictures, and the grain it
    /// cuts the edges of leaves with is the same in every one: DLSS and FSR average nothing then, and what moves flickers. So 0 is for the engine's own
    /// upscaler alone (its pass for that does not run under DLSS and FSR anyway).
    fn for_engine(&self, upscaled: bool) -> Option<f64> {
        if idle(self.def) {
            return Some(0.0);
        }
        self.value().filter(|&v| !(upscaled && self.def.key == TAA && v == 0.0))
    }

    /// The value the engine has in this run, where `chosen` is what it would have by what is chosen now. What only counts from the next start on stays as
    /// this one began: the engine gets all of its settings again with every change of one, and would take it in the middle of the game.
    fn in_this_run(&self, chosen: Option<f64>) -> Option<f64> {
        self.first.filter(|_| self.waits()).unwrap_or(chosen)
    }

    /// `v`, or the most this card gets of it.
    fn at_most(&self, v: f64) -> f64 {
        self.most.map_or(v, |most| v.min(most))
    }

    /// What of the player's choice runs on this card, as the file would have it.
    fn runs(&self) -> Option<String> {
        Some(self.text(self.at_most(self.value()?)))
    }

    /// What goes to the engine where it would get `now`, or keep `was` if that is none: no more than this card takes. The log says it, once.
    fn on_this_card(&mut self, now: Option<f64>, was: f64) -> Option<f64> {
        let wanted = now.unwrap_or(was);
        let Some(most) = self.most.filter(|most| wanted > *most) else { return now };
        if !std::mem::replace(&mut self.said, true) {
            tracing::warn!("settings: {}", does::the_sun_stays_low(&self.text(wanted)));
        }
        Some(most)
    }

    /// Whether a choice waits for the next start.
    fn waits(&self) -> bool {
        matches!(self.def.when, When::Start(_))
    }

    /// A value as the file would have it.
    fn text(&self, v: f64) -> String {
        match (self.def.choices.iter().find(|c| (c.value - v).abs() < 1e-4), self.def.target) {
            (Some(c), _) => c.text.into(),
            (None, Target::OutputSize { .. }) => {
                let (w, h) = size_of(v);
                format!("{w}x{h}")
            }
            _ => format!("{}", (v * 1000.0).round() / 1000.0),
        }
    }
}

/// The row of the engine's own temporal anti-aliasing ([`Opt::for_engine`]).
const TAA: &str = "taa";

/// Whether DLSS or FSR upscales, as far as the player's choice goes (nothing chosen: one of them does).
fn upscaled(opts: &[Opt]) -> bool {
    opts.iter().find(|o| o.def.target == Target::Upscaler).and_then(Opt::value) != Some(0.0)
}

struct State {
    path: PathBuf,
    /// Why nothing of what stands in the file counts.
    unread: Option<String>,
    /// What was turned off because the card was lost with it, and what to say of that.
    turned_off: Option<(Vec<&'static str>, String)>,
    opts: Vec<Opt>,
    /// The size of the pictures the engine makes, once its first settings are current.
    output: Option<(u32, u32)>,
    /// What of the engine's own the player changed, and the engine has not heard of.
    changed: Vec<&'static str>,
    /// Last `object_detail_distance` written into a settings block, restored if world LOD init resets it to `1.0`.
    applied_lod: Option<f32>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Nobody else is at the settings until this is dropped.
#[cfg(test)]
pub(crate) fn held_for_a_test() -> impl Drop {
    state()
}

// ---- The file and the environment ---------------------------------------------------------------------------------------------------------

/// The choice of `of` with this text, or with this number; `Some(None)`: `default`; none: it has no such choice.
fn choice(of: &Setting, text: &str) -> Option<Option<usize>> {
    if text.eq_ignore_ascii_case("default") {
        return Some(None);
    }
    let by_text = of.choices.iter().position(|c| c.text.eq_ignore_ascii_case(text));
    let by_number = || text.parse::<f64>().ok().and_then(|n| of.choices.iter().position(|c| (c.value - n).abs() < 1e-4));
    by_text.or_else(by_number).map(Some)
}

/// A part of the whole: "75%", "0.75".
fn part(text: &str, from: f64, to: f64) -> Option<f64> {
    let part = match text.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f64>().ok()? / 100.0,
        None => text.parse().ok()?,
    };
    (from..=to).contains(&part).then_some(part)
}

/// What the text of an option's environment variable means.
fn meant(of: &Setting, text: &str) -> Option<f64> {
    let text = text.trim();
    let word = text.to_ascii_lowercase();
    match of.target {
        // (Any rate, not only those of the menus.)
        Target::Field { .. } => text.parse::<u32>().ok().filter(|n| (1..=1000).contains(n)).map(f64::from),
        Target::DrawScale => part(text, 0.2, 1.5),
        Target::CrowdDensity | Target::TrafficDensity => part(text, 0.0, 1.5),
        Target::CarDetailDistance => part(text, f64::from(engine::car_detail::LEAST), f64::from(engine::car_detail::MOST)),
        // (An earlier port's variables take any number of these.)
        Target::Ours(Ours::Adapter) => text.trim_start_matches('#').parse().ok().filter(|n| (1.0..=16.0).contains(n)),
        Target::Ours(Ours::Pace) if text.parse::<u32>().is_ok() => text.parse().ok().filter(|n| (0.0..=64.0).contains(n)),
        Target::Ours(Ours::PreloadWorkers) if text.parse::<u32>().is_ok() => text.parse().ok().filter(|n| (0.0..=64.0).contains(n)),
        Target::Ours(Ours::PauseIdle) if text.parse::<u32>().is_ok() => text.parse().ok(),
        Target::Light(Light::Estimate | Light::Neutral | Light::Reflections | Light::Air | Light::Mirror) if text.parse::<f64>().is_ok() => {
            text.parse().ok().filter(|n| (0.0..=16.0).contains(n))
        }
        Target::Ours(Ours::SpeakerVolume) => part(text, 0.0, 8.0),
        Target::Exposure if word != "off" => text.parse().ok().filter(|v| (-2.0..=2.0).contains(v)),
        Target::HudScale => part(text, 0.5, 1.5),
        // (Any number a filter takes, and for a colour its hue in degrees.)
        Target::Filter(filter) => choice(of, text).flatten().map(|i| of.choices[i].value).or_else(|| crate::render::filter_value(filter, text)),
        Target::FrameWarpReach => text.trim_end_matches('°').trim().parse().ok().filter(|v| (0.5..=15.0).contains(v)),
        // (As a number: how many pictures there are then for each the engine makes.)
        Target::FrameGeneration if text.parse::<u32>().is_ok() => match text.parse().unwrap_or(0) {
            0u32 => Some(0.0),
            n @ 1..=6 => Some(f64::from(n.max(2) - 1)),
            _ => None,
        },
        // (Any rate, as the usual engine's `LEONIDA_FG_FRAME_CAP`, but whole.)
        Target::TotalFrames => match (word.as_str(), text.parse::<f64>()) {
            ("off" | "0" | "unlimited", _) => Some(0.0),
            ("auto" | "1", _) => Some(1.0),
            (_, Ok(n)) if (10.0..=1000.0).contains(&n) => Some(n.floor()),
            _ => None,
        },
        // (A letter or its number, also of models the menu does not have; 0: the library's own choice.)
        Target::DlssPreset | Target::RrPreset => match (text.parse::<u32>(), word.as_bytes()) {
            (Ok(n @ 0..=15), _) => Some(f64::from(n)),
            (_, [letter @ b'a'..=b'o']) => Some(f64::from(letter - b'a' + 1)),
            _ => None,
        },
        Target::NeuralStrength(_) | Target::NeuralLocalTone if text.parse::<f64>().is_ok() => text.parse().ok().filter(|v| (0.0..=1.0).contains(v)),
        Target::HdrPaperWhite => text.parse().ok().filter(|v| (80.0..=500.0).contains(v)),
        // (Those are no choices of the row: anything else goes by it, below.)
        Target::OutputSize { .. } if short_size(text).is_some() => short_size(text),
        // (The usual engine's variable names the rules of its pacer; one of them is here.)
        Target::FramePacer if word == "steady" => Some(1.0),
        Target::DisplayMode => match word.as_str() {
            "windowed" | "window" | "0" => Some(0.0),
            "borderless" | "borderless-fullscreen" | "borderless_fullscreen" | "fullscreen" | "exclusive" | "1" => Some(1.0),
            _ => None,
        },
        _ => match (choice(of, text).flatten(), word.as_str()) {
            (Some(i), _) => Some(of.choices[i].value),
            (None, "off" | "false" | "no") => Some(0.0),
            (None, "on" | "true" | "yes") => Some(1.0),
            _ => None,
        },
    }
}

fn environment(of: &Setting) -> Option<f64> {
    let name = of.env?;
    let text = std::env::var(name).ok()?;
    let value = meant(of, &text);
    if value.is_none() {
        tracing::warn!("settings: {name}={text} is nothing {} can be; the file counts", of.key);
    }
    value
}

/// The options as `file` has them. Of a key that stands there twice the last value counts that is one.
fn options(path: &Path, file: &file::File) -> Vec<Opt> {
    let mut opts: Vec<_> = SETTINGS.iter().map(|def| Opt { def, pick: None, env: environment(def), own: None, first: None, most: None, said: false }).collect();
    for line in file.strays() {
        tracing::warn!("settings: {} line {line}: no `key = value`", path.display());
    }
    for e in file.entries() {
        let at = format!("{} line {}", path.display(), e.line);
        let Some(o) = opts.iter_mut().find(|o| o.def.key == e.key) else {
            if anothers_key(e.key) {
                tracing::debug!("settings: {at}: {} is another program's, and stays as it is", e.key);
            } else {
                tracing::warn!("settings: {at}: nobody knows `{}`", e.key);
            }
            continue;
        };
        match choice(o.def, e.value) {
            Some(pick) => o.pick = pick,
            None => tracing::warn!("settings: {at}: {} is one of {}, not `{}`", e.key, file::values(o.def), e.value),
        }
    }
    opts
}

/// How long somebody else may have the file for himself.
const PATIENCE: Duration = Duration::from_secs(3);

fn read(path: &Path) -> std::io::Result<Option<String>> {
    match Patience::of(PATIENCE).with(|| leonida_native_core::text::read(path)) {
        Ok(text) if text.contains('\0') => Err(std::io::Error::other("it has bytes that are no text")),
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Puts `text` in the place of the file, which still has to say `before` (nothing: there is none). Either all of it is there afterwards or nothing
/// has changed.
fn write(path: &Path, before: Option<&str>, text: &str) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let new = path.with_extension(format!("ini.{}.{}.new", std::process::id(), NEXT.fetch_add(1, Relaxed)));
    let mut file = std::fs::File::create_new(&new)?;
    let done = (|| {
        std::io::Write::write_all(&mut file, text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        Patience::of(PATIENCE).with(|| {
            if read(path)?.as_deref() != before {
                return Err(std::io::Error::other("somebody else changed it meanwhile"));
            }
            std::fs::rename(&new, path)
        })
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

/// Writes what is chosen for one option into the file. One after the other, and each what is chosen by then: of two changes in quick succession the last
/// one stands there.
fn keep_chosen(path: &Path, of: &'static Setting) -> Result<(), String> {
    let _one = one_writes();
    let pick = state().as_ref().and_then(|s| s.opts.iter().find(|o| o.def.key == of.key)?.pick);
    let kept = keep(path, of, pick.map_or("default", |i| of.choices[i].text));
    kept.map_err(|e| format!("it counts until the game ends; it is not kept: {e}"))
}

/// Changes of the file go one after the other.
fn one_writes() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes a value for one option into the file, as it is by now.
fn keep(path: &Path, of: &Setting, value: &str) -> std::io::Result<()> {
    keep_line(path, of.key, value, file::section(of.page))
}

fn keep_line(path: &Path, key: &str, value: &str, section: &str) -> std::io::Result<()> {
    let before = read(path)?;
    let mut file = file::File::parse(&before.clone().unwrap_or_else(file::default_text));
    file.set(key, value, section);
    write(path, before.as_deref(), &file.text())
}

/// Reads this engine's own file (one with every option at its default is written if there is none), puts what Mandy's files say (`mandys`, by the names of
/// this engine's options) over it, and tells everybody of ours. Once, before the engine is changed. `turns_off` puts an option the card was lost with
/// out of use in Mandy's files, and says whether they have it at all.
pub fn load(path: PathBuf, mandys: &[(&'static str, &'static str)], turns_off: impl FnMut(&str) -> Result<bool, String>) {
    let mut unread = None;
    let text = match read(&path) {
        Ok(Some(text)) => text,
        Ok(None) => {
            let text = file::default_text();
            if let Err(e) = write(&path, None, &text) {
                tracing::warn!("settings: {} is not written: {e}", path.display());
            }
            text
        }
        Err(e) => {
            tracing::warn!("settings: {} is not read, everything is as if nothing were set: {e}", path.display());
            unread = Some(format!("settings.ini was not read, and nothing in it counts until the next start: {e}"));
            String::new()
        }
    };
    let file = file::File::parse(&text);
    leonida_native_input::pad_bindings::load(file.entries().map(|e| (e.key, e.value)));
    let mut opts = options(&path, &file);
    follow(&mut opts, mandys);
    let turned_off = without_what_lost_the_card(&path, &mut opts, turns_off);
    hold(&mut opts, keeps_the_sun_low());
    if std::env::var_os(does::CARD).is_none() {
        tracing::info!("settings: nobody said what kind of card this is ({}): ray-traced sun shadows go as they are chosen", does::CARD);
    }
    crate::render::crawl::beside(&path);
    // (Under Wine the record has nothing in it, and each draw takes four times as long.)
    if watched_start(&path) && !crate::panels::on_wine() {
        crate::render::watch_the_card();
        tracing::info!("the card was lost lately: this start alone writes down what it is at, and the card needs about a fifth longer for a frame; the next one is as fast as ever (LEONIDA_NATIVE_D3D12_DRED=0: not)");
    }
    if by_engine(&path).exists() {
        crate::render::lost_to_a_guest();
        tracing::info!("the card was lost once as somebody drew over the picture: with generated pictures the window's buffers stay on the engine's queue (without {} no more)", by_engine(&path).display());
    }
    let set = opts.iter().filter(|o| o.value().is_some());
    let (later, now): (Vec<_>, Vec<_>) = set.partition(|o| idle(o.def));
    let [now, later] = [now, later].map(|some| some.into_iter().filter_map(|o| Some((o.def.key, o.runs()?))).collect::<Vec<_>>());
    crate::session::settings(&path, &now, &later, opts.len());
    opts.iter().for_each(tell);
    *state() = Some(State { path, unread, turned_off, opts, output: None, changed: Vec::new(), applied_lod: None });
}

/// For the process that only compiles, before it opens the card: tells of the one option without which the card may not do there though it does in the
/// game, and of the one that the samplers in programs go by, which the pipelines' names have in them. Writes nothing.
pub fn of_the_card(path: &Path, mandys: &[(&'static str, &'static str)]) {
    let text = read(path).ok().flatten().unwrap_or_default();
    let mut opts = options(path, &file::File::parse(&text));
    follow(&mut opts, mandys);
    opts.iter().filter(|o| matches!(o.def.target, Target::NvapiCvv | Target::Anisotropic16)).for_each(tell);
}

/// For `play`, before it asks the cards: the one the game will draw with, as the variable and the file have it. Writes nothing.
/// (Mandy's files have no row for it.)
pub fn choose_card_as_set(path: &Path) {
    crate::render::choose_card(card_as_set(path));
}

/// By its place in the list of cards, from 1; none: Windows' choice.
fn card_as_set(path: &Path) -> Option<usize> {
    let text = read(path).ok().flatten().unwrap_or_default();
    let opts = options(path, &file::File::parse(&text));
    opts.iter().find(|o| o.def.target == Target::Ours(Ours::Adapter))?.value().map(|which| which as usize)
}

/// What the player should know of the file.
pub(crate) fn trouble() -> Option<String> {
    let guard = state();
    let s = guard.as_ref()?;
    s.unread.clone().or_else(|| s.turned_off.as_ref().map(|(_, said)| said.clone()))
}

/// Beside the settings: the option the card was lost with, for the next start.
fn loss(path: &Path) -> PathBuf {
    path.with_file_name("lost-with.txt")
}

/// Whether an option is on, or raised, with this value of the player's.
fn is_raised(value: Option<f64>) -> bool {
    value.is_some_and(|v| v != 0.0)
}

/// Of the first of `rows` with an option that is on or raised in this run, those that are. What the player has chosen since for the next start has not run
/// yet, and what they have chosen away for it ran all the same.
fn raised_in_this_run(opts: &[Opt], rows: &[&str]) -> Vec<&'static str> {
    let raised = |key: &str| opts.iter().find(|o| o.def.key == key && is_raised(o.in_this_run(o.value()).map(|v| o.at_most(v)))).map(|o| o.def.key);
    rows.iter().map(|row| row.split_whitespace().filter_map(raised).collect::<Vec<_>>()).find(|row| !row.is_empty()).unwrap_or_default()
}

/// The card's device is gone, and an option that is on or raised may be why: the next start turns it off, or has it at its default where it has no
/// "off". Each of `rows` names some that go together, and only those of the first row with one that is on or raised count. (The program ends now.)
pub(crate) fn off_after_loss(rows: &[&str]) {
    // (Whoever has the settings now may never give them back.)
    if let Ok(guard) = STATE.try_lock()
        && let Some(s) = guard.as_ref()
    {
        off_after_loss_of(s, rows);
    }
}

fn off_after_loss_of(s: &State, rows: &[&str]) {
    let (any, raised) = (rows.join(", or "), raised_in_this_run(&s.opts, rows).join(" "));
    if raised.is_empty() {
        tracing::warn!("settings: the card was lost at something that only {any} can bring, and none of it was on or raised by the player");
        return;
    }
    match std::fs::write(loss(&s.path), &raised) {
        Ok(()) => tracing::warn!("settings: the card was lost at something that only {any} can bring: the next start is without {raised}"),
        Err(e) => tracing::warn!("settings: the card was lost at something that only {any} can bring, here {raised}, which the next start does not know: {e}"),
    }
}

/// Whether there is an option of this name that can be blamed: of another one that waits for the next start nobody knows what it was in this run.
#[cfg(test)]
pub(crate) fn can_be_blamed(key: &str) -> bool {
    SETTINGS.iter().any(|d| d.key == key && (d.target.in_block() || !waits_for_a_start(key)))
}

/// Beside the settings: the next start writes down what the card is at.
fn watch(path: &Path) -> PathBuf {
    path.with_file_name("watch-the-card.txt")
}

/// The card's device is gone: the next start writes down what it is at. (The program ends now.)
///
/// One start alone: the card needs about a fifth more for a frame with it (four players' runs with it and without: 8 to 50 % more, 21 in the middle). It
/// was three, and who had lost the card once had a slower game for as long, whatever was tried. A card that is lost again has the next one, too.
pub(crate) fn watch_next_start() {
    let Some(path) = STATE.try_lock().ok().and_then(|s| s.as_ref().map(|s| watch(&s.path))) else { return };
    if let Err(e) = std::fs::write(&path, "1") {
        tracing::warn!("settings: the next start does not know that the card was lost: {e}");
    }
}

/// Beside the settings: the window's buffers stay on the engine's queue (`render::guests`).
fn by_engine(path: &Path) -> PathBuf {
    path.with_file_name("window-by-engine.txt")
}

/// The card's device is gone because somebody drew into the window's buffers by another queue than theirs. Every start from the next one on has them on
/// the engine's, for who did it once does it again. (The program ends now.)
pub(crate) fn window_by_engine() {
    let Some(path) = STATE.try_lock().ok().and_then(|s| s.as_ref().map(|s| by_engine(&s.path))) else { return };
    match std::fs::write(&path, "1") {
        Ok(()) => tracing::warn!("settings: the card was lost as somebody drew over the picture, as a mod's menu does: from the next start on the window is ready for that"),
        Err(e) => tracing::warn!("settings: the next start does not know that somebody draws over the picture: {e}"),
    }
}

/// Whether this start is that one. (Versions before wrote how many were to come: that counts as one, too.)
fn watched_start(path: &Path) -> bool {
    let path = watch(path);
    let Some(left) = std::fs::read_to_string(&path).ok().and_then(|text| text.trim().parse::<u32>().ok()) else { return false };
    // (If it can't go, no start is one: it would never end.)
    std::fs::remove_file(&path).is_ok() && left > 0
}

/// Turns off what the last run lost the card with, in the file that has it too: which, and what to say of it.
fn without_what_lost_the_card(path: &Path, opts: &mut [Opt], mut turns_off: impl FnMut(&str) -> Result<bool, String>) -> Option<(Vec<&'static str>, String)> {
    let rows = std::fs::read_to_string(loss(path)).ok()?;
    if let Err(e) = std::fs::remove_file(loss(path)) {
        tracing::warn!("settings: {} stays: {e}", loss(path).display());
    }
    let raised = |o: &Opt, row: &str| row.split_whitespace().any(|key| key == o.def.key) && is_raised(o.value());
    let row = rows.lines().find(|row| opts.iter().any(|o| raised(o, row)))?;
    let (mut keys, mut said) = (Vec::new(), Vec::new());
    for o in opts.iter_mut().filter(|o| raised(o, row)) {
        let off = choice(o.def, "off");
        o.pick = off.flatten();
        let (to, what) = match off {
            Some(_) => ("off", format!("{} is off: the graphics card stopped with it on in the last run. You can turn it on again here.", o.def.label)),
            None => {
                ("default", format!("{} is back at its default: the graphics card stopped with it raised in the last run. You can raise it again here.", o.def.label))
            }
        };
        tracing::warn!("settings: {what}");
        // (In Mandy's file, where it stands there: the next start reads that, and would have it on again.)
        let kept = turns_off(o.def.key).and_then(|theirs| if theirs { Ok(()) } else { keep(path, o.def, to).map_err(|e| e.to_string()) });
        if let Err(e) = kept {
            tracing::warn!("settings: {} = {to} is not kept: {e}", o.def.key);
        }
        keys.push(o.def.key);
        said.push(what);
    }
    Some((keys, said.join(" ")))
}

// ---- What is ours -------------------------------------------------------------------------------------------------------------------------

/// Tells who has to know of an option that is not only a field of the engine's settings.
fn tell(o: &Opt) {
    let value = o.value();
    match o.def.target {
        Target::DisplayMode => crate::system::window::covers(value != Some(0.0)),
        Target::HudPlacement => crate::render::laid::set_radar_at_edge(value == Some(1.0)),
        Target::HudScale => crate::render::laid::set_radar_scale(value.unwrap_or(1.0) as f32),
        Target::Exposure => crate::render::laid::set_exposure(value.unwrap_or(0.0) as f32),
        Target::Warmth => crate::render::laid::set_warmth(value.unwrap_or(0.0) as f32),
        Target::Filter(of) => crate::render::set_filter(of, value),
        Target::NeuralRendering => crate::render::neural::ask(value == Some(1.0)),
        Target::NeuralStrength(of) => crate::render::neural::ask_strength(of, value),
        Target::NeuralStyle => crate::render::neural::ask_style(value.map(|v| v as u32)),
        Target::NeuralLevel => crate::render::neural::ask_level(value.map(|v| v as u32)),
        Target::NeuralScale => crate::render::neural::ask_scale(value.map(|v| v as f32)),
        Target::NeuralLocalTone => crate::render::neural::ask_local_tone(value.map(|v| v as f32)),
        Target::NeuralAutoMask => crate::render::neural::ask_auto_mask(value == Some(1.0)),
        Target::NeuralKeepLights => crate::render::neural::ask_keep_lights(value == Some(1.0)),
        Target::NeuralForce => crate::render::neural::ask_force(value == Some(1.0)),
        Target::FrameGeneration => crate::render::generate::ask(value.unwrap_or(0.0) as u32),
        Target::FrameGenerator => crate::render::generate::ask_generator(value.map(|v| v as u32)),
        Target::UnderScreen => crate::render::frames::keep_under_screen(value == Some(1.0)),
        Target::TotalFrames => crate::render::frames::limit_all(value.unwrap_or(0.0) as u32),
        Target::SharperTextures => engine::finer::want(engine::finer::Want::of(value)),
        Target::TextureDetail => engine::leave_out_levels(value.unwrap_or(0.0) as u32),
        Target::FirstPerson => engine::first_person::set(value == Some(1.0)),
        Target::Fov(view) => engine::view_angle::set(view, engine::view_angle::Asked::from_setting(view, value)),
        Target::CrowdDensity => engine::crowds::set_people(value.map(|v| v as f32)),
        Target::TrafficDensity => engine::crowds::set_cars(value.map(|v| v as f32)),
        Target::CarDetailDistance => engine::car_detail::set(value.map(|v| v as f32)),
        Target::Hdr => crate::render::hdr::set(value == Some(1.0)),
        Target::PerfAlerts => crate::render::advisor::set(value),
        Target::HdrPaperWhite => crate::render::hdr::set_white(value),
        Target::FramePacer => crate::render::keep_even(value != Some(0.0)),
        Target::Anisotropic16 => crate::render::samplers::set_finer(value != Some(0.0)),
        Target::Reflex => crate::render::reflex::set(value),
        Target::FrameWarp => crate::render::warp::ask(value == Some(1.0)),
        Target::FrameWarpReach => crate::render::warp::ask_reach(value),
        Target::NvapiCvv => crate::render::cvv::ask(value == Some(1.0)),
        Target::UltimateEdition => crate::system::own_ultimate_edition(value == Some(1.0)),
        Target::ScreenEffect(effect) => engine::effects::keep(effect, value != Some(0.0)),
        Target::EffectVignettes => engine::effects::keep_effects_corners(value != Some(0.0)),
        Target::ReflectionSparkles => crate::render::sparkles::ask(value.map(|v| v != 0.0)),
        Target::FullReflections => engine::full_reflections::set(value == Some(1.0)),
        Target::Darkening => engine::effects::darken(value.map(|v| v as f32)),
        Target::Light(of) => crate::render::light::set(of, value),
        Target::MipBias => crate::render::samplers::set_bias(value),
        // (Every weather in turn is a change of the engine's code: `engine::weathers`.)
        Target::WeatherLook => engine::rain::set(value.filter(|&v| v > 0.0).map(|_| true)),
        Target::Upscaler => crate::render::upscaler::ask(value.map(|v| v as u32)),
        Target::UpscalerScale => crate::render::upscaler::ask_part(value),
        Target::DlssPreset => crate::render::dlss::ask_model(value.map(|v| v as u32)),
        Target::RrPreset => crate::render::rr::ask_model(value.map_or(0, |v| v as u32)),
        Target::RrRaw => crate::render::rr::ask_raw(value == Some(1.0)),
        Target::Fsr4Int8 => crate::render::fsr::ask_own(value == Some(1.0)),
        Target::RayReconstruction => crate::render::rr::ask(value == Some(1.0)),
        Target::RayRegeneration => crate::render::fsr::regeneration::ask(value == Some(1.0)),
        Target::Sharpening => crate::render::sharpen::ask(value),
        Target::Sharpener => crate::render::sharpen::ask_kind(value.map_or(0, |v| v as u32)),
        Target::Field { .. } if o.def.key == "sync_interval" => crate::render::refresh::set_interval(value.map(|v| v as u32)),
        Target::Field { .. } if o.def.key == "scaling_mode" => crate::scale::set(o.pick.and_then(|i| crate::scale::part(o.def.choices[i].text))),
        Target::Ours(what) => tell_ours(what, value),
        _ => {}
    }
}

/// (What is only asked for, [`wanted`], needs no word: the threads' and the pictures' folder.)
fn tell_ours(what: Ours, value: Option<f64>) {
    match what {
        Ours::Adapter => crate::render::choose_card(value.map(|v| v as usize)),
        Ours::Pace => crate::render::refresh::set_pace(value.unwrap_or(0.0) as i32),
        Ours::DarkTitle => crate::system::comfort::dark_title(value.filter(|&v| v < 2.0).map(|v| v != 0.0)),
        Ours::KeepAwake => crate::system::comfort::keep_awake(value != Some(0.0)),
        Ours::QuietBehind => crate::system::comfort::quiet_behind(value == Some(1.0)),
        Ours::PauseIdle => crate::render::idle::set(Duration::from_secs(value.unwrap_or(0.0) as u64)),
        Ours::RecordSide => crate::system::hold_render_threads(value == Some(1.0)),
        Ours::SkipIntro => crate::system::skip_films(value.unwrap_or(0.0) as u8),
        Ours::SkipStart => leonida_native_input::answer_start_screen(value == Some(1.0)),
        Ours::SpeakerVolume => leonida_native_sound::set_echo(value.unwrap_or(1.0) as f32),
        Ours::PreloadWorkers => crate::render::set_compile_threads(value.unwrap_or(0.0) as u32),
        Ours::Stretch => crate::render::canvas::set_stretch(value == Some(1.0)),
        Ours::PauseBars => crate::render::canvas::set_pause_bars(value != Some(0.0)),
        Ours::CutsceneBars => {
            // (Before the engine is there its code is not known yet: `install` asks again.)
            crate::engine::cutscene_bars::show(value != Some(0.0));
        }
        Ours::ScreenshotFolder | Ours::AspectRatio | Ours::Supersampling => {}
    }
}

/// Which folder pictures of the screen go to, as the file names it: `an earlier port`, `pictures` or `captures`. (`LEONIDA_NATIVE_SCREENSHOT_DIR` comes before it, and may
/// name any folder.)
pub fn screenshot_folder() -> &'static str {
    match wanted(Target::Ours(Ours::ScreenshotFolder)) {
        Some(1.0) => "pictures",
        Some(2.0) => "captures",
        _ => "mandy",
    }
}

pub(crate) fn wanted(target: Target) -> Option<f64> {
    state().as_ref()?.opts.iter().find(|o| o.def.target == target)?.value()
}

/// [`wanted`], by the name the file has.
pub(crate) fn wanted_by_name(key: &str) -> Option<f64> {
    state().as_ref()?.opts.iter().find(|o| o.def.key == key)?.value()
}

/// Whether one of the engine's effects of the screen stays.
pub fn screen_effect_kept(effect: ScreenEffect) -> bool {
    wanted(Target::ScreenEffect(effect)) != Some(0.0)
}

/// The size of the picture the engine makes; before it has its first settings: the one the player chose, if they did.
pub fn output() -> Option<(u32, u32)> {
    made(state().as_ref()?)
}

/// (One chosen while the game runs is for the next start.)
fn made(s: &State) -> Option<(u32, u32)> {
    s.output.or_else(|| Some(chosen(&s.opts)?.0.output))
}

/// What `resolution` comes to with `aspect_ratio` and `supersampling`, and what of it cannot be.
fn chosen(opts: &[Opt]) -> Option<(shape::Shape, Option<String>)> {
    let given = opts.iter().find(|o| o.def.at_launch())?.value()?;
    let ours = |what| opts.iter().find(|o| o.def.target == Target::Ours(what)).and_then(Opt::value).unwrap_or(0.0);
    let small = std::env::var("LEONIDA_NATIVE_CONSOLE").is_ok_and(|which| which.trim().eq_ignore_ascii_case("series-s"));
    Some(shape::shape(size_of(given), ours(Ours::AspectRatio) as usize, ours(Ours::Supersampling), small))
}

/// An environment variable says that the engine's own upscaler stays, so no other can be chosen while the game runs either.
pub fn upscaler_kept() -> bool {
    state().as_ref().and_then(|s| s.opts.iter().find(|o| o.def.target == Target::Upscaler)?.env) == Some(0.0)
}

/// What the engine has of its own for an option, once its first settings are current.
pub(crate) fn own(key: &str) -> Option<f64> {
    state().as_ref()?.opts.iter().find(|o| o.def.key == key)?.own
}

/// What an environment variable says of an option, and which.
pub(crate) fn fixed(key: &str) -> Option<(String, &'static str)> {
    let guard = state();
    let o = guard.as_ref()?.opts.iter().find(|o| o.def.key == key)?;
    Some((o.text(o.env?), o.def.env?))
}

/// The options are as Mandy's files have them, by this engine's names for them (none that a variable says). What stood in this engine's own file for one of
/// these does not count: nothing keeps it there any more.
fn follow(opts: &mut [Opt], these: &[(&'static str, &'static str)]) {
    for (key, value) in these {
        let Some(o) = opts.iter_mut().find(|o| o.def.key == *key) else { continue };
        let said = choice(o.def, value);
        if o.env.is_some() && !same_as_the_variable(o, said) {
            continue;
        }
        match said {
            Some(pick) => o.pick = pick,
            None => tracing::warn!("settings: {key} is not `{value}`"),
        }
    }
}

/// What the player set in Mandy that does nothing with this engine, or not with that value, `key = value` each: for the log. `data`: the folder of the files.
pub fn lacking(data: &Path) -> Vec<String> {
    let text = read(&data.join("settings.ini")).ok().flatten().unwrap_or_default();
    leonida_native_menu::lacking(&text)
}

/// Whether the player's files say of an option what its variable says. Then it is the files' and free in the menu: the launcher passes some of what stands
/// there as variables too, and nobody else has decided anything.
fn same_as_the_variable(o: &mut Opt, said: Option<Option<usize>>) -> bool {
    let same = said.flatten().is_some_and(|i| o.env == Some(o.def.choices[i].value));
    if same {
        o.env = None;
    }
    same
}

/// Whether an option has this value.
#[cfg(test)]
pub(crate) fn knows(key: &str, value: &str) -> bool {
    SETTINGS.iter().find(|def| def.key == key).is_some_and(|def| choice(def, value).is_some())
}

/// Whether nothing here hears of an option: it stands in the table and changes nothing ([`tell`]).
#[cfg(test)]
pub(crate) fn nobody_hears(key: &str) -> bool {
    let target = SETTINGS.iter().find(|def| def.key == key).map(|def| def.target);
    matches!(target, None | Some(Target::PanelScale | Target::PanelSide))
}

/// An option as a menu shows it.
pub(crate) struct Shown {
    pub(crate) def: &'static Setting,
    /// What it is if nothing is chosen, if that is known.
    pub(crate) usual: String,
    pub(crate) pick: Option<usize>,
    /// An environment variable says it: the value, and which.
    pub(crate) fixed: Option<(String, &'static str)>,
}

/// All options that do something here and can be chosen while the game runs.
pub(crate) fn shown() -> Vec<Shown> {
    let guard = state();
    let output = guard.as_ref().and_then(|s| s.output);
    let there = |o: &&Opt| !(o.def.ini_only() || idle(o.def) || output.is_some_and(|size| in_vain(o.def.target, size)));
    let all = guard.iter().flat_map(|s| &s.opts).filter(there).map(|o| Shown {
        def: o.def,
        usual: match o.def.key {
            "scaling_mode" => crate::scale::unsaid(o.def.choices.iter().map(|c| c.text)).unwrap_or_default().to_owned(),
            "sync_interval" => crate::render::refresh::unsaid().to_string(),
            _ => o.def.target.layer_default().map(str::to_owned).or_else(|| o.own.map(|v| o.text(v))).unwrap_or_default(),
        },
        pick: o.pick,
        fixed: o.env.map(|v| (o.text(v), o.def.env.unwrap_or_default())),
    });
    all.collect()
}

/// It changes nothing in a picture of this size.
fn in_vain(target: Target, (width, height): (u32, u32)) -> bool {
    match target {
        // (The interface is as wide as such a picture.)
        Target::HudPlacement => u64::from(width) * 9 <= u64::from(height) * 16,
        // (It has no picture of its own: [`interface`].)
        Target::HudScale => engine::budget::own_plane((width, height)).is_none(),
        // (On a card that has none of it.)
        Target::FrameWarp | Target::FrameWarpReach => !crate::render::warp::offered(),
        _ => false,
    }
}

/// This program has nothing for it to change.
fn idle(of: &Setting) -> bool {
    of.key == OFF_HERE && crate::engine::threads::one_queue()
}

/// The player chooses for an option: one of its choices, or none. It counts at once where that is possible; the file keeps it. An error says why it
/// does not, or that it only counts until the game ends.
pub(crate) fn choose(key: &str, pick: Option<usize>) -> Result<(), String> {
    let (path, def) = take(key, pick)?;
    keep_chosen(&path, def)
}

/// An option gets another value until the game ends, as the file would name it. (For scenes, which take none that [`waits_for_a_start`].)
pub(crate) fn try_out(key: &str, value: &str) -> Result<(), String> {
    take(key, named(key, value)?).map(|_| ())
}

/// Whether the option of this name only counts from the next start on.
pub(crate) fn waits_for_a_start(key: &str) -> bool {
    SETTINGS.iter().any(|def| def.key == key && matches!(def.when, When::Start(_)))
}

/// The choice of an option that the file would name so (none: its default).
pub(crate) fn named(key: &str, value: &str) -> Result<Option<usize>, String> {
    let pick = SETTINGS.iter().find(|def| def.key == key).and_then(|def| choice(def, value));
    pick.ok_or_else(|| format!("no setting is {key} = {value}"))
}

/// The choice counts, as far as that is possible at once. The file, and the option it is.
fn take(key: &str, pick: Option<usize>) -> Result<(PathBuf, &'static Setting), String> {
    take_in(state().as_mut().ok_or("there are no settings")?, key, pick, tell)
}

/// [`take`], where `tell` is for an option that counts at once. What waits for the next start is told of then, by what the file says ([`load`]): who
/// heard of it now would go by it in the middle of the game.
fn take_in(s: &mut State, key: &str, pick: Option<usize>, tell: impl FnOnce(&Opt)) -> Result<(PathBuf, &'static Setting), String> {
    let o = s.opts.iter_mut().find(|o| o.def.key == key).ok_or("nobody knows it")?;
    if let Some(by) = o.def.env.filter(|_| o.env.is_some()) {
        return Err(format!("{by} in the environment says it"));
    }
    if pick.is_some_and(|i| i >= o.def.choices.len()) {
        return Err("it has no such choice".into());
    }
    o.pick = pick;
    let def = o.def;
    s.turned_off.take_if(|(of, _)| of.contains(&key));
    let waits = o.waits();
    tracing::info!("settings: {key} = {}{}", pick.map_or("default", |i| def.choices[i].text), if waits { " (from the next start on)" } else { "" });
    if !waits {
        tell(o);
    }
    if def.target.in_block() && !waits {
        s.changed.push(def.key);
        if matches!(def.when, When::Reset) {
            *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        }
        CHANGED.store(true, Release);
    }
    if def.target == Target::Upscaler {
        // (They go by who upscales: [`by_upscaler`].)
        s.changed.extend([LEVEL_BIAS, FLARES]);
        CHANGED.store(true, Release);
    }
    // (What the engine gets of its own anti-aliasing depends on who upscales, too.)
    if def.target == Target::Upscaler && s.opts.iter().any(|o| o.def.key == TAA && o.value() == Some(0.0)) {
        s.changed.push(TAA);
        *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        CHANGED.store(true, Release);
    }
    Ok((s.path.clone(), def))
}

/// Whether words over the picture name the view when it changes.
static SAYS_THE_VIEW: AtomicBool = AtomicBool::new(true);

pub(crate) fn say_the_view(on: bool) {
    SAYS_THE_VIEW.store(on, Release);
}

/// The words for the view that is on now, if the player wants them.
pub(crate) fn words_for_the_view(first: bool) -> Option<String> {
    SAYS_THE_VIEW.load(Acquire).then(|| leonida_native_menu::words_for_a_switch("first_person", first))
}

/// The player looks through the eyes of the person played, or does not any more; the file keeps it.
pub fn change_first_person() {
    let on = !engine::first_person::on();
    engine::first_person::set(on);
    if let Some(words) = words_for_the_view(on) {
        crate::panels::brief(&words);
    }
    // (The menu writes it into Mandy's file. Without one it counts until the game ends.)
    if !crate::panels::keep("first_person", if on { "on" } else { "off" }) {
        tracing::warn!("settings: first_person = {on} is not kept");
    }
}

/// Alt+Enter: the window covers its screen from now on, or is an ordinary one. The row in F1 says so, and the next start opens it like that.
/// (Where a variable says how it opens, that goes first at the next start anyway.)
pub(crate) fn window_covers(whole: bool) {
    let word = if whole { "borderless" } else { "windowed" };
    if !crate::panels::keep("display_mode", word) {
        tracing::warn!("settings: display_mode = {word} is not kept");
    }
}

/// The title's own 1P/3P prompt switched the view (`engine::first_person`): F1's row follows it, and the words over the picture say it, as
/// for F7. The file is left as it is: the prompt is the game's own control, not a choice of the setting. False while the settings are busy on
/// another thread; the engine asks again at its next update.
pub(crate) fn follow_first_person() -> bool {
    let mut guard = match STATE.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return false,
    };
    let Some(on) = engine::first_person::take_native_sync() else { return true };
    if let Some(o) = guard.as_mut().and_then(|s| s.opts.iter_mut().find(|o| o.def.target == Target::FirstPerson)) {
        o.pick = choice(o.def, if on { "on" } else { "off" }).flatten();
    }
    drop(guard);
    if let Some(words) = words_for_the_view(on) {
        crate::panels::brief(&words);
    }
    crate::panels::changed();
    true
}

// ---- The engine's own ---------------------------------------------------------------------------------------------------------------------

/// A block of the engine's settings.
#[derive(Clone, Copy)]
struct Block(*mut u8);

impl Block {
    /// # Safety
    /// It is a block of the engine's, which nobody else is at, and has a field of `kind` at `at`.
    unsafe fn get(self, at: usize, kind: Kind) -> f64 {
        // SAFETY: by contract.
        unsafe {
            let at = self.0.add(at);
            match kind {
                Kind::Bool => f64::from(at.read()),
                Kind::U32 => f64::from(at.cast::<u32>().read_unaligned()),
                Kind::I32 => f64::from(at.cast::<i32>().read_unaligned()),
                Kind::F32 => f64::from(at.cast::<f32>().read_unaligned()),
            }
        }
    }

    /// # Safety
    /// As for [`Self::get`].
    unsafe fn put(self, at: usize, kind: Kind, v: f64) {
        // SAFETY: by contract.
        unsafe {
            let at = self.0.add(at);
            match kind {
                Kind::Bool => at.write((v != 0.0).into()),
                Kind::U32 => at.cast::<u32>().write_unaligned(v as u32),
                Kind::I32 => at.cast::<i32>().write_unaligned(v as i32),
                Kind::F32 => at.cast::<f32>().write_unaligned(v as f32),
            }
        }
    }

    /// The value of an option; none: it is not one of the engine's.
    ///
    /// # Safety
    /// As for [`Self::get`]: the fields are those of the table.
    unsafe fn has(self, target: Target) -> Option<f64> {
        // SAFETY: by contract.
        unsafe {
            match target {
                Target::Field { at, kind } => Some(self.get(at, kind)),
                Target::OutputSize { width_at, height_at } => Some(size(self.get(width_at, Kind::U32) as u32, self.get(height_at, Kind::U32) as u32)),
                _ => None,
            }
        }
    }

    /// # Safety
    /// As for [`Self::has`].
    unsafe fn takes(self, target: Target, v: f64) {
        // SAFETY: by contract.
        unsafe {
            match target {
                Target::Field { at, kind } => self.put(at, kind, v),
                Target::OutputSize { width_at, height_at } => {
                    let (w, h) = size_of(v);
                    self.put(width_at, Kind::U32, w.into());
                    self.put(height_at, Kind::U32, h.into());
                }
                _ => {}
            }
        }
    }
}

/// What the option for how far things are drawn makes of the engine's own value of a field; none: it does not concern this one.
fn at_distance(key: &str, own: f64, scale: f64) -> Option<f64> {
    Some(match key {
        "object_detail_distance" if own > 0.0 => (own * scale).clamp(0.15, 4.0),
        "grass_lod" if own > 0.0 => (own * scale).clamp(0.1, 4.0),
        // (From which size on something is left out: it goes the other way, and only things closer than usual are.)
        "small_cull_threshold" if scale < 1.0 && own > 0.0 => (own / scale).min(4.0),
        "small_cull_threshold" if scale < 1.0 => ((1.0 - scale) * 2.5).clamp(0.0, 4.0),
        _ => return None,
    })
}

const LEVEL_BIAS: &str = "texture_level_bias";

/// The engine adds so many levels to every texture by hand, -1.5 as a Series S and none as a Series X, beside what its upscaler asks for: too sharp
/// for ours, fine patterns are grain. So none under them, and its own again under its own; none said: it does not concern this one.
fn level_bias(key: &str, own: f64, ours_upscales: bool) -> Option<f64> {
    (key == LEVEL_BIAS && own < 0.0).then_some(if ours_upscales { 0.0 } else { own })
}

const FLARES: &str = "lens_flares_screen_res_div_exponent";

/// The engine takes what shines out of a picture made smaller by this power of two, and lays its stars and halos over the frame by the pixel. With an
/// upscaler of ours that picture is as large as the screen and not as what the engine drew, so from 1440 lines on lamps at night had stars twice as
/// large. So it is made smaller once more where it has more than 270 lines, as many as on the console. (Origin: NOTICE.md.)
fn flares(key: &str, own: f64, ours_upscales: bool, lines: Option<u32>) -> Option<f64> {
    let large = ours_upscales && lines.is_some_and(|lines| lines >> 2 > 270);
    (key == FLARES).then(|| if large { own.max(3.0) } else { own })
}

/// What goes by who upscales, where the player chose nothing.
fn by_upscaler(key: &str, own: f64, ours_upscales: bool, output: Option<(u32, u32)>) -> Option<f64> {
    level_bias(key, own, ours_upscales).or_else(|| flares(key, own, ours_upscales, output.map(|(_, lines)| lines)))
}

/// The engine is about to make these settings current: the player's go in. What there is to say, the first time.
///
/// # Safety
/// `block` is a block of the engine's settings, and nobody else is at it.
unsafe fn applying(s: &mut State, block: Block) -> Option<String> {
    let first = s.output.is_none();
    let ours_upscales = crate::render::upscaler::to_be_ours();
    let upscaled = upscaled(&s.opts);
    let scale = s.opts.iter().find(|o| o.def.target == Target::DrawScale).and_then(Opt::value);
    let mut ours = Vec::new();
    // SAFETY: by contract; the places of the fields are the table's.
    unsafe {
        let output = s.output.or_else(|| chosen(&s.opts).map(|(shape, _)| shape.output)).or_else(|| {
            let o = s.opts.iter().find(|o| o.def.at_launch())?;
            Some(shape::listed(size_of(block.has(o.def.target)?)))
        });
        for o in &mut s.opts {
            let Some(was) = block.has(o.def.target) else { continue };
            let own = *o.own.get_or_insert(was);
            let now = o.for_engine(upscaled).or_else(|| at_distance(o.def.key, own, scale?)).or_else(|| by_upscaler(o.def.key, own, ours_upscales, output));
            let now = o.in_this_run(now);
            let now = o.on_this_card(now, was);
            o.first.get_or_insert(now);
            if now.is_none() && o.value().is_some() {
                ours.push(format!("{} stays {} ({} is only for the engine's own upscaler)", o.def.key, o.text(was), o.text(o.value().unwrap_or_default())));
            }
            if let Some(v) = now {
                block.takes(o.def.target, v);
                ours.push(format!("{} = {} (it had {})", o.def.key, o.text(v), o.text(was)));
            }
            if o.def.key == "object_detail_distance" {
                s.applied_lod = Some(now.unwrap_or(was) as f32);
            }
        }
        // The size of the picture is settled once: the engine makes its pictures once.
        if let Some(o) = s.opts.iter().find(|o| o.def.at_launch()) {
            let (w, h) = size_of(block.has(o.def.target).unwrap_or_default());
            let chosen = chosen(&s.opts).map(|(shape, _)| shape.output);
            let (w, h) = *s.output.get_or_insert_with(|| chosen.unwrap_or_else(|| shape::listed((w, h))));
            block.takes(o.def.target, size(w, h));
            interface(block, (w, h));
            ours.push(format!("the picture is {w}x{h}"));
        }
    }
    first.then(|| ours.join(", "))
}

/// What of the engine's current settings is not what the player chose, or the engine had at first where he chose nothing: a mod changed it, or the
/// game did. (Nothing in F1 shows it, and a player's "all at default" is not true then.)
///
/// # Safety
/// As for [`applying`]; it is only read.
unsafe fn otherwise(s: &State, block: Block) -> String {
    let ours_upscales = crate::render::upscaler::to_be_ours();
    let upscaled = upscaled(&s.opts);
    let scale = s.opts.iter().find(|o| o.def.target == Target::DrawScale).and_then(Opt::value);
    let mut found = Vec::new();
    // (The size of the picture is ours to settle, and what the engine has not heard of yet is no difference.)
    for o in s.opts.iter().filter(|o| !o.def.at_launch() && !s.changed.contains(&o.def.key)) {
        // SAFETY: by contract; the places of the fields are the table's.
        let (Some(own), Some(is)) = (o.own, unsafe { block.has(o.def.target) }) else { continue };
        let of_upscaler = || by_upscaler(o.def.key, own, ours_upscales, s.output);
        let meant = o.for_engine(upscaled).or_else(|| at_distance(o.def.key, own, scale?)).or_else(of_upscaler);
        let meant = o.at_most(o.in_this_run(meant).unwrap_or(own));
        if (is - meant).abs() > 1e-3 {
            found.push(format!("{} = {} (meant to be {})", o.def.key, o.text(is), o.text(meant)));
        }
    }
    found.join(", ")
}

/// How often the engine asks between two looks at what it has ([`otherwise`]): some seconds.
const LOOKS: u32 = 256;

/// Looks now and then, and writes down what is not as F1 has it whenever that is something else than before.
///
/// # Safety
/// `manager` is the engine's keeper of its settings, as `m` has it, and nobody else is at it.
unsafe fn look(manager: usize, m: &SettingsManager) {
    static ASKS: AtomicU32 = AtomicU32::new(0);
    static SAID: Mutex<(String, u32)> = Mutex::new((String::new(), 0));
    /// (What changes all the time is not to fill the log.)
    const MOST: u32 = 24;
    // SAFETY: by contract.
    if ASKS.fetch_add(1, Relaxed) % LOOKS != LOOKS - 1 || unsafe { waits(manager, m) } {
        return;
    }
    let found = {
        let guard = state();
        let Some(s) = guard.as_ref().filter(|s| s.output.is_some()) else { return };
        // SAFETY: by contract.
        unsafe { otherwise(s, Block((manager + m.current_at) as *mut u8)) }
    };
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.0 != found && said.1 < MOST {
        match found.as_str() {
            "" => tracing::info!("settings: the engine has them as F1 does again"),
            _ => tracing::info!("settings: the engine has some otherwise than F1, by a mod or the game itself: {found}"),
        }
        *said = (found, said.1 + 1);
    }
}

/// The most frames a second in these settings.
///
/// # Safety
/// As for [`applying`].
unsafe fn rate(block: Block) -> Option<u32> {
    let def = SETTINGS.iter().find(|def| def.key == "frame_rate")?;
    // SAFETY: by contract.
    unsafe { block.has(def.target) }.map(|v| v as u32)
}

/// Keep the interface dimensions in agreement with the back buffer allocation.
///
/// # Safety
/// As for [`applying`].
unsafe fn interface(block: Block, output: (u32, u32)) {
    const OWN: usize = 0x638;
    const WIDTH: usize = 0x63C;
    const HEIGHT: usize = 0x640;
    // SAFETY: by contract; read in the engine's code.
    unsafe {
        let own = engine::budget::own_plane(output);
        block.put(OWN, Kind::Bool, f64::from(own.is_some()));
        if let Some((w, h)) = own {
            block.put(WIDTH, Kind::U32, f64::from(w));
            block.put(HEIGHT, Kind::U32, f64::from(h));
        }
    }
}

static BASE: OnceLock<usize> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LOD_INIT: AtomicUsize = AtomicUsize::new(0);
static WORLD_LOD: AtomicUsize = AtomicUsize::new(0);
static CHECK_DRAW: AtomicBool = AtomicBool::new(false);

/// Restores `world` from `1.0` back to the last applied `object_detail_distance` when owned by saved/live settings.
fn restore_world_lod(s: &State, world: &mut f32) -> Option<f32> {
    let owned = s.opts.iter().any(|o| matches!(o.def.key, "draw_distance" | "object_detail_distance") && o.value().is_some());
    let lod = s.applied_lod?;
    if owned && *world == 1.0 && lod != 1.0 && lod > 0.0 && lod <= 4.0 {
        *world = lod;
        Some(lod)
    } else {
        None
    }
}

/// Hooks the title's world LOD initializer (`0x1DF5040`) so a saved `draw_distance` / `object_detail_distance`
/// is not silently reset to `1.0` when the world finishes initializing.
extern "system" fn lod_init() {
    // SAFETY: the checked initializer takes no arguments.
    let original: extern "system" fn() = unsafe { std::mem::transmute(LOD_INIT.load(Acquire)) };
    original();
    let at = WORLD_LOD.load(Acquire);
    if at != 0 {
        let restored = state().as_ref().and_then(|s| {
            // SAFETY: hash-checked aligned float owned by this initializer on the startup thread.
            unsafe { restore_world_lod(s, &mut *(at as *mut f32)) }
        });
        if let Some(v) = restored {
            tracing::info!("settings: restored object_detail_distance = {v} after world LOD initialization");
        }
        CHECK_DRAW.store(true, Release);
    }
}

extern "system" fn apply(manager: usize, block: *mut u8, flag: u32) -> u64 {
    let told = state().as_mut().map(|s| {
        let given = s.opts.iter().any(|o| o.def.at_launch() && o.value().is_some());
        // SAFETY: the engine's settings, which it is about to copy.
        let (said, rate) = unsafe { (applying(s, Block(block)), rate(Block(block))) };
        // (How long a frame takes is the renderer's. The engine counts its time by this field from now on, and not from when the player chose: before
        // the world is there that can be long ago, and with more frames than the field says its time would run too fast.)
        crate::render::frames::limit(rate);
        (said, s.output.filter(|_| !given))
    });
    if let Some((Some(said), output)) = told {
        tracing::info!("settings: the engine's first ones: {said}");
        // (A size it kept itself is not known before.)
        if let (Some((w, h)), Some(&base)) = (output, BASE.get()) {
            // SAFETY: the program of this build, which makes its pictures after this.
            if let Err(why) = unsafe { engine::budget::fit(base, w, h) } {
                tracing::error!("{why}");
                engine::budget::no_room_apart();
                // SAFETY: the engine's settings, which it is about to copy.
                unsafe { interface(Block(block), (w, h)) };
            }
        }
    }
    // SAFETY: the engine's function, with its own arguments.
    unsafe {
        let original: extern "system" fn(usize, *mut u8, u32) -> u64 = std::mem::transmute(ORIGINAL.load(Relaxed));
        original(manager, block, flag)
    }
}

/// Something waits for the engine to hear of it.
static CHANGED: AtomicBool = AtomicBool::new(false);

/// Whether a change is still to be handed to the engine.
pub(crate) fn changes() -> bool {
    CHANGED.load(Acquire)
}
static ASKED: AtomicUsize = AtomicUsize::new(0);
/// So much memory of the card's may be in pictures the engine gave up for the change before when it hears of the next: a change may have it make
/// all of them anew, and there is not room for many sets of them.
const GIVEN_UP: u64 = 512 << 20;
/// When the player last chose something for which the engine makes its pictures anew ([`When::Reset`]).
static PICKED: Mutex<Option<Instant>> = Mutex::new(None);
/// The frame in which such a choice last went to the engine.
static TAKEN: AtomicU64 = AtomicU64::new(0);
/// Who goes through the values of such an option in a menu means the one he stops at. (A pad's or key's repeat takes a tenth of a second for each.)
const SETTLED: Duration = Duration::from_millis(400);
/// So many frames of the engine's come between two such changes: those with the pictures of the first are through by then, and what it gave up is gone.
const APART: u64 = 12;

/// Whether the engine may hear of a choice made so long ago, when it heard of the one before so many frames ago.
fn settled(picked: Option<Duration>, frames: u64) -> bool {
    picked.is_none_or(|ago| ago >= SETTLED && frames >= APART)
}
/// What the option for how far things are drawn changes ([`at_distance`]).
const BY_DISTANCE: [&str; 3] = ["object_detail_distance", "grass_lod", "small_cull_threshold"];

/// Puts what the player changed into a copy of the engine's settings. What it was, for the log.
///
/// # Safety
/// As for [`applying`].
unsafe fn changing(s: &mut State, block: Block) -> String {
    let changed = std::mem::take(&mut s.changed);
    let farther = changed.contains(&"draw_distance");
    let ours_upscales = crate::render::upscaler::to_be_ours();
    let upscaled = upscaled(&s.opts);
    let scale = s.opts.iter().find(|o| o.def.target == Target::DrawScale).and_then(Opt::value);
    let mut given = Vec::new();
    for o in &mut s.opts {
        let key = o.def.key;
        let Some(own) = o.own.filter(|_| changed.contains(&key) || (farther && BY_DISTANCE.contains(&key))) else { continue };
        let v = o.for_engine(upscaled).or_else(|| at_distance(key, own, scale?)).or_else(|| by_upscaler(key, own, ours_upscales, s.output));
        let v = o.in_this_run(v);
        let v = o.on_this_card(v, own).unwrap_or(own);
        // SAFETY: by contract.
        unsafe { block.takes(o.def.target, v) };
        if key == "object_detail_distance" {
            s.applied_lod = Some(v as f32);
        }
        given.push(format!("{key} = {}", o.text(v)));
    }
    given.join(", ")
}

/// The engine asks once a frame whether its settings want something done. What the player changed meanwhile goes to it then, the way its own menus
/// would change it: a copy of what is current with the new values in it, given to its function for that. It makes them current when it is time.
extern "system" fn asked(manager: usize) -> u64 {
    engine::finer::frame();
    crate::system::frame();
    // SAFETY: the engine's keeper of its settings, on the thread that looks after them.
    unsafe { leonida_native_usual::light::settings::keep_up(manager) };
    if CHECK_DRAW.swap(false, AcqRel) {
        let at = WORLD_LOD.load(Acquire);
        if at != 0 {
            let restored = state().as_ref().and_then(|s| {
                // SAFETY: hash-checked world LOD float in the loaded title image.
                unsafe { restore_world_lod(s, &mut *(at as *mut f32)) }
            });
            if let Some(v) = restored {
                tracing::info!("settings: restored object_detail_distance = {v} on frame check");
            }
        }
    }
    if CHANGED.load(Acquire)
        && crate::render::pictures_given_up() < GIVEN_UP
        && settled(
            PICKED.lock().unwrap_or_else(|e| e.into_inner()).map(|at| at.elapsed()),
            crate::render::frames::now().saturating_sub(TAKEN.load(Relaxed)),
        )
        && let Some(m) = engine::places().ok().and_then(|places| places.settings.as_ref())
    {
        // SAFETY: the engine's keeper of its settings, on the thread that looks after them.
        unsafe { hand_over(manager, m) };
    }
    if let Some(m) = engine::places().ok().and_then(|places| places.settings.as_ref()) {
        // SAFETY: as above.
        unsafe { look(manager, m) };
    }
    // SAFETY: the engine's function, with its own argument.
    let original: extern "system" fn(usize) -> u64 = unsafe { std::mem::transmute(ASKED.load(Relaxed)) };
    original(manager)
}

/// Whether the engine is still at the change before: what is current is not what it was given yet.
///
/// # Safety
/// As for [`hand_over`].
unsafe fn waits(manager: usize, m: &SettingsManager) -> bool {
    // SAFETY: by contract.
    [m.pending_flag_at, m.restart_flag_at].iter().any(|at| unsafe { ((manager + at) as *const u8).read() } != 0)
}

/// # Safety
/// `manager` is the engine's keeper of its settings, as `m` has it, and nobody else is at it.
unsafe fn hand_over(manager: usize, m: &SettingsManager) {
    // SAFETY: by contract.
    if unsafe { waits(manager, m) } {
        // (It is still at the change before: with the next frame, then.)
        return;
    }
    let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
    let block = copy.as_mut_ptr().cast::<u8>();
    let given = {
        let mut guard = state();
        let Some(s) = guard.as_mut() else { return };
        CHANGED.store(false, Relaxed);
        if PICKED.lock().unwrap_or_else(|e| e.into_inner()).take().is_some() {
            TAKEN.store(crate::render::frames::now(), Relaxed);
        }
        // SAFETY: as many bytes on both sides; the copy is ours alone.
        unsafe {
            std::ptr::copy_nonoverlapping((manager + m.current_at) as *const u8, block, BLOCK_SIZE);
            changing(s, Block(block))
        }
    };
    if given.is_empty() {
        return;
    }
    // SAFETY: the function in the keeper's own table; it copies the block.
    let took = unsafe {
        let table = (manager as *const usize).read();
        let take: extern "system" fn(usize, *const u8) -> u8 = std::mem::transmute(((table + m.set_slot) as *const usize).read());
        take(manager, block) & 1 != 0
    };
    tracing::info!("settings: the engine {}: {given}", if took { "changes" } else { "has already" });
}

/// Puts [`applying`] before the engine's own function that makes settings current, and [`asked`] before the one that says whether there are new ones.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet; [`load`] was called.
pub unsafe fn install(base: usize) -> Result<(), String> {
    let _ = BASE.set(base);
    let manager = engine::places()?.settings.as_ref().ok_or("the engine: its settings are not in the table for this build")?;
    let f = &manager.apply;
    // SAFETY: by contract; the bytes are compared.
    unsafe {
        let chosen = state().as_ref().and_then(|s| chosen(&s.opts));
        if let Some((shape::Shape { output: (w, h), smaller }, why)) = chosen {
            engine::budget::fit(base, w, h)?;
            engine::shapes::fit(base, w, h)?;
            if engine::budget::wide() {
                let interface = engine::budget::interface_size(w, h);
                engine::wide_interface::install(base)?;
                let edges = wanted(Target::HudPlacement).map_or_else(|| leonida_native_menu::hud::at_the_edges_by_itself((w, h)), |at| at == 1.0);
                engine::wide_interface::keep_shapes(base, (w, h), interface, edges);
                if edges {
                    // (What F3 shows stands at the left end of the game's HUD, which is the screen's then.)
                    leonida_native_menu::hud::interface_to_the_edges();
                }
                // (A mod may have its own there. The map works without it.)
                if let Err(why) = engine::map_cursor::install(base, interface) {
                    tracing::warn!("{why}");
                }
            }
            crate::render::canvas::set_smaller(smaller);
            if let Some((sw, sh)) = smaller {
                tracing::info!("settings: supersampling: the engine makes {w}x{h}, the window is for {sw}x{sh}");
            }
            if let Some(why) = why {
                tracing::warn!("settings: {why}: it is {w}x{h}");
            }
        }
        WORLD_LOD.store(base + manager.world_lod, Release);
        if let Err(e) = leonida_native_loader::detour(base + manager.lod_init.rva, manager.lod_init.entry, manager.lod_init.rip_relative, lod_init as *const () as usize, &LOD_INIT) {
            tracing::warn!("settings: world LOD initialization hook unavailable at +{:#x}: {e}", manager.lod_init.rva);
        }
        let ours = [(f, apply as *const () as usize, &ORIGINAL), (&manager.needs_update, asked as *const () as usize, &ASKED)];
        for (f, ours, original) in ours {
            leonida_native_loader::detour(base + f.rva, f.entry, f.rip_relative, ours, original).map_err(|e| format!("settings: the engine's at +{:#x}: {e}", f.rva))?;
        }
    }
    engine::cutscene_bars::show(wanted(Target::Ours(Ours::CutsceneBars)) != Some(0.0));
    Ok(())
}

#[cfg(test)]
mod tests {
    use leonida_native_game::settings::BLOCK_SIZE;

    use super::*;
    use std::os::windows::fs::OpenOptionsExt as _;

    fn opts(text: &str) -> Vec<Opt> {
        let mut all = options(Path::new("settings.ini"), &file::File::parse(text));
        // (Whoever runs the tests may have some of the variables.)
        all.iter_mut().for_each(|o| o.env = None);
        all
    }

    fn opt<'a>(all: &'a mut [Opt], key: &str) -> &'a mut Opt {
        all.iter_mut().find(|o| o.def.key == key).unwrap()
    }

    fn setting(key: &str) -> &'static Setting {
        SETTINGS.iter().find(|s| s.key == key).unwrap()
    }

    #[test]
    fn what_somebody_else_changed_is_named() {
        let mut memory = vec![0u128; BLOCK_SIZE.div_ceil(16)];
        let block = Block(memory.as_mut_ptr().cast());
        let field = |key: &str| match setting(key).target {
            Target::Field { at, kind } => (at, kind),
            _ => panic!("{key} is a field"),
        };
        let (shadows, kind) = field("rt_local_shadows");
        let mut s = State {
            path: PathBuf::new(),
            unread: None,
            turned_off: None,
            opts: opts("[picture]\nshadow_soft_shadows = high\n"),
            output: None,
            changed: Vec::new(),
            applied_lod: None,
        };
        let soft = opt(&mut s.opts, "shadow_soft_shadows").value().unwrap();
        // SAFETY: a block of our own, as large as the engine's.
        unsafe {
            block.put(shadows, kind, 1.0);
            applying(&mut s, block);
            assert_eq!(otherwise(&s, block), "", "as the engine and the player have it");
            block.put(shadows, kind, 3.0);
            let found = otherwise(&s, block);
            assert!(found.starts_with("rt_local_shadows = ") && !found.contains(','), "{found}");
            let (at, kind) = field("shadow_soft_shadows");
            block.put(at, kind, soft + 1.0);
            assert!(otherwise(&s, block).contains("shadow_soft_shadows = "));
            // The player has just chosen it, and the engine has not heard of it.
            s.changed.push("shadow_soft_shadows");
            assert_eq!(otherwise(&s, block), found);
        }
    }

    #[test]
    fn the_last_good_value_counts_and_the_environment_before_it() {
        let mut all = opts("[picture]\nframe_rate = 30\nframe_rate = 40\nframe_rate = 45\nvignette = OFF\nvignette = typo\nheat_haze = off\nheat_haze = default\nwho = 1\nstray\n");
        assert_eq!(opt(&mut all, "frame_rate").value(), Some(40.0));
        assert_eq!((opt(&mut all, "vignette").value(), opt(&mut all, "heat_haze").value()), (Some(0.0), None));
        let rate = opt(&mut all, "frame_rate");
        rate.env = Some(144.0);
        assert_eq!((rate.value(), rate.text(144.0), rate.text(40.0)), (Some(144.0), "144".into(), "40".into()));
    }

    #[test]
    fn a_variable_that_says_what_the_files_say_holds_nothing_fixed() {
        let mut all = opts("");
        let intro = opt(&mut all, "skip_intro");
        let on = choice(intro.def, "on");
        for (variable, said, same) in [(Some(1.0), on, true), (Some(0.0), on, false), (Some(1.0), Some(None), false), (Some(1.0), None, false), (None, on, false)] {
            intro.env = variable;
            assert_eq!(same_as_the_variable(intro, said), same, "{variable:?} {said:?}");
            assert_eq!(intro.env, variable.filter(|_| !same));
        }
    }

    /// Mandy's files are the truth: what an earlier start or an earlier version left in this engine's own file does not come back over them.
    #[test]
    fn what_mandys_files_say_counts_over_this_engines_own() {
        let mut all = opts("upscaler_mode = quality\nfirst_person = on\nvignette = off\npace = 2\n");
        follow(&mut all, &leonida_native_menu::given("upscaler_mode = balanced\n", "", None, false, Default::default()));
        let text = |all: &mut [Opt], key: &str| {
            let o = opt(all, key);
            o.pick.map_or("default", |i| o.def.choices[i].text)
        };
        assert_eq!(["upscaler_mode", "first_person", "vignette", "pace"].map(|key| text(&mut all, key)), ["balanced", "off", "on", "2"]);
    }

    /// The option a card is lost with is Mandy's: off at the next start and at those after it, not raised again by the file that has it raised.
    #[test]
    fn what_the_card_was_lost_with_goes_out_of_mandys_file() {
        let at = std::env::temp_dir().join(format!("leonida-native-lost-mandys-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        let (own, theirs) = (at.join("native-settings.ini"), at.join("settings.ini"));
        std::fs::write(&theirs, "picture_preset = ps5-pro\nrt_local_shadows = ultra\nvignette = on ; mine\n").unwrap();
        let start = || {
            let mut opts = options(&own, &file::File::parse(""));
            follow(&mut opts, &leonida_native_menu::given(&std::fs::read_to_string(&theirs).unwrap(), "", None, false, Default::default()));
            let off = without_what_lost_the_card(&own, &mut opts, |key| leonida_native_menu::turn_off(&at, key));
            (off.map(|(key, _)| key), opts.iter().find(|o| o.def.key == "rt_local_shadows").unwrap().value())
        };
        assert_eq!(start(), (None, Some(3.0)));
        std::fs::write(loss(&own), "rt_local_shadows").unwrap();
        assert_eq!(start(), (Some(vec!["rt_local_shadows"]), None));
        assert_eq!(start(), (None, None));
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "picture_preset = ps5-pro\nrt_local_shadows = default\nvignette = on ; mine\n");
        assert!(!own.exists());
        std::fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn a_variable_may_say_it_in_its_own_words() {
        let all = [
            ("frame_rate", "144", Some(144.0)),
            ("frame_rate", "0", None),
            ("frame_rate", "fast", None),
            ("traffic_density", "75%", Some(0.75)),
            ("traffic_density", "0.5", Some(0.5)),
            ("traffic_density", "9", None),
            ("display_mode", " Windowed ", Some(0.0)),
            ("display_mode", "fullscreen", Some(1.0)),
            ("resolution", "2560x1440", Some(size(2560, 1440))),
            ("resolution", "2560x1441", None),
            ("hdr", "true", Some(1.0)),
            ("hdr_paper_white", "203", Some(203.0)),
            ("hdr_paper_white", "20", None),
            ("frame_pacer", "steady", Some(1.0)),
            ("upscaler", "off", Some(0.0)),
            ("first_person", "1", Some(1.0)),
            ("exposure", "-0.3", Some(-0.3)),
            ("exposure", "+0.5", Some(0.5)),
            ("exposure", "off", Some(0.0)),
            ("exposure", "3", None),
            ("color_saturation", "0.85", Some(0.85)),
            ("color_saturation", "2", None),
            ("color_warmth", "+0.4", Some(0.4)),
            ("color_tint", "gold", Some(50.0)),
            ("color_tint", "215", Some(215.0)),
            ("color_grain", "off", Some(0.0)),
            ("resolution", "1440p", Some(size(2560, 1440))),
            ("resolution", "4K", Some(size(3840, 2160))),
            ("resolution", "1080x", None),
            ("hud_scale", "75%", Some(0.75)),
            ("hud_scale", "2", None),
            ("hud_placement", "Screen Edges", Some(1.0)),
            ("frame_generation", "1", Some(1.0)),
            ("frame_generation", "4", Some(3.0)),
            ("frame_generation", "6x", Some(5.0)),
            ("frame_generation", "7", None),
            ("draw_distance", "50%", Some(0.5)),
            ("adapter", "#2", Some(2.0)),
            ("adapter", "0", None),
            ("pace", "auto", Some(-1.0)),
            ("pace", "8", Some(8.0)),
            ("pause_idle", "90", Some(90.0)),
            ("dsp_gain", "150%", Some(1.5)),
            ("skip_intro", "all", Some(2.0)),
        ];
        for (key, text, want) in all {
            assert_eq!(meant(setting(key), text), want, "{key}={text}");
        }
    }

    /// The menu writes `#2`. Read as a comment, the choice was gone at every start.
    #[test]
    fn the_card_chosen_in_the_menu_is_read_again() {
        for (line, value) in [("adapter = #2", Some(2.0)), ("adapter = #2 ; mine", Some(2.0)), ("adapter = #2 # mine", Some(2.0)), ("adapter = # 2", None), ("adapter = default # 2", None)] {
            assert_eq!(opt(&mut opts(line), "adapter").value(), value, "{line}");
        }
        for (line, value) in [("frame_rate = 60 # 2", Some(60.0)), ("frame_rate = 60 #2", Some(60.0)), ("frame_rate = 60;", Some(60.0))] {
            assert_eq!(opt(&mut opts(line), "frame_rate").value(), value, "{line}");
        }
    }

    /// Else a card that has such memory by NVIDIA's driver alone is refused where the pipelines are made, and every one is made in the game.
    #[test]
    fn who_only_compiles_hears_of_the_cards_memory_and_writes_nothing() {
        let folder = std::env::temp_dir().join(format!("leonida-native-compiles-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("settings.ini");
        for (text, on) in [("[picture]\nnvapi_cvv = on\n", true), ("nvapi_cvv = off\n", false), ("nvapi_cvv = on\n", true), ("frame_rate = 60\n", false)] {
            std::fs::write(&path, text).unwrap();
            of_the_card(&path, &[]);
            assert_eq!(crate::render::cvv::asked(), on, "{text}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
        // (Nor would the game find what was compiled with other samplers in programs than its own.)
        std::fs::write(&path, "anisotropic_16 = off\n").unwrap();
        of_the_card(&path, &[]);
        assert!(!crate::render::samplers::finer_asked());
        std::fs::remove_file(&path).unwrap();
        of_the_card(&path, &[]);
        assert!(!path.exists() && !crate::render::cvv::asked() && crate::render::samplers::finer_asked());
        std::fs::remove_dir(&folder).unwrap();
    }

    /// Else `play` makes the programs for one card and the game draws with another.
    #[test]
    fn the_card_in_the_file_is_known_before_the_game() {
        // (The variable counts before the file.)
        if std::env::var_os("LEONIDA_NATIVE_ADAPTER").is_some() {
            return;
        }
        let folder = std::env::temp_dir().join(format!("leonida-native-card-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("settings.ini");
        assert_eq!(card_as_set(&path), None);
        assert!(!path.exists());
        for (text, which) in [("[picture]\nadapter = #2\n", Some(2)), ("adapter = default\n", None), ("frame_rate = 60\n", None)] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(card_as_set(&path), which, "{text}");
        }
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&folder).unwrap();
    }

    #[test]
    fn the_engine_makes_no_work_for_a_queue_that_is_not_there() {
        let mut all = opts("[untested]\nasync_compute_enabled = on\n");
        let of = opt(&mut all, OFF_HERE);
        crate::engine::threads::TEST_ONE_QUEUE.set(true);
        assert!([false, true].iter().all(|&upscaled| of.for_engine(upscaled) == Some(0.0)), "whatever the file says");
        assert!(opt(&mut opts(""), OFF_HERE).for_engine(true) == Some(0.0), "and if it says nothing");
        assert!(idle(setting(OFF_HERE)) && !idle(setting("vignette")));
        crate::engine::threads::TEST_ONE_QUEUE.set(false);
        assert_eq!(of.for_engine(true), Some(1.0), "the queue is there: the player's word counts");
    }

    #[test]
    fn the_log_names_what_cannot_be_done_yet() {
        let text = "reflex = on\nhdr = off\ndepth_of_field = off\nvignette = on\naim_vignette = off\nframe_generation = 2x\nframe_generator = dlss\nray_reconstruction = off\nframe_rate = 60\npanel_scale = 100%\n";
        let missing: Vec<_> = opts(text).iter().filter(|o| o.value().is_some() && idle(o.def)).map(|o| o.def.key).collect();
        let mut want: Vec<&str> = vec![];
        want.sort_by_key(|k| SETTINGS.iter().position(|s| s.key == *k));
        assert_eq!(missing, want);
    }

    /// What an earlier port writes: its names of today and of before, its own values, its other sections.
    #[test]
    fn a_file_of_mandys_is_read_and_kept() {
        let theirs = "[picture]\nresolution = 2560x1440\ndraw_distance = 70%\nupscaler = dittosr\nframe_generator = mvfg\nframe_generation = 6x\nnvapi_cvv = on\nframe_warp = on\nframe_warp_reach = 2.5°\n\
            [untested]\ntexture_distance_all = 2\n[layer]\npipeline_cache_dir = D:\\a\n[controller]\nbind_a = b\n";
        let mut all = opts(theirs);
        let mut value = |key: &str| opt(&mut all, key).value();
        assert_eq!((value("resolution"), value("draw_distance"), value("texture_distance_all")), (Some(size(2560, 1440)), Some(0.7), Some(2.0)));
        assert_eq!((value("nvapi_cvv"), value("frame_warp"), value("frame_warp_reach")), (Some(1.0), Some(1.0), Some(2.5)));
        assert_eq!((value("upscaler"), value("frame_generator"), value("frame_generation")), (Some(3.0), Some(3.0), Some(5.0)));
        let mut file = file::File::parse(theirs);
        // (Nobody is warned: each key and value is known here, or known to be another's.)
        for e in file.entries() {
            let known = SETTINGS.iter().find(|s| s.key == e.key).map_or(anothers_key(e.key), |s| choice(s, e.value).is_some());
            assert!(known, "{} = {}", e.key, e.value);
        }
        assert_eq!(file.strays().count(), 0);
        file.set("draw_distance", "50%", "picture");
        assert_eq!(file.text(), theirs.replace("70%", "50%"));
        // The names from before.
        let mut all = opts("lod_scale = 2\ndraw_scale = 50%\n");
        assert_eq!((opt(&mut all, "object_detail_distance").value(), opt(&mut all, "draw_distance").value()), (Some(2.0), Some(0.5)));
        assert!(!anothers_key("who") && anothers_key("language"));
    }

    #[test]
    fn a_choice_changes_one_line_of_the_players_file() {
        let folder = std::env::temp_dir().join(format!("leonida-native-settings-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("settings.ini");
        // None yet: all of it is written, and reads as nothing set.
        keep(&path, setting("first_person"), "on").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let set: Vec<_> = opts(&text).iter().filter(|o| o.value().is_some()).map(|o| o.def.key).collect();
        assert_eq!(set, ["first_person"]);
        // The player's own, with notes, other line ends and keys nobody here knows.
        let theirs = "; mine\r\n[picture]\r\nhdr = on ; for the TV\r\nsync_interval_of_mine = 1\r\nfirst_person = on\r\n";
        std::fs::write(&path, theirs).unwrap();
        keep(&path, setting("first_person"), "off").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs.replace("first_person = on", "first_person = off"));
        // Somebody else wrote it meanwhile: theirs stays.
        assert!(write(&path, Some("what it was"), "ours").is_err());
        assert!(write(&path, None, "ours").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs.replace("first_person = on", "first_person = off"));
        // Written with an editor that takes two bytes for a letter: read all the same, and written the usual way.
        let wide = |text: &str| [vec![0xFF, 0xFE], text.encode_utf16().flat_map(u16::to_le_bytes).collect()].concat();
        std::fs::write(&path, wide(theirs)).unwrap();
        keep(&path, setting("first_person"), "off").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs.replace("first_person = on", "first_person = off"));
        // Somebody has it for himself for a moment.
        let held = std::fs::File::options().read(true).share_mode(0).open(&path).unwrap();
        assert!(std::fs::read(&path).is_err());
        std::thread::scope(|s| {
            s.spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                drop(held);
            });
            keep(&path, setting("first_person"), "on").unwrap();
        });
        assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1, "nothing is left over");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_engines_settings_get_the_players_and_keep_the_rest() {
        let mut block = vec![0u8; BLOCK_SIZE];
        let b = Block(block.as_mut_ptr());
        let field = |key: &str| match setting(key).target {
            Target::Field { at, kind } => (at, kind),
            _ => panic!("{key} is no field"),
        };
        let (rate, lod, grass, small) = (field("frame_rate"), field("object_detail_distance"), field("grass_lod"), field("small_cull_threshold"));
        let Target::OutputSize { width_at, height_at } = setting("resolution").target else { panic!() };
        // SAFETY: a block of this test's.
        unsafe {
            let fill = || {
                b.put(rate.0, rate.1, 30.0);
                b.put(lod.0, lod.1, 1.0);
                b.put(grass.0, grass.1, 0.5);
                b.put(small.0, small.1, 0.0);
                b.put(width_at, Kind::U32, 1920.0);
                b.put(height_at, Kind::U32, 1200.0);
                b.put(0x638, Kind::Bool, 0.0);
            };
            fill();
            let mut s = State { path: PathBuf::new(), unread: None, turned_off: None, opts: opts("frame_rate = 60\ngrass_lod = default\n"), output: None, changed: Vec::new(), applied_lod: None };
            opt(&mut s.opts, "draw_distance").env = Some(0.5);
            let said = applying(&mut s, b).unwrap();
            assert!(said.contains("frame_rate = 60 (it had 30)") && said.contains("the picture is 1920x1080"), "{said}");
            let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-5, "{a} {b}");
            near(b.get(rate.0, rate.1), 60.0);
            assert_eq!(super::rate(b), Some(60));
            near(b.get(lod.0, lod.1), 0.5);
            near(b.get(grass.0, grass.1), 0.25);
            near(b.get(small.0, small.1), 1.25);
            // The size the engine does not have, and nobody chose, became one it has, and the interface has its own picture.
            assert_eq!((b.get(width_at, Kind::U32), b.get(height_at, Kind::U32)), (1920.0, 1080.0));
            assert_eq!([0x638, 0x63C, 0x640].map(|at| b.get(at, if at == 0x638 { Kind::Bool } else { Kind::U32 })), [1.0, 3840.0, 2160.0]);
            // Again: the same comes out of it, and nothing is said.
            fill();
            assert_eq!(applying(&mut s, b), None);
            near(b.get(lod.0, lod.1), 0.5);
            assert_eq!(b.get(height_at, Kind::U32), 1080.0);
            super::interface(b, (5120, 1440));
            assert_eq!([0x638, 0x63C, 0x640].map(|at| b.get(at, if at == 0x638 { Kind::Bool } else { Kind::U32 })), [1.0, 7680.0, 2160.0]);
            // As large as the interface's picture: that is kept apart all the same.
            let mut s = State { path: PathBuf::new(), unread: None, turned_off: None, opts: opts(""), output: None, changed: Vec::new(), applied_lod: None };
            b.put(width_at, Kind::U32, 3840.0);
            b.put(height_at, Kind::U32, 2160.0);
            assert!(applying(&mut s, b).unwrap().ends_with("the picture is 3840x2160"));
            assert_eq!([0x638, 0x63C, 0x640].map(|at| b.get(at, if at == 0x638 { Kind::Bool } else { Kind::U32 })), [1.0, 3840.0, 2160.0]);
        }
        // One the player chose stays; another shape and a larger picture come out of the options together.
        let of = |text: &str| chosen(&opts(text)).map(|(shape, _)| (shape.output, shape.smaller));
        assert_eq!(of("resolution = 3440x1440\n"), Some(((3440, 1440), None)));
        assert_eq!(of("aspect_ratio = 21:9\n"), None);
        if std::env::var_os("LEONIDA_NATIVE_CONSOLE").is_none() {
            assert_eq!(of("resolution = 2560x1440\naspect_ratio = 21:9\n"), Some(((3440, 1440), None)));
            assert_eq!(of("resolution = 2560x1440\nsupersampling = 1.5\n"), Some(((3840, 2160), Some((2560, 1440)))));
        }
    }

    /// The engine gets all of its settings again with every change of one.
    #[test]
    fn what_counts_from_the_next_start_on_stays_out_of_this_run() {
        let waits = |o: &Opt| o.waits() && o.def.target.in_block() && o.def.env.is_none_or(|_| o.env.is_none());
        let another = |o: &mut Opt| {
            let now = o.value().or(o.own);
            o.pick = o.def.choices.iter().position(|c| Some(c.value) != now);
        };
        // Nothing chosen at the start, and everything.
        for chosen in [false, true] {
            let mut bytes = vec![0u8; BLOCK_SIZE];
            let b = Block(bytes.as_mut_ptr());
            let mut s = State { path: PathBuf::new(), unread: None, turned_off: None, opts: opts(""), output: None, changed: Vec::new(), applied_lod: None };
            if chosen {
                s.opts.iter_mut().filter(|o| waits(o)).for_each(|o| o.pick = Some(o.def.choices.len() - 1));
            }
            // SAFETY: a block of this test's.
            unsafe {
                applying(&mut s, b).unwrap();
                let began: Vec<_> = s.opts.iter().filter(|o| waits(o)).map(|o| (o.def.key, b.has(o.def.target))).collect();
                assert!(began.iter().any(|(key, _)| *key == "shadow_long_shadows") && began.len() > 5, "{began:?}");
                let size = made(&s);
                assert!(size.is_some());
                // The player chooses something else for all of them, and then one that counts at once.
                s.opts.iter_mut().filter(|o| waits(o)).for_each(another);
                another(opt(&mut s.opts, "shadow_soft_shadows"));
                let soft = opt(&mut s.opts, "shadow_soft_shadows").value();
                // (The title takes its own scale while it runs, by the same reset.)
                another(opt(&mut s.opts, "scaling_mode"));
                let scale = opt(&mut s.opts, "scaling_mode").value();
                s.changed.extend(["shadow_soft_shadows", "scaling_mode"]);
                // (Nobody else's doing, before the engine has it and after.)
                assert_eq!(super::otherwise(&s, b), "");
                let said = changing(&mut s, b);
                assert!(said.contains("shadow_soft_shadows = ") && said.contains("scaling_mode = ") && said.matches(" = ").count() == 2, "{said}");
                assert_eq!(applying(&mut s, b), None);
                for &(key, was) in &began {
                    assert_eq!(b.has(setting(key).target), was, "{key} came into the run, chosen at the start: {chosen}");
                }
                assert_eq!(b.has(setting("shadow_soft_shadows").target), soft);
                assert_eq!(b.has(setting("scaling_mode").target), scale);
                assert_eq!(made(&s), size, "the picture's size came into the run, chosen at the start: {chosen}");
                assert_eq!(super::otherwise(&s, b), "");
            }
        }
    }

    /// The sharpness of textures, the place of the radar, raw reflections and the rain went by a choice at once that was said to wait.
    #[test]
    fn what_waits_for_the_next_start_is_told_to_nobody_before() {
        let mut s = State { path: PathBuf::new(), unread: None, turned_off: None, opts: opts(""), output: None, changed: Vec::new(), applied_lod: None };
        let (mut waiting, mut told) = (Vec::new(), Vec::new());
        for def in SETTINGS {
            let mut heard = false;
            let pick = def.choices.len().checked_sub(1);
            take_in(&mut s, def.key, pick, |o| {
                assert!(o.def.key == def.key && o.pick == pick);
                heard = true;
            })
            .unwrap();
            // (The file and the menu have the choice either way.)
            assert_eq!(opt(&mut s.opts, def.key).pick, pick, "{}", def.key);
            let waits = matches!(def.when, When::Start(_));
            assert_eq!(heard, !waits, "{}: told at once: {heard}, waits for the next start: {waits}", def.key);
            if waits { waiting.push(def.key) } else { told.push(def.key) }
        }
        for key in ["mip_bias", "hud_placement", "rr_raw", "weather", "ray_tracing"] {
            assert!(waiting.contains(&key), "{key}");
        }
        for key in ["hud_scale", "rr_preset", "upscaler", "scaling_mode", "sync_interval"] {
            assert!(told.contains(&key), "{key}");
        }
        assert!(!s.changed.is_empty() && !s.changed.iter().any(|key| waiting.contains(key)), "{:?}", s.changed);
    }

    #[test]
    fn the_engine_keeps_counting_its_pictures_under_dlss_and_fsr() {
        let Target::Field { at, kind } = setting("taa").target else { panic!() };
        let mut bytes = vec![0u8; BLOCK_SIZE];
        let b = Block(bytes.as_mut_ptr());
        for (text, has) in [
            ("taa = 0\n", 2.0),
            ("taa = 0\nupscaler = dlss\n", 2.0),
            ("taa = 0\nupscaler = fsr\n", 2.0),
            ("taa = 0\nupscaler = off\n", 0.0),
            ("taa = 1\nupscaler = dlss\n", 1.0),
            ("upscaler = off\n", 2.0),
        ] {
            let mut s = State { path: PathBuf::new(), unread: None, turned_off: None, opts: opts(text), output: None, changed: Vec::new(), applied_lod: None };
            opt(&mut s.opts, "upscaler").env = None;
            // SAFETY: a block of this test's.
            unsafe {
                b.put(at, kind, 2.0);
                let said = applying(&mut s, b).unwrap();
                assert_eq!(b.get(at, kind), has, "{text}");
                assert_eq!(said.contains("taa stays 2 (0 is only for the engine's own upscaler)"), text.starts_with("taa = 0") && has == 2.0, "{said}");
                // (And what it kept is not somebody else's doing.)
                assert!(!super::otherwise(&s, b).contains("taa"), "{text}");
                // Another upscaler while the game runs: the same comes out of it.
                let off = has == 0.0;
                let o = opt(&mut s.opts, "upscaler");
                o.pick = choice(o.def, if off { "dlss" } else { "off" }).unwrap();
                s.changed.push("taa");
                changing(&mut s, b);
                let then = if !text.starts_with("taa") { 2.0 } else if text.starts_with("taa = 1") { 1.0 } else if off { 2.0 } else { 0.0 };
                assert_eq!(b.get(at, kind), then, "{text} and the other upscaler");
            }
        }
    }

    #[test]
    fn a_change_goes_into_a_copy_of_what_the_engine_has() {
        let at = |key: &str| match setting(key).target {
            Target::Field { at, kind } => (at, kind),
            _ => unreachable!(),
        };
        let mut bytes = vec![0u8; BLOCK_SIZE];
        let block = Block(bytes.as_mut_ptr());
        // SAFETY: this test's own.
        let get = |key: &str| unsafe { block.get(at(key).0, at(key).1) };
        let put = |key: &str, v| unsafe { block.put(at(key).0, at(key).1, v) };
        put("frame_rate", 30.0);
        put("object_detail_distance", 1.0);
        put("small_cull_threshold", 1.0);
        let mut s = State { path: PathBuf::new(), unread: None, turned_off: None, opts: opts("frame_rate = 60\n"), output: Some((2560, 1440)), changed: Vec::new(), applied_lod: None };
        // SAFETY: as above.
        let turn = |s: &mut State| unsafe { changing(s, block) };
        // (What the engine had by itself is known from its first settings.)
        for o in &mut s.opts {
            // SAFETY: as above.
            o.own = unsafe { block.has(o.def.target) };
        }
        assert_eq!(turn(&mut s), "");
        let pick = |s: &mut State, key: &'static str, text: &str| {
            let o = s.opts.iter_mut().find(|o| o.def.key == key).unwrap();
            o.pick = choice(o.def, text).unwrap();
            s.changed.push(key);
        };
        pick(&mut s, "frame_rate", "default");
        assert_eq!((turn(&mut s).as_str(), get("frame_rate")), ("frame_rate = 30", 30.0));
        // (Nothing chosen is a limit too: the engine's own.)
        // SAFETY: as above.
        assert_eq!(unsafe { rate(block) }, Some(30));
        // How far things are drawn is three fields, except what the player has set by itself.
        pick(&mut s, "draw_distance", "50%");
        pick(&mut s, "small_cull_threshold", "4");
        turn(&mut s);
        assert_eq!((get("object_detail_distance"), get("small_cull_threshold"), get("grass_lod")), (0.5, 4.0, 0.0));
        pick(&mut s, "draw_distance", "default");
        pick(&mut s, "small_cull_threshold", "default");
        turn(&mut s);
        assert_eq!((get("object_detail_distance"), get("small_cull_threshold")), (1.0, 1.0));
        assert!(s.changed.is_empty());
    }

    /// The Series S's sharpness by hand goes under our upscalers and is written again under the engine's own; the Series X has none.
    #[test]
    fn the_engines_level_bias_goes_by_who_upscales() {
        assert_eq!([true, false].map(|ours| level_bias(LEVEL_BIAS, -1.5, ours)), [Some(0.0), Some(-1.5)]);
        assert_eq!([true, false].map(|ours| level_bias(LEVEL_BIAS, 0.0, ours)), [None; 2]);
        assert_eq!(level_bias("grass_lod", -1.5, true), None);
        assert!(SETTINGS.iter().any(|def| def.key == LEVEL_BIAS));
    }

    #[test]
    fn stars_around_lamps_are_no_larger_with_an_upscaler_of_ours() {
        let at = |own, ours, lines| by_upscaler(FLARES, own, ours, Some((0, lines)));
        assert_eq!([720, 1080, 1440, 2160].map(|lines| at(2.0, true, lines)), [Some(2.0), Some(2.0), Some(3.0), Some(3.0)]);
        assert_eq!((at(2.0, false, 2160), at(4.0, true, 2160)), (Some(2.0), Some(4.0)));
        assert_eq!((by_upscaler(FLARES, 2.0, true, None), by_upscaler("grass_lod", 2.0, true, Some((0, 2160)))), (Some(2.0), None));
        assert!(SETTINGS.iter().any(|def| def.key == FLARES));
    }

    #[test]
    fn the_engine_makes_its_pictures_anew_for_the_value_the_player_stops_at() {
        let ms = |n| Some(Duration::from_millis(n));
        // What needs no new pictures goes at once, whatever was before.
        assert!(settled(None, 0));
        // The next value comes soon after; or the frames of the change before are still on their way.
        assert!(!settled(ms(100), 1000) && !settled(ms(5000), 3));
        assert!(settled(ms(400), APART));
        assert!(matches!(setting("global_illumination_quality").when, When::Reset));
    }

    #[test]
    fn a_model_is_a_letter_or_its_number() {
        let of = |key: &str| SETTINGS.iter().find(|d| d.key == key).unwrap();
        for key in ["dlss_preset", "rr_preset"] {
            assert_eq!(["E", " e ", "5", "0", "16", "p", "off"].map(|t| meant(of(key), t)), [Some(5.0), Some(5.0), Some(5.0), Some(0.0), None, None, None]);
        }
        // Each choice's word is the letter of its number.
        assert!(["dlss_preset", "rr_preset"].iter().flat_map(|k| of(k).choices.iter().map(move |c| (k, c))).all(|(k, c)| meant(of(k), c.text) == Some(c.value)));
    }

    /// Chosen in play, written down, and there again at the next start: each model of both, and its default.
    #[test]
    fn a_model_is_kept_and_read_at_the_next_start() {
        let at = std::env::temp_dir().join(format!("leonida-native-model-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        let path = at.join("native-settings.ini");
        for key in ["rr_preset", "dlss_preset"] {
            let of = setting(key);
            for c in of.choices {
                keep(&path, of, c.text).unwrap();
                let mut again = opts(&std::fs::read_to_string(&path).unwrap());
                assert_eq!(opt(&mut again, key).value(), Some(c.value), "{key} = {}", c.text);
                // (What the renderer is told of it then.)
                if key == "rr_preset" {
                    tell(opt(&mut again, key));
                    assert_eq!(crate::render::rr::model(), c.value as u32);
                }
            }
            keep(&path, of, "default").unwrap();
            assert_eq!(opt(&mut opts(&std::fs::read_to_string(&path).unwrap()), key).value(), None, "{key}");
        }
        crate::render::rr::ask_model(0);
        std::fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn the_start_after_a_lost_card_is_watched_and_then_no_more() {
        let at = std::env::temp_dir().join(format!("leonida-native-watch-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        let path = at.join("settings.ini");
        assert!(!watched_start(&path));
        for left in ["1", "3"] {
            std::fs::write(watch(&path), left).unwrap();
            assert_eq!([(); 3].map(|_| watched_start(&path)), [true, false, false]);
            assert!(!watch(&path).exists());
        }
        std::fs::write(watch(&path), "what").unwrap();
        assert!(!watched_start(&path));
        std::fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn what_stands_beside_the_settings_has_a_name_of_its_own() {
        let path = Path::new("a").join("settings.ini");
        let beside = [by_engine(&path), watch(&path), loss(&path)];
        assert!(beside.iter().all(|p| p.parent() == path.parent() && *p != path));
        assert!(beside[0] != beside[1] && beside[1] != beside[2] && beside[0] != beside[2]);
    }

    #[test]
    fn what_the_card_was_lost_with_is_off_at_the_next_start_and_only_then() {
        let at = std::env::temp_dir().join(format!("leonida-native-lost-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        let path = at.join("settings.ini");
        std::fs::write(&path, "neural_rendering = on\nvignette = on\n").unwrap();
        let start = || {
            let text = std::fs::read_to_string(&path).unwrap();
            let mut opts = options(&path, &file::File::parse(&text));
            let off = without_what_lost_the_card(&path, &mut opts, |_| Ok(false));
            (off.map(|(key, _)| key), opts.iter().find(|o| o.def.key == "neural_rendering").unwrap().value())
        };
        assert_eq!(start(), (None, Some(1.0)));
        std::fs::write(loss(&path), "neural_rendering").unwrap();
        assert_eq!(start(), (Some(vec!["neural_rendering"]), Some(0.0)));
        // The file has it, and the player may turn it on again.
        assert_eq!(start(), (None, Some(0.0)));
        keep(&path, SETTINGS.iter().find(|d| d.key == "neural_rendering").unwrap(), "on").unwrap();
        assert_eq!(start(), (None, Some(1.0)));
        assert!(std::fs::read_to_string(&path).unwrap().contains("vignette = on"));
        // One without an "off" goes back to its default; at its default it stays, and nothing is said.
        std::fs::write(&path, "rt_local_shadows = ultra\nvignette = on\n").unwrap();
        let start = || {
            std::fs::write(loss(&path), "rt_local_shadows").unwrap();
            let mut opts = options(&path, &file::File::parse(&std::fs::read_to_string(&path).unwrap()));
            let off = without_what_lost_the_card(&path, &mut opts, |_| Ok(false));
            (off, opts.iter().find(|o| o.def.key == "rt_local_shadows").unwrap().value())
        };
        let (off, value) = start();
        assert!(off.is_some_and(|(keys, said)| keys == ["rt_local_shadows"] && said.contains("back at its default")) && value.is_none());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("rt_local_shadows = default") && text.contains("vignette = on"), "{text}");
        assert_eq!(start(), (None, None));
        // Several may be why: all of the first row with one that is raised, and those of the rows behind it stay.
        let rows = ["rt_local_shadows rt_directional_shadows", "shadow_soft_shadows shadow_alpha_tinted_shadows"].join("\n");
        let start = |settings: &str| {
            std::fs::write(&path, settings).unwrap();
            std::fs::write(loss(&path), &rows).unwrap();
            let mut opts = options(&path, &file::File::parse(settings));
            let off = without_what_lost_the_card(&path, &mut opts, |_| Ok(false)).map(|(keys, _)| keys);
            (off, std::fs::read_to_string(&path).unwrap())
        };
        let (off, text) = start("rt_directional_shadows = medium\nrt_local_shadows = high\nshadow_soft_shadows = high\n");
        assert_eq!(off.map(|mut keys| { keys.sort(); keys }), Some(vec!["rt_directional_shadows", "rt_local_shadows"]));
        assert!(text.contains("rt_directional_shadows = default") && text.contains("rt_local_shadows = default") && text.contains("shadow_soft_shadows = high"), "{text}");
        let (off, text) = start("shadow_soft_shadows = high\nrt_local_shadows = default\nshadow_alpha_tinted_shadows = on\n");
        assert_eq!(off.map(|mut keys| { keys.sort(); keys }), Some(vec!["shadow_alpha_tinted_shadows", "shadow_soft_shadows"]));
        assert!(text.contains("shadow_soft_shadows = default") && text.contains("shadow_alpha_tinted_shadows = off"), "{text}");
        assert_eq!(start("vignette = on\n").0, None);
        std::fs::remove_dir_all(&at).unwrap();
    }

    const SUN: &str = "rt_directional_shadows";

    /// The engine's settings as a game begins that has `own` of the sun's ray-traced shadows by itself, with the player's `file`, on a card that keeps them
    /// low or on another: the state, what they come to, and whether the log said so.
    fn begins(file: &str, own: f64, low: bool) -> (State, Vec<u8>, f64, bool) {
        let Target::Field { at, kind } = setting(SUN).target else { unreachable!() };
        let mut bytes = vec![0u8; BLOCK_SIZE];
        let b = Block(bytes.as_mut_ptr());
        let mut s = State { path: PathBuf::new(), unread: None, turned_off: None, opts: opts(file), output: None, changed: Vec::new(), applied_lod: None };
        hold(&mut s.opts, low);
        // SAFETY: a block of this test's.
        let is = unsafe {
            b.put(at, kind, own);
            applying(&mut s, b);
            b.get(at, kind)
        };
        let said = opt(&mut s.opts, SUN).said;
        (s, bytes, is, said)
    }

    /// No more than low goes into the title's settings on a card that is lost above it: whoever asks, and also where the title has more by itself. The log
    /// says it where more was wanted, and only there. On every other card all is as it was.
    #[test]
    fn the_suns_ray_traced_shadows_stay_low_on_a_card_that_is_lost_above_it() {
        let named = |text: &str| setting(SUN).choices.iter().find(|c| c.text == text).unwrap().value;
        let low = named("low");
        for (file, own, wanted) in [
            ("rt_directional_shadows = ultra\n", low, named("ultra")),
            ("rt_directional_shadows = high\n", low, named("high")),
            ("rt_directional_shadows = medium\n", low, named("medium")),
            ("", named("high"), named("high")),
            ("rt_directional_shadows = low\n", named("high"), low),
            ("rt_directional_shadows = low\n", low, low),
            ("", low, low),
        ] {
            let (mut s, _, is, said) = begins(file, own, true);
            assert_eq!((is, said), (low, wanted > low), "{file:?} with {own}");
            // What the player chose is still his choice: F1 shows it, and it is what his file has. The list at the log's start has what runs.
            let chosen = opts(file).iter().find(|o| o.def.key == SUN).unwrap().value();
            let sun = opt(&mut s.opts, SUN);
            assert_eq!((sun.value(), sun.runs()), (chosen, chosen.map(|_| "low".to_owned())));
            let (mut s, _, is, said) = begins(file, own, false);
            assert_eq!((is, said), (wanted, false), "{file:?} with {own} on another card");
            let sun = opt(&mut s.opts, SUN);
            assert_eq!(sun.runs(), chosen.map(|v| sun.text(v)), "{file:?} on another card");
        }
    }

    /// What is chosen in F1 in the middle of the game is held to it as well (and what a variable would say, should there be one for it), and it is said once.
    #[test]
    fn a_choice_while_the_game_runs_stays_low_there_too() {
        let Target::Field { at, kind } = setting(SUN).target else { unreachable!() };
        for low in [true, false] {
            let (mut s, mut bytes, _, said) = begins("", 0.0, low);
            assert!(!said, "nobody wanted more so far");
            let b = Block(bytes.as_mut_ptr());
            for (pick, text) in [("high", "high"), ("ultra", "ultra"), ("default", "low")] {
                let o = opt(&mut s.opts, SUN);
                (o.pick, o.env) = (choice(o.def, pick).unwrap(), None);
                s.changed.push(SUN);
                let given = if low { "low" } else { text };
                // SAFETY: a block of this test's.
                let told = unsafe { changing(&mut s, b) };
                assert_eq!(told, format!("rt_directional_shadows = {given}"));
                // SAFETY: as above.
                unsafe {
                    assert_eq!(b.get(at, kind), setting(SUN).choices.iter().find(|c| c.text == given).unwrap().value);
                    assert_eq!(otherwise(&s, b), "", "what stays low is meant to be low");
                }
                assert_eq!(opt(&mut s.opts, SUN).said, low);
            }
            let o = opt(&mut s.opts, SUN);
            o.env = Some(3.0);
            s.changed.push(SUN);
            // SAFETY: as above.
            unsafe { changing(&mut s, b) };
            // SAFETY: as above.
            assert_eq!(unsafe { b.get(at, kind) }, if low { 0.0 } else { 3.0 });
        }
    }

    /// Nothing but this one option is held there.
    #[test]
    fn a_card_that_keeps_the_suns_shadows_low_has_all_else_as_it_is_chosen() {
        let mut all = opts("rt_local_shadows = high\ndirectional_shadow_quality = high\n");
        hold(&mut all, true);
        assert_eq!(all.iter().filter(|o| o.most.is_some()).map(|o| (o.def.key, o.most)).collect::<Vec<_>>(), [(SUN, Some(0.0))]);
        hold(&mut all, false);
        assert!(all.iter().all(|o| o.most.is_none()));
    }

    /// A value that is no number is none of this rule's: it goes its way, and the log does not speak of the sun for it.
    #[test]
    fn what_is_no_number_is_left_alone() {
        let mut all = opts("");
        hold(&mut all, true);
        let o = opt(&mut all, "grass_lod");
        assert!(o.on_this_card(Some(f64::NAN), 0.0).is_some_and(f64::is_nan) && !o.said);
        assert_eq!((o.on_this_card(None, f64::NAN), o.said), (None, false));
    }

    /// The card was lost: what was held down had not run, so it is not blamed, and the player's choice of it stays.
    #[test]
    fn what_stays_low_is_not_blamed_for_a_lost_card() {
        let rows = ["rt_local_shadows rt_directional_shadows", "shadow_soft_shadows shadow_alpha_tinted_shadows"];
        let blamed = |file: &str, low: bool| raised_in_this_run(&begins(file, 0.0, low).0.opts, &rows);
        assert_eq!(blamed("rt_directional_shadows = high\n", false), [SUN]);
        assert!(blamed("rt_directional_shadows = high\n", true).is_empty());
        assert_eq!(blamed("rt_directional_shadows = high\nrt_local_shadows = high\n", true), ["rt_local_shadows"]);
        assert_eq!(blamed("rt_directional_shadows = high\nshadow_soft_shadows = high\n", true), ["shadow_soft_shadows"]);
    }

    /// What was chosen for the next start was blamed for a loss it had no part in, and what ran was not, once it was chosen away.
    #[test]
    fn the_card_was_lost_with_what_ran_and_not_with_what_was_chosen_since() {
        let at = std::env::temp_dir().join(format!("leonida-native-lost-with-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        let path = at.join("settings.ini");
        let rows = ["rt_local_shadows rt_directional_shadows", "shadow_soft_shadows shadow_alpha_tinted_shadows"];
        // What stood in the file as the run began, and what the player chose in it: what is blamed, and what the next start turns off.
        let run = |began: &str, chosen: &[(&str, &str)]| {
            let mut bytes = vec![0u8; BLOCK_SIZE];
            let b = Block(bytes.as_mut_ptr());
            let mut s = State { path: path.clone(), unread: None, turned_off: None, opts: opts(began), output: None, changed: Vec::new(), applied_lod: None };
            // SAFETY: a block of this test's.
            unsafe { applying(&mut s, b) };
            std::fs::write(&path, began).unwrap();
            for &(key, value) in chosen {
                let pick = choice(setting(key), value).unwrap();
                let o = opt(&mut s.opts, key);
                o.pick = pick;
                keep(&path, o.def, value).unwrap();
            }
            off_after_loss_of(&s, &rows);
            let blamed = std::fs::read_to_string(loss(&path)).ok();
            let mut next = opts(&std::fs::read_to_string(&path).unwrap());
            let off = without_what_lost_the_card(&path, &mut next, |_| Ok(false)).map(|(keys, _)| keys);
            (blamed.as_deref().map_or(Vec::new(), |keys| keys.split(' ').map(|key| setting(key).key).collect()), off.unwrap_or_default())
        };
        let (lamps, sun, soft) = ("rt_local_shadows", "rt_directional_shadows", "shadow_soft_shadows");
        assert_eq!(run("rt_local_shadows = high\n", &[]), (vec![lamps], vec![lamps]));
        // (The lamps' wait for the next start, the sun's do not.)
        assert_eq!(run("", &[(lamps, "high")]), (vec![], vec![]));
        assert_eq!(run("", &[(sun, "medium")]), (vec![sun], vec![sun]));
        assert_eq!(run("shadow_soft_shadows = high\n", &[(lamps, "high")]), (vec![soft], vec![soft]));
        // The player has chosen it away since: nothing is left to turn off, and least of all something else.
        assert_eq!(run("rt_local_shadows = high\nshadow_soft_shadows = high\n", &[(lamps, "default")]), (vec![lamps], vec![]));
        assert_eq!(run("vignette = on\n", &[]), (vec![], vec![]));
        std::fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn a_menu_has_only_what_does_something() {
        let hidden: Vec<_> = SETTINGS.iter().filter(|d| idle(d)).map(|d| d.key).collect();
        let something = ["dark_edges", "reflex", "hdr", "ray_reconstruction", "neural_rendering", "neural_scale", "frame_generation", "frame_generator", "sync_interval", "scaling_mode", "pace"];
        assert!(something.iter().all(|key| !hidden.contains(key)), "{hidden:?}");
        assert!(choose("no such thing", None).is_err());
        assert!(in_vain(Target::HudPlacement, (2560, 1440)) && !in_vain(Target::HudPlacement, (3440, 1440)));
        assert!(!in_vain(Target::HudScale, (3840, 2160)) && !in_vain(Target::HudScale, (2560, 1440)));
    }

    #[test]
    fn world_lod_restores_saved_draw_distance_and_tracks_live_edits() {
        let mut raw = vec![0u128; BLOCK_SIZE.div_ceil(16)];
        let block = Block(raw.as_mut_ptr().cast());
        let lod_target = setting("object_detail_distance").target;
        // SAFETY: `raw` is a full-sized aligned settings block.
        unsafe { block.takes(lod_target, 1.0) };

        // 1. Default draw_distance leaves world_lod untouched.
        let mut s_def = State { path: PathBuf::new(), unread: None, turned_off: None, opts: opts("draw_distance = default\n"), output: None, changed: Vec::new(), applied_lod: None };
        // SAFETY: as above.
        unsafe { applying(&mut s_def, block) };
        let mut world = 1.0f32;
        assert_eq!(restore_world_lod(&s_def, &mut world), None);
        assert_eq!(world, 1.0);

        // 2. Saved draw_distance = 60% restores world_lod when reset to 1.0 by world LOD init.
        // SAFETY: as above.
        unsafe { block.takes(lod_target, 1.0) };
        let mut s = State { path: PathBuf::new(), unread: None, turned_off: None, opts: opts("draw_distance = 60%\n"), output: None, changed: Vec::new(), applied_lod: None };
        // SAFETY: as above.
        unsafe { applying(&mut s, block) };
        assert_eq!(s.applied_lod, Some(0.6));
        world = 1.0;
        assert_eq!(restore_world_lod(&s, &mut world), Some(0.6));
        assert_eq!(world, 0.6);
        // Second call when already restored (not 1.0) is a no-op.
        assert_eq!(restore_world_lod(&s, &mut world), None);

        // 3. Sequence: live F1 edit to 80% updates applied_lod; releasing to default stops overriding.
        let pick_80 = choice(setting("draw_distance"), "80%").unwrap();
        opt(&mut s.opts, "draw_distance").pick = pick_80;
        s.changed.push("draw_distance");
        // SAFETY: as above.
        unsafe { changing(&mut s, block) };
        assert_eq!(s.applied_lod, Some(0.8));
        world = 1.0;
        assert_eq!(restore_world_lod(&s, &mut world), Some(0.8));
        assert_eq!(world, 0.8);

        opt(&mut s.opts, "draw_distance").pick = None;
        s.changed.push("draw_distance");
        // SAFETY: as above.
        unsafe { changing(&mut s, block) };
        world = 1.0;
        assert_eq!(restore_world_lod(&s, &mut world), None);
        assert_eq!(world, 1.0);
    }
}
