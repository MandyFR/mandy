//! `leonida warm`: host pipelines made ahead of a run (`known_pipelines`), in
//! processes of their own: a compiler that crashes or hangs costs one pipeline.

use std::cell::Cell;
use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use leonida_gpu::pipeline::fallback::{self, Standing, listed_entry};
use leonida_gpu::pipeline::precompile::{Memory, Worker};
use leonida_gpu::pipeline::unanswered::{self, NoAnswer};
use leonida_hle::known_pipelines as known;
use leonida_time_left::{Countdown, Pace, Pipelines, Preparation, Times, ToDo, WorkLeft, awake, step};

use crate::out::say;

#[cfg(test)]
mod false_card;

/// Pipelines a process makes before another takes its place: the compiler's
/// and the translations' memory goes with it.
const AT_ONCE: usize = 40;
/// A pipeline that takes longer is taken for one the compiler hangs on.
const LONGEST: Duration = Duration::from_secs(180);

/// As the runs count one that takes long.
const SLOW_MS: f64 = 1000.0;

/// Processes in a row that end before they begin a pipeline after which a worker stops: they
/// did not start for want of something the system has (0xc0000142, the PC out of resources),
/// and no pipeline is to blame.
const STARTS: u32 = 5;

/// `LEONIDA_WARM_START_RETRY` (on unless `0`): a process that ends before it began a
/// pipeline (no `at N` line) is not blamed on the first pipeline left: that one is not put in
/// `warm-bad.txt`, and the process is started again after a pause (2, 4, 8 ... s, at
/// most 30), `STARTS` times in a row without a pipeline made at most. Off: the first pipeline
/// left is noted as bad whatever ended the process, as up to 2.1.4, but an interrupt ([`drive`]):
/// a PC on which the processes could not work for a while lost one pipeline to each.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner; warm.rs by trustno1-coder, commit f93268c; at commit 75441c1, apps/darner/src/warm.rs `after`, `failed_in_a_row`,
/// `pause`), GPL-3.0.
fn start_retry_on() -> bool {
    leonida_core::switch::on_by_default("LEONIDA_WARM_START_RETRY")
}

/// What a worker does after a process of its own ended with `rest` left, `ended` badly or not,
/// and `at` the pipeline it had begun and not made.
#[derive(Debug, PartialEq)]
enum After {
    /// Nothing left, or it ended well.
    Done,
    /// The pipeline at this place in `rest` ended it: noted as bad, and the rest goes on after it.
    Blame(usize),
    /// It ended before it began one: no pipeline is noted, and it is tried again after a pause.
    Again,
}

fn after(rest: &[usize], ended: bool, at: Option<usize>) -> After {
    if !ended || rest.is_empty() {
        return After::Done;
    }
    at.and_then(|n| rest.iter().position(|&m| m == n)).map_or(After::Again, After::Blame)
}

/// Processes in a row that ended without a pipeline made, after one that made `made` and ended
/// between pipelines ([`After::Again`]): one that made progress is no failed start, and the count
/// begins again.
fn failed_in_a_row(before: u32, made: usize) -> u32 {
    if made > 0 { 0 } else { before + 1 }
}

/// The pause before the `tries`th start again: 2, 4, 8 ... seconds, at most 30.
fn pause(tries: u32) -> Duration {
    let pause = Duration::from_secs((1u64 << tries.clamp(1, 5)).min(30));
    #[cfg(test)]
    let pause = false_card::shorter(pause);
    pause
}

/// `LEONIDA_WARM_BAD_FP` (on unless `0`, [`known::bad_fp_on`]): a pipeline that ended a process is
/// quarantined in `warm-bad.txt` under the translator and driver it ended it on
/// (`<key> fp=<fingerprint> <why>`; the key stays first), and the next precompile, and the game's
/// guard (`pipeline/guard.rs`), skip it only under that fingerprint: after a translator or driver
/// change it is tried again. A line without a fingerprint (an earlier version's) keeps its pipeline
/// out of the game until the next precompile has tried it once more ([`fallback::Ends`]).
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner; warm.rs by trustno1-coder, commit f93268c; at commit 75441c1, apps/darner/src/warm.rs `bad_keys`; Darner's own source
/// credits TaynanGT's Vice-Tay#316 and BlueCatsz's Belobug#294; file by trustno1-coder,
/// https://git.gtahub.st/TrustNo1/Darner), GPL-3.0.
/// The line `warm-bad.txt` gets for `key` that ended a process (`why`): under `fingerprint` when
/// there is one ([`known::bad_fp_on`]), the one [`bad_listed`] reads the file under.
fn bad_line(key: &str, why: &str, fingerprint: Option<&str>) -> String {
    match fingerprint {
        Some(fingerprint) => format!("{key} fp={fingerprint} {why}"),
        None => format!("{key} {why}"),
    }
}

/// The keys `warm-bad.txt` (`text`) keeps out of the game: under `fingerprint` with
/// [`known::bad_fp_on`] ([`known::bad_keys`]), the first word of every line without. A line of a
/// process that was interrupted ([`known::interrupted`]) keeps none out either way.
pub(crate) fn bad_listed<'a>(text: &'a str, fingerprint: Option<&str>) -> HashSet<&'a str> {
    text.lines().filter_map(|line| listed_entry(line, fingerprint)).map(|(key, _)| key).collect()
}

/// The most pipelines [`bad_said`] names.
const BAD_SAID: usize = 20;

/// A line for each of the pipelines `these` (their keys) that `warm-bad.txt` in `dir` lists under `fingerprint`: the
/// shaders it is made of, and why it is out. In the file's order, [`BAD_SAID`] of them, and how many more there are.
fn bad_said(dir: &Path, these: &HashSet<&str>, fingerprint: Option<&str>) -> Vec<String> {
    if these.is_empty() {
        return Vec::new();
    }
    let text = std::fs::read_to_string(dir.join(known::BAD_FILE)).unwrap_or_default();
    // (Its last line says the most: a second end.)
    let mut listed: Vec<(&str, &str)> = Vec::new();
    for (key, why) in text.lines().filter_map(|line| listed_entry(line, fingerprint)).filter(|(key, _)| these.contains(key)) {
        match listed.iter_mut().find(|(of, _)| *of == key) {
            Some(line) => line.1 = why,
            None => listed.push((key, why)),
        }
    }
    let shaders = known::shaders_of(dir, &listed.iter().take(BAD_SAID).map(|&(key, _)| key).collect());
    let mut said: Vec<String> = listed
        .iter()
        .take(BAD_SAID)
        .map(|&(key, why)| {
            let of = shaders.get(key).map_or("shaders not known: not in the lists any more", String::as_str);
            let why = if why.is_empty() { "no reason noted" } else { why };
            format!("  bad: {of} (pipeline {key}): {why}")
        })
        .collect();
    if listed.len() > BAD_SAID {
        said.push(format!("  and {} more ({})", listed.len() - BAD_SAID, known::BAD_FILE));
    }
    said
}

/// How the pipelines `warm-bad.txt` lists stand ([`strikes`]).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Listed<'a> {
    /// Out for good: two ends of a process.
    pub(crate) out: HashSet<&'a str>,
    /// Made again by the next precompile ([`planned`]), and kept out of the game until then: they ended a process once,
    /// or are to be made as translated (those of `translated` not made yet).
    pub(crate) doubted: HashSet<&'a str>,
    /// Those that run translations in place of replacements given up.
    translated: std::collections::HashMap<&'a str, AsTranslated>,
}

/// A pipeline whose replacements are given up ([`fallback`]).
#[derive(Debug, Clone, PartialEq)]
struct AsTranslated {
    /// The programs with a replacement, as the logs name them.
    programs: String,
    /// Why they were given up.
    why: String,
    /// It ended a process as translated too.
    ended: bool,
    /// The precompile made it as translated: the game makes it.
    made: bool,
}

/// Leonida (this base): how each key `warm-bad.txt` (`text`, in `dir`) lists under `fingerprint` ([`bad_listed`])
/// stands ([`fallback::Ends::standing`]). The replacements are to be opened, the host made ([`known::replaced_of`]).
pub(crate) fn strikes<'a>(dir: &Path, text: &'a str, fingerprint: Option<&str>) -> Listed<'a> {
    let ends = fallback::read(text, fingerprint);
    let replaced = known::replaced_of(dir, &ends.keys().copied().collect());
    strikes_of(ends, &replaced, fallback::on())
}

/// [`strikes`] of the lines `ends`, with the pipelines of replaced programs (`replaced`) and whether they fall back
/// (`on`).
fn strikes_of<'a>(
    ends: std::collections::HashMap<&'a str, fallback::Ends>,
    replaced: &std::collections::HashMap<String, String>,
    on: bool,
) -> Listed<'a> {
    let mut listed = Listed::default();
    for (key, ends) in ends {
        let programs = replaced.get(key);
        match ends.standing(programs.is_some(), on) {
            Standing::Clear => {}
            Standing::Out => _ = listed.out.insert(key),
            Standing::Doubted => _ = listed.doubted.insert(key),
            Standing::Translated { proven } => {
                if !proven {
                    listed.doubted.insert(key);
                }
                let programs = programs.cloned().unwrap_or_default();
                let of = AsTranslated { programs, ended: ends.translated_ended(), made: proven, why: ends.why };
                listed.translated.insert(key, of);
            }
        }
    }
    listed
}

/// Leonida (this base): writes `text` to `path` whole: to a file beside it, then renamed over it.
pub(crate) fn replace_whole(path: &Path, text: &str) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Leonida (this base): what `warm-bad.txt` (`text`) keeps after a precompile: every line but those of a first end of a
/// process ([`fallback::stays`] says no) whose pipeline, as [`listed_entry`] reads the line under `fingerprint`, `still`
/// says is no longer doubted (made by this precompile, or no longer known). A line of a second end or of a pipeline made
/// as translated, and the lines it does not read as a pipeline's (comments, another fingerprint's, an interrupt's), stay as they are.
fn bad_left(text: &str, fingerprint: Option<&str>, still: impl Fn(&str) -> bool) -> String {
    text.lines()
        .filter(|line| {
            listed_entry(line, fingerprint).is_none_or(|(key, why)| fallback::stays(line, why, fingerprint) || still(key))
        })
        .map(|line| format!("{line}\n"))
        .collect()
}

/// Leonida (this base): the pipelines a precompile takes out of `warm-bad.txt` ([`tidy_bad`]): those it answered
/// (`answered`: made, or refused by the driver), never one that ended a process in it (`struck`). One that is only marked
/// made keeps its line until it is made again ([`planned`]): the mark may be older than the end.
fn cleared<'a>(answered: impl IntoIterator<Item = &'a str>, struck: &HashSet<&str>) -> HashSet<&'a str> {
    answered.into_iter().filter(|key| !struck.contains(key)).collect()
}

/// The fewest pipelines an earlier run's list (`early-pipelines.txt`) must hold for
/// `LEONIDA_WARM_AUTO_USED` to warm only those (`LEONIDA_WARM_USED_MIN`). A run that reached the
/// world leaves 2,000 to 4,000; one that ended at the menu or crashed at the start leaves a few,
/// and warming only those left every other pipeline to be made while playing (Darner v2026.11.29:
/// "1 to make" of 60,672, its discussion #3156).
pub(crate) const USED_LIST_MIN: usize = 1000;

/// `LEONIDA_WARM_AUTO_USED=1` (off by default): a precompile that was not asked for `--used` makes
/// only the pipelines earlier runs drew with when the list of them holds at least
/// [`USED_LIST_MIN`] (`LEONIDA_WARM_USED_MIN`), as if `--used` was given: Darner measured 28 to 31
/// minutes for these (about 7,500 pipelines, early and slow) against 47 for every known one. The
/// pipelines never drawn with are left to the game, and to the driver's own compiler there. The
/// launcher's `-PrecompileAll` given by hand turns it off for that start. Off: every known
/// pipeline, as before.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner; warm.rs by trustno1-coder, commit f93268c; at commit 75441c1, apps/darner/src/warm.rs `used_pipelines_recorded`,
/// apps/darner/src/main.rs `preload_used`), GPL-3.0.
fn auto_used(early_list: &str, switch: Option<&str>) -> bool {
    if switch.map(str::trim) != Some("1") {
        return false;
    }
    let least = std::env::var("LEONIDA_WARM_USED_MIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(USED_LIST_MIN);
    let enough = list_holds(early_list, least);
    if enough {
        say!("LEONIDA_WARM_AUTO_USED=1: only the pipelines earlier runs drew with (the list holds {least} or more)");
    } else {
        say!("LEONIDA_WARM_AUTO_USED=1: the list of pipelines earlier runs drew with holds fewer than {least}: every known pipeline");
    }
    enough
}

/// Whether `list` (a pipeline key to a line) holds at least `at_least` of them (one at least).
fn list_holds(list: &str, at_least: usize) -> bool {
    let at_least = at_least.max(1);
    list.lines().filter(|line| !line.trim().is_empty()).take(at_least).count() >= at_least
}

/// `LEONIDA_PRELOAD_SCHEDULE=1` (off by default): within the pipelines earlier runs drew with and
/// within the others, those a pass found slow (`slow-pipelines.txt`, `<key> <ms>`, 1 s or more)
/// are made first, the longest first, the unknown ones after them in their old order. The
/// processes take chunks of 40 as they are free, so the last chunks are the quick ones and the
/// precompile does not end with one process alone on a pipeline of several seconds. Off: by key,
/// as before.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner; schedule.rs by Jesper-Andersson, commit a1dde3c; at commit 75441c1, apps/darner/src/warm/schedule.rs, `DARNER_PRELOAD_SCHEDULE`;
/// its chunks handed out as threads free up are already what this precompile does), GPL-3.0.
fn schedule_on() -> bool {
    std::env::var_os("LEONIDA_PRELOAD_SCHEDULE").is_some_and(|v| v == "1")
}

/// The milliseconds `slow-pipelines.txt` (`text`) holds for each key (the file is appended to by
/// every pass, so the longest of a key's lines counts). Lines that do not read are left out.
fn recorded_ms(text: &str) -> std::collections::HashMap<&str, f64> {
    let mut ms = std::collections::HashMap::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let (Some(key), Some(value)) = (words.next(), words.next()) else { continue };
        let Ok(value) = value.parse::<f64>() else { continue };
        if value.is_finite() {
            let at = ms.entry(key).or_insert(value);
            *at = at.max(value);
        }
    }
    ms
}

/// Puts the items with a recorded time first, the longest first; the others keep their order after
/// them, and so do items of the same time (the sort is stable). How many have a time.
fn slow_first<T>(items: &mut [T], ms: impl Fn(&T) -> Option<f64>) -> usize {
    items.sort_by(|a, b| match (ms(a), ms(b)) {
        (Some(x), Some(y)) => y.total_cmp(&x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    items.iter().take_while(|item| ms(item).is_some()).count()
}

/// Most passes `LEONIDA_WARM_ROUNDS` may ask for.
const ROUNDS_MOST: usize = 5;

/// Passes of one precompile over the pipelines a pass left unanswered
/// (`LEONIDA_WARM_ROUNDS=<n>`, 1 to 5; unset, `0`, `1` or anything else: one pass, as before). A
/// process that ended before it answered for all of its pipelines (or never started) left them to
/// the game; they go round again here, until each is answered (made, refused by the driver, or
/// noted bad) or a pass answers none.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner; warm.rs by trustno1-coder, commit f93268c; at commit 75441c1, apps/darner/src/warm.rs `ROUNDS`; its discussion #3217:
/// "I had to run the precompilation 2-3 times"), GPL-3.0.
fn rounds_from(value: Option<&str>) -> usize {
    value.and_then(|v| v.trim().parse::<usize>().ok()).map_or(1, |n| n.clamp(1, ROUNDS_MOST))
}

/// What follows a pass: [`next_round`].
#[derive(Debug, PartialEq)]
enum Round {
    /// Every pipeline of the pass was answered.
    Done,
    /// The pass answered none of those left: another would do the same.
    Stuck,
    /// Some were not answered; `todo` holds them.
    Again,
}

/// Leaves in `todo` the pipelines of the pass not in `answered`.
fn next_round(todo: &mut Vec<usize>, answered: &HashSet<usize>) -> Round {
    let before = todo.len();
    todo.retain(|n| !answered.contains(n));
    if todo.is_empty() {
        Round::Done
    } else if todo.len() == before {
        Round::Stuck
    } else {
        Round::Again
    }
}

/// How a worker's go at a chunk ended.
#[derive(Debug, PartialEq)]
enum Drive {
    /// The chunk is answered (or left as it was, for the next round).
    Done,
    /// Too many starts in a row failed: the worker takes no more chunks in this round. Or a
    /// process of the precompile was interrupted ([`drive`]): no worker starts another.
    Stop,
}

/// Has processes (`make`: `rest` -> how many it made, how it ended, the pipeline it had begun) make
/// `chunk` until none is left, as a warm worker does. `bad(n, why)` is called for the pipeline a
/// process ended on; `wait` for the pause before a start again. With `retry`
/// (`LEONIDA_WARM_START_RETRY`) a process that ended before it began a pipeline is no pipeline's
/// fault; without, the first one left is bad, as before. A process that was interrupted
/// ([`known::interrupted`]: Ctrl+C, its console closed) is no pipeline's fault either way, not even
/// of the one it had begun, and the whole precompile is being stopped: `interrupted`, which every
/// worker shares, is set, and while it is set no process is started, for this chunk or another
/// worker's. What is left is for the next precompile.
///
/// Nor is a process that ended because the card was lost, or for want of memory ([`NoAnswer`]), the fault of the pipeline
/// it was at: every other process lost the card with it, and any of them may have been the cause. So that pipeline goes
/// `aside`, and is tried again when nothing else is at work ([`one_by_one`]). The last of the lot comes behind it, to know
/// soon that the card is well. A worker whose processes do none any more ends after `STARTS` of them, and nothing is said of
/// what they were at. Nor is another process begun once it is `over` for all of them.
#[allow(clippy::too_many_arguments)]
fn drive(
    chunk: &[usize],
    retry: bool,
    interrupted: &AtomicBool,
    aside: &mut Vec<(usize, String)>,
    over: impl Fn() -> bool,
    mut make: impl FnMut(&[usize]) -> (usize, Option<String>, Option<usize>),
    mut bad: impl FnMut(usize, &str),
    mut wait: impl FnMut(Duration),
) -> Drive {
    let mut rest = chunk.to_vec();
    let mut failed_starts = 0;
    while !rest.is_empty() {
        if interrupted.load(Ordering::Relaxed) || over() {
            return Drive::Stop;
        }
        let (made, ended, at) = make(&rest);
        rest.drain(..made.min(rest.len()));
        // Leonida (this base): a process that did not start ([`not_started`]) is no pipeline's fault, whatever the
        // retry switch: counted, paused, this worker stops after `STARTS` in a row (as the retry path's `Again`).
        if let Some(why) = ended.as_deref().filter(|why| why.starts_with(NOT_STARTED)) {
            failed_starts += 1;
            if failed_starts >= STARTS {
                say!(
                    "a process to make pipelines could not start {STARTS} times ({why}): this worker stops"
                );
                return Drive::Stop;
            }
            let delay = pause(failed_starts);
            say!(
                "a process to make pipelines could not start ({why}); again in {} s",
                delay.as_secs()
            );
            wait(delay);
            continue;
        }
        if let Some(why) = ended.as_deref().filter(|why| known::interrupted(why)) {
            interrupted.store(true, Ordering::Relaxed);
            say!(
                "a process to make pipelines was interrupted ({why}): no pipeline is noted bad, and no process is started after it"
            );
            return Drive::Stop;
        }
        if let Some(why) = ended.as_deref().filter(|why| NoAnswer::ended(why).is_some()) {
            failed_starts = failed_in_a_row(failed_starts, made);
            if failed_starts >= STARTS {
                say!("the last {STARTS} processes to make pipelines made none ({why}): this worker stops");
                return Drive::Stop;
            }
            // (Without a device it ended before it began one.)
            if let Some(i) = rest.iter().position(|&n| Some(n) == at) {
                aside.push((rest.remove(i), why.to_owned()));
                // (The last one comes first now: the next may lose it as well, and one that is made says that the card is
                // well.)
                let one = rest.len().min(1);
                rest.rotate_right(one);
            }
            // (Longer than for a start that failed: the driver itself is starting again.)
            let delay = pause(failed_starts + 2);
            say!("a process to make pipelines ended ({why}): no pipeline is noted bad for it; again in {} s", delay.as_secs());
            wait(delay);
            continue;
        }
        // It had made others before, whose memory it still held: the one it was at is made by a process of its own first
        // before anything is said against it. (It may only have been the PC that was short.)
        if let Some(why) = ended.as_deref().filter(|why| made > 0 && why.starts_with(fallback::GREW)) {
            say!("a process to make pipelines was ended ({why}); the next one goes on where it was");
            continue;
        }
        if retry {
            match after(&rest, ended.is_some(), at) {
                After::Done => break,
                After::Blame(i) => {
                    bad(rest[i], &ended.unwrap_or_default());
                    rest.drain(..=i);
                    failed_starts = 0;
                }
                After::Again => {
                    failed_starts = failed_in_a_row(failed_starts, made);
                    if failed_starts == 0 {
                        continue;
                    }
                    let why = ended.unwrap_or_default();
                    if failed_starts >= STARTS {
                        say!("a process to make pipelines ended {STARTS} times before it began one ({why}): this worker stops");
                        return Drive::Stop;
                    }
                    let delay = pause(failed_starts);
                    say!("a process to make pipelines ended before it began one ({why}); again in {} s", delay.as_secs());
                    wait(delay);
                }
            }
            continue;
        }
        match ended {
            Some(why) if !rest.is_empty() => bad(rest.remove(0), &why),
            _ => break,
        }
    }
    Drive::Done
}

/// Has processes make those the workers set `aside` ([`drive`]), one at a time, when nothing else of the precompile is at
/// work: a loss is then of the only pipeline there is. All of them go in a row first, for most were only beside the one that
/// is the cause. One that loses the card there gets a process of its own, and is `bad` when it loses it again and the card
/// is seen to be well behind that (`look`: how a process with a pipeline that was made before ends, if badly). When it is not,
/// it was the card: nobody is blamed, and all that is left is for the next start. One there is no memory for twice is `bad` at
/// once ([`blamer`] leaves it to the game). Behind them come those whose replacement was `given_up` meanwhile, as translated.
#[allow(clippy::too_many_arguments)]
fn one_by_one(
    aside: Vec<(usize, String)>,
    retry: bool,
    interrupted: &AtomicBool,
    over: impl Fn() -> bool,
    mut make: impl FnMut(&[usize]) -> (usize, Option<String>, Option<usize>),
    mut look: impl FnMut() -> Option<String>,
    mut bad: impl FnMut(usize, &str),
    mut given_up: impl FnMut() -> Option<usize>,
    mut wait: impl FnMut(Duration),
) {
    let (row, mut once) = (aside.into_iter().map(|(n, _)| n).collect::<Vec<_>>(), Vec::new());
    // (Where this ends early, those that lost it so far are looked at still.)
    drive(&row, retry, interrupted, &mut once, &over, &mut make, &mut bad, &mut wait);
    for (n, _) in once {
        let mut twice = Vec::new();
        drive(&[n], retry, interrupted, &mut twice, &over, &mut make, &mut bad, &mut wait);
        let Some((_, why)) = twice.pop() else { continue };
        if NoAnswer::ended(&why) == Some(NoAnswer::CardLost) {
            let is_well = (1..=STARTS).any(|time| {
                if time > 1 && !interrupted.load(Ordering::Relaxed) {
                    wait(pause(time + 1));
                }
                if interrupted.load(Ordering::Relaxed) || over() {
                    return false;
                }
                let ended = look();
                // (The precompile is being stopped: that says nothing of the card.)
                interrupted.fetch_or(ended.as_deref().is_some_and(known::interrupted), Ordering::Relaxed);
                ended.is_none()
            });
            if !is_well {
                if !interrupted.load(Ordering::Relaxed) && !over() {
                    say!("the card was not seen to be well behind that: no pipeline is noted bad for it, and what is left is for the next start");
                }
                return;
            }
        }
        bad(n, &why);
    }
    while let Some(n) = given_up() {
        drive(&[n], retry, interrupted, &mut Vec::new(), &over, &mut make, &mut bad, &mut wait);
    }
}

/// A step's progress for the launcher's bar (`MANDY_LAUNCHER=1`): `@progress <what> <made> <all> <seconds left>`
/// (`pipelines`, `shaders`; the seconds of the whole preparation when they are known, 0: not known yet, or nothing is
/// left), which the launcher reads and never shows as a line.
pub(crate) fn progress_line(what: &str, made: usize, all: usize, _secs: f64, left: f64) -> String {
    format!("@progress {what} {made} {all} {:.0}", left.max(0.0).min(Countdown::MOST))
}

/// Whether the launcher started this process (`MANDY_LAUNCHER=1`): its steps then tell their progress as
/// [`progress_line`]s for its bar instead of a line every thousand.
pub(crate) fn for_launcher() -> bool {
    std::env::var_os("MANDY_LAUNCHER").is_some_and(|v| v == "1")
}

/// The preparation a start begins, with what earlier ones took on this PC (`preparation-times.txt` in the cache folder).
pub(crate) fn preparation() -> Preparation {
    Preparation::new(leonida_core::Config::load().ok().map(|cfg| cfg.cache_dir.join(Times::FILE)))
}

/// When the progress line of a step goes out, and the time left it says. A line goes out at once for the first pipeline,
/// then at most every 250 ms, and always for the last one. The time left is that of the whole preparation
/// ([`Preparation::say`]), this step's by its [`Pace`], if it has one, or as the caller knows it.
pub(crate) struct ProgressClock<'a> {
    /// What the lines count (`pipelines`, `shaders`).
    what: &'static str,
    of: &'a Preparation,
    pace: Option<Pace>,
    /// The time the step has until (seconds since the preparation began), if it has a limit.
    until: f64,
    /// The last line's time.
    last: Option<f64>,
}

impl<'a> ProgressClock<'a> {
    const EVERY: f64 = 0.25;

    /// The lines of a step of the preparation `of`, which goes at `pace`.
    pub(crate) fn new(what: &'static str, of: &'a Preparation, pace: Option<Pace>) -> Self {
        Self { what, of, pace, until: f64::INFINITY, last: None }
    }

    /// The line of `made` of `all`, each the same work.
    pub(crate) fn tick(&mut self, made: usize, all: usize, secs: f64) -> Option<String> {
        self.tick_work(made, all, made as f64, all.saturating_sub(made) as f64, secs)
    }

    /// The line of `made` of `all`: `work` done so far, and `more` to do.
    pub(crate) fn tick_work(&mut self, made: usize, all: usize, work: f64, more: f64, secs: f64) -> Option<String> {
        if !self.due(made, all, secs) {
            return None;
        }
        let limit = (self.until - secs).max(1.0);
        let own = match &mut self.pace {
            _ if made >= all => Some(0.0),
            pace => pace.as_mut().and_then(|pace| pace.left(secs, work, more)).map(|own| own.min(limit)),
        };
        Some(self.line(made, all, own, secs))
    }

    fn due(&self, made: usize, all: usize, secs: f64) -> bool {
        made >= all || self.last.is_none_or(|last| secs - last >= Self::EVERY)
    }

    /// The line of `made` of `all` at `secs`, with `own` seconds left of this step (none: not known).
    fn line(&mut self, made: usize, all: usize, own: Option<f64>, secs: f64) -> String {
        self.last = Some(secs);
        progress_line(self.what, made, all, secs, self.of.say(secs, own))
    }
}

/// How many chunks ([`AT_ONCE`]) of the pipelines no earlier run drew with [`sampled`] puts among the first: as many as
/// their time takes to be known, and one for those that are never made (they end their process).
const SAMPLED: usize = WorkLeft::SAMPLE.div_ceil(AT_ONCE) + 1;
/// How many of the drawn ones go before them: the first pipelines made tell nothing of the others ([`WorkLeft`]).
const DRAWN_BEFORE: usize = 4 * AT_ONCE;

/// `all` with a few of the pipelines that are not `drawn`, taken evenly over them, among the first ones: their time
/// ([`WorkLeft`]) is known early instead of once the drawn ones are all made. The rest keeps its order.
fn sampled(all: &[usize], drawn: impl Fn(usize) -> bool) -> Vec<usize> {
    let others: Vec<usize> = (0..all.len()).filter(|&at| !drawn(all[at])).collect();
    if others.is_empty() || others.len() == all.len() {
        return all.to_vec();
    }
    let take = others.len().min(SAMPLED * AT_ONCE);
    let taken: Vec<usize> = (0..take).map(|k| others[k * others.len() / take]).collect();
    let out: HashSet<usize> = taken.iter().copied().collect();
    let mut rest = (0..all.len()).filter(|at| !out.contains(at)).map(|at| all[at]);
    let mut order = Vec::with_capacity(all.len());
    // One chunk of them for one of the drawn, after the first of those.
    for (k, chunk) in taken.chunks(AT_ONCE).enumerate() {
        order.extend(rest.by_ref().take(if k == 0 { DRAWN_BEFORE } else { AT_ONCE }));
        order.extend(chunk.iter().map(|&at| all[at]));
    }
    order.extend(rest);
    order
}

/// The pipelines folder.
/// (On this base: the game's own, as `run` takes it (`LEONIDA_PIPELINE_CACHE_DIR`, the title's
/// `pipeline_cache_dir`, else the cache's `pipelines`), the title's settings found by `LEONIDA_GAME_DIR`.)
pub(crate) fn folder() -> Result<PathBuf> {
    crate::run::pipelines_folder()
}

/// A first run's cache has no pipelines folder yet (the game makes it), and the files below are opened in it.
fn ensure_folder(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))
}

pub fn run(
    jobs: Option<usize>,
    limit: Option<usize>,
    again: bool,
    used: bool,
    these: Option<String>,
    store: bool,
    shaders: &[PathBuf],
    preparation: &Preparation,
) -> Result<()> {
    let dir = folder()?;
    ensure_folder(&dir)?;
    if let Some(these) = these {
        return if store { store_these(&dir, &these, false) } else { make(&dir, &these) };
    }
    let (began, looks_from) = (Instant::now(), preparation.secs());
    // `LEONIDA_PIPELINE_RECIPES` (off by default): the shipped recipes the book lacks go into it first, with the
    // containers found in the player's own files, and are made below as the book's own.
    crate::recipes::before_warm(&dir, shaders, known::learn_on(), leonida_hle::pipeline_tags::current())?;
    // Leonida (this base): the translations are in the cache's `shaders` folder, which the pipelines folder is not
    // always beside (`LEONIDA_PIPELINE_CACHE_DIR`, the title's `pipeline_cache_dir`).
    // Leonida (this base): the pipelines folder too, which this device's blobs folder is in (`blobs_kept` below).
    store_set_up(&dir)?;
    let fingerprint = known::fingerprint();
    // Leonida (this base): the marks below are not trusted without blobs in this device's blobs folder (the folder
    // deleted): every pipeline is looked at again. A precompile interrupted before its store keeps them: the next
    // makes only what is left, and marks only that. With no blobs folder at all they are trusted, as Mandy's.
    let again = again_now(again, blobs_kept());
    keep_children_log(&dir);
    note_interrupted(false);
    note_planned(false);
    // Leonida: the driver keeps a cache on disk for each name a process runs under (the launcher's
    // `leonida_sm.exe` beside `leonida.exe`), so what was made is noted for the name it was made under.
    let mark = driver_mark(&fingerprint);
    let done_file = dir.join("warm-done.txt");
    let bad_file = dir.join(known::BAD_FILE);
    let keys = known::keys(&dir);
    // `LEONIDA_PIPELINE_LEARN`: the pipelines the game learned (made, never created by the title) are numbered
    // after the book's ([`known::learned_from`]).
    let learned_from = if known::learn_on() { known::learned_from(&dir) } else { keys.len() };
    let listed = std::fs::read_to_string(&done_file).unwrap_or_default();
    let mut done: HashSet<&str> = HashSet::new();
    for line in listed.lines() {
        if let Some((of, key)) = line.split_once(' ')
            && of == mark
        {
            done.insert(key);
        }
    }
    let bad = std::fs::read_to_string(&bad_file).unwrap_or_default();
    // What is written in `warm-bad.txt` below and what is read from it here, under one choice.
    let bad_fp = known::bad_fp_on().then_some(fingerprint.as_str());
    // Leonida (this base): two strikes ([`known::TWICE`]). Out of this precompile only the pipelines that ended a
    // process twice; those that ended one once (every line an earlier build wrote among them) are made again
    // ([`planned`]), and one that ends a process again gets a line of a second end ([`blamer`]).
    let Listed { out: bad, doubted, translated } = strikes(&dir, &bad, bad_fp);
    // (To be made as translated, whatever a mark of before says.)
    done.retain(|key| translated.get(key).is_none_or(|of| of.made));
    leonida_gpu::pipeline::unanswered::watch();
    let early = std::fs::read_to_string(dir.join("early-pipelines.txt")).unwrap_or_default();
    let used = used || auto_used(&early, std::env::var("LEONIDA_WARM_AUTO_USED").ok().as_deref());
    let early: HashSet<&str> = early.lines().collect();
    let mut all = planned(&keys, &done, &bad, &doubted, &early, again, used);
    // Leonida (this base): the plan went over the book and the learned list as they are ([`was_planned`]).
    note_planned(true);
    if leonida_hle::pipeline_tags::on() {
        // `LEONIDA_PIPELINE_TAGS=1`: the slow ones, those that stuttered, then the most drawn go first; the rest keep
        // the order above, and the list's keys of other settings come last. Nothing is left out.
        let ranker = leonida_hle::pipeline_tags::Ranker::of(&dir);
        let last = ranker.arrange(&keys, &mut all);
        say!(
            "LEONIDA_PIPELINE_TAGS: {} keys in the list, settings {:04x}: slow and most drawn first, {last} pipelines of other settings last",
            ranker.listed(),
            leonida_hle::pipeline_tags::current()
        );
    } else if schedule_on() {
        let text = std::fs::read_to_string(dir.join("slow-pipelines.txt")).unwrap_or_default();
        let ms = recorded_ms(&text);
        let split = all.partition_point(|&n| early.contains(keys[n].as_str()));
        let (head, tail) = all.split_at_mut(split);
        let a = slow_first(head, |&n| ms.get(keys[n].as_str()).copied());
        let b = slow_first(tail, |&n| ms.get(keys[n].as_str()).copied());
        say!("LEONIDA_PRELOAD_SCHEDULE: {a} early and {b} other pipelines of known time go first, longest first");
    }
    let jobs_asked = jobs.is_some();
    let jobs = default_jobs(jobs);
    // Leonida: the marks above follow the whole translation, so a change of the translator made every pipeline
    // again, and each new set went into the driver's cache on top of the old ones until it was full. Those not
    // made for this translation are named by what is in them (`known::names`: translated code, root signature,
    // state) and those made before under that name are only marked: the driver keeps them by what is in them.
    // A translator change that touches ten programs makes again the pipelines of those ten. After Darner's
    // marks by name (TrustNo1/Darner, GPL-3.0); here only the pipelines this translation has not made are
    // named, so a start with nothing new names nothing. `LEONIDA_WARM_BY_CONTENT=0`: as before.
    // Leonida (this base): a new driver has no marks (the fingerprint follows the driver), and its blobs folder (one
    // per card and driver) is empty: no blob to pass a pipeline over for, so every pipeline of the book is compiled
    // again (Mandy's precompile also made them all again then: its marks followed the driver).
    let by_content = driver_mark(&known::made_for(&dir));
    let content_on = !again && by_content_on();
    let content_done: HashSet<&str> = if content_on { marked(&listed, &by_content) } else { HashSet::new() };
    // The first time (marks by content not written yet), the pipelines made for this translation are named
    // too, once, so that a later translation finds them.
    let backfill: Vec<usize> = if content_on && content_done.is_empty() && !done.is_empty() {
        (0..keys.len()).filter(|&n| done.contains(keys[n].as_str())).collect()
    } else {
        Vec::new()
    };
    let mut names = std::collections::HashMap::new();
    let mut reused = Vec::new();
    let mut looked_over = 0;
    // `LEONIDA_WARM_TWINS`: the pipelines left out for the name of a pipeline made (its twins), by it.
    let mut twins_of: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    if content_on && (!all.is_empty() || !backfill.is_empty()) {
        let naming = Instant::now();
        let asked: Vec<usize> = all.iter().chain(&backfill).copied().collect();
        looked_over = asked.len();
        let named = known::names(&dir, &asked, jobs);
        let unnamed = named.iter().filter(|n| n.is_none()).count();
        names = asked.iter().copied().zip(named).filter_map(|(n, name)| Some((n, name?))).collect();
        names.retain(|&n, _| goes_by_name(&keys[n], &doubted, translated.get(keys[n].as_str())));
        (all, reused) = by_name(&all, &names, &content_done);
        if twins_on() {
            let (kept, twins) = without_twins(&all, &names);
            if !twins.is_empty() {
                say!("{} pipelines have the name of one made in this pass (LEONIDA_WARM_TWINS): made once", twins.len());
            }
            for (of, twin) in twins {
                twins_of.entry(of).or_default().push(twin);
            }
            all = kept;
        }
        let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&done_file)?;
        for n in &reused {
            writeln!(out, "{mark} {}", keys[*n])?;
        }
        for n in &backfill {
            if let Some(name) = names.get(n) {
                writeln!(out, "{by_content} {name}")?;
            }
        }
        say!(
            "{} pipelines known named in {:.1} s ({unnamed} have no host pipeline here): {} made before by what is in them ({by_content}){}",
            asked.len(),
            naming.elapsed().as_secs_f64(),
            reused.len(),
            if backfill.is_empty() { String::new() } else { format!(", {} named for later translations", backfill.len()) }
        );
    }
    all.truncate(limit.unwrap_or(usize::MAX));
    say!(
        "{} pipelines known, {} made before ({mark}), {} bad; {} to make, {jobs} processes",
        keys.len(),
        done.len() + reused.len(),
        bad.len(),
        all.len()
    );
    for line in bad_said(&dir, &bad, bad_fp) {
        say!("{line}");
    }
    for (key, of) in translated.iter().take(BAD_SAID) {
        say!("  as translated: {} (pipeline {key}), its replacement given up: {}", of.programs, of.why);
    }
    // Each is a file of its own (but those with no name, which have no pipeline here): none is begun on a drive that
    // cannot take them all.
    let blob_bytes = crate::room::pipeline_bytes();
    let files = match &names {
        // Gone over again as asked (`--again`): their files are there.
        _ if again && blobs_kept() == Some(true) => 0,
        names if names.is_empty() => all.len(),
        names => all.iter().filter(|&n| names.contains_key(n)).count(),
    };
    crate::room::check(&[(&dir, files as u64 * blob_bytes)])?;
    let no_room = AtomicBool::new(false);
    let lost = Mutex::new(Lost::default());
    // Those the workers were at as the card was lost, or the memory gone ([`one_by_one`]).
    let aside = Mutex::new(Vec::<(usize, String)>::new());
    let made_last = Mutex::new(None);
    if !doubted.is_empty() {
        say!(
            "{} pipelines in warm-bad.txt ended a process of an earlier precompile: made again ({} as translated, their replacement given up), out for good only if one ends a process again",
            doubted.len(),
            translated.values().filter(|of| !of.made).count()
        );
    }
    if known::learn_on() {
        let (held, to_make) = learned_counts(keys.len(), learned_from, &all);
        say!("LEONIDA_PIPELINE_LEARN: {held} pipelines learned in the game are in the list, {to_make} of them to make");
    }
    let made_learned = AtomicUsize::new(0);
    let state = Mutex::new((Vec::<f64>::new(), 0usize, 0usize));
    let for_launcher = for_launcher();
    // The launcher shows the time left: what each kind of pipeline takes on this PC is measured from the start.
    let drawn = |n: usize| early.contains(keys[n].as_str());
    if for_launcher {
        all = sampled(&all, drawn);
    }
    let makes_from = preparation.secs();
    preparation.note_list(step::LOOK_OVER, makes_from - looks_from, looked_over, keys.len());
    let known_drawn = all.iter().filter(|&&n| drawn(n)).count();
    let of = Pipelines { drawn: known_drawn, others: all.len() - known_drawn, at_once: jobs, each: AT_ONCE };
    let work = Mutex::new(WorkLeft::new(of, makes_from, preparation.times()));
    // (`work` knows the time of these.)
    let clock = Mutex::new(ProgressClock::new("pipelines", preparation, None));
    // (The blobs of the pipelines listed when it began: a few more are slow by its end.)
    let after = ToDo {
        stored: if blob_store_on() { keys.len() } else { 0 },
        driver_blobs: driver_blobs_ahead(&dir, keys.len()),
        driver_blobs_most: driver_blobs_limit().map(|most| most.as_secs_f64()),
        ..ToDo::default()
    };
    preparation.then(&after);
    if for_launcher
        && !all.is_empty()
        && let Some(line) = progress_said(0, all.len(), &lock(&work), makes_from, true, &clock)
    {
        // The launcher took the time away with the line of what is known.
        say!("{line}");
    }
    let done_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&done_file)?);
    // (Read back by the runs: these are made beside the others, not before.)
    let slow_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(dir.join("slow-pipelines.txt"))?);
    let bad_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&bad_file)?);
    let struck = Mutex::new(HashSet::<usize>::new());
    let done_all = done_all();
    // Rounds (`LEONIDA_WARM_ROUNDS`): the pipelines a pass left unanswered go round again.
    let rounds = rounds_from(std::env::var("LEONIDA_WARM_ROUNDS").ok().as_deref());
    let answered = Mutex::new(HashSet::<usize>::new());
    let interrupted = AtomicBool::new(false);
    let fallen = Fallen {
        on: fallback::on(),
        programs: &|key| known::replaced_of(&dir, &HashSet::from([key])).remove(key),
        of: Mutex::new((0..keys.len()).filter_map(|n| Some((n, translated.get(keys[n].as_str())?.clone()))).collect()),
        todo: Mutex::default(),
    };
    let strikes_now = Strikes { out: &bad_out, suspects: &doubted, struck: &struck, fallen: &fallen };
    let blame = blamer(&keys, &strikes_now, bad_fp, &answered, &state);
    let finished = Finished::new(leonida_time_left::awake());
    let stands = || finished.is_too_long_ago(leonida_time_left::awake());
    let over = || no_room.load(Ordering::Relaxed) || lock(&lost).is_too_often() || stands();
    let note = |ended: Option<&str>| {
        if let Some(none) = ended.and_then(NoAnswer::ended) {
            lock(&lost).note(none, Instant::now());
        }
    };
    let make = |rest: &[usize]| {
        let from = preparation.secs();
        lock(&work).begins(from);
        let mut spent = 0.0;
        let ended = child_with(std::env::current_exe(), rest, None, None, &Mutex::default(), |n, ms, came| {
            spent += ms;
            finished.one(leonida_time_left::awake());
            let there = matches!(came, 1 | 2);
            if ms >= SLOW_MS {
                let _ = writeln!(lock(&slow_out), "\n{} {ms:.0}", keys[n]);
            }
            lock(&answered).insert(n);
            if there {
                *lock(&made_last) = Some(n);
            }
            if strikes_now.answered(&keys, n, came, bad_fp) {
                // (Counted among those that ended their process: it is made.)
                lock(&state).2 -= 1;
            }
            if there && n >= learned_from {
                made_learned.fetch_add(1, Ordering::Relaxed);
            }
            let mut state = lock(&state);
            state.0.push(ms);
            state.1 += usize::from(!there);
            let count = state.0.len();
            // Started by the launcher: its bar follows every pipeline made (a line as soon as
            // one is ready, at most four times a second, and for the last one). In a console:
            // a line every 1,000, as before.
            let secs = if for_launcher { preparation.secs() } else { began.elapsed().as_secs_f64() };
            let mut work = lock(&work);
            work.made(drawn(n), ms);
            if let Some(line) = progress_said(count, all.len(), &work, secs, for_launcher, &clock) {
                say!("{line}");
            }
            drop(work);
            drop(state);
            if there || done_all {
                let mut out = lock(&done_out);
                let _ = writeln!(out, "{mark} {}", keys[n]);
                if let Some(name) = made_by_content(came, names.get(&n)) {
                    let _ = writeln!(out, "{by_content} {name}");
                }
                // Its twins are made with it: marked now, so that they stay in `made_now`
                // and go through the blob step with it.
                if there {
                    for &t in twins_of.get(&n).into_iter().flatten() {
                        let _ = writeln!(out, "{mark} {}", keys[t]);
                    }
                }
            }
        });
        let to = preparation.secs();
        lock(&work).ends(to, (to - from) * 1000.0 - spent);
        note(ended.1.as_deref());
        ended
    };
    let mut todo = all.clone();
    for round in 1..=rounds {
        let chunks: Vec<&[usize]> = todo.chunks(AT_ONCE).collect();
        let next = AtomicUsize::new(0);
        // Fewer processes are started while the PC is short of memory (`LEONIDA_PIPELINE_RECOVERY`).
        let at_once = jobs.min(chunks.len());
        let (memory, first) = Memory::new(at_once, jobs_asked);
        #[cfg(test)]
        let memory = false_card::has(memory);
        if first < at_once {
            say!("{first} of {at_once} processes at first, by the memory free (LEONIDA_PIPELINE_RECOVERY)");
        }
        let left = || {
            next.load(Ordering::Relaxed) < chunks.len()
                && !interrupted.load(Ordering::Relaxed)
                && !over()
        };
        let take = |worker: &Worker| {
            worker.wait(left, |said| say!("{said}"));
            chunks.get(next.fetch_add(1, Ordering::Relaxed))
        };
        std::thread::scope(|s| {
            for _ in 0..at_once {
                s.spawn(|| {
                    let worker = memory.worker();
                    // First those whose replacement was given up just now: as translated, before the game.
                    let next = || {
                        let given_up = lock(&fallen.todo).pop().map(|n| vec![n]);
                        given_up.or_else(|| Some(take(&worker)?.to_vec()))
                    };
                    let mut set_aside = Vec::new();
                    'chunks: while let Some(chunk) = next() {
                        if no_room.load(Ordering::Relaxed) || leonida_gpu::disk::gone(&dir) {
                            no_room.store(true, Ordering::Relaxed);
                            break;
                        }
                        if over() {
                            break;
                        }
                        let stop = drive(
                            &chunk,
                            start_retry_on(),
                            &interrupted,
                            &mut set_aside,
                            over,
                            &make,
                            &blame,
                            |delay| {
                                std::thread::sleep(delay);
                                // (Without memory the next one would end as the last: one goes on, the others wait.)
                                let goes_on = || !interrupted.load(Ordering::Relaxed) && !no_room.load(Ordering::Relaxed);
                                worker.wait(goes_on, |said| say!("{said}"));
                            },
                        );
                        if stop == Drive::Stop {
                            break 'chunks;
                        }
                    }
                    lock(&aside).append(&mut set_aside);
                });
            }
        });
        if interrupted.load(Ordering::Relaxed) {
            say!("the precompile was interrupted: no other round, what is left is for the next precompile");
            break;
        }
        if round == rounds || over() {
            break;
        }
        let before = todo.len();
        // (Those set aside have their turn behind the last round.)
        let done_with = lock(&answered).iter().copied().chain(lock(&aside).iter().map(|(n, _)| *n)).collect();
        match next_round(&mut todo, &done_with) {
            Round::Done => break,
            Round::Stuck => {
                say!("{before} pipelines were not made (their processes ended early); the next precompile tries them again");
                break;
            }
            Round::Again => say!(
                "{} pipelines were not made (their processes ended early); making them again, round {} of {rounds}",
                todo.len(),
                round + 1
            ),
        }
    }
    let aside = std::mem::take(&mut *lock(&aside));
    let (to_the_game, suspects_left) = (AtomicUsize::new(0), AtomicUsize::new(0));
    if !aside.is_empty() && !interrupted.load(Ordering::Relaxed) && !over() {
        say!("{} pipelines were being made as the card was lost or the memory gone: each again now, with nothing else at work", aside.len());
        let good = lock(&made_last).or_else(|| {
            (0..keys.len()).find(|&n| {
                let key = keys[n].as_str();
                done.contains(key) && !bad.contains(key) && !doubted.contains(key)
            })
        });
        let look = || {
            let Some(n) = good else { return Some("none was made before".to_owned()) };
            let (_, ended, _) = child_with(std::env::current_exe(), &[n], None, None, &Mutex::default(), |_, _, _| ());
            note(ended.as_deref());
            ended
        };
        let blame = |n: usize, why: &str| {
            if NoAnswer::ended(why) == Some(NoAnswer::NoMemory) {
                let of = if strikes_now.keeps_out(n, &keys[n]) { &suspects_left } else { &to_the_game };
                of.fetch_add(1, Ordering::Relaxed);
            }
            blame(n, why);
        };
        let given_up = || lock(&fallen.todo).pop();
        one_by_one(aside, start_retry_on(), &interrupted, over, make, look, blame, given_up, std::thread::sleep);
    }
    let stood = stands();
    drop(blame);
    if !interrupted.load(Ordering::Relaxed) {
        preparation.note(&lock(&work).took());
    }
    // Leonida (this base): what the last round left unanswered (its workers stopped, its processes ended early).
    let answered = answered.into_inner().unwrap_or_else(|e| e.into_inner());
    let unmade = all.iter().filter(|&&n| !answered.contains(&n)).count();
    let (mut times, refused, crashed) = state.into_inner().unwrap_or_else(|e| e.into_inner());
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times.get((times.len() as f64 * q) as usize).copied().unwrap_or(0.0);
    say!(
        "{} made in {:.0} s ({refused} have no host pipeline, {crashed} ended their process); ms each: median {:.1}, p90 {:.1}, p99 {:.1}, most {:.0}, sum {:.0} s",
        times.len(),
        began.elapsed().as_secs_f64(),
        at(0.5),
        at(0.9),
        at(0.99),
        times.last().copied().unwrap_or(0.0),
        times.iter().sum::<f64>() / 1e3
    );
    if known::learn_on() {
        say!("LEONIDA_PIPELINE_LEARN: {} made from the list of pipelines learned in the game", made_learned.into_inner());
    }
    let mut struck = std::mem::take(&mut *lock(&struck));
    if !struck.is_empty() {
        let now = std::fs::read_to_string(&bad_file).unwrap_or_default();
        let out_now = strikes(&dir, &now, bad_fp).out;
        let twice = struck.iter().filter(|&&n| out_now.contains(keys[n].as_str())).count();
        let once = struck.len() - twice;
        say!("of those that ended their process, {once} are made again by the next precompile and {twice} are out for good");
        for line in bad_said(&dir, &struck.iter().map(|&n| keys[n].as_str()).collect(), bad_fp) {
            say!("{line}");
        }
    }
    // Still to be made as translated: their lines stay, and the store, which would make them, does not get them.
    struck.extend(lock(&fallen.of).iter().filter(|(_, of)| !of.made).map(|(&n, _)| n));
    drop(bad_out);
    let (to_the_game, suspects_left) = (to_the_game.into_inner(), suspects_left.into_inner());
    if to_the_game > 0 {
        say!("for {to_the_game} pipelines there was no memory even with nothing else at work: the game makes them while it plays, and may stutter there");
    }
    if suspects_left > 0 {
        say!("for {suspects_left} pipelines that ended a process before there was no memory even with nothing else at work: the game goes without them until a precompile has made them");
    }
    let made_now = std::fs::read_to_string(&done_file).unwrap_or_default();
    let made_now: HashSet<&str> = made_now
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(of, _)| *of == mark)
        .map(|(_, key)| key)
        .collect();
    // Leonida (this base): interrupted or not, what was made was ([`settle_strikes`]). With the learned list left out
    // (`LEONIDA_PIPELINE_LEARN=0`) its keys still count as known: their lines stay, as nothing here makes them.
    let learned_out = if known::learn_on() { Vec::new() } else { known::learned_keys(&dir) };
    let struck = settle_strikes(&bad_file, bad_fp, &keys, &learned_out, &answered, &struck);
    // What was made is noted: the next precompile goes on from there.
    if no_room.into_inner() {
        return Err(crate::room::stopped(&dir, unmade.min(files) as u64 * blob_bytes).into());
    }
    // An interrupted precompile is being stopped: its store would start a process too ([`drive`]).
    if interrupted.into_inner() {
        note_interrupted(true);
        say!("the pipeline blobs are not kept: the precompile was interrupted, the next one keeps them");
        return Ok(());
    }
    // (The marks of what was made count at the next start only beside this device's blobs, [`again_now`].)
    let kept = blobs_kept() != Some(false);
    let short = |short: Short, why| Short {
        planned: all.len() - refused,
        made: if kept { times.len() - refused } else { 0 },
        why,
        ..short
    };
    let why = lock(&lost).why;
    if why.is_some() {
        let [card, memory] = [NoAnswer::CardLost, NoAnswer::NoMemory].map(|why| lock(&lost).times_of(why));
        say!("while the pipelines were made the card was lost {card} times and the memory gone {memory} times; those left to the next start: {unmade}");
    }
    let stood = stood && unmade > 0;
    if stood {
        say!("the driver finished none for {:.0} minutes: this precompile ends, {unmade} are left", Finished::MOST / 60.0);
    }
    if unmade > 0 && (why.is_some() || stood) {
        return Err(short(Short { unmade, stood, ..Short::default() }, why).into());
    }
    // Leonida: then the pipeline blobs, where the game looks first. Those made for this translation go through
    // a process of their own that keeps their blobs (one whose blob is kept is passed over); by key.
    let mut todo: Vec<usize> = (0..keys.len())
        .filter(|&n| {
            let key = keys[n].as_str();
            into_blobs(made_now.contains(key), bad.contains(key) || struck.contains(key))
        })
        .collect();
    todo.sort_by_key(|&n| &keys[n]);
    todo.truncate(limit.unwrap_or(usize::MAX));
    if for_launcher && !times.is_empty() {
        // (As above: the line of what was made took the time away.)
        let left = preparation.say(preparation.secs(), Some(0.0));
        say!("{}", progress_line("pipelines", times.len(), all.len(), 0.0, left));
    }
    let mut left_for = None;
    // (`warm-bad.txt` was written anew since the workers had it.)
    let bad_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&bad_file)?);
    let strikes_then = Strikes { out: &bad_out, suspects: &doubted, struck: &Mutex::default(), fallen: &fallen };
    let bad = |n: usize, why: &str| set_aside(&strikes_then, &keys, n, why, bad_fp);
    let unkept = store_as_blobs(&dir, &fingerprint, &mark, &keys, &todo, preparation, bad, &mut left_for)?;
    // Leonida: then the blobs given to the driver once for this executable (`LEONIDA_WARM_DRIVER_BLOBS`). It does not
    // change how the precompile ends.
    driver_blobs(&dir, limit, preparation);
    // Leonida (this base): pipelines left unmade or not kept: the first start notes a failure ([`ended`]).
    ended(unmade, unkept).map_err(|left| short(left, left_for))?;
    // And a doubted one there was no memory for: the next start would make it again, and each one after it.
    ended(suspects_left, 0).map_err(|left| short(Short { suspects: true, ..left }, Some(NoAnswer::NoMemory)))?;
    Ok(())
}

/// The pipelines of `keys` this precompile makes: those not marked made (`done`, unless `again`), not in
/// `warm-bad.txt` (`bad`), and with `used` only those earlier runs drew with (`early`) and those that ended a process
/// once (`doubted`, unmarked lines of `warm-bad.txt`: their second try is what lets them out of it, also when they are
/// marked made, for one may have ended the process that kept its blob); those earlier runs drew with
/// first, the others in no order (by key).
/// (Leonida, this base: the selection of `run`, as it was, in a function of its own for its test.)
fn planned(
    keys: &[String],
    done: &HashSet<&str>,
    bad: &HashSet<&str>,
    doubted: &HashSet<&str>,
    early: &HashSet<&str>,
    again: bool,
    used: bool,
) -> Vec<usize> {
    let mut all: Vec<usize> = (0..keys.len())
        .filter(|&n| {
            let key = keys[n].as_str();
            (again || !done.contains(key) || doubted.contains(key))
                && !bad.contains(key)
                && (!used || early.contains(key) || doubted.contains(key))
        })
        .collect();
    all.sort_by_key(|&n| (!early.contains(keys[n].as_str()), &keys[n]));
    all
}

/// How many pipelines a precompile for the translation `fingerprint` would make: those of the shipped list `list` and of
/// the book in `dir` not marked made for it, nor kept out by `warm-bad.txt`. (As [`run`] plans them, but for those it
/// then finds made by what is in them, which it knows once their shaders are translated.)
pub(crate) fn to_make(dir: &Path, list: &Path, fingerprint: &str) -> usize {
    let learn = known::learn_on();
    let shipped = std::fs::read(list).ok().and_then(|bytes| known::recipes::read(&bytes).ok()).unwrap_or_default();
    let mut keys: HashSet<String> = known::keys(dir).into_iter().collect();
    keys.extend(
        shipped
            .iter()
            .filter(|r| (learn || !r.learned) && r.matches(leonida_hle::pipeline_tags::current()))
            .map(|r| r.key.iter().map(|b| format!("{b:02x}")).collect()),
    );
    let done = std::fs::read_to_string(dir.join("warm-done.txt")).unwrap_or_default();
    let trusted = blobs_kept() != Some(false);
    let done = if trusted { marked(&done, &driver_mark(fingerprint)) } else { HashSet::new() };
    let bad = std::fs::read_to_string(dir.join(known::BAD_FILE)).unwrap_or_default();
    let bad = strikes(dir, &bad, known::bad_fp_on().then_some(fingerprint)).out;
    keys.iter().filter(|key| !done.contains(key.as_str()) && !bad.contains(key.as_str())).count()
}

/// Whether a pipeline made before by what is in it is passed over ([`run`]): on unless `LEONIDA_WARM_BY_CONTENT=0`.
fn by_content_on() -> bool {
    std::env::var_os("LEONIDA_WARM_BY_CONTENT").is_none_or(|v| v != "0")
}

/// So many pipelines are named to foresee how many a precompile makes ([`share_to_make`]), on so many threads: the
/// share of them is then known to a few hundredths.
const FORESEEN: usize = 200;
const FORESEEN_THREADS: usize = 8;

/// What comes after the shaders of a first start, where at most `most` pipelines are to be made for `fingerprint`
/// ([`to_make`]): for the time left said while they are translated.
pub(crate) fn foreseen(dir: &Path, fingerprint: &str, most: usize) -> ToDo {
    let share = share_to_make(dir, fingerprint);
    let made = |pipelines: usize| (pipelines as f64 * share).round() as usize;
    let early = std::fs::read_to_string(dir.join("early-pipelines.txt")).map_or(0, |early| early.lines().count());
    let (all, drawn) = (made(most), made(early.min(most)));
    let known = known::keys(dir).len().max(most);
    ToDo {
        looked_over: most,
        pipelines: Pipelines { drawn, others: all - drawn, at_once: default_jobs(None), each: AT_ONCE },
        stored: if blob_store_on() { known } else { 0 },
        driver_blobs: driver_blobs_ahead(dir, known),
        driver_blobs_most: driver_blobs_limit().map(|most| most.as_secs_f64()),
    }
}

/// Of the pipelines not marked made for `fingerprint`, the share a precompile makes: it finds the others made by what is
/// in them ([`run`]), which it knows once all their shaders are translated (after an update of the translation 8,914 of
/// 100,366 were to be made, after another 91,462). So [`FORESEEN`] of them, evenly taken, are named beside the first
/// shaders; what is translated for it stays in the cache.
fn share_to_make(dir: &Path, fingerprint: &str) -> f64 {
    let listed = std::fs::read_to_string(dir.join("warm-done.txt")).unwrap_or_default();
    let by_content = marked(&listed, &driver_mark(&known::made_for(dir)));
    if by_content.is_empty() || !by_content_on() || blobs_kept() == Some(false) {
        return 1.0;
    }
    let done = marked(&listed, &driver_mark(fingerprint));
    let keys = known::keys(dir);
    let left: Vec<usize> = (0..keys.len()).filter(|&n| !done.contains(keys[n].as_str())).collect();
    let some: Vec<usize> = evenly(left.len(), FORESEEN).map(|at| left[at]).collect();
    share_unmade(&known::names(dir, &some, FORESEEN_THREADS), &by_content)
}

/// `take` places of `len`, evenly over them; all of them when there are no more.
fn evenly(len: usize, take: usize) -> impl Iterator<Item = usize> {
    let take = take.min(len);
    (0..take).map(move |k| k * len / take)
}

/// The share of the pipelines of these names that `made` does not hold (one without a name is asked for: it counts).
fn share_unmade(names: &[Option<String>], made: &HashSet<&str>) -> f64 {
    if names.is_empty() {
        return 1.0;
    }
    let unmade = names.iter().filter(|name| name.as_deref().is_none_or(|name| !made.contains(name)));
    unmade.count() as f64 / names.len() as f64
}

/// Whether pipelines of another translation were made here for this driver, some of which this one may find made by what
/// is in them ([`run`]).
pub(crate) fn some_by_content(dir: &Path) -> bool {
    let done = std::fs::read_to_string(dir.join("warm-done.txt")).unwrap_or_default();
    !marked(&done, &driver_mark(&known::made_for(dir))).is_empty()
}

/// How a precompile ended that left some of its plan undone ([`ended`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Short {
    /// So many pipelines of the plan were not made, and so many of all were not kept as blobs.
    pub(crate) unmade: usize,
    pub(crate) unkept: usize,
    /// So many it was to make, and so many of them the next start finds made.
    pub(crate) planned: usize,
    pub(crate) made: usize,
    /// What ended its processes last without a pipeline being to blame.
    pub(crate) why: Option<NoAnswer>,
    /// It ended because the driver finished none for too long ([`Finished`]).
    pub(crate) stood: bool,
    /// All is done but those that ended a process before and found no memory now: they stay out of the game.
    pub(crate) suspects: bool,
}

impl std::fmt::Display for Short {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.why {
            _ if self.stood => "the graphics driver finished none for 20 minutes: ",
            Some(NoAnswer::CardLost) => "the graphics card was lost: ",
            Some(NoAnswer::NoMemory) => "the PC ran out of memory, so close other programs before the next start: ",
            None => "",
        })?;
        write!(f, "{} planned pipelines were not made and {} were not kept as blobs", self.unmade, self.unkept)
    }
}

impl std::error::Error for Short {}

impl Short {
    /// Whether it did so much that it is no failure, for which a list is given up: a tenth of its work, which the next
    /// start finds done. (Each then has that much less to do, so there is an end to them.) Not when the store failed; but
    /// where the card was lost under it, what was made is there: each process keeps its own.
    pub(crate) fn went_on(&self) -> bool {
        (self.unkept == 0 || self.why.is_some()) && self.made > 0 && self.made * 10 >= self.planned
    }

    /// Whether it brought the list on at all, where there was no memory: a hundredth of its work. A PC that makes less at each start would wait at hundreds of
    /// them for it, so that counts like nothing. (One that makes a hundredth and less than a tenth goes on, and has less to do each time.)
    pub(crate) fn gained(&self) -> bool {
        self.made > 0 && self.made * 100 >= self.planned
    }

    /// Whether it ended for want of memory: that says nothing of the list, nor of the driver.
    pub(crate) fn had_no_memory(&self) -> bool {
        self.why == Some(NoAnswer::NoMemory) && !self.stood
    }
}

/// When a pipeline was last finished in a precompile, made or not: in seconds the PC was awake ([`leonida_time_left::awake`]).
struct Finished(Mutex<f64>);

impl Finished {
    /// When none was for so long, whatever was tried, the driver comes back from none: the precompile ends, as the store's processes do
    /// ([`HUNG_MOST`]). One of them alone is taken for hung after [`LONGEST`].
    const MOST: f64 = HUNG_MOST as f64;

    fn new(now: f64) -> Finished {
        Finished(Mutex::new(now))
    }

    fn one(&self, now: f64) {
        *lock(&self.0) = now;
    }

    fn is_too_long_ago(&self, now: f64) -> bool {
        let most = Duration::from_secs_f64(Finished::MOST);
        #[cfg(test)]
        let most = false_card::sooner(most);
        now - *lock(&self.0) >= most.as_secs_f64()
    }
}

/// How often the card was lost under the processes of a precompile, or there was no memory for one, and which it was last
/// ([`NoAnswer`]).
#[derive(Debug, Default)]
struct Lost {
    card: Counted,
    memory: Counted,
    why: Option<NoAnswer>,
}

#[derive(Debug, Default)]
struct Counted {
    times: u32,
    since: Option<Instant>,
}

impl Lost {
    /// With so many of either the precompile ends: what is left is for the next start.
    const MOST: u32 = 20;
    /// The processes lose the card together: what ends one within this time of the first counts as the same time. So does
    /// what finds no memory, for where there is little of it a process without any now and then is nothing out of the way.
    const ONE: Duration = Duration::from_secs(30);

    fn note(&mut self, why: NoAnswer, now: Instant) {
        self.why = Some(why);
        let of = match why {
            NoAnswer::CardLost => &mut self.card,
            NoAnswer::NoMemory => &mut self.memory,
        };
        let one = Lost::ONE;
        #[cfg(test)]
        let one = false_card::shorter(one);
        if of.since.is_none_or(|since| now.duration_since(since) >= one) {
            *of = Counted { times: of.times + 1, since: Some(now) };
        }
    }

    fn times_of(&self, why: NoAnswer) -> u32 {
        match why {
            NoAnswer::CardLost => self.card.times,
            NoAnswer::NoMemory => self.memory.times,
        }
    }

    fn is_too_often(&self) -> bool {
        self.card.times.max(self.memory.times) >= Lost::MOST
    }
}

/// Leonida (this base): how a precompile that was not interrupted ends: with an error when pipelines it planned are
/// left unmade (`unmade`: not answered, as when its workers stopped after processes that did not start, or processes
/// ended before them) or the store did not keep them (`unkept`, [`unkept`]); the first start then notes a failure, and
/// the next start tries again, twice at most (Mandy's `due`). A pipeline that ended its process (`warm-bad.txt`) or
/// has no host pipeline is answered: no other precompile would make it.
pub(crate) fn ended(unmade: usize, unkept: usize) -> Result<(), Short> {
    if unmade == 0 && unkept == 0 { Ok(()) } else { Err(Short { unmade, unkept, ..Short::default() }) }
}

/// Leonida (this base): of the `of` pipelines the store was given, how many it did not keep: none counted when the
/// device keeps no blobs in a folder (`folder`: false, so nothing is kept by design), nor with
/// `LEONIDA_WARM_DONE_ALL=1` (`done_all`: pipelines with no host pipeline are marked made then, as Mandy's switch
/// does, and the store, which keeps only a host pipeline's blob, cannot keep them; its report does not tell them from
/// one it did not keep); all of them when it did not end well (`ended_well`).
fn unkept(of: usize, kept: usize, ended_well: bool, folder: bool, done_all: bool) -> usize {
    match (ended_well, folder && !done_all) {
        (false, _) => of,
        (true, true) => of.saturating_sub(kept),
        (true, false) => 0,
    }
}

/// Whether this device's blobs folder holds any (`precompile::blobs_kept`), or the false card's of a test.
fn blobs_kept() -> Option<bool> {
    #[cfg(test)]
    if let Some(kept) = false_card::blobs_kept() {
        return Some(kept);
    }
    leonida_gpu::pipeline::precompile::blobs_kept()
}

/// Leonida (this base): whether every pipeline is looked at again: asked (`again`), or no blob is in this device's
/// blobs folder (`blobs`: `Some(false)`, the marks are not to be trusted then).
fn again_now(again: bool, blobs: Option<bool>) -> bool {
    again || blobs == Some(false)
}

/// Leonida (this base): the processes a precompile starts: `jobs`, else [`processes`] for this PC's logical
/// processors within the game's memory cap; one at least.
pub(crate) fn default_jobs(jobs: Option<usize>) -> usize {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    jobs.unwrap_or_else(|| processes(cores, leonida_gpu::pipeline::precompile::compile_memory_cap()))
        .max(1)
}

/// Leonida (this base): the processes (and the store's threads) of a precompile on `cores` logical processors: two
/// thirds of them, as Mandy had, within `memory_cap` (the compiles the PC's memory lets run at once, the game's own
/// cap for its workers), one at least.
fn processes(cores: usize, memory_cap: usize) -> usize {
    (cores * 2 / 3).min(memory_cap).max(1)
}

/// Leonida (this base): the marks `warm-done.txt` gets for the pipelines of `there` (numbers in `keys`) under
/// `mark`, those its text (`done`) holds already left out.
fn new_marks(done: &str, mark: &str, keys: &[String], there: &[usize]) -> String {
    let marked: HashSet<&str> = done.lines().filter_map(|l| l.split_once(' ')).filter(|(of, _)| *of == mark).map(|(_, k)| k).collect();
    there.iter().map(|&n| keys[n].as_str()).filter(|key| !marked.contains(key)).map(|key| format!("{mark} {key}\n")).collect()
}

/// Leonida (this base): the line said after `count` of `all` pipelines (in `secs`): the launcher's `@progress` line
/// when started by it (`for_launcher`, at most four a second, [`ProgressClock`]; the time left from `work`), else a
/// line every 1,000.
fn progress_said(
    count: usize,
    all: usize,
    work: &WorkLeft,
    secs: f64,
    for_launcher: bool,
    clock: &Mutex<ProgressClock>,
) -> Option<String> {
    if for_launcher {
        let mut clock = lock(clock);
        clock.due(count, all, secs).then(|| clock.line(count, all, work.left(secs), secs))
    } else {
        count.is_multiple_of(1000).then(|| format!("{count} of {all}, {secs:.0} s"))
    }
}

/// Leonida (this base): where [`blamer`] writes a pipeline that ended its process: `warm-bad.txt` (`out`), with the
/// mark of a second end ([`known::TWICE`]) when it is in `suspects` (it ended a process of an earlier precompile);
/// `struck` gets its number either way. One of a replaced program is made as translated instead ([`Fallen`]).
struct Strikes<'a, W> {
    out: &'a Mutex<W>,
    suspects: &'a HashSet<&'a str>,
    struck: &'a Mutex<HashSet<usize>>,
    fallen: &'a Fallen<'a>,
}

/// The pipelines whose replacements are given up ([`fallback`]), by their numbers.
struct Fallen<'a> {
    /// Whether they fall back to their translations at all ([`fallback::on`]).
    on: bool,
    /// The programs of a pipeline (its key) that have a replacement ([`known::replaced_of`]).
    programs: &'a (dyn Fn(&str) -> Option<String> + Sync),
    of: Mutex<std::collections::HashMap<usize, AsTranslated>>,
    /// Given up in this precompile, to be made as translated in it.
    todo: Mutex<Vec<usize>>,
}

impl AsTranslated {
    /// The line for one that ended a process, or came to nothing, as translated too (`why`).
    fn ended_too(&mut self, why: &str) -> String {
        self.made = false;
        let line = format!("{why} {}", fallback::AS_TRANSLATED);
        if std::mem::replace(&mut self.ended, true) { format!("{line} {}", known::TWICE) } else { line }
    }
}

impl<W: Write> Strikes<'_, W> {
    /// Whether the game goes without the pipeline `n` until a precompile has made it: it ended a process before, or its replacement was given up just now.
    fn keeps_out(&self, n: usize, key: &str) -> bool {
        self.suspects.contains(key) || lock(&self.fallen.of).get(&n).is_some_and(|of| !of.made)
    }

    /// The line for the pipeline `n` that ended a process (`why`), and whether its replacements are given up for it now.
    fn line(&self, n: usize, key: &str, why: &str) -> (String, bool) {
        let mut fallen = lock(&self.fallen.of);
        if let Some(of) = fallen.get_mut(&n) {
            return (of.ended_too(why), false);
        }
        let second = self.suspects.contains(key);
        let line = if second { format!("{why} {}", known::TWICE) } else { why.to_owned() };
        if !self.fallen.on || !(second || fallback::hung(why)) {
            return (line, false);
        }
        let Some(programs) = (self.fallen.programs)(key) else { return (line, false) };
        say!("  {programs}: its replacement is given up on this driver, the translation takes its place in pipeline {key} (LEONIDA_SHADER_REPLACE_FALLBACK)");
        fallen.insert(n, AsTranslated { programs, why: why.to_owned(), ended: false, made: false });
        (line, true)
    }

    /// A process answered for the pipeline `n`, which came as `came` ([`came_of`]). One made as translated in place of its
    /// replacement gets its line, and is no longer struck: whether it was. One that came to no pipeline counts as an end.
    fn answered(&self, keys: &[String], n: usize, came: u8, bad_fp: Option<&str>) -> bool {
        let mut fallen = lock(&self.fallen.of);
        let Some(of) = fallen.get_mut(&n).filter(|of| !of.made) else { return false };
        let key = keys[n].as_str();
        match came {
            2 => {
                say!("pipeline {n} {key}: made as translated, {}", of.programs);
                let _ = write_bad(&mut *lock(self.out), key, &format!("{} {}", of.why, fallback::MADE_AS_TRANSLATED), bad_fp);
                of.made = true;
                lock(self.struck).remove(&n)
            }
            0 => {
                say!("pipeline {n} {key}: not made as translated either, {}", of.programs);
                let _ = write_bad(&mut *lock(self.out), key, &of.ended_too("no host pipeline"), bad_fp);
                false
            }
            _ => false,
        }
    }
}

/// What [`run`]'s workers do with the pipeline that ended its process ([`drive`]'s `bad`): said, its line in
/// `warm-bad.txt` ([`Strikes`]), answered, counted. (Leonida, this base: in a function of its own for its test.) Its
/// exit code cannot tell a crash of the driver's compiler from a process ended from outside (`taskkill /F`,
/// `Stop-Process`, Task Manager): its first line keeps it out of the game until the next precompile makes it again,
/// and only a second end, in another precompile, keeps it out for good.
fn blamer<'a, W: Write + Send>(
    keys: &'a [String],
    strikes: &'a Strikes<'a, W>,
    bad_fp: Option<&'a str>,
    answered: &'a Mutex<HashSet<usize>>,
    state: &'a Mutex<(Vec<f64>, usize, usize)>,
) -> impl Fn(usize, &str) + Sync + 'a
where
    Strikes<'a, W>: Sync,
{
    move |n, why| {
        let key = keys[n].as_str();
        say!("pipeline {n} {key}: {why}");
        if NoAnswer::ended(why) == Some(NoAnswer::NoMemory) {
            lock(answered).insert(n);
            // One that ended a process before was not made now either: its line stays, and the next precompile makes it.
            if strikes.keeps_out(n, key) {
                say!("  there was no memory for it, and it ended a process before: the next precompile makes it again");
                lock(strikes.struck).insert(n);
                return;
            }
            // (In the game it may well be made: kept out of it, it would only be missing there.)
            say!("  there was no memory for it: it is left to the game");
            return;
        }
        let (line, again) = strikes.line(n, key, why);
        let _ = write_bad(&mut *lock(strikes.out), key, &line, bad_fp);
        let first = lock(strikes.struck).insert(n);
        lock(answered).insert(n);
        lock(state).2 += usize::from(first);
        // (Its line first: the process that makes it as translated reads it.)
        if again {
            lock(&strikes.fallen.todo).push(n);
        }
    }
}

/// Leonida (this base): the line `warm-bad.txt` gets for `key` that ended a process (`why`), written to `out` in one
/// write: a precompile ended while it writes leaves no half line for the next one to run into.
fn write_bad(out: &mut impl Write, key: &str, why: &str, fingerprint: Option<&str>) -> io::Result<()> {
    out.write_all(format!("{}\n", bad_line(key, why, fingerprint)).as_bytes())
}

/// Leonida (this base): what a precompile does with `warm-bad.txt` (`bad`) at its end: a doubted one it made (`answered`,
/// numbers in `keys`) loses its line of a first end, and so does one no
/// longer known (neither in `keys` nor in `learned_out`, the learned list when it is left out of `keys`); a pipeline
/// that ended a process in it (`struck`) never does ([`cleared`]). The keys of those, for the store step.
fn settle_strikes<'a>(
    bad: &Path,
    fingerprint: Option<&str>,
    keys: &'a [String],
    learned_out: &[String],
    answered: &HashSet<usize>,
    struck: &HashSet<usize>,
) -> HashSet<&'a str> {
    let struck: HashSet<&str> = struck.iter().map(|&n| keys[n].as_str()).collect();
    let cleared = cleared(answered.iter().map(|&n| keys[n].as_str()), &struck);
    let known: HashSet<&str> = keys.iter().chain(learned_out).map(String::as_str).collect();
    tidy_bad(bad, fingerprint, &known, &cleared);
    struck
}

/// Leonida (this base): `warm-bad.txt` (`bad`) after a precompile ([`bad_left`]): without the lines of a first end of
/// the pipelines it made (`cleared`, [`cleared`]) and of those no longer known (`known`), so that a start after it is
/// not due for them again (`first_start`). Written whole, then renamed; left as it is when nothing goes.
fn tidy_bad(bad: &Path, fingerprint: Option<&str>, known: &HashSet<&str>, cleared: &HashSet<&str>) {
    let Ok(text) = std::fs::read_to_string(bad) else { return };
    let left = bad_left(&text, fingerprint, |key| known.contains(key) && !cleared.contains(key));
    if left.lines().count() == text.lines().count() {
        return;
    }
    if let Err(e) = replace_whole(bad, &left) {
        say!("warm-bad.txt was not written again ({e}): the pipelines made in this precompile stay in it until the next");
    }
}

/// How many of the `keys` pipelines known were learned in the game (those numbered from `learned_from` on), and
/// how many of those `todo` holds.
fn learned_counts(keys: usize, learned_from: usize, todo: &[usize]) -> (usize, usize) {
    (keys.saturating_sub(learned_from), todo.iter().filter(|&&n| n >= learned_from).count())
}

/// Leonida: whether a pipeline goes through the blob step: made here, not one that failed, and only one an earlier
/// run drew with (`early-pipelines.txt`), also when every known one was made above (without `--used`,
/// -PrecompileAll). Those never drawn with stay in the driver's cache alone: the driver checks an entry of its own
/// cache against the pipeline asked for and compiles again where they differ, while a stored pipeline is taken as
/// it was stored. With some 85,000 never-drawn pipelines put in the pipeline library earlier builds kept, the device
/// was removed (no hang, no page fault, the library file whole) during a burst of their first loads in a new place,
/// twice (RTX 3060, driver 621.40, 2026-12-01); with them kept out, a run of the same settings stayed up. The cause
/// inside the driver is not known.
///
/// Since 2026-12-09 every pipeline the precompile made goes through the blob step, drawn or not, as the other ports
/// keep one blob per pipeline made: the precompile's work no longer lives in the driver's own cache alone (whose
/// default size of 4 GB a few translations fill). The crash above came with the old pipeline library, one file the
/// game loaded whole; blobs are separate files read one at a time.
fn into_blobs(made: bool, bad: bool) -> bool {
    made && !bad
}

/// Leonida: what `warm-done.txt` notes pipelines made by: the translation's fingerprint, with the
/// executable's name after it where that is not `leonida` (the driver's cache on disk is the name's;
/// the launcher's Smooth Motion copy runs as `leonida_sm.exe`). `leonida.exe` keeps the bare
/// fingerprint the precompile noted before names were.
pub(crate) fn driver_mark(fingerprint: &str) -> String {
    let name = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_default();
    if name.is_empty() || name.eq_ignore_ascii_case("leonida") {
        fingerprint.to_owned()
    } else {
        format!("{fingerprint}-{name}")
    }
}

/// Leonida: the bytes of `warm-done.txt` in `dir` ([`forget_earlier`]).
pub(crate) fn marks_bytes(dir: &Path) -> u64 {
    std::fs::metadata(dir.join("warm-done.txt")).map_or(0, |m| m.len())
}

/// Leonida: `warm-done.txt` in `dir` without the marks of earlier translations, whose blobs the first start removes: only
/// those of `fingerprints` are left (under any name of the executable) and those written after its first `from` bytes
/// (the names by content this precompile made).
pub(crate) fn forget_earlier(dir: &Path, fingerprints: &[&str], from: u64) -> io::Result<()> {
    let file = dir.join("warm-done.txt");
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    replace_whole(&file, &marks_left(&text, fingerprints, from))
}

/// `warm-done.txt` in `dir` without what it says of this fingerprint's pipelines (under any name of the executable) and of what is in them on this driver: their
/// compiled files are not there any more. A precompile for them that is cut off leaves some behind, and the next one would believe the marks of all others.
pub(crate) fn forget_marks(dir: &Path, fingerprint: &str) {
    let file = dir.join("warm-done.txt");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let left = marks_of_others(&text, &[fingerprint, &known::made_for(dir)]);
    if left != text
        && let Err(e) = replace_whole(&file, &left)
    {
        say!("warm-done.txt was not written again ({e}): what is missing is left to the precompile's last step");
    }
}

/// The lines of `text` that are not marks of `these`.
fn marks_of_others(text: &str, these: &[&str]) -> String {
    let of = |line: &str, mark: &str| line.strip_prefix(mark).is_some_and(|rest| rest.starts_with([' ', '-']));
    text.split_inclusive('\n').filter(|line| !these.iter().any(|mark| of(line, mark))).collect()
}

/// The marks [`forget_earlier`] leaves of `text`.
fn marks_left(text: &str, fingerprints: &[&str], from: u64) -> String {
    let mut at = 0;
    let mut left = String::new();
    for line in text.split_inclusive('\n') {
        let of_one = |of: &&str| line.strip_prefix(*of).is_some_and(|rest| rest.starts_with([' ', '-']));
        if fingerprints.iter().any(of_one) || at >= from {
            left.push_str(line);
        }
        at += line.len() as u64;
    }
    left
}

#[cfg(test)]
#[test]
fn the_marks_of_what_is_gone_are_forgotten_and_the_others_kept() {
    let text = "aa k1\nbb k1\nbb-leonida_sm k2\nbbb k9\nname n1\nother n1\n";
    assert_eq!(marks_of_others(text, &["bb", "name"]), "aa k1\nbbb k9\nother n1\n");
}

#[cfg(test)]
#[test]
fn an_earlier_translations_marks_are_forgotten_and_this_ones_kept() {
    let before = "aa k1\nname:d n1\nbb k1\nbb-leonida_sm k2\nbbb k9\n";
    let text = format!("{before}bb k3\nname:d n3\n");
    assert_eq!(marks_left(&text, &["bb"], before.len() as u64), "bb k1\nbb-leonida_sm k2\nbb k3\nname:d n3\n");
    let two = marks_left(&text, &["bb", "aa"], before.len() as u64);
    assert_eq!(two, "aa k1\nbb k1\nbb-leonida_sm k2\nbb k3\nname:d n3\n");
}

/// Leonida: what `text` (warm-done.txt) marks done under `mark`: lines `<mark> <key or name>`.
pub(crate) fn marked<'a>(text: &'a str, mark: &str) -> HashSet<&'a str> {
    text.lines().filter_map(|line| line.split_once(' ').filter(|(of, _)| *of == mark).map(|(_, what)| what)).collect()
}

/// Leonida: of `all` (to make), those whose name (`names`) is in `done` by content, and the rest, to make. One
/// with no name is made, as before.
fn by_name(
    all: &[usize],
    names: &std::collections::HashMap<usize, String>,
    done: &HashSet<&str>,
) -> (Vec<usize>, Vec<usize>) {
    all.iter().copied().partition(|n| !names.get(n).is_some_and(|name| done.contains(name.as_str())))
}

/// Whether a pipeline made before under its name does for this one (`key`): not where it ended a process, nor where it is
/// to be made as translated. Those are made themselves, for only that takes their line out of `warm-bad.txt`.
fn goes_by_name(key: &str, suspects: &HashSet<&str>, as_translated: Option<&AsTranslated>) -> bool {
    !suspects.contains(key) && as_translated.is_none_or(|of| of.made)
}

/// `LEONIDA_WARM_TWINS=1` (off by default): of the pipelines to make that have the same name (the
/// same translated code, root signature and state, [`known::names`]), only the first is made: the
/// driver keeps a pipeline by what is in it, so the others would be found in its cache. Only with
/// the marks by content (`LEONIDA_WARM_BY_CONTENT`, which names them). A twin is marked done
/// (`warm-done.txt`, by key) as soon as the pipeline it was left out for is made, so that it goes
/// through the blob step with it.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner; warm.rs by trustno1-coder, commit f93268c; at commit 75441c1, apps/darner/src/warm.rs `to_make`, `twins`), GPL-3.0.
fn twins_on() -> bool {
    std::env::var_os("LEONIDA_WARM_TWINS").is_some_and(|v| v == "1")
}

/// `all` without the pipelines whose name (`names`) an earlier one of `all` has, and the pairs
/// (the one kept, the twin left out). One with no name is kept.
fn without_twins(
    all: &[usize],
    names: &std::collections::HashMap<usize, String>,
) -> (Vec<usize>, Vec<(usize, usize)>) {
    let mut first: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let (mut kept, mut twins) = (Vec::new(), Vec::new());
    for &n in all {
        match names.get(&n).map(|name| *first.entry(name.as_str()).or_insert(n)) {
            Some(of) if of != n => twins.push((of, n)),
            _ => kept.push(n),
        }
    }
    (kept, twins)
}

/// Leonida: whether the precompile keeps the blobs of what it made (`LEONIDA_WARM_LIBRARY`, on unless `0`; the
/// name is that of the pipeline library earlier builds kept).
fn blob_store_on() -> bool {
    std::env::var("LEONIDA_WARM_LIBRARY").map_or(true, |v| v.trim() != "0")
}

/// Leonida: the pipelines of `todo` go through one process of their own ([`store_these`]) with the
/// pipeline cache in use: each whose blob is kept under the name the game looks it up by is passed over, the
/// others are made (from the driver's cache, which the processes before filled, where it still has them) and
/// their blob kept. Those kept are noted in `warm-done.txt` for this name's driver cache (`mark`), once the
/// process has ended well.
///
/// The precompile left its pipelines to the driver's own cache on disk, and the game's runs did not
/// take them from it: right after a precompile that had made them, 1,100 to 2,300 pipelines were
/// "being made" in the first world frames (runs d257, d285, d286, d287), compiled again at a few to
/// thirty a second with frames of 2 to 10 s (the launcher waits 10 s a frame for a pipeline), and
/// none of the driver's files was written in the four minutes of d287's compiling.
///
/// (Leonida, this base: what it did not keep is returned, [`unkept`], without those the host refuses as they are
/// described: no other precompile could keep them, and each start would be noted as failed for them, then the list given
/// up; an error where the disk is full.)
///
/// What ends its process and one of its own ([`keep_blobs`]) goes to `bad`, and is not counted as missing. `why`: the card
/// was lost under them, or there was no memory, and what they left is for that.
#[allow(clippy::too_many_arguments)]
fn store_as_blobs(
    dir: &Path,
    fingerprint: &str,
    mark: &str,
    keys: &[String],
    todo: &[usize],
    preparation: &Preparation,
    bad: impl FnMut(usize, &str),
    why: &mut Option<NoAnswer>,
) -> io::Result<usize> {
    if !blob_store_on() || todo.is_empty() {
        return Ok(0);
    }
    // A store that ended badly twice for this translation (a driver that fails on one of them) is not tried
    // again for it: every start would lose that time. One that was interrupted is no failure ([`failed_line`]).
    // (The file keeps the name earlier builds gave it.)
    if store_gave_up(dir, fingerprint) {
        say!("the pipeline blobs are not kept for this translation (their store failed twice)");
        return Ok(0);
    }
    say!("{} pipelines through the pipeline blobs (kept there, or passed over: kept already)", todo.len());
    let (began, from) = (Instant::now(), preparation.secs());
    let listed = dir.join("library-todo.txt");
    let keep = |these: &[usize]| {
        let (mut pass, mut count, begun) = (Pass::default(), 0, Mutex::default());
        let list: Vec<String> = these.iter().map(usize::to_string).collect();
        if let Err(e) = std::fs::write(&listed, list.join(",")) {
            let full = leonida_gpu::disk::is_full(&e);
            pass.ended = Some(if full { format!("exit code: {UNWRITTEN_FULL}") } else { format!("{NOT_STARTED}: their list: {e}") });
            return pass;
        }
        let (_, ended, _) = child_with(std::env::current_exe(), these, Some(&listed), None, &begun, |n, _, came| {
            match came {
                1 => pass.there.push(n),
                REFUSED => {
                    pass.refused += 1;
                    say!("pipeline {n} {}: the host refuses it, no blob of it is kept", keys[n]);
                }
                _ => {}
            }
            count += 1;
            if count % 1000 == 0 {
                say!("{count} of {} through the pipeline blobs, {:.0} s", these.len(), began.elapsed().as_secs_f64());
            }
        });
        pass.in_hand = begun.into_inner().unwrap_or_else(|e| e.into_inner()).into_iter().collect();
        pass.in_hand.sort_unstable();
        if let Some(why) = &ended {
            say!("the process of the pipeline blobs ended ({why}), with {} pipelines in hand", pass.in_hand.len());
        }
        pass.ended = ended;
        pass
    };
    let alone = |n: usize| child_with(std::env::current_exe(), &[n], None, None, &Mutex::default(), |_, _, _| ()).1;
    let kept = keep_blobs(todo, keep, alone, bad, std::thread::sleep);
    let _ = std::fs::remove_file(&listed);
    let there = kept.there.len();
    let (left, well) = store_over(dir, fingerprint, mark, keys, todo.len(), kept, why)?;
    if well {
        preparation.note_list(step::STORE, preparation.secs() - from, todo.len(), keys.len());
        say!("{} of {} kept as pipeline blobs, in {:.0} s", there, todo.len(), began.elapsed().as_secs_f64());
    }
    Ok(store_unkept(left, there, well))
}

/// What came of all the store's processes for `of` pipelines (`kept`) is noted, and `why` ([`store_as_blobs`]) given. How
/// many of them it could keep ([`to_keep`]), and whether it ended well.
fn store_over(
    dir: &Path,
    fingerprint: &str,
    mark: &str,
    keys: &[String],
    of: usize,
    kept: Kept,
    why: &mut Option<NoAnswer>,
) -> io::Result<(usize, bool)> {
    let Kept { there, refused, aside, ended } = kept;
    *why = ended.as_deref().and_then(NoAnswer::ended);
    let ended = ended.map(|why| unwritten_said(&why).unwrap_or(why));
    let well = store_ended(dir, fingerprint, mark, keys, &there, ended.as_deref());
    if ended.as_deref() == Some(DISK_FULL) {
        return Err(io::Error::new(io::ErrorKind::StorageFull, DISK_FULL));
    }
    if well && refused > 0 {
        say!("{refused} of them the host refuses: nothing to keep, not counted as missing");
    }
    Ok((to_keep(of, refused + aside.len(), well), well))
}

/// What came of one process that keeps the blobs of the pipelines it is given ([`keep_blobs`]).
#[derive(Default)]
struct Pass {
    /// Those kept, by their numbers, and how many the host refuses as they are described.
    there: Vec<usize>,
    refused: usize,
    /// How it ended, if badly, and what it had begun and not done by then.
    ended: Option<String>,
    in_hand: Vec<usize>,
}

/// What came of all of them.
#[derive(Debug, Default, PartialEq)]
struct Kept {
    there: Vec<usize>,
    refused: usize,
    /// Those that ended a process of their own, and how.
    aside: Vec<(usize, String)>,
    /// How the last process ended, if badly.
    ended: Option<String>,
}

/// The store's processes ([`store_these`]) in a row stop after so many; and after so many that crashed over no pipeline
/// that can be told.
const PASSES: u32 = 20;
const PASSES_FOR_NOTHING: u32 = 3;
/// And no other process is begun, for all or for one, once the driver hung for so many seconds in all. A store's process
/// is seen to hang after a quarter of an hour, one with a single pipeline after three minutes: 15 + 3 + 15 minutes at the
/// worst, where the one process there was before took 15.
const HUNG_MOST: u64 = 20 * 60;

/// How many seconds a process hung that ended so ([`watch_child`]).
fn hung_for(why: &str) -> u64 {
    why.strip_prefix("hung for ").and_then(|s| s.strip_suffix(" s")?.parse().ok()).unwrap_or(0)
}

/// Has processes keep the blobs of `todo` until one ends well: `keep` starts one for those it is given. One that crashed or
/// hung was over a pipeline it had in hand. Each of those gets a process of its own (`alone`: how it ended, if badly), which
/// keeps the blob where it goes well; what ends that one too is left aside, and is `bad` at once: a player who does not
/// wait for the end has it known by the next start. The next goes over all the others, which takes
/// little: those kept are passed over. Where the card was lost ([`NoAnswer`]) the same are given again after a pause
/// (`wait`), `STARTS` times at most. A process that was interrupted, that did not start or whose files were not written is
/// the last.
fn keep_blobs(
    todo: &[usize],
    mut keep: impl FnMut(&[usize]) -> Pass,
    mut alone: impl FnMut(usize) -> Option<String>,
    mut bad: impl FnMut(usize, &str),
    mut wait: impl FnMut(Duration),
) -> Kept {
    let mut left = todo.to_vec();
    let mut aside: Vec<(usize, String)> = Vec::new();
    let (mut losses, mut for_nothing, mut hung) = (0, 0, 0);
    for pass in 1.. {
        let Pass { there, refused, ended, in_hand } = keep(&left);
        let is_last = |why: &str| known::interrupted(why) || why.starts_with(NOT_STARTED) || unwritten_said(why).is_some();
        let Some(why) = ended.as_deref().filter(|why| !is_last(why)) else {
            return Kept { there, refused, aside, ended };
        };
        if NoAnswer::ended(why).is_some() {
            losses += 1;
            if losses >= STARTS {
                return Kept { there, refused, aside, ended };
            }
            wait(pause(losses + 1));
            continue;
        }
        hung += hung_for(why);
        let before = aside.len();
        for n in in_hand {
            if hung >= HUNG_MOST {
                break;
            }
            // (The card lost meanwhile says nothing of it.)
            if let Some(why) = alone(n).filter(|why| NoAnswer::ended(why).is_none()) {
                if is_last(&why) {
                    return Kept { there, refused, aside, ended: Some(why) };
                }
                hung += hung_for(&why);
                bad(n, &why);
                aside.push((n, why));
            }
        }
        for_nothing = if aside.len() > before { 0 } else { for_nothing + 1 };
        if pass >= PASSES || for_nothing >= PASSES_FOR_NOTHING || hung >= HUNG_MOST {
            return Kept { there, refused, aside, ended };
        }
        left.retain(|n| !aside.iter().any(|(of, _)| of == n));
    }
    unreachable!("a pass is the last")
}

/// How the store's process ([`store_these`]) ends when the files of the blobs it says it kept were not written: the
/// disk was full, or more than one in a hundred was refused ([`unwritten`]).
const UNWRITTEN_FULL: i32 = 4;
const UNWRITTEN: i32 = 5;

/// The pipeline `n` of `keys` ended the process that kept the blobs, and one of its own (`why`): said, and written into
/// `warm-bad.txt` as [`blamer`] writes one that ended a process that made it.
fn set_aside<W: Write>(strikes: &Strikes<W>, keys: &[String], n: usize, why: &str, fingerprint: Option<&str>) {
    let key = keys[n].as_str();
    say!("pipeline {n} {key}: {why}, while its blob was to be kept, and alone too");
    let (line, _) = strikes.line(n, key, why);
    if let Err(e) = write_bad(&mut *lock(strikes.out), key, &line, fingerprint) {
        say!("{} was not written ({e}): the next precompile tries it again", known::BAD_FILE);
    }
}

/// What [`store_as_blobs`] says of the first.
const DISK_FULL: &str = "the disk is full";

/// The store's exit code for what the blobs' writer could not write, once it has written all it was given, of the `of`
/// pipelines of the store: a blob is said kept when it is handed to the writer, before it is on the disk.
fn unwritten(refused: Option<leonida_gpu::disk::Refused>, of: usize) -> Option<i32> {
    let refused = refused?;
    if refused.full {
        return Some(UNWRITTEN_FULL);
    }
    (refused.files as usize * 100 > of).then_some(UNWRITTEN)
}

/// Those codes in words, from how the process ended (`why`).
fn unwritten_said(why: &str) -> Option<String> {
    let code = why.strip_prefix("exit code: ")?.parse().ok()?;
    match code {
        UNWRITTEN_FULL => Some(DISK_FULL.to_owned()),
        UNWRITTEN => Some("their files could not be written".to_owned()),
        _ => None,
    }
}

/// Of the `of` pipelines the store was given, those it could keep: without the `refused` the host refuses, when it ended
/// `well` (when it did not, all of them are the next precompile's again).
fn to_keep(of: usize, refused: usize, well: bool) -> usize {
    if well { of.saturating_sub(refused) } else { of }
}

/// Leonida (this base): what [`store_as_blobs`] counts as not kept after its process, of the `of` pipelines it gave
/// it (`kept` kept, `well`: it ended well), [`unkept`]. (In a function of its own for its test.)
pub(crate) fn store_unkept(of: usize, kept: usize, well: bool) -> usize {
    // Leonida (this base): the store keeps blobs only when the device has a blobs folder.
    unkept(of, kept, well, leonida_gpu::pipeline::precompile::blobs_folder(), done_all())
}

/// After the store process (`ended`: why it ended, if it ended badly): whether it ended well. Then the pipelines it
/// kept (`there`) are marked (Leonida, this base: only those not marked yet); else a store that failed gets its line
/// in `library-failed.txt` (not one interrupted, nor one that did not start, [`after_store`]).
/// (Leonida, this base: in a function of its own for its test.)
fn store_ended(
    dir: &Path,
    fingerprint: &str,
    mark: &str,
    keys: &[String],
    there: &[usize],
    ended: Option<&str>,
) -> bool {
    let Some(why) = ended else {
        // Kept, and seen by this name's driver cache.
        let done = std::fs::read_to_string(dir.join("warm-done.txt")).unwrap_or_default();
        let lines = new_marks(&done, mark, keys, there);
        let noted = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("warm-done.txt"))
            .and_then(|mut f| f.write_all(lines.as_bytes()));
        if let Err(e) = noted {
            say!("the list of pipelines made could not be written: {e}");
        }
        return true;
    };
    match after_store(fingerprint, why) {
        Some(line) => {
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("library-failed.txt"))
                .and_then(|mut f| writeln!(f, "{line}"));
            say!(
                "the pipeline blobs were not all kept ({why}): the game makes those pipelines itself"
            );
        }
        None => say!(
            "the pipeline blobs were not all kept ({why}, which is no failure of theirs): the next precompile keeps them"
        ),
    }
    false
}

/// The failed stores of the translation `fingerprint` that `library-failed.txt` (`text`) notes: lines
/// `<fingerprint> <why>` ([`failed_line`]) whose `why` is not an interrupt ([`known::interrupted`]). A
/// bare `<fingerprint>` line, as builds before the reason was written left for every store that ended
/// badly, interrupted or not, does not count: an interrupt there cannot be told from a failure, and a
/// store that really fails is noted again, with its reason, twice at most.
fn store_failures(text: &str, fingerprint: &str) -> usize {
    text.lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(of, why)| *of == fingerprint && !why.trim().is_empty() && !known::interrupted(why))
        .count()
}

/// Leonida (this base): whether the store failed twice for the translation `fingerprint` (`library-failed.txt` in
/// `dir`, [`store_failures`]): it is not run again for it.
fn store_gave_up(dir: &Path, fingerprint: &str) -> bool {
    let failed = std::fs::read_to_string(dir.join("library-failed.txt")).unwrap_or_default();
    store_failures(&failed, fingerprint) >= 2
}

/// Leonida (this base): whether a precompile for the translation `fingerprint` keeps no blobs by design: the store
/// switched off (`LEONIDA_WARM_LIBRARY=0`), or given up for that translation (failed twice, [`store_gave_up`],
/// `library-failed.txt` in `dir`). The first start's `done` then counts without blobs in this device's folder.
pub(crate) fn no_blobs_to_keep(dir: &Path, fingerprint: &str) -> bool {
    !blob_store_on() || store_gave_up(dir, fingerprint)
}

/// Leonida (this base): [`failed_line`] for a store that ended with `why`; an interrupted one is told to the first
/// start ([`note_interrupted`]), which then notes neither done nor failed.
fn after_store(fingerprint: &str, why: &str) -> Option<String> {
    // A store that did not start, whose disk was full or whose card was lost is no failure of the store, nor an interrupt. One that found no memory is: where
    // that is so every time, each start would come back to it with nothing else to do. (Little is lost with it: each process kept what it made.)
    match NoAnswer::ended(why) {
        Some(NoAnswer::NoMemory) => {}
        Some(NoAnswer::CardLost) => return None,
        None if why.starts_with(NOT_STARTED) || why == DISK_FULL => return None,
        None => {}
    }
    let line = failed_line(fingerprint, why);
    if line.is_none() {
        note_interrupted(true);
    }
    line
}

/// The line `library-failed.txt` gets for a store of the translation `fingerprint` whose process
/// ended with `why`: `<fingerprint> <why>`, or none when it was interrupted ([`known::interrupted`]:
/// the precompile was stopped, Ctrl+C or its console closed), which is no failure of the store.
fn failed_line(fingerprint: &str, why: &str) -> Option<String> {
    (!known::interrupted(why)).then(|| format!("{fingerprint} {why}"))
}

/// The set-up of each of the precompile's processes: as the game has them (`run::use_caches`), before the host device
/// is made, the pipeline cache, the translations and the option the samplers in the shaders go by.
/// (Leonida, this base: in a function of its own, which the identity tests run as the store does.)
pub(crate) fn store_set_up(dir: &Path) -> Result<()> {
    let cfg = leonida_core::Config::load()?;
    known::use_library(dir.to_path_buf());
    leonida_hle::known_pipelines::use_translations(cfg.cache_subdir("shaders")?);
    leonida_hle::settings::ask_aniso_16(&crate::run::precompile_settings(&cfg));
    Ok(())
}

/// Leonida (this base): the store process's set-up ([`store_these`]): the precompile's caches for `dir`
/// ([`store_set_up`]), and its threads: as many as the precompile has processes (what the driver's cache lost is
/// compiled again here), within the memory's cap ([`default_jobs`]).
pub(crate) fn store_process_set_up(dir: &Path) -> Result<usize> {
    store_set_up(dir)?;
    Ok(default_jobs(None))
}

/// Leonida: what the process that keeps the pipelines' blobs does ([`store_as_blobs`]); with `present`, what the
/// driver-blobs step's process does instead ([`driver_blobs`]): each pipeline with a blob kept made once from it
/// ([`known::present`]), the others passed over.
fn store_these(dir: &Path, these: &str, present: bool) -> Result<()> {
    let these = match these.strip_prefix('@') {
        Some(file) => std::fs::read_to_string(file).context("--these @file")?,
        None => these.to_owned(),
    };
    let these: Vec<usize> = these.trim().split(',').map(|n| n.parse().context("--these")).collect::<Result<_>>()?;
    let threads = store_process_set_up(dir)?;
    let mut out = std::io::stdout();
    let tell = |n: usize, came: Option<(f64, u8)>| {
        let told = match came {
            None => writeln!(out, "at {n}"),
            Some((ms, how)) => writeln!(out, "made {n} {ms:.2} {how}"),
        };
        if told.and_then(|()| out.flush()).is_err() {
            std::process::exit(1);
        }
    };
    if present {
        // The time the step gives this process ([`PRESENT_UNTIL`]): no pipeline is begun past it.
        let until = std::env::var(PRESENT_UNTIL)
            .ok()
            .and_then(|ms| ms.trim().parse::<u64>().ok())
            .map(|ms| Instant::now() + Duration::from_millis(ms));
        let well = known::present(dir, &these, threads, until, tell);
        let _ = writeln!(out, "saving").and_then(|()| out.flush());
        known::save_library();
        let _ = out.flush();
        // A pipeline not made though its blob is kept, or the device gone: an error ([`PRESENT_FAILED`]).
        std::process::exit(if well { 0 } else { PRESENT_FAILED });
    } else if let Some(why) = known::store(dir, &these, threads, tell) {
        known::flush_blobs();
        unanswered(why);
    }
    // (A line before the write, which takes a while: whoever waits hears from us.)
    let _ = writeln!(out, "saving").and_then(|()| out.flush());
    known::save_library();
    let _ = out.flush();
    // Only a process that came this far, its blobs on the disk, ends well: one that ended otherwise is a failed store.
    std::process::exit(unwritten(leonida_gpu::disk::refused(), these.len()).unwrap_or(0))
}

/// Leonida: the driver-blobs step's process (`leonida warm --these <list> --store --present`), started by
/// [`driver_blobs`].
pub(crate) fn present_these(these: &str) -> Result<()> {
    let dir = folder()?;
    ensure_folder(&dir)?;
    store_these(&dir, these, true)
}

/// Leonida: what the driver-blobs step ([`driver_blobs`]) notes in the pipelines folder: `<mark> <scope>` once it went
/// over its pipelines for an executable and a driver ([`present_mark`]), `<mark> failed <why>` when its process ended
/// badly. What follows the first two words is for a person to read.
const PRESENTED_FILE: &str = "warm-driver-blobs.txt";

/// Leonida: what `LEONIDA_WARM_DRIVER_BLOBS` asks of the driver-blobs step ([`driver_blobs`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Present {
    /// `0` (or `off`): no step.
    Off,
    /// Unset, `1`, `early` (or anything else): the pipelines earlier runs drew with (`early-pipelines.txt`) and those a
    /// pass found slow (`slow-pipelines.txt`).
    Listed,
    /// `all`: those, then every other pipeline of the book whose blob is kept.
    All,
}

/// [`Present`] from the switch's value.
fn present_from(value: Option<&str>) -> Present {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off") => Present::Off,
        Some("all") => Present::All,
        _ => Present::Listed,
    }
}

/// The word [`PRESENTED_FILE`] notes for a step that went over `want`'s pipelines.
fn present_scope(want: Present) -> &'static str {
    if want == Present::All { "all" } else { "early" }
}

/// Leonida: what the driver keeps its own cache by, of the executable at `exe`: its full path (in lower case: the same
/// file whatever the case it is named in), its size and the time it was last written. A copy elsewhere, a build put
/// over it or another name is another executable. `None` when it cannot be read.
fn exe_identity(exe: &Path) -> Option<String> {
    let meta = std::fs::metadata(exe).ok()?;
    let written = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let path = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    Some(format!("{}|{}|{written}", path.to_string_lossy().to_lowercase(), meta.len()))
}

/// Leonida: the mark of the driver-blobs step ([`driver_blobs`]) for an executable (`exe`, [`exe_identity`]) and a
/// card and driver (`driver`, `precompile::driver_scope`): 16 hex digits.
fn present_mark(exe: &str, driver: &str) -> String {
    let mut h = blake3::Hasher::new();
    for part in ["driver blobs", exe, driver] {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.finalize().to_hex()[..16].to_owned()
}

/// Leonida: whether the driver-blobs step is due under `mark` for `want` ([`PRESENTED_FILE`]'s `text`).
#[derive(Debug, PartialEq)]
enum PresentDue {
    /// To do.
    Due,
    /// Done for this executable and driver: a line `<mark> all`, or `<mark> early` when only those are asked.
    Done(&'static str),
    /// Its process ended badly twice under this mark with no pipeline to blame (an interrupt is no failure), or
    /// [`PRESENT_ASIDE_MOST`] pipelines were set aside under it: not tried again for it.
    GaveUp,
}

/// Leonida: the pipelines the driver-blobs step sets aside under one mark at most ([`present_aside`]) before it gives
/// up for that mark.
const PRESENT_ASIDE_MOST: usize = 50;

fn present_due(text: &str, mark: &str, want: Present) -> PresentDue {
    if present_aside(text, mark).len() >= PRESENT_ASIDE_MOST {
        return PresentDue::GaveUp;
    }
    let mut failed = 0;
    for line in text.lines() {
        let mut words = line.split_whitespace();
        if words.next() != Some(mark) {
            continue;
        }
        match words.next() {
            Some("all") => return PresentDue::Done("all"),
            Some("early") if want == Present::Listed => return PresentDue::Done("early"),
            Some("failed") => {
                let why = line.split_once(" failed").map_or("", |(_, why)| why.trim());
                if !known::interrupted(why) {
                    failed += 1;
                }
            }
            _ => {}
        }
    }
    if failed >= 2 { PresentDue::GaveUp } else { PresentDue::Due }
}

/// Leonida: the pipelines of `keys` the driver-blobs step goes over, in order, and how many of each group: those
/// earlier runs drew with (`early`), then those a pass found slow (`slow`, milliseconds by key), then, with `all`,
/// every other one. In each group the longest known first (the step's threads take them in order: the last ones are
/// quick), then by key. None that `warm-bad.txt` keeps out (`out`), nor one that ended a process once (`doubted`).
fn present_order(
    keys: &[String],
    early: &HashSet<&str>,
    slow: &std::collections::HashMap<&str, f64>,
    out: &HashSet<&str>,
    doubted: &HashSet<&str>,
    all: bool,
) -> (Vec<usize>, [usize; 3]) {
    let group = |key: &str| {
        if early.contains(key) {
            0
        } else if slow.contains_key(key) {
            1
        } else {
            2
        }
    };
    let mut order: Vec<usize> = (0..keys.len())
        .filter(|&n| {
            let key = keys[n].as_str();
            !out.contains(key) && !doubted.contains(key) && (all || group(key) < 2)
        })
        .collect();
    order.sort_by(|&a, &b| {
        let (ka, kb) = (keys[a].as_str(), keys[b].as_str());
        let ms = |key| slow.get(key).copied().unwrap_or(-1.0);
        group(ka).cmp(&group(kb)).then(ms(kb).total_cmp(&ms(ka))).then(ka.cmp(kb))
    });
    // (A key twice in the book is gone over once.)
    let mut seen = HashSet::new();
    order.retain(|&n| seen.insert(keys[n].as_str()));
    let mut counts = [0; 3];
    for &n in &order {
        counts[group(keys[n].as_str())] += 1;
    }
    (order, counts)
}

/// Leonida: the time the driver-blobs step ([`driver_blobs`]) has at each start, at most (`LEONIDA_WARM_DRIVER_BLOBS_SECS`,
/// [`present_cap`]).
const PRESENT_SECS: u64 = 120;

/// Leonida: what the driver-blobs step's process is given ([`child_with`]): the milliseconds it may begin pipelines in.
const PRESENT_UNTIL: &str = "LEONIDA_WARM_DRIVER_BLOBS_UNTIL_MS";

/// Leonida: the time the driver-blobs step has at a start (`LEONIDA_WARM_DRIVER_BLOBS_SECS`): unset or not a whole
/// number, [`PRESENT_SECS`]; `0`, no limit. Past it no other pipeline is begun, and the next start goes on from there
/// ([`present_resume`]).
fn present_cap(value: Option<&str>) -> Option<Duration> {
    match value.map(str::trim).and_then(|v| v.parse::<u64>().ok()) {
        Some(0) => None,
        Some(secs) => Some(Duration::from_secs(secs)),
        None => Some(Duration::from_secs(PRESENT_SECS)),
    }
}

/// Leonida: where the driver-blobs step goes on under `mark`, in `order` (the keys in the step's order,
/// [`present_order`]): the last `<mark> at <place> <key>` line of [`PRESENTED_FILE`]'s `text` ([`present_notes`]), its
/// place when the key is still there; else the start (the lists changed since: a pipeline put before it is not passed
/// over, and one gone over already costs about 2 ms again).
fn present_resume(text: &str, mark: &str, order: &[&str]) -> usize {
    let mut last = None;
    for line in text.lines() {
        let mut words = line.split_whitespace();
        if words.next() != Some(mark) || words.next() != Some("at") {
            continue;
        }
        if let (Some(at), Some(key)) = (words.next().and_then(|at| at.parse::<usize>().ok()), words.next()) {
            last = Some((at, key));
        }
    }
    match last {
        Some((at, key)) if order.get(at) == Some(&key) => at,
        _ => 0,
    }
}

/// Leonida: the pipelines the driver-blobs step set aside under `mark` (`<mark> aside <key>` lines of
/// [`PRESENTED_FILE`]'s `text`, [`present_notes`]): those its process was making when it crashed, did not make though
/// their blob is kept, or was making past its time. Left out of the step for that mark, as `warm-bad.txt` keeps
/// pipelines out of the precompile; the game makes them as before.
fn present_aside<'a>(text: &'a str, mark: &str) -> HashSet<&'a str> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some(mark) && words.next() == Some("aside")).then(|| words.next()).flatten()
        })
        .collect()
}

/// Leonida: how far the driver-blobs step went in its order: the first place not answered yet, the places before
/// `from` (gone over at an earlier start) counted as answered. The step's threads take the pipelines in order but end
/// them in any order.
struct Reached {
    answered: Vec<bool>,
    next: usize,
}

impl Reached {
    fn new(from: usize, len: usize) -> Reached {
        let mut answered = vec![false; len];
        answered[..from.min(len)].fill(true);
        Reached { answered, next: from.min(len) }
    }

    /// The pipeline at `place` answered: where the step goes on from now.
    fn answer(&mut self, place: usize) -> usize {
        if let Some(seen) = self.answered.get_mut(place) {
            *seen = true;
        }
        while self.answered.get(self.next) == Some(&true) {
            self.next += 1;
        }
        self.next
    }
}

/// Leonida: how the driver-blobs step's process ended ([`present_notes`]).
#[derive(Debug, PartialEq)]
enum PresentEnd {
    /// It is still going: only how far it went.
    Going,
    /// It ended well: the pipelines it did not answer were left at the time limit ([`present_cap`]), if any.
    Well,
    /// It ended badly (`why`), or was interrupted, or did not start.
    Ended(String),
}

/// Leonida: the lines [`PRESENTED_FILE`] gets for a driver-blobs step under `mark` that went over `want`'s pipelines
/// (`scope`), `order` (keys, [`present_order`]) gone over to `next` ([`Reached`], the pipelines set aside counted as
/// answered), ended as `end`:
/// - done (`<mark> <scope> <about>`) when it reached the end;
/// - else the place it goes on from (`<mark> at <place> <key>`: the place in the next start's order, which leaves out
///   those set aside here);
/// - when it ended badly (not an interrupt, nor a process that did not start), the pipelines it set aside (`aside`,
///   places in `order`: `<mark> aside <key>`, [`present_aside`]), or a failure (`<mark> failed <why>`) when it had none
///   to blame.
///
/// None for a slice (`limit`, `warm --limit`): a test's slice marks nothing.
#[allow(clippy::too_many_arguments)]
fn present_notes(
    mark: &str,
    scope: &str,
    end: &PresentEnd,
    next: usize,
    order: &[&str],
    limit: Option<usize>,
    about: &str,
    aside: &[usize],
) -> Vec<String> {
    if limit.is_some() {
        return Vec::new();
    }
    // Those set aside are noted (and left out of the next start's order) only after a crash, never after an interrupt.
    let noted_aside = match end {
        PresentEnd::Ended(why) => !known::interrupted(why) && !why.starts_with(NOT_STARTED),
        _ => false,
    };
    let place = next - if noted_aside { aside.iter().filter(|&&at| at < next).count() } else { 0 };
    let at = order.get(next).map(|key| format!("{mark} at {place} {key}"));
    match end {
        PresentEnd::Going => at.filter(|_| next > 0).into_iter().collect(),
        PresentEnd::Well => vec![at.unwrap_or_else(|| format!("{mark} {scope} {about}"))],
        PresentEnd::Ended(why) => {
            let mut lines: Vec<String> = at.filter(|_| next > 0).into_iter().collect();
            if known::interrupted(why) || why.starts_with(NOT_STARTED) {
                return lines;
            }
            let mut set_aside: Vec<&str> = aside.iter().filter_map(|&at| order.get(at).copied()).collect();
            set_aside.sort_unstable();
            set_aside.dedup();
            if set_aside.is_empty() {
                lines.push(format!("{mark} failed {why}"));
            }
            lines.extend(set_aside.iter().map(|key| format!("{mark} aside {key}")));
            lines
        }
    }
}

/// Leonida: how the driver-blobs step's process ended, from what it said: `ended` (why, if it ended badly), `next` the
/// place reached ([`Reached`]), `end_of_todo` the place after the last it was given, `capped` whether its time limit
/// was reached. One that ended well short of its pipelines before its time limit did not do what it was given: a
/// failure ([`present_notes`]), not a stop at the limit.
fn present_end(ended: Option<String>, next: usize, end_of_todo: usize, capped: bool) -> PresentEnd {
    match ended {
        Some(why) => PresentEnd::Ended(why),
        None if next >= end_of_todo || capped => PresentEnd::Well,
        None => PresentEnd::Ended(format!(
            "ended well at {next} of {end_of_todo}, before its time limit, its pipelines not all answered"
        )),
    }
}

/// Leonida: how many executables and drivers [`PRESENTED_FILE`] keeps lines of ([`present_compact`]).
const PRESENT_MARKS_KEPT: usize = 20;

/// Leonida: [`PRESENTED_FILE`]'s `text` kept short: the lines of the [`PRESENT_MARKS_KEPT`] marks seen last, and of
/// each only what is read ([`present_due`], [`present_resume`], [`present_aside`]): its last `all` line alone when it
/// has one; else its last `early` line, its last `at` line, its `aside` lines once each and its `failed` lines. In
/// their order.
fn present_compact(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    fn word(line: &str, i: usize) -> &str {
        line.split_whitespace().nth(i).unwrap_or("")
    }
    // Each mark's last line, the marks kept.
    let mut last: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (i, line) in lines.iter().enumerate() {
        if !word(line, 0).is_empty() && !word(line, 1).is_empty() {
            last.insert(word(line, 0), i);
        }
    }
    let mut marks: Vec<(&str, usize)> = last.into_iter().collect();
    marks.sort_by_key(|&(_, i)| std::cmp::Reverse(i));
    let kept: HashSet<&str> = marks.iter().take(PRESENT_MARKS_KEPT).map(|&(mark, _)| mark).collect();
    let last_of = |mark: &str, what: &str| lines.iter().rposition(|line| word(line, 0) == mark && word(line, 1) == what);
    let mut seen_aside = HashSet::new();
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        let (mark, what) = (word(line, 0), word(line, 1));
        if !kept.contains(mark) {
            continue;
        }
        let keep = match last_of(mark, "all") {
            Some(all) => i == all,
            None => match what {
                "early" | "at" => last_of(mark, what) == Some(i),
                "aside" => seen_aside.insert((mark, word(line, 2))),
                "failed" => true,
                _ => false,
            },
        };
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Leonida: what the driver-blobs step's process did with the pipelines it was given, for its line ([`present_said`]).
#[derive(Default)]
struct Presented {
    /// Made from their blob: key and milliseconds.
    times: Vec<(String, f64)>,
    /// Made again without their blob (refused by the driver or damaged): compiled, and the blob replaced.
    remade: usize,
    /// Not made though their blob is kept (refused, and the making without it failed too; or the device gone): set
    /// aside, and the process ends in error.
    not_made: usize,
    /// Passed over: no blob kept (or not in the book).
    passed: usize,
}

impl Presented {
    /// The pipeline `key` came as `came` ([`came_of`]) in `ms`: counted. Whether it is to be set aside (not made though
    /// its blob is kept).
    fn take(&mut self, key: &str, ms: f64, came: u8) -> bool {
        match came {
            1 => self.times.push((key.to_owned(), ms)),
            2 => self.remade += 1,
            3 => self.not_made += 1,
            _ => self.passed += 1,
        }
        came == 3
    }
}

/// Leonida: what the driver-blobs step says of `asked` pipelines its process went over in `secs` ([`Presented`]): how
/// many were made from their blob, made again (blob refused or damaged), not made (set aside), passed over, and left
/// for the next start (not begun before the time limit, or the process ended); the mean, how many took 20 ms or more
/// (a compile behind the blob, as the game counts one) and 1 s or more, and the three longest.
fn present_said(done: &mut Presented, asked: usize, secs: f64) -> String {
    let times = &mut done.times;
    times.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let sum: f64 = times.iter().map(|(_, ms)| ms).sum();
    let mean = if times.is_empty() { 0.0 } else { sum / times.len() as f64 };
    let longest: Vec<String> = times.iter().take(3).map(|(key, ms)| format!("{key} {ms:.0}")).collect();
    let answered = times.len() + done.remade + done.not_made + done.passed;
    format!(
        "{} of {asked} made from their blob in {secs:.1} s ({} refused or damaged, made again and replaced; {} not made though their blob is kept, set aside; {} passed over: no blob kept; {} left for the next start); ms each: mean {mean:.1}, sum {:.1} s, 20 ms or more {}, 1 s or more {}; longest: {}",
        times.len(),
        done.remade,
        done.not_made,
        done.passed,
        asked.saturating_sub(answered),
        sum / 1e3,
        times.iter().filter(|(_, ms)| *ms >= 20.0).count(),
        times.iter().filter(|(_, ms)| *ms >= 1000.0).count(),
        if longest.is_empty() { "none".to_owned() } else { longest.join(", ") }
    )
}

/// Leonida: how often the driver-blobs step notes how far it went while it runs ([`present_notes`]'s `at` line): a
/// start ended from outside (the launcher's Stop ends the process tree) keeps what was done.
const PRESENT_NOTE_EVERY: Duration = Duration::from_secs(10);

/// Leonida: the driver-blobs step (`LEONIDA_WARM_DRIVER_BLOBS`, on by default), at the end of the precompile and at a
/// start with nothing to make (`first_start::ensure`), before the title: once per executable and driver
/// ([`present_mark`]), the pipelines earlier runs drew with and those found slow (`all`: then every other one), each
/// made once from its blob in one process of its own ([`store_these`] with `present`) and let go at once. The driver
/// then has in its own cache, for this executable, what it makes of each blob. Nothing is done in the game: no
/// thread, no wait at the menu, no change of what is drawn. Its end is one line, `driver blobs: ...`.
///
/// At most [`present_cap`] at each start (120 s by default): past it no other pipeline is begun, and the process is
/// ended [`PRESENT_MARGIN`] later if it is still making one. The place reached is noted under the mark (also every
/// [`PRESENT_NOTE_EVERY`] while it runs) and the next start goes on from there ([`present_resume`]); the step is marked
/// done only once it reached the end. A process that crashed, did not make a pipeline whose blob is kept, or was
/// ended past its time sets aside the pipelines it was making ([`present_aside`]): the next start goes on without them.
/// Started by the launcher, its progress goes to the launcher's bar (`@progress pipelines`, [`ProgressClock`]). With
/// `limit` (`warm --limit`) nothing is noted.
///
/// Why: on an RTX 5090, frames of about 1.7 s in the game where a pipeline of the early list was made from its blob,
/// accepted by the driver (none refused) but with 1,687 ms of driver time where it took 96 (the `longest` of "made from
/// their blob", 2026-12-15). They came back with every new executable: the driver's own cache is cold for it, and it
/// compiles again behind a blob it accepts. Neither the marks of `warm-done.txt` nor the store (which passes over a
/// pipeline whose blob is kept) gave a blob to the driver before.
pub(crate) fn driver_blobs(dir: &Path, limit: Option<usize>, preparation: &Preparation) {
    let Asked { want, mark, driver, text, exe } = match driver_blobs_asked(dir) {
        Ok(asked) => asked,
        Err(why) => {
            say!("driver blobs: skipped{why}");
            return;
        }
    };
    let noted = dir.join(PRESENTED_FILE);
    let began = Instant::now();
    let from_secs = preparation.secs();
    let cap = driver_blobs_limit();
    let keys = known::keys(dir);
    let early = std::fs::read_to_string(dir.join("early-pipelines.txt")).unwrap_or_default();
    let early: HashSet<&str> = early.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let slow = std::fs::read_to_string(dir.join("slow-pipelines.txt")).unwrap_or_default();
    let slow = recorded_ms(&slow);
    let bad = std::fs::read_to_string(dir.join(known::BAD_FILE)).unwrap_or_default();
    let fingerprint = known::fingerprint();
    let Listed { mut out, doubted, .. } = strikes(dir, &bad, known::bad_fp_on().then_some(fingerprint.as_str()));
    // Those set aside under this mark at an earlier start: left out as `warm-bad.txt`'s are.
    out.extend(present_aside(&text, &mark));
    let (order, [early_n, slow_n, rest_n]) = present_order(&keys, &early, &slow, &out, &doubted, want == Present::All);
    let order_keys: Vec<&str> = order.iter().map(|&n| keys[n].as_str()).collect();
    let from = present_resume(&text, &mark, &order_keys);
    let mut todo = order[from..].to_vec();
    todo.truncate(limit.unwrap_or(usize::MAX));
    let scope = present_scope(want);
    let about = format!("# {} {driver}", exe.display());
    let note = |lines: Vec<String>| {
        if lines.is_empty() {
            return;
        }
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        let written =
            std::fs::OpenOptions::new().create(true).append(true).open(&noted).and_then(|mut f| f.write_all(text.as_bytes()));
        if let Err(e) = written {
            say!("driver blobs: {PRESENTED_FILE} could not be written ({e}): the step goes on from where it was at the next start");
        }
    };
    if todo.is_empty() {
        say!("driver blobs: nothing to make from a blob ({scope}: no pipeline listed); once per executable and driver (mark {mark})");
        note(present_notes(&mark, scope, &PresentEnd::Well, order.len(), &order_keys, limit, &about, &[]));
        compact_presented(&noted);
        return;
    }
    // (Named for this process: two starts at once do not share it.)
    let listed = dir.join(format!("driver-blobs-todo-{}.txt", std::process::id()));
    let list: Vec<String> = todo.iter().map(usize::to_string).collect();
    if let Err(e) = std::fs::write(&listed, list.join(",")) {
        say!("driver blobs: skipped (its list: {e})");
        return;
    }
    say!(
        "driver blobs: {} pipelines made once from their blob for the driver's cache ({scope}: {early_n} early, {slow_n} slow, {rest_n} others; from {from} of {}; at most {})",
        todo.len(),
        order.len(),
        cap.map_or_else(|| "no time limit".to_owned(), |cap| format!("{} s", cap.as_secs()))
    );
    // Where each pipeline is in the order, for how far the step went.
    let place: std::collections::HashMap<usize, usize> = todo.iter().enumerate().map(|(i, &n)| (n, from + i)).collect();
    let mut reached = Reached::new(from, order.len());
    let mut done = Presented::default();
    let mut aside = Vec::new();
    let begun = Mutex::new(HashSet::new());
    let (mut count, mut noted_at, mut last_note) = (0, from, Instant::now());
    let for_launcher = for_launcher();
    preparation.then(&ToDo::default());
    let pace = Pace::new(preparation.each(step::DRIVER_BLOBS), todo.len() as f64, preparation.secs());
    let mut clock = ProgressClock::new("pipelines", preparation, Some(pace));
    clock.until = cap.map_or(f64::INFINITY, |cap| from_secs + cap.as_secs_f64());
    // The time left once the lists are read: the process begins no pipeline past it (none: ten days).
    let left = cap.map_or(Duration::from_secs(10 * 24 * 3600), |cap| cap.saturating_sub(began.elapsed()).max(Duration::from_millis(1)));
    let (_, ended, _) = child_with(std::env::current_exe(), &todo, Some(&listed), Some(left), &begun, |n, ms, came| {
        let at = place.get(&n).copied();
        if done.take(&keys[n], ms, came) {
            aside.extend(at);
        }
        count += 1;
        let next = at.map_or(reached.next, |at| reached.answer(at));
        if for_launcher {
            if let Some(line) = clock.tick(count, todo.len(), preparation.secs()) {
                say!("{line}");
            }
        } else if count % 1000 == 0 {
            say!("driver blobs: {count} of {}, {:.0} s", todo.len(), began.elapsed().as_secs_f64());
        }
        // How far it went, noted while it runs: a start ended from outside keeps it.
        if next > noted_at && last_note.elapsed() >= PRESENT_NOTE_EVERY {
            note(present_notes(&mark, scope, &PresentEnd::Going, next, &order_keys, limit, &about, &[]));
            (noted_at, last_note) = (next, Instant::now());
        }
    });
    let _ = std::fs::remove_file(&listed);
    if for_launcher {
        // Where it stopped, not a full bar.
        say!("{}", progress_line("pipelines", count, todo.len(), 0.0, 0.0));
    }
    // A process that crashed or was ended past its time: the pipelines it was making are set aside (not after an
    // interrupt, nor when it did not start).
    if let Some(why) = ended.as_deref()
        && !known::interrupted(why)
        && !why.starts_with(NOT_STARTED)
    {
        for n in lock(&begun).iter() {
            if let Some(&at) = place.get(n) {
                aside.push(at);
                reached.answer(at);
            }
        }
    }
    let said = present_said(&mut done, todo.len(), began.elapsed().as_secs_f64());
    let next = reached.next;
    let capped = cap.is_some_and(|cap| began.elapsed() + Duration::from_secs(1) >= cap);
    if ended.is_none() || capped {
        note_driver_blobs(preparation, preparation.secs() - from_secs, count, order.len(), capped);
    }
    let end = present_end(ended, next, from + todo.len(), capped);
    match &end {
        PresentEnd::Well if next >= order.len() => {
            say!("driver blobs: {said}; once per executable and driver (mark {mark}, {scope})")
        }
        PresentEnd::Well | PresentEnd::Going => say!(
            "driver blobs: {said}; stopped at the time limit (LEONIDA_WARM_DRIVER_BLOBS_SECS), the next start goes on from {next} of {} (mark {mark})",
            order.len()
        ),
        PresentEnd::Ended(why) => say!(
            "driver blobs: its process ended ({why}): {said}; {} set aside, the next start goes on from {next} of {}",
            aside.len(),
            order.len()
        ),
    }
    note(present_notes(&mark, scope, &end, next, &order_keys, limit, &about, &aside));
    compact_presented(&noted);
}

/// What the driver-blobs step was asked for, and the marks of the executable and driver it is for.
struct Asked {
    want: Present,
    mark: String,
    driver: String,
    /// The text of [`PRESENTED_FILE`].
    text: String,
    exe: PathBuf,
}

/// The driver-blobs step as it is due; else why it is skipped, as its line goes on.
fn driver_blobs_asked(dir: &Path) -> Result<Asked, String> {
    let want = present_from(std::env::var("LEONIDA_WARM_DRIVER_BLOBS").ok().as_deref());
    if want == Present::Off {
        return Err(" (LEONIDA_WARM_DRIVER_BLOBS=0)".to_owned());
    }
    if !blob_store_on() || !leonida_gpu::pipeline::precompile::blobs_folder() {
        return Err(" (no pipeline blobs kept on this device)".to_owned());
    }
    let exe = std::env::current_exe().ok().and_then(|exe| Some((exe_identity(&exe)?, exe)));
    let (Some((exe_id, exe)), Some(driver)) = (exe, leonida_gpu::pipeline::precompile::driver_scope()) else {
        return Err(" (the executable or the driver is not known)".to_owned());
    };
    let mark = present_mark(&exe_id, &driver);
    let text = std::fs::read_to_string(dir.join(PRESENTED_FILE)).unwrap_or_default();
    match present_due(&text, &mark, want) {
        PresentDue::Done(scope) => {
            Err(format!(", done already for this executable and driver (mark {mark}, {scope})"))
        }
        PresentDue::GaveUp => {
            Err(format!(", given up for this executable and driver (mark {mark}, {PRESENTED_FILE})"))
        }
        PresentDue::Due => Ok(Asked { want, mark, driver, text, exe }),
    }
}

/// Keeps for the next preparations that the driver-blobs step went through `count` of the `all` listed in `secs`: when
/// that was most of them, or as many as its time limit let it (`capped`), as it will the next time.
fn note_driver_blobs(preparation: &Preparation, secs: f64, count: usize, all: usize, capped: bool) {
    if capped {
        preparation.note(&[(step::DRIVER_BLOBS, secs, count as f64)]);
    } else {
        preparation.note_list(step::DRIVER_BLOBS, secs, count, all);
    }
}

/// The time the driver-blobs step has at each start.
fn driver_blobs_limit() -> Option<Duration> {
    present_cap(std::env::var("LEONIDA_WARM_DRIVER_BLOBS_SECS").ok().as_deref())
}

/// About how many pipelines the driver-blobs step at the end of this start gives the driver, of the `known` ones.
fn driver_blobs_ahead(dir: &Path, known: usize) -> usize {
    let Ok(asked) = driver_blobs_asked(dir) else { return 0 };
    if asked.want == Present::All {
        return known;
    }
    let read = |name| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (early, slow) = (read("early-pipelines.txt"), read("slow-pipelines.txt"));
    let mut listed: HashSet<&str> = early.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    listed.extend(recorded_ms(&slow).into_keys());
    listed.len().min(known)
}

/// Leonida: [`PRESENTED_FILE`] at `path` written again short ([`present_compact`]) when that leaves lines out.
fn compact_presented(path: &Path) {
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let short = present_compact(&text);
    if short.lines().count() < text.lines().count()
        && let Err(e) = replace_whole(path, &short)
    {
        say!("driver blobs: {PRESENTED_FILE} was not written again short ({e})");
    }
}

/// Whether a pipeline that got no host pipeline in the warm's process is written to
/// `warm-done.txt` all the same: `LEONIDA_WARM_DONE_ALL=1`, as before; unset or `0` (the
/// default): only those that have one are done.
///
/// One left out by the warm's switches (a skip list, the ray-tracing resolves without the
/// structure builder) or refused was written down as done, so a later warm under other
/// switches passed it over for good and the run made it in play, with the driver's
/// background compile behind it. Asking again costs no compile where it is refused again.
///
/// From trustno1-coder/VIctory-NVIDIA 5ed66db (Yorivel; there a cherry-pick of 4f2be38),
/// GPL-3.0. Its numbers, on an RTX 4090 with ray tracing: about 670 pipelines "being made"
/// in a run's first minutes and frames of 3 to 10 s while the D3D background threads
/// compiled. Not measured here.
fn done_all() -> bool {
    std::env::var("LEONIDA_WARM_DONE_ALL").is_ok_and(|v| v.trim() == "1")
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Has a process make `these`; how many it made, how it ended if not well, and the pipeline it had
/// begun and not made (none: it ended between them, or before it began any).
#[cfg(test)]
fn child(
    these: &[usize],
    store: Option<&Path>,
    each: impl FnMut(usize, f64, bool),
) -> (usize, Option<String>, Option<usize>) {
    child_of(std::env::current_exe(), these, store, each)
}

/// [`child`] with the process started from `exe` (Leonida, this base: in a function of its own, so that a test can
/// give it one that does not start).
#[cfg(test)]
fn child_of(
    exe: io::Result<PathBuf>,
    these: &[usize],
    store: Option<&Path>,
    mut each: impl FnMut(usize, f64, bool),
) -> (usize, Option<String>, Option<usize>) {
    child_with(exe, these, store, None, &Mutex::default(), |n, ms, came| each(n, ms, came == 1))
}

/// [`child_of`], each pipeline told with the third word of its `made` line ([`came_of`]); with `present` (and
/// `store`), the driver-blobs step's process ([`driver_blobs`]), given that time to make pipelines in
/// ([`PRESENT_UNTIL`]) and ended past it and [`PRESENT_MARGIN`]. `begun` holds the pipelines it began and has not
/// made (all of its threads'), when it ends.
fn child_with(
    exe: io::Result<PathBuf>,
    these: &[usize],
    store: Option<&Path>,
    present: Option<Duration>,
    begun: &Mutex<HashSet<usize>>,
    each: impl FnMut(usize, f64, u8),
) -> (usize, Option<String>, Option<usize>) {
    // (The store's list is in a file: thousands of numbers do not fit a command line.)
    let list = match store {
        Some(file) => format!("@{}", file.display()),
        None => these.iter().map(usize::to_string).collect::<Vec<_>>().join(","),
    };
    let spawned = exe.and_then(|exe| {
        let mut command = child_command(exe, &list, store.is_some());
        if let Some(left) = present.filter(|_| store.is_some()) {
            command.arg("--present");
            command.env(PRESENT_UNTIL, left.as_millis().to_string());
        }
        // Leonida (this base): in the job that ends it with this process ([`Job`]).
        spawn_in_job(&mut command)
    });
    #[cfg(test)]
    tests::note_started(&spawned);
    let process = match spawned {
        Ok(process) => process,
        Err(e) => return not_started(e),
    };
    let at = AtomicUsize::new(NO_PIPELINE);
    // The driver-blobs step's process is ended past its time and a margin: no wait of the store's silence limit.
    let deadline = present.filter(|_| store.is_some()).map(|left| awake() + (left + PRESENT_MARGIN).as_secs_f64());
    // (The store's process holds thousands of them, and is large for that.)
    let watch = Watch { quiet_limit: silence_limit(store.is_some()), deadline, grows: store.is_some() || !ends_growing(), at: &at, begun };
    let (made, ended) = collect_child_at(process, these.len(), &watch, each);
    (made, ended, Some(at.load(Ordering::Relaxed)).filter(|&n| n != NO_PIPELINE))
}

/// The command of a [`child_of`] process making the pipelines `list` (`@<file>` with `store`). With
/// `LEONIDA_CACHE_CLEANUP=0`: the process that starts it holds the shader cache's folder and has
/// cleaned it (`leonida-gpu` `cache_generations`); each child would only find it in use.
fn child_command(exe: PathBuf, list: &str, store: bool) -> Command {
    use std::os::windows::process::CommandExt;
    const IDLE_PRIORITY_CLASS: u32 = 0x40;
    #[cfg(test)]
    if let Some(command) = false_card::process(&exe, list, store) {
        return command;
    }
    let mut command = Command::new(exe);
    command.args(["warm", "--these", list]);
    command.env("LEONIDA_CACHE_CLEANUP", "0");
    // A fault of the driver's compiler ends this process, which is how its pipeline is found and left out
    // (`leonida-gpu` `pipeline::compiler_guard`); the game itself keeps the guard.
    command.env("LEONIDA_COMPILER_GUARD", "0");
    if store {
        command.arg("--store");
    } else {
        // (The store is one process the launcher waits for: not idle.)
        command.creation_flags(IDLE_PRIORITY_CLASS);
    }
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

/// [`came_of`]: the host refuses the pipeline as it is described.
const REFUSED: u8 = 4;

/// The third word of a process's `made <n> <ms> <word>` line: `1` made (and kept, or from its blob for the
/// driver-blobs step), `2` made again after its blob was refused or damaged (the driver-blobs step) or made as
/// translated where the driver refused a replacement ([`known::make`]), `3` not made though its blob is kept (the
/// driver-blobs step), `4` refused by the host as it is described (the store, [`known::store`]), anything else 0.
fn came_of(word: &str) -> u8 {
    match word {
        "1" => 1,
        "2" => 2,
        "3" => 3,
        "4" => REFUSED,
        _ => 0,
    }
}

/// The name (`name`, [`known::names`]) under which a pipeline that came as `came` ([`came_of`]) is noted made by what is
/// in it: none for one made as translated in place of a refused replacement, whose name is that replacement's. (Its
/// key is noted all the same: it is made, and its blob kept, for this translation and driver.)
fn made_by_content(came: u8, name: Option<&String>) -> Option<&String> {
    name.filter(|_| came == 1)
}

/// Leonida: the exit code of a driver-blobs process that did not make a pipeline whose blob is kept, or whose device
/// was gone at its end ([`known::present`]).
const PRESENT_FAILED: i32 = 3;

/// `at` while the process has begun no pipeline it has not made.
const NO_PIPELINE: usize = usize::MAX;

/// Leonida (this base): what [`child`] says of a process that did not start (`e`): it made none of its pipelines,
/// and that is why it ended; [`drive`] blames no pipeline for it. (Mandy's counted it as all made and ended well:
/// nothing marked, nothing blamed, the next chunk taken at once.)
fn not_started(e: io::Error) -> (usize, Option<String>, Option<usize>) {
    (0, Some(format!("{NOT_STARTED}: {e}")), None)
}

/// How [`not_started`]'s reason begins: [`drive`] blames no pipeline for it, the store notes no failure.
const NOT_STARTED: &str = "could not start";

/// Leonida (this base): how long a process may say nothing before it counts as hung: a pipeline's limit
/// ([`LONGEST`]); the store's own (it reads every pipeline it is given before its first line and waits up to 600 s
/// for the blobs' writer at its end).
fn silence_limit(store: bool) -> Duration {
    let most = if store { STORE_SILENCE } else { LONGEST };
    #[cfg(test)]
    let most = false_card::less_patient(most);
    most
}

/// The store's silence limit ([`silence_limit`]).
const STORE_SILENCE: Duration = Duration::from_secs(900);

/// Leonida (this base): starts `command` in this process's job ([`job`]), which ends it with this process.
pub(crate) fn spawn_in_job(command: &mut Command) -> io::Result<Child> {
    let process = command.spawn()?;
    if let Some(job) = job()
        && !job.take(&process)
    {
        say!(
            "a precompile process is not in the job ({}): it may outlive this one",
            io::Error::last_os_error()
        );
    }
    Ok(process)
}

/// Leonida (this base): the precompile's processes' log, beside the pipelines ([`keep_children_log`]).
const CHILDREN_LOG: &str = "warm-children.log";

/// Where the lines the precompile's processes say on stderr go ([`log_child_line`]).
static CHILDREN: Mutex<Option<std::fs::File>> = Mutex::new(None);

/// Leonida (this base): from now on, what the precompile's processes say on stderr (their log: the store's
/// "pipeline blobs saved: ..." among it) is kept in `warm-children.log` in `dir`, written anew.
fn keep_children_log(dir: &Path) {
    let file = std::fs::File::create(dir.join(CHILDREN_LOG));
    if let Err(e) = &file {
        say!("the precompile's processes' log is not kept ({e})");
    }
    *lock(&CHILDREN) = file.ok();
}

/// One line a precompile's process said on stderr, into its log ([`keep_children_log`]).
fn log_child_line(line: &[u8]) {
    if let Some(file) = lock(&CHILDREN).as_mut() {
        let mut whole = line.to_vec();
        whole.push(b'\n');
        let _ = file.write_all(&whole);
    }
}

/// Leonida (this base): a job whose processes Windows ends when its last handle is closed
/// (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`). Every process the precompile starts is put in this process's one
/// ([`job`]), whose handle is never closed nor inherited: when this process ends, however it ends (its console
/// closed, a crash, the launcher ending it alone), its processes end with it. One hung in the driver's
/// compiler, which only its watcher here would end, no longer outlives the precompile.
struct Job(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: a job's handle is a kernel handle, used from any thread.
unsafe impl Send for Job {}
// SAFETY: as above.
unsafe impl Sync for Job {}

impl Job {
    fn new() -> Option<Job> {
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        };
        // SAFETY: no attributes (a handle not inherited) and no name.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return None;
        }
        let job = Job(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the job's handle, and the information of the class given, of its size.
        let set = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        (set != 0).then_some(job)
    }

    /// Puts `process` in the job: whether it went.
    fn take(&self, process: &Child) -> bool {
        // SAFETY: the job's handle and the live process's own.
        unsafe { windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(self.0, process.as_raw_handle()) != 0 }
    }

    /// The numbers of the processes in it now, as many as there is room for.
    fn processes(&self) -> Vec<u32> {
        use windows_sys::Win32::System::JobObjects::{
            JOBOBJECT_BASIC_PROCESS_ID_LIST, JobObjectBasicProcessIdList, QueryInformationJobObject,
        };
        const MOST: usize = 256;
        // (Two numbers of 32 bits, how many there are and how many follow, then those, as wide as a pointer.)
        let mut list = [0usize; MOST + 1];
        // SAFETY: a list of whole words, as long as is said, of the class asked for.
        let asked = unsafe {
            QueryInformationJobObject(
                self.0,
                JobObjectBasicProcessIdList,
                list.as_mut_ptr().cast(),
                size_of_val(&list) as u32,
                std::ptr::null_mut(),
            )
        };
        const _: () = assert!(std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList) == size_of::<usize>());
        let follow = if asked != 0 { list[0] >> 32 } else { 0 };
        list[1..].iter().take(follow).map(|&id| id as u32).collect()
    }
}

/// Whether a process [`spawn_in_job`] started, or one that came of it, runs the program with this file name now.
pub(crate) fn runs_in_job(program: &str) -> bool {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    let is = |id: u32| {
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        // SAFETY: a process by its number, which may be gone by now, and a place for its path of the length said.
        let told = unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
            if process.is_null() {
                return false;
            }
            let told = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) != 0;
            windows_sys::Win32::Foundation::CloseHandle(process);
            told
        };
        let path = String::from_utf16_lossy(&path[..length as usize]);
        told && Path::new(&path).file_name().is_some_and(|name| name.eq_ignore_ascii_case(program))
    };
    job().is_some_and(|job| job.processes().into_iter().any(is))
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the job's own handle, closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// This process's job ([`Job`]), made at the first process started; none if Windows refused it (the processes
/// are then started as before, without one).
fn job() -> Option<&'static Job> {
    static JOB: std::sync::OnceLock<Option<Job>> = std::sync::OnceLock::new();
    JOB.get_or_init(|| {
        let job = Job::new();
        if job.is_none() {
            tracing::warn!("precompile: no job for its processes; one left behind by a crash would go on");
        }
        job
    })
    .as_ref()
}

/// Leonida (this base): whether this process's last precompile was interrupted ([`drive`]), for the first
/// start's note (`first_start::note_after`): such a one is noted neither done nor failed.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

pub(crate) fn note_interrupted(interrupted: bool) {
    INTERRUPTED.store(interrupted, Ordering::Relaxed);
}

/// Leonida (this base, review B F4): whether this process's last precompile ([`run`]) reached its plan: it read the
/// book and the learned list (the shipped recipes put in first) and chose what to make. One that ended before (the
/// translation failed, the folder could not be read) went over nothing the game met in play.
static PLANNED: AtomicBool = AtomicBool::new(false);

pub(crate) fn note_planned(planned: bool) {
    PLANNED.store(planned, Ordering::Relaxed);
}

/// Whether this process's last precompile ([`run`]) reached its plan ([`PLANNED`]).
pub(crate) fn was_planned() -> bool {
    PLANNED.load(Ordering::Relaxed)
}

/// Whether this process's last precompile ([`run`]) was interrupted.
pub(crate) fn was_interrupted() -> bool {
    INTERRUPTED.load(Ordering::Relaxed)
}

#[cfg(test)]
fn collect_child(
    process: Child,
    total: usize,
    quiet_limit: Duration,
    mut each: impl FnMut(usize, f64, bool),
) -> (usize, Option<String>) {
    let (at, begun) = (AtomicUsize::new(NO_PIPELINE), Mutex::default());
    let watch = Watch { quiet_limit, deadline: None, grows: true, at: &at, begun: &begun };
    collect_child_at(process, total, &watch, |n, ms, came| each(n, ms, came == 1))
}

/// [`collect_child_at`] with only a silence limit, the pipeline last begun in `at` (the tests' processes).
#[cfg(test)]
fn collect_child_quiet_at(
    process: Child,
    total: usize,
    quiet_limit: Duration,
    at: &AtomicUsize,
    each: impl FnMut(usize, f64, u8),
) -> (usize, Option<String>) {
    let begun = Mutex::default();
    collect_child_at(process, total, &Watch { quiet_limit, deadline: None, grows: true, at, begun: &begun }, each)
}

/// `LEONIDA_PRECOMPILE_ENDS_GROWING`: `0` leaves a process that makes pipelines alone however much memory it takes.
fn ends_growing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_PRECOMPILE_ENDS_GROWING"))
}

/// Whether a process that makes pipelines and has `own` bytes has run away, with `free` of the PC's memory and `commit` of
/// what Windows can promise left. A compile holds 400 to 600 MB. On some pipelines a driver's compiler takes more and more
/// until it crashes, which can last minutes: on a player's PC with 32 GB (NVIDIA 621.47) several of those at once took the
/// 31 GB Windows had left, and nothing on it answered any more.
fn runs_away(own: u64, free: u64, commit: u64) -> bool {
    const GB: u64 = 1 << 30;
    own >= 6 * GB || own >= 3 * GB && (free < 2 * GB || commit < 2 * GB)
}

/// What `process` has, and what the PC has left: of its memory, and of what Windows can promise.
#[cfg(windows)]
fn memory_of(process: &Child) -> Option<(u64, u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain queries into structures of ours that say how large they are, about a process whose handle is open.
    unsafe {
        let mut own: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        own.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let mut all: MEMORYSTATUSEX = std::mem::zeroed();
        all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        let known = K32GetProcessMemoryInfo(process.as_raw_handle(), &mut own, own.cb) != 0 && GlobalMemoryStatusEx(&mut all) != 0;
        known.then_some((own.PagefileUsage as u64, all.ullAvailPhys, all.ullAvailPageFile))
    }
}

#[cfg(not(windows))]
fn memory_of(_: &Child) -> Option<(u64, u64, u64)> {
    None
}

/// Leonida: how [`watch_child`] watches a process: ended after `quiet_limit` without a line, or past `deadline`, or, unless it
/// is one that `grows`, when it takes too much memory ([`runs_away`]); the
/// pipeline it last began and has not made in `at`, all of those in `begun`.
struct Watch<'a> {
    quiet_limit: Duration,
    /// In seconds of [`awake`], as the silence is counted: a PC asleep is not a compiler hung (an [`Instant`] counts it).
    deadline: Option<f64>,
    grows: bool,
    at: &'a AtomicUsize,
    begun: &'a Mutex<HashSet<usize>>,
}

/// Leonida: the time a driver-blobs process has past its own ([`PRESENT_UNTIL`]) to end the pipelines it began, before
/// it is ended ([`child_with`]): one made from its blob that takes longer is the driver hung, or compiling for long.
const PRESENT_MARGIN: Duration = Duration::from_secs(30);

/// Leonida: why a driver-blobs process was ended ([`PRESENT_MARGIN`]).
const PAST_ITS_TIME: &str = "past its time limit";

/// How often [`watch_child`] asks how much memory its process has.
const WEIGHED_EVERY: Duration = Duration::from_millis(200);

fn collect_child_at(
    process: Child,
    total: usize,
    watch: &Watch<'_>,
    mut each: impl FnMut(usize, f64, u8),
) -> (usize, Option<String>) {
    let (progress, reports) = mpsc::channel();
    std::thread::scope(|scope| {
        // Keep the watchdog running while a progress callback is writing a receipt or waiting for the log.
        let watcher = scope.spawn(move || {
            watch_child(process, total, watch, |n, ms, there| {
                let _ = progress.send((n, ms, there));
            })
        });
        for (n, ms, there) in reports {
            each(n, ms, there);
        }
        watcher.join().unwrap()
    })
}

fn watch_child(
    mut process: Child,
    total: usize,
    watch: &Watch<'_>,
    mut report: impl FnMut(usize, f64, u8),
) -> (usize, Option<String>) {
    let Watch { quiet_limit, deadline, grows, at, begun } = *watch;
    const STACK_OVERFLOW: &str = "compiler process stack overflow";
    let (Some(out), Some(err)) = (process.stdout.take(), process.stderr.take()) else {
        return (total, None);
    };
    let mut stdout = PipeLines::new(out);
    let mut stderr = PipeLines::new(err);
    // Leonida (this base): each line of its stderr kept in the log ([`log_child_line`]).
    // Rust ends a process that finds no memory as one that failed: only what it says tells the two apart ([`end_of`]).
    let no_memory = Cell::new(false);
    // When it began the pipeline it is at.
    let begun_at = Cell::new(Instant::now());
    let mut logged_overflow = |line: &[u8]| {
        log_child_line(line);
        no_memory.set(no_memory.get() || line.starts_with(b"memory allocation of "));
        is_stack_overflow(line)
    };
    let heard = Cell::new(awake());
    let mut weighed = Instant::now();
    let mut made = 0;
    let mut report_progress = |line: &[u8]| {
        if let Ok(line) = std::str::from_utf8(line) {
            heard.set(awake());
            let mut words = line.trim_end_matches('\r').split(' ');
            let word = words.next();
            if word == Some("at") {
                if let Some(n) = words.next().and_then(|n| n.parse::<usize>().ok()) {
                    at.store(n, Ordering::Relaxed);
                    begun_at.set(Instant::now());
                    lock(begun).insert(n);
                }
            } else if word == Some("made")
                && let (Some(n), Some(ms), Some(there)) = (words.next(), words.next(), words.next())
                && let (Ok(n), Ok(ms)) = (n.parse(), ms.parse())
            {
                made += 1;
                at.store(NO_PIPELINE, Ordering::Relaxed);
                lock(begun).remove(&n);
                report(n, ms, came_of(there));
            }
        }
        false
    };
    let why = loop {
        let status = process.try_wait();
        let stopped = !matches!(status, Ok(None));
        stdout.poll(stopped, &mut report_progress);
        // A helper can share stderr. The direct child's successful exit takes precedence.
        if matches!(&status, Ok(Some(status)) if status.success()) {
            return (total, None);
        }
        if stderr.poll(stopped, &mut logged_overflow) {
            // Wine can leave the process alive after the Rust thread reports this diagnostic.
            break STACK_OVERFLOW.into();
        }
        match status {
            Ok(Some(status)) => {
                let why = end_of(&status.to_string(), no_memory.get(), || unanswered::was_short(begun_at.get()));
                return (made, Some(stopped_or(why)));
            }
            Err(error) => break error.to_string(),
            Ok(None) => {}
        }
        if awake() - heard.get() > quiet_limit.as_secs_f64() {
            break format!("hung for {} s", quiet_limit.as_secs());
        }
        if deadline.is_some_and(|deadline| awake() > deadline) {
            break PAST_ITS_TIME.to_owned();
        }
        if !grows && weighed.elapsed() >= WEIGHED_EVERY {
            weighed = Instant::now();
            if let Some((own, free, commit)) = memory_of(&process).filter(|&(own, free, commit)| runs_away(own, free, commit)) {
                let gb = |bytes: u64| bytes as f64 / f64::from(1 << 30);
                let left = format!("{:.1} GB of RAM and {:.1} GB of commit left", gb(free), gb(commit));
                break format!("{}{:.1} GB of memory ({left})", fallback::GREW, gb(own));
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = process.kill();
    let status = process.wait();
    stdout.poll(true, &mut report_progress);
    if status.is_ok_and(|status| status.success()) {
        return (total, None);
    }
    let why = if stderr.poll(true, &mut logged_overflow) {
        STACK_OVERFLOW.into()
    } else {
        why
    };
    (made, Some(stopped_or(why)))
}

/// How a process ended (`status`) that said an allocation failed (`says_no_memory`): want of memory is the reason only
/// where the PC was `short` of it, as for what a driver says. Else it asked for more than there can be, and that is the
/// pipeline's.
fn end_of(status: &str, says_no_memory: bool, short: impl FnOnce() -> bool) -> String {
    if says_no_memory && short() { format!("{} ({status})", unanswered::NO_MEMORY_SAID) } else { status.to_owned() }
}

/// The reason a process to make pipelines ended, as an interrupt ([`known::interrupted`]) when the player stopped
/// the precompile: the launcher writes `LEONIDA_STOP_MARKER` before it ends the process tree with `taskkill /F`,
/// whose exit code (1) cannot be told from a crash. Without the marker, `why` as it is.
fn stopped_or(why: String) -> String {
    let asked = std::env::var_os("LEONIDA_STOP_MARKER").is_some_and(|path| std::path::Path::new(&path).exists());
    stopped_or_with(why, asked)
}

fn stopped_or_with(why: String, stop_asked: bool) -> String {
    if stop_asked { STOPPED_BY_THE_PLAYER.to_owned() } else { why }
}

/// What an ending the player asked for is noted as: the exit code of an interrupt (STATUS_CONTROL_C_EXIT), which
/// [`known::interrupted`] recognises everywhere a reason is read.
const STOPPED_BY_THE_PLAYER: &str = "exit code: 0xc000013a";

fn is_stack_overflow(line: &[u8]) -> bool {
    let line = line.trim_ascii();
    line.starts_with(b"thread '") && line.ends_with(b" has overflowed its stack")
}

/// Line-by-line access to the bytes already in the pipe. A helper can inherit a write
/// handle and outlive the warm child, so exit is determined by the process handle.
struct PipeLines<R> {
    reader: Option<R>,
    line: Vec<u8>,
    discarded: bool,
}

impl<R: Read + AsRawHandle> PipeLines<R> {
    fn new(reader: R) -> Self {
        Self {
            reader: Some(reader),
            line: Vec::new(),
            discarded: false,
        }
    }

    fn poll(&mut self, stopped: bool, on_line: &mut impl FnMut(&[u8]) -> bool) -> bool {
        match self.read_available(on_line) {
            Ok(true) => return true,
            Ok(false) if !stopped => return false,
            _ => {}
        }
        self.reader = None;
        let found = !self.discarded && !self.line.is_empty() && on_line(&self.line);
        self.line.clear();
        found
    }

    fn read_available(&mut self, on_line: &mut impl FnMut(&[u8]) -> bool) -> io::Result<bool> {
        const MAX_LINE: usize = 4096;
        let Some(reader) = self.reader.as_mut() else {
            return Ok(false);
        };
        let mut bytes = [0; MAX_LINE];
        let mut remaining = pipe_bytes_available(reader)?;
        while remaining != 0 {
            let count = reader.read(&mut bytes[..remaining.min(MAX_LINE)])?;
            if count == 0 {
                break;
            }
            remaining -= count;
            for &byte in &bytes[..count] {
                if byte == b'\n' {
                    let found = !self.discarded && on_line(&self.line);
                    self.line.clear();
                    self.discarded = false;
                    if found {
                        return Ok(true);
                    }
                } else if self.line.len() < MAX_LINE {
                    self.line.push(byte);
                } else {
                    self.discarded = true;
                }
            }
        }
        Ok(false)
    }
}

fn pipe_bytes_available(pipe: &impl AsRawHandle) -> io::Result<usize> {
    use std::{ffi::c_void, ptr::null_mut};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn PeekNamedPipe(
            pipe: *mut c_void,
            buffer: *mut c_void,
            size: u32,
            read: *mut u32,
            available: *mut u32,
            left: *mut u32,
        ) -> i32;
    }
    let mut available = 0;
    // SAFETY: the reader owns the pipe for this call. Only `available` requests an output.
    let ok = unsafe {
        PeekNamedPipe(pipe.as_raw_handle(), null_mut(), 0, null_mut(), &mut available, null_mut())
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(available as usize)
}

/// Stack of the thread a warm process does its work on: the shader compiler
/// below the driver (dxil-spirv under vkd3d-proton) recurses deeper than the
/// 1 MiB default of the main thread on a few thousand pipelines, even with
/// a larger `/STACK` (#2621). Only address space is reserved, not memory.
const MAKE_STACK: usize = 1 << 30;

/// Ends a process that can say nothing of the pipeline it is at ([`NoAnswer`]): at once, with no driver that is asked to
/// take its leave.
fn unanswered(why: NoAnswer) -> ! {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    // SAFETY: this process's own end, with what it made on the disk.
    unsafe { TerminateProcess(GetCurrentProcess(), why.code()) };
    std::process::abort()
}

/// What such a process does.
fn make(dir: &Path, these: &str) -> Result<()> {
    let dir = dir.to_path_buf();
    let these = these.to_owned();
    let worker = std::thread::Builder::new()
        .name("warm-make".into())
        .stack_size(MAKE_STACK)
        .spawn(move || make_here(&dir, &these))
        .context("the warm worker thread")?;
    worker.join().map_err(|_| anyhow::anyhow!("the warm worker thread panicked"))?
}

/// [`make`], on the thread with the larger stack.
fn make_here(dir: &Path, these: &str) -> Result<()> {
    let these: Vec<usize> = these.split(',').map(|n| n.parse().context("--these")).collect::<Result<_>>()?;
    // Each pipeline made here keeps its blob at once, as the game looks it up (the pipeline cache in use, the
    // static samplers in the game's places), as the other ports keep one blob per pipeline they make: the
    // precompile's work no longer waits for a second pass that makes every pipeline again for its blob. The store
    // after the processes passes over those with a blob and writes the lists.
    store_set_up(dir)?;
    // (Without one every pipeline would be taken for one this PC has none of.)
    leonida_gpu::refusal::require_device();
    makes_and_ends(dir, &these, known::no_answer)
}

/// The rest of [`make_here`], once there is a device. (`ask`: [`known::make`]; in a function of its own for its test.)
fn makes_and_ends(dir: &Path, these: &[usize], ask: impl Fn(Instant) -> Option<NoAnswer>) -> ! {
    let mut out = std::io::stdout();
    let each = |n: usize, came: Option<(f64, u8)>| {
        let told = match came {
            None => writeln!(out, "at {n}"),
            Some((ms, came)) => writeln!(out, "made {n} {ms:.2} {came}"),
        };
        if told.and_then(|()| out.flush()).is_err() {
            // Whoever asked is gone.
            std::process::exit(1);
        }
    };
    let none = known::make(dir, these, each, ask);
    // The blobs this process kept, written before it ends (not the lists: the store writes those).
    known::flush_blobs();
    // Without what a run's end does (nothing to save, the host's threads).
    let _ = std::io::stdout().flush();
    if let Some(why) = none {
        unanswered(why);
    }
    std::process::exit(0)
}

#[cfg(test)]
pub(crate) mod tests {
    /// The launcher's progress line: made, all and the seconds left, for its bar.
    #[test]
    fn the_progress_line_is_for_the_launchers_bar() {
        assert_eq!(super::progress_line("pipelines", 1000, 4000, 30.0, 90.4), "@progress pipelines 1000 4000 90");
        assert_eq!(super::progress_line("pipelines", 4000, 4000, 125.0, 0.0), "@progress pipelines 4000 4000 0");
        // Whatever was estimated, the launcher can read it: a number, of a hundred hours at most.
        for (left, said) in [(1e300, 359_999), (f64::INFINITY, 359_999), (f64::NAN, 0), (-5.0, 0)] {
            assert_eq!(super::progress_line("shaders", 1, 2, 0.0, left), format!("@progress shaders 1 2 {said}"));
        }
    }

    /// The line goes out for the first pipeline, then at most every 250 ms and always for the last; the time left
    /// follows the pace of the last minute, not the slow start.
    #[test]
    fn the_progress_clock_follows_each_pipeline_and_the_recent_pace() {
        let of = first();
        let mut c = clock_of(&of, 1000);
        assert!(c.tick(1, 1000, 1.0).is_some(), "the first one");
        assert!(c.tick(2, 1000, 1.1).is_none(), "under 250 ms");
        assert!(c.tick(3, 1000, 1.3).is_some());
        // A slow start: 10 made in the first 100 s, then 100 a second.
        let of = first();
        let mut c = clock_of(&of, 10_000);
        c.tick(10, 10_000, 100.0);
        for s in 1..=40 {
            c.tick(10 + s * 100, 10_000, 100.0 + s as f64);
        }
        let line = c.tick(4_110, 10_000, 141.0).unwrap();
        // 5,890 left at 100 a second: about a minute, not the 10 minutes the start's pace says.
        assert!((58..=60).contains(&left(&line)), "{line}");
        assert_eq!(left(&c.tick(10_000, 10_000, 141.05).expect("the last one always")), 0);
    }

    /// The lines of a step of `all` pipelines from the beginning of the preparation `of` on.
    fn clock_of(of: &Preparation, all: usize) -> ProgressClock<'_> {
        ProgressClock::new("pipelines", of, Some(Pace::new(None, all as f64, 0.0)))
    }

    /// A PC's first preparation, nothing being known of what comes after the step at hand.
    fn first() -> Preparation {
        let of = Preparation::new(None);
        of.then(&ToDo::default());
        of
    }

    /// A preparation that remembers what each `(step, seconds, units)` took.
    pub(crate) fn remembering(name: &str, took: &[(&str, f64, f64)]) -> Preparation {
        let dir = std::env::temp_dir().join(format!("leonida-warm-times-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Times::add(&dir.join(Times::FILE), took).unwrap();
        let of = Preparation::new(Some(dir.join(Times::FILE)));
        std::fs::remove_dir_all(dir).unwrap();
        of
    }

    /// While the shaders are made the line says the time of all that is left, from the first one on: theirs, and what
    /// comes after them as it went before on this PC.
    #[test]
    fn the_shaders_line_has_the_time_of_all_that_is_left() {
        let took = [(step::SHADERS, 170.0, 400.0), (step::OTHERS, 1_600.0, 10_000.0), (step::STARTS, 800.0, 250.0)];
        let of = remembering("shaders", &took);
        let pipelines = Pipelines { drawn: 0, others: 10_000, at_once: 16, each: AT_ONCE };
        of.then(&ToDo { pipelines, ..ToDo::default() });
        let mut c = ProgressClock::new("shaders", &of, Some(Pace::new(of.each(step::SHADERS), 400.0, 0.0)));
        // (1,600 + 800) / 16 s of pipelines after 170 s of shaders.
        assert_eq!(c.tick_work(1, 400, 0.0, 400.0, 0.0).unwrap(), "@progress shaders 1 400 0", "not in the first second");
        let mut line = c.tick_work(6, 400, 400.0 / 170.0, 400.0 - 400.0 / 170.0, 1.0).unwrap();
        assert_eq!(line, "@progress shaders 6 400 319");
        // The small ones first: 9 of 10 are gone through, and a third of the time.
        for s in 2..=57 {
            line = c.tick_work(6 * s, 400, 400.0 * s as f64 / 170.0, 400.0 - 400.0 * s as f64 / 170.0, s as f64).unwrap();
        }
        assert_eq!(left(&line), 263, "{line}");
        assert_eq!(left(&c.tick_work(400, 400, 400.0, 0.0, 170.0).unwrap()).div_ceil(10), 15, "the pipelines are left");
        // A step with a time limit has no more than that.
        let of = remembering("limit", &took);
        of.then(&ToDo::default());
        let mut c = ProgressClock::new("pipelines", &of, Some(Pace::new(Some(0.2), 10_000.0, 0.0)));
        c.until = 31.0;
        assert_eq!(left(&c.tick(1, 10_000, 1.0).unwrap()), 30);
        // One without a pace of its own says no time but what it is given.
        let of = first();
        let mut c = ProgressClock::new("pipelines", &of, None);
        assert_eq!(left(&c.tick(500, 10_000, 100.0).unwrap()), 0);
        assert_eq!(left(&c.line(501, 10_000, Some(77.0), 100.0)), 77);
    }

    /// The driver-blobs step is remembered when it went through its list, and when its time limit ended it: with 5,000 of
    /// 11,681 done in 120 s nothing was, and the next preparation had two minutes more than it said. A few pipelines say
    /// nothing.
    #[test]
    fn a_driver_blobs_step_that_came_to_its_limit_is_remembered() {
        let dir = std::env::temp_dir().join(format!("leonida-warm-blobs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(Times::FILE);
        let next = |count, all, secs, capped| {
            let _ = std::fs::remove_file(&file);
            note_driver_blobs(&Preparation::new(Some(file.clone())), secs, count, all, capped);
            let of = Preparation::new(Some(file.clone()));
            of.then(&ToDo { driver_blobs: 11_681, driver_blobs_most: Some(120.0), ..ToDo::default() });
            of.say(0.0, Some(1.0)).round()
        };
        assert_eq!(next(5_000, 11_681, 120.0, true), 121.0);
        assert_eq!(next(11_681, 11_681, 27.4, false), 28.0);
        // (What is guessed of a step nobody timed: 3 ms each.)
        assert_eq!(next(30, 11_681, 2.0, false), 36.0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// How many a precompile makes is told by some of its pipelines, evenly taken; one without a name is asked for.
    #[test]
    fn some_pipelines_tell_how_many_are_to_be_made() {
        assert_eq!(evenly(10, 4).collect::<Vec<_>>(), [0, 2, 5, 7]);
        assert_eq!(evenly(3, 200).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(evenly(0, 200).count(), 0);
        let names: Vec<Option<String>> = ["a", "b", "c", "d"].map(|n| Some(n.to_owned())).into_iter().chain([None]).collect();
        assert_eq!(share_unmade(&names, &HashSet::from(["a", "c", "d", "z"])), 0.4);
        assert_eq!(share_unmade(&[], &HashSet::from(["a"])), 1.0);
    }

    /// The seconds left a progress line says.
    fn left(line: &str) -> u64 {
        line.rsplit(' ').next().unwrap().parse().unwrap()
    }

    /// No time is said while the processes start: the first pipeline made after 8 s, of 95,000, said nine days.
    #[test]
    fn no_time_left_is_said_before_the_pace_is_known() {
        let of = first();
        let mut c = clock_of(&of, 95_000);
        assert_eq!(left(&c.tick(1, 95_000, 8.0).unwrap()), 0);
        for s in 1..30 {
            assert_eq!(left(&c.tick(1 + s, 95_000, 8.0 + s as f64).unwrap()), 0, "{s} s after the first");
        }
        assert!(left(&c.tick(31, 95_000, 38.0).unwrap()) > 0);
        // Known and not all made: never 0, which would say it is not known.
        for s in 31..1000 {
            let made = (s * 100).min(94_999);
            assert!(left(&c.tick(made, 95_000, 8.0 + s as f64).unwrap()) > 0, "{made}");
        }
    }

    /// How a precompile goes ([`played`]).
    #[derive(Clone, Copy)]
    struct Goes {
        processes: usize,
        drawn: usize,
        all: usize,
        /// Milliseconds one drawn before takes, one of the others at first (the programs known), and how many times that for the last.
        slow: f64,
        quick: f64,
        ends: f64,
        /// Whether the programs of the others are new to the driver at first ([`WARMS_UP`]), and those of the drawn ones.
        cold: bool,
        drawn_cold: bool,
    }

    /// (Pipelines made, how many times longer one took up to there than around the 2,000th): a whole first precompile on
    /// an RTX 4070 Laptop, from the times its blobs were written.
    const WARMS_UP: [(usize, f64); 9] =
        [(20, 11.3), (40, 16.3), (80, 9.1), (160, 5.0), (320, 2.2), (640, 1.5), (1000, 1.4), (1500, 1.26), (usize::MAX, 1.0)];

    /// That precompile, `processes` taking chunks in turn. (Seconds, seconds left said) at each line, and how long it took.
    fn played(goes: Goes) -> (Vec<(f64, u64)>, f64) {
        let Goes { processes, drawn, all, slow, quick, ends, cold, drawn_cold } = goes;
        let order = sampled(&(0..all).collect::<Vec<_>>(), |n| n < drawn);
        let mut chunks = order.chunks(AT_ONCE);
        // Each process slot: when it is done with its pipeline, that one and its time, and what is left of its process's.
        let mut at: Vec<(f64, Option<(usize, f64)>, &[usize])> =
            (0..processes).map(|k| (3.0 + k as f64 * 0.1, None, &[][..])).collect();
        let of = first();
        let pipelines = Pipelines { drawn, others: all - drawn, at_once: processes, each: AT_ONCE };
        let (clock, mut work) = (Mutex::new(clock_of(&of, all)), WorkLeft::new(pipelines, 3.0, of.times()));
        let (mut said, mut count, mut end) = (Vec::new(), 0, 0.0);
        while count < all {
            let k = (0..processes).min_by(|&a, &b| at[a].0.total_cmp(&at[b].0)).unwrap();
            let (now, making, chunk) = at[k];
            if let Some((n, ms)) = making {
                work.made(n < drawn, ms);
                count += 1;
                end = now;
                if let Some(line) = progress_said(count, all, &work, now, true, &clock) {
                    said.push((now, left(&line)));
                }
            }
            // (A process takes a third of a second to start.)
            let (starts, chunk) = if chunk.is_empty() {
                if making.is_some() {
                    work.ends(now, 300.0);
                }
                (0.3, chunks.next().unwrap_or(&[]))
            } else {
                (0.0, chunk)
            };
            let Some((&n, rest)) = chunk.split_first() else {
                at[k] = (f64::INFINITY, None, &[]);
                continue;
            };
            if starts > 0.0 {
                work.begins(now);
            }
            let gone = count as f64 / all as f64;
            let warms = WARMS_UP.iter().find(|&&(to, _)| count < to).map_or(1.0, |&(_, times)| times);
            let ms = if n < drawn { slow } else { quick * (1.0 + (ends - 1.0) * gone) };
            let ms = ms * if (n < drawn && drawn_cold) || (n >= drawn && cold) { warms } else { 1.0 };
            // Uneven, as they are: a half to one and a half times those drawn before; of ten others one takes 7 times
            // what they do on average, and the nine a third.
            let mixed = (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let dice = ((mixed ^ (mixed >> 32)).wrapping_mul(0xD6E8_FEB8_6659_FD93) >> 40) % 1000;
            let ms = ms
                * match (n < drawn, dice) {
                    (true, dice) => 0.5 + dice as f64 / 1000.0,
                    (false, 0..100) => 7.0,
                    (false, _) => 1.0 / 3.0,
                };
            at[k] = (now + starts + ms / 1000.0, Some((n, ms)), rest);
        }
        (said, end)
    }

    /// The time left said is near the true one on every PC from the first one said: as measured on an RTX 4070 Laptop
    /// (4,300 pipelines earlier runs drew with, 7.5 times longer), with fewer that take 14 times longer, with 3 times, on a
    /// slow PC, with none drawn before (a first start: 14 processes, and four on a slow PC, which said 45 hours), with
    /// others that end four times quicker, as on an RTX 4060, and for the pipelines of an update.
    #[test]
    fn the_time_left_follows_what_each_kind_of_pipeline_takes_on_this_pc() {
        let goes = |processes, drawn, all, (slow, quick, ends): (f64, f64, f64), cold| Goes {
            processes,
            drawn,
            all,
            slow,
            quick,
            ends,
            cold,
            drawn_cold: false,
        };
        for (goes, first_by) in [
            (goes(14, 4_300, 82_900, (1_600.0, 240.0, 0.7), true), 120.0),
            (goes(24, 750, 74_000, (3_000.0, 240.0, 0.6), true), 120.0),
            (goes(24, 4_300, 74_000, (750.0, 240.0, 0.6), true), 120.0),
            (goes(4, 5_000, 90_000, (2_400.0, 440.0, 0.7), true), 400.0),
            (goes(14, 0, 95_000, (0.0, 240.0, 0.7), true), 120.0),
            (goes(4, 0, 98_900, (0.0, 340.0, 0.7), true), 300.0),
            (goes(14, 4_300, 82_900, (1_600.0, 215.0, 1.0), true), 120.0),
            (goes(10, 4_300, 80_000, (1_700.0, 450.0, 0.25), true), 180.0),
            (goes(14, 0, 7_800, (0.0, 700.0, 0.7), false), 60.0),
        ] {
            let (said, end) = played(goes);
            let Goes { processes, drawn, all, .. } = goes;
            let first = said.iter().find(|&&(_, left)| left > 0).expect("a time left is said");
            assert!(first.0 < first_by, "{processes} processes, {drawn} drawn: first said at {:.0} s", first.0);
            for &(secs, left) in said.iter().filter(|&&(secs, left)| left > 0 && end - secs > 60.0) {
                let truly = end - secs;
                // (Eight times too much at first when each was taken as it came.)
                let times = left as f64 / truly;
                assert!(
                    times > 0.65 && times < 1.75,
                    "{processes} processes, {drawn} drawn of {all}, {secs:.0} s: {left} said, {truly:.0} left"
                );
            }
        }
    }

    /// With several processes the others of the sample, the quick ones, end before the drawn ones given out with them. In a
    /// first start on an RTX 4060 (10 processes, 7,005 drawn of 100,244) 98 of the first 160 made were others, which are
    /// not timed. The other 222 of the sample, 320 then, were too few: no time was said for 446 s, until the drawn ones
    /// were nearly all made.
    #[test]
    fn a_first_start_says_its_time_long_before_the_drawn_ones_are_made() {
        for processes in [1, 4, 6, 10, 16, 24, 32] {
            let (drawn, all, cold) = (7_005, 100_244, true);
            let (said, end) =
                played(Goes { processes, drawn, all, slow: 500.0, quick: 120.0, ends: 0.5, cold, drawn_cold: true });
            let first = said.iter().find(|&&(_, left)| left > 0).expect("a time left is said").0;
            assert!(first < end / 10.0, "{processes} processes: first said at {first:.0} s of {end:.0}");
        }
    }

    /// The others of the sample are enough for their time to be known in whatever order they end, and with a process's
    /// worth of them never made: here all of them before any drawn one.
    #[test]
    fn the_sample_is_enough_in_whatever_order_it_ends() {
        for (drawn, all) in [(7_005, 100_244), (7_000, 12_000), (7_000, 7_500), (400, 1_500)] {
            let order = sampled(&(0..all).collect::<Vec<_>>(), |n| n < drawn);
            let first = &order[..DRAWN_BEFORE + (2 * SAMPLED - 1) * AT_ONCE];
            let pipelines = Pipelines { drawn, others: all - drawn, at_once: 10, each: AT_ONCE };
            let mut work = WorkLeft::new(pipelines, 0.0, &Times::default());
            first.iter().filter(|&&n| n >= drawn).skip(AT_ONCE).for_each(|_| work.made(false, 100.0));
            first.iter().filter(|&&n| n < drawn).for_each(|_| work.made(true, 500.0));
            assert!(work.left(60.0).is_some(), "{drawn} drawn of {all}: no time after {} pipelines", first.len());
        }
    }

    /// Some of the others go among the first, evenly taken; nothing is lost and the rest keeps its order.
    #[test]
    fn some_of_the_pipelines_not_drawn_before_are_made_among_the_first() {
        let all: Vec<usize> = (0..10_000).collect();
        let order = sampled(&all, |n| n < 2_000);
        let first = &order[..DRAWN_BEFORE + (2 * SAMPLED - 1) * AT_ONCE];
        assert_eq!(first.iter().filter(|&&n| n >= 2_000).count(), SAMPLED * AT_ONCE);
        assert!(order[..DRAWN_BEFORE].iter().all(|&n| n < 2_000), "the first chunks are of those drawn");
        assert!(order[DRAWN_BEFORE..DRAWN_BEFORE + AT_ONCE].iter().all(|&n| n >= 2_000), "the next is of the others");
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, all);
        assert!(order.iter().filter(|&&n| n < 2_000).is_sorted());
        // Fewer others than that: all of them. One kind only: as they were.
        assert_eq!(sampled(&all[..2_010], |n| n < 2_000)[DRAWN_BEFORE..DRAWN_BEFORE + 10], all[2_000..2_010]);
        assert_eq!(sampled(&all, |_| true), all);
        assert_eq!(sampled(&all, |_| false), all);
    }

    /// A process the player stopped from the launcher (its marker written before `taskkill /F`) ends as an
    /// interrupt, whatever its exit code; without the marker its reason stays as it was.
    #[test]
    fn a_stop_the_player_asked_for_is_an_interrupt() {
        let ended = stopped_or_with("exit code: 1".to_owned(), true);
        assert!(known::interrupted(&ended), "{ended}");
        assert_eq!(stopped_or_with("exit code: 1".to_owned(), false), "exit code: 1");
        assert!(!known::interrupted(&stopped_or_with("exit code: 0xc0000005".to_owned(), false)));
        assert!(failed_line("fp", &ended).is_none(), "no library failure either");
    }

    use super::*;

    #[test]
    fn marks_are_read_under_their_own_mark_only() {
        let text = "aaaa k1
bbbb n1
aaaa k2
bbbb n2
cccc k3
";
        assert_eq!(marked(text, "aaaa"), HashSet::from(["k1", "k2"]));
        assert_eq!(marked(text, "bbbb"), HashSet::from(["n1", "n2"]));
        assert!(marked(text, "dddd").is_empty());
    }

    #[test]
    fn a_pipeline_made_before_by_its_content_is_not_made_again() {
        // 1 and 3 have names made before by content, 2 a new name, 4 no host pipeline (no name): made as before.
        let names = std::collections::HashMap::from([(1, "n1".to_owned()), (2, "new".to_owned()), (3, "n3".to_owned())]);
        let done = HashSet::from(["n1", "n3"]);
        let (make, reused) = by_name(&[1, 2, 3, 4], &names, &done);
        assert_eq!(make, vec![2, 4]);
        assert_eq!(reused, vec![1, 3]);
        // Nothing made before by content: all made.
        let (make, reused) = by_name(&[1, 2, 3, 4], &names, &HashSet::new());
        assert_eq!(make, vec![1, 2, 3, 4]);
        assert!(reused.is_empty());
    }

    /// Every pipeline made goes into the blobs, drawn with or not.
    #[test]
    fn every_pipeline_made_goes_into_the_blobs() {
        assert!(into_blobs(true, false));
        // One that failed before is left out.
        assert!(!into_blobs(true, true));
        // Not made: nothing to keep.
        assert!(!into_blobs(false, false));
    }

    #[test]
    fn a_bad_pipeline_is_out_only_under_the_fingerprint_it_ended_a_process_on() {
        let (a, b) = ("0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210");
        let (fp, other) = ("00000000000000aa", "00000000000000bb");
        let text = format!("{a} fp={fp} crashed
{b} fp={other} crashed
{fp} {a}
not a key
");
        let kept = known::bad_keys(&text, fp);
        assert!(kept.contains(a));
        assert!(!kept.contains(b));
        assert_eq!(known::bad_keys(&text, other).into_iter().collect::<Vec<_>>(), [b]);
        // No fingerprint: out whatever it is, as the lines of older builds and of the game's guard.
        let plain = format!("{a} exit code: 1
");
        assert!(known::bad_keys(&plain, other).contains(a));
        // A comment or a short word is no key.
        assert!(known::bad_keys("# {a}
abc fp=00000000000000aa
", fp).is_empty());
    }

    #[test]
    fn a_worker_waits_and_starts_again_then_stops_after_five_starts_that_made_none() {
        // Again -> pause -> Again ... -> Stop (the 5th failed start), the pauses 2, 4, 8, 16 s.
        let (mut calls, mut waits, mut blamed) = (0, Vec::new(), Vec::new());
        let stop = drive(
            &[1, 2, 3],
            true,
            &AtomicBool::new(false),
            &mut Vec::new(),
            || false,
            |_| {
                calls += 1;
                (0, Some("exit code: 0xc0000142".into()), None)
            },
            |n, _| blamed.push(n),
            |d| waits.push(d.as_secs()),
        );
        assert_eq!(stop, Drive::Stop);
        assert_eq!(calls, 5);
        assert_eq!(waits, [2, 4, 8, 16]);
        assert!(blamed.is_empty());
    }

    /// Ended for its memory after it had made some, a process says nothing against the one it was at: the next begins with
    /// it, and only one that takes that much for it alone has it noted.
    #[test]
    fn a_process_that_grew_blames_a_pipeline_only_when_it_was_its_first() {
        let grew = format!("{}6.1 GB of memory", fallback::GREW);
        for retry in [false, true] {
            let mut runs = vec![(1, Some(grew.clone()), Some(2)), (0, Some(grew.clone()), Some(2)), (1, None, None)].into_iter();
            let (mut seen, mut blamed) = (Vec::new(), Vec::new());
            let stop = drive(
                &[1, 2, 3],
                retry,
                &AtomicBool::new(false),
                &mut Vec::new(),
                || false,
                |rest| {
                    seen.push(rest.to_vec());
                    runs.next().unwrap()
                },
                |n, why| blamed.push((n, why.to_owned())),
                |_| {},
            );
            assert_eq!(stop, Drive::Done);
            assert_eq!(seen, [vec![1, 2, 3], vec![2, 3], vec![3]]);
            assert_eq!(blamed, [(2, grew.clone())]);
        }
    }

    /// What each process was given, the pipelines blamed, the pauses and how the worker ended, with processes that end as
    /// `runs` says.
    #[allow(clippy::type_complexity)]
    fn driven(
        chunk: &[usize],
        retry: bool,
        runs: Vec<(usize, Option<String>, Option<usize>)>,
    ) -> (Drive, Vec<Vec<usize>>, Vec<(usize, String)>, Vec<u64>) {
        driven_on(chunk, retry, &mut Vec::new(), runs)
    }

    /// The same for a worker that has passed some over already.
    #[allow(clippy::type_complexity)]
    fn driven_on(
        chunk: &[usize],
        retry: bool,
        passed_over: &mut Vec<(usize, String)>,
        runs: Vec<(usize, Option<String>, Option<usize>)>,
    ) -> (Drive, Vec<Vec<usize>>, Vec<(usize, String)>, Vec<u64>) {
        let mut runs = runs.into_iter();
        let (mut seen, mut blamed, mut waits) = (Vec::new(), Vec::new(), Vec::new());
        let stop = drive(
            chunk,
            retry,
            &AtomicBool::new(false),
            passed_over,
            || false,
            |rest| {
                seen.push(rest.to_vec());
                runs.next().expect("another process than expected")
            },
            |n, why| blamed.push((n, why.to_owned())),
            |d| waits.push(d.as_secs()),
        );
        assert_eq!(runs.next(), None, "a process less than expected");
        (stop, seen, blamed, waits)
    }

    fn code(of: u32) -> Option<String> {
        use std::os::windows::process::ExitStatusExt;
        Some(std::process::ExitStatus::from_raw(of).to_string())
    }

    /// The card was lost under a process, or there was no memory for it: the pipeline it was at is set aside for the end, and the next process goes on with
    /// the others.
    #[test]
    fn what_a_process_was_at_as_the_card_was_lost_is_set_aside() {
        for (retry, lost) in [false, true].into_iter().flat_map(|retry| [NoAnswer::CardLost, NoAnswer::NoMemory].map(|lost| (retry, lost))) {
            let (runs, mut aside) = (vec![(1, code(lost.code()), Some(2)), (2, None, None)], Vec::new());
            let (stop, seen, blamed, waits) = driven_on(&[1, 2, 3, 4], retry, &mut aside, runs);
            assert_eq!((stop, seen), (Drive::Done, vec![vec![1, 2, 3, 4], vec![4, 3]]), "{lost:?}, retry {retry}");
            assert_eq!((blamed.len(), aside), (0, vec![(2, code(lost.code()).unwrap())]), "{lost:?}, retry {retry}");
            assert!(waits.len() == 1 && waits[0] > 0, "the driver, or the memory, gets a moment: {waits:?}");
        }
    }

    /// A card that several processes share: it is lost once the pipeline `bad` was in work for a moment, or by `outside`, and every process at work then
    /// ends for it, whatever it was at.
    struct Card {
        lost: AtomicUsize,
        bad: Option<usize>,
        made: Mutex<HashSet<usize>>,
    }

    impl Card {
        fn process(&self, rest: &[usize]) -> (usize, Option<String>, Option<usize>) {
            let begun = self.lost.load(Ordering::SeqCst);
            for (made, &n) in rest.iter().enumerate() {
                // (The good ones are slower than the bad one is bad.)
                let bad = self.bad == Some(n);
                std::thread::sleep(Duration::from_millis(if bad { 20 } else { 50 }));
                self.lost.fetch_add(usize::from(bad), Ordering::SeqCst);
                if self.lost.load(Ordering::SeqCst) != begun {
                    return (made, code(NoAnswer::CardLost.code()), Some(n));
                }
                lock(&self.made).insert(n);
            }
            (rest.len(), None, None)
        }
    }

    /// Four workers, whose processes lose the card together: only the pipeline that is the cause of it is written down, whoever was at work beside it. And
    /// where none is, as when another program brings the card down, none is written down.
    #[test]
    fn beside_a_pipeline_that_loses_the_card_nobody_else_is_blamed() {
        for (bad, outside) in [(Some(0), 0), (None, 3)] {
            let card = Card { lost: AtomicUsize::new(0), bad, made: Mutex::default() };
            let (blamed, aside, interrupted) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()), AtomicBool::new(false));
            // (A hundredth of the pauses.)
            let wait = |pause: Duration| std::thread::sleep(pause / 100);
            let blame = |n: usize, _: &str| lock(&blamed).push(n);
            std::thread::scope(|s| {
                for worker in 0..4 {
                    let (card, aside, interrupted) = (&card, &aside, &interrupted);
                    s.spawn(move || {
                        let lot: Vec<usize> = (0..8).map(|n| worker * 8 + n).collect();
                        let mut own = Vec::new();
                        let end = drive(&lot, true, interrupted, &mut own, || false, |rest| card.process(rest), blame, wait);
                        assert_eq!(end, Drive::Done);
                        lock(aside).append(&mut own);
                    });
                }
                for _ in 0..outside {
                    std::thread::sleep(Duration::from_millis(30));
                    card.lost.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(80));
                }
            });
            let look = || card.process(&[31]).1;
            one_by_one(aside.into_inner().unwrap(), true, &interrupted, || false, |rest| card.process(rest), look, blame, || None, wait);
            assert_eq!(blamed.into_inner().unwrap(), Vec::from_iter(bad));
            assert_eq!(card.made.into_inner().unwrap(), (0..32).filter(|n| Some(*n) != bad).collect(), "all others are made");
        }
    }

    /// What becomes of `aside` with nothing else at work: what each process was given, those blamed, and how often it was looked whether the card is well.
    /// `ends`: how a process ends at a pipeline, by how many there were before; `well`: what the looks say, one after the other.
    #[allow(clippy::type_complexity)]
    fn by_themselves(
        aside: &[usize],
        ends: impl Fn(usize, usize) -> Option<String>,
        well: &[bool],
        over: impl Fn(usize) -> bool,
    ) -> (Vec<Vec<usize>>, Vec<usize>, usize) {
        let (given, mut blamed, mut looks) = (std::cell::RefCell::new(Vec::<Vec<usize>>::new()), Vec::new(), 0);
        let aside = aside.iter().map(|&n| (n, "lost".to_owned())).collect();
        let make = |rest: &[usize]| {
            let before = given.borrow().len();
            assert!(before < 60, "it goes on for ever");
            given.borrow_mut().push(rest.to_vec());
            let bad = rest.iter().enumerate().find_map(|(made, &n)| Some((made, ends(n, before)?, n)));
            bad.map_or((rest.len(), None, None), |(made, why, n)| (made, Some(why), Some(n)))
        };
        let look = || {
            looks += 1;
            let well = well.get(looks - 1).copied().unwrap_or(false);
            if well { None } else { code(NoAnswer::CardLost.code()) }
        };
        one_by_one(aside, true, &AtomicBool::new(false), || over(given.borrow().len()), make, look, |n, _| blamed.push(n), || None, |_| ());
        (given.into_inner(), blamed, looks)
    }

    /// Nobody is blamed for a lost card unless it was the only pipeline in work, twice, and one that was made before goes well behind that.
    #[test]
    fn a_pipeline_is_blamed_for_a_lost_card_only_when_it_was_alone_twice() {
        let lost = code(NoAnswer::CardLost.code());
        let over = |bad: usize| (lost.clone(), bad);
        let ends = |(why, bad): (Option<String>, usize)| move |n: usize, _: usize| why.clone().filter(|_| n == bad);
        assert_eq!(by_themselves(&[3, 7, 9], ends(over(7)), &[true], |_| false), (vec![vec![3, 7, 9], vec![9], vec![7]], vec![7], 1));
        // The last and only one, too: no other of them is there to say that the card is well.
        assert_eq!(by_themselves(&[7], ends(over(7)), &[false, false, true], |_| false), (vec![vec![7], vec![7]], vec![7], 3));
        // The card is not well: it was that, and none is blamed. What is left is the next start's.
        let (_, blamed, looks) = by_themselves(&[7], ends(over(7)), &[], |_| false);
        assert_eq!((blamed.len(), looks), (0, STARTS as usize));
        // Once only: it was somebody else.
        let once = |n: usize, before: usize| lost.clone().filter(|_| n == 7 && before == 0);
        assert_eq!(by_themselves(&[3, 7, 9], once, &[], |_| false), (vec![vec![3, 7, 9], vec![9], vec![7]], vec![], 0));
        // Nor does the loss of one count for another: 8 loses it once, right behind 7.
        let both = |n: usize, before: usize| lost.clone().filter(|_| n == 7 || n == 8 && before == 1);
        let (given, blamed, _) = by_themselves(&[7, 9, 8], both, &[true], |_| false);
        assert_eq!((given, blamed), (vec![vec![7, 9, 8], vec![8, 9], vec![9], vec![7], vec![8]], vec![7]));
        // The card is gone for good: there is an end to it.
        let (given, blamed, _) = by_themselves(&(0..40).collect::<Vec<_>>(), |_, _| lost.clone(), &[], |_| false);
        assert!(blamed.is_empty() && given.len() <= 2 * STARTS as usize, "{} processes, {blamed:?}", given.len());
        // It was lost too often in all: nothing more is begun.
        let (given, blamed, _) = by_themselves(&[1, 7, 9], ends(over(7)), &[true], |processes| processes == 2);
        assert_eq!((given.len(), blamed.len()), (2, 0));
        // One the driver crashes on is blamed for that, at once.
        assert_eq!(by_themselves(&[3, 7, 9], ends((code(0xC000_0005), 7)), &[], |_| false), (vec![vec![3, 7, 9], vec![9]], vec![7], 0));
    }

    /// One whose replacement is given up there is made as translated in this precompile still, as behind the workers.
    #[test]
    fn a_replacement_given_up_at_the_end_is_made_as_translated_at_once() {
        let (given, given_up) = (std::cell::RefCell::new(Vec::new()), std::cell::RefCell::new(Vec::new()));
        let make = |rest: &[usize]| {
            given.borrow_mut().push(rest.to_vec());
            let crashes = given.borrow().len() == 1;
            if crashes { (0, code(0xC000_0005), rest.first().copied()) } else { (rest.len(), None, None) }
        };
        let aside = vec![(7, "lost".to_owned()), (9, "lost".to_owned())];
        let (bad, next) = (|n, _: &str| given_up.borrow_mut().push(n), || given_up.borrow_mut().pop());
        one_by_one(aside, true, &AtomicBool::new(false), || false, make, || None, bad, next, |_| ());
        assert_eq!(given.into_inner(), [vec![7, 9], vec![9], vec![7]]);
    }

    /// The player stops it while the pipeline that was made before is looked at: that says nothing of the card, nobody is blamed, and nothing else is begun.
    #[test]
    fn a_stop_while_the_card_is_looked_at_ends_it_at_once() {
        let (interrupted, mut looks, mut waits) = (AtomicBool::new(false), 0, 0);
        let make = |rest: &[usize]| (0, code(NoAnswer::CardLost.code()), rest.first().copied());
        let look = || {
            looks += 1;
            Some(STOPPED_BY_THE_PLAYER.to_owned())
        };
        one_by_one(vec![(7, "lost".to_owned())], true, &interrupted, || false, make, look, |n, _| panic!("{n}"), || None, |_| waits += 1);
        assert_eq!((looks, waits, interrupted.into_inner()), (1, 2, true), "a wait behind each of the two losses, and no more");
    }

    /// Too often in all: a worker begins no other process, though its lot is not done.
    #[test]
    fn a_worker_ends_in_the_middle_of_its_lot_when_the_card_was_lost_too_often() {
        let (lost, processes) = (code(NoAnswer::CardLost.code()), std::cell::Cell::new(0));
        let make = |rest: &[usize]| {
            processes.set(processes.get() + 1);
            assert!(processes.get() < 60, "it goes on for ever");
            (1, lost.clone(), rest.get(1).copied())
        };
        let lot: Vec<usize> = (0..40).collect();
        let end = drive(&lot, true, &AtomicBool::new(false), &mut Vec::new(), || processes.get() >= 3, make, |n, _| panic!("{n}"), |_| ());
        assert_eq!((end, processes.get()), (Drive::Stop, 3));
    }

    /// A pipeline there is no memory for, twice by itself, is left to the game and is not kept out of it: it may well be
    /// made there.
    #[test]
    fn a_pipeline_without_memory_is_left_to_the_game() {
        let short = code(NoAnswer::NoMemory.code());
        let ends = |n: usize, _: usize| short.clone().filter(|_| n == 2);
        assert_eq!(by_themselves(&[2, 3], ends, &[], |_| false), (vec![vec![2, 3], vec![3], vec![2]], vec![2], 0), "nobody asks the card");
        // What is told so gets no line, and is answered.
        let keys: Vec<String> = ["k0", "k1"].map(str::to_owned).into();
        let out = Mutex::new(Vec::<u8>::new());
        let (suspects, struck, fallen) = (HashSet::from(["k1"]), Mutex::new(HashSet::new()), fallen(&|_| None));
        let strikes_now = Strikes { out: &out, suspects: &suspects, struck: &struck, fallen: &fallen };
        let (answered, state) = (Mutex::new(HashSet::new()), Mutex::new((Vec::new(), 0, 0)));
        let blame = blamer(&keys, &strikes_now, None, &answered, &state);
        blame(0, &short.unwrap());
        blame(1, &code(NoAnswer::CardLost.code()).unwrap());
        drop(blame);
        assert_eq!(String::from_utf8(out.into_inner().unwrap()).unwrap(), "k1 exit code: 0x887a0005 (twice)\n");
        assert_eq!(answered.into_inner().unwrap(), HashSet::from([0, 1]));
        assert_eq!(struck.into_inner().unwrap(), HashSet::from([1]));
    }

    /// The game goes without one that ended a process before, and without one whose replacement was given up just now: where there is no memory for those, they are
    /// not left to it. Once that one is made as translated, it is the game's.
    #[test]
    fn what_is_kept_out_of_the_game_is_not_left_to_it() {
        let keys: Vec<String> = ["k0", "k1", "k2"].map(str::to_owned).into();
        let (out, suspects, struck) = (Mutex::new(Vec::<u8>::new()), HashSet::from(["k1"]), Mutex::new(HashSet::new()));
        let fallen = fallen(&|key| (key == "k2").then(|| "a program".to_owned()));
        let strikes_now = Strikes { out: &out, suspects: &suspects, struck: &struck, fallen: &fallen };
        let out_of_it = || [0, 1, 2].map(|n| strikes_now.keeps_out(n, &keys[n]));
        assert_eq!(out_of_it(), [false, true, false]);
        let (answered, state) = (Mutex::new(HashSet::new()), Mutex::new((Vec::new(), 0, 0)));
        let blame = blamer(&keys, &strikes_now, None, &answered, &state);
        blame(2, "hung for 180 s");
        assert_eq!((out_of_it(), lock(&fallen.todo).pop()), ([false, true, true], Some(2)));
        blame(2, &code(NoAnswer::NoMemory.code()).unwrap());
        assert_eq!(out_of_it(), [false, true, true]);
        assert!(strikes_now.answered(&keys, 2, 2, None));
        assert_eq!(out_of_it(), [false, true, false]);
    }

    /// A pipeline that ended a process at an earlier start, and finds no memory at this one, was not made: it keeps its line, and the game does not make it. Only
    /// a start that makes it takes the line away. (It was let back into the game for having been tried.)
    #[test]
    fn a_suspect_there_is_no_memory_for_keeps_its_line() {
        let short = code(NoAnswer::NoMemory.code()).unwrap();
        let dir = strikes_dir("doubted-short");
        let bad = dir.join(known::BAD_FILE);
        precompile_over(&bad, true, &[(2, CRASHED)], None);
        let doubted = stand(&bad, true)[2].clone();
        assert!(doubted.is_some());
        for start in 0..3 {
            precompile_over(&bad, true, &[(2, short.as_str())], None);
            assert_eq!(stand(&bad, true)[2], doubted, "start {start}");
        }
        // It crashes once more: out for good, as the second time.
        precompile_over(&bad, true, &[(2, CRASHED)], None);
        assert_eq!(stand(&bad, true)[2], Some(Standing::Out));
        // One that never crashed gets no line for it.
        precompile_over(&bad, true, &[(1, short.as_str())], None);
        assert_eq!(stand(&bad, true)[1], None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The driver hangs on whatever it is given: each costs three minutes, and that has an end once none at all was finished for twenty. As long as one is
    /// now and then, by whichever worker, the others go on: that is a driver that works.
    #[test]
    fn a_driver_that_finishes_none_for_twenty_minutes_ends_the_precompile() {
        let lot: Vec<usize> = (0..40).collect();
        let hangs = |finishes: &dyn Fn(usize) -> bool| {
            let (now, finished) = (std::cell::Cell::new(500.0), Finished::new(500.0));
            let mut blamed = 0;
            let make = |rest: &[usize]| {
                let made = usize::from(finishes(rest[0]));
                if made > 0 {
                    finished.one(now.get());
                }
                now.set(now.get() + LONGEST.as_secs_f64());
                (made, Some("hung for 180 s".to_owned()), rest.get(made).copied())
            };
            let end = drive(&lot, true, &AtomicBool::new(false), &mut Vec::new(), || finished.is_too_long_ago(now.get()), make, |_, _| blamed += 1, |_| ());
            (end, blamed, (now.get() - 500.0) / 60.0)
        };
        assert_eq!(hangs(&|_| false), (Drive::Stop, 7, 21.0));
        let (end, blamed, _) = hangs(&|n| n % 7 == 0);
        assert_eq!((end, blamed), (Drive::Done, 34));
    }

    /// Several of the first ones lose it, one behind the other: one from the end of the lot is made in between, so that the
    /// card is known to be well, and the worker comes to its end.
    #[test]
    fn several_that_lose_the_card_one_behind_the_other_do_not_stop_the_worker() {
        let chunk: Vec<usize> = (0..12).collect();
        for bad in [vec![0, 1, 2, 3], vec![0, 1, 2, 3, 11]] {
            let (mut made, mut passed_over, mut processes) = (HashSet::<usize>::new(), Vec::new(), 0);
            let stop = drive(
                &chunk,
                true,
                &AtomicBool::new(false),
                &mut passed_over,
                || false,
                |rest| {
                    processes += 1;
                    assert!(processes < 60, "it goes on for ever");
                    let well = rest.iter().take_while(|n| !bad.contains(n)).count();
                    made.extend(&rest[..well]);
                    match rest.get(well) {
                        Some(&at) => (well, code(NoAnswer::CardLost.code()), Some(at)),
                        None => (well, None, None),
                    }
                },
                |n, _| panic!("{n} is blamed beside others"),
                |_| (),
            );
            assert_eq!((stop, made.len()), (Drive::Done, chunk.len() - bad.len()), "{bad:?}");
            passed_over.sort_unstable();
            assert_eq!(passed_over.iter().map(|(n, _)| *n).collect::<Vec<_>>(), bad, "each once");
        }
    }

    /// A card that stays lost: the worker ends after a few processes, and nothing is said against any pipeline.
    #[test]
    fn a_card_that_stays_lost_ends_the_worker_and_no_pipeline_is_noted() {
        let chunk: Vec<usize> = (0..40).collect();
        let runs = [0, 39, 38, 37, 36].map(|at| (0, code(0x887A_0005), Some(at))).to_vec();
        let (stop, seen, blamed, _) = driven(&chunk, true, runs);
        assert_eq!((stop, seen.len()), (Drive::Stop, STARTS as usize));
        assert!(blamed.is_empty(), "{blamed:?}");
        // No device at all: the process ends before it began one.
        for retry in [true, false] {
            let runs = vec![(0, code(leonida_gpu::refusal::EXIT as u32), None); STARTS as usize];
            let (stop, _, blamed, _) = driven(&chunk, retry, runs);
            assert_eq!((stop, blamed.len()), (Drive::Stop, 0), "retry {retry}");
        }
    }

    /// Several processes lose the card at the same moment: that is one time, and there is an end to them.
    #[test]
    fn a_precompile_ends_when_the_card_is_lost_too_often() {
        let mut now = Instant::now();
        // The same for want of memory: where a process finds none every half minute, nothing comes of it.
        for (why, other) in [(NoAnswer::CardLost, NoAnswer::NoMemory), (NoAnswer::NoMemory, NoAnswer::CardLost)] {
            let mut lost = Lost::default();
            for time in 1..=Lost::MOST {
                assert!(!lost.is_too_often(), "{time}");
                for _ in 0..16 {
                    lost.note(why, now);
                    now += Duration::from_millis(100);
                }
                assert_eq!((lost.times_of(why), lost.times_of(other)), (time, 0));
                now += Lost::ONE;
            }
            assert!(lost.is_too_often() && lost.why == Some(why));
            // One after the other without a pause has an end too.
            let mut lost = Lost::default();
            for _ in 0..=Lost::MOST * 30 {
                lost.note(why, now);
                now += Duration::from_secs(1);
            }
            assert!(lost.is_too_often());
        }
        // Each has its own count.
        let mut lost = Lost::default();
        for why in [NoAnswer::NoMemory, NoAnswer::CardLost].repeat(Lost::MOST as usize - 1) {
            lost.note(why, now);
            now += Lost::ONE;
        }
        assert!(!lost.is_too_often());
        assert_eq!((Lost::MOST, Lost::ONE.as_secs(), STARTS), (20, 30, 5), "as the documentation says");
    }

    /// What was left undone, in words, and when it is no failure: with a tenth of the work done and kept, the next start
    /// has less to do, so that there is an end to them.
    #[test]
    fn a_precompile_that_went_on_is_no_failure() {
        let short = |made, unkept, why| Short { unmade: 1_000 - made, unkept, planned: 1_000, made, why, ..Short::default() };
        assert!(short(100, 0, Some(NoAnswer::CardLost)).went_on() && short(999, 0, None).went_on());
        assert!(!short(99, 0, Some(NoAnswer::CardLost)).went_on() && !Short::default().went_on());
        // A store that failed is one, but not where the card was lost under it: what was made is there, each process keeps its own.
        assert!(!short(900, 1, None).went_on() && short(900, 1, Some(NoAnswer::CardLost)).went_on());
        let left = "900 planned pipelines were not made and 0 were not kept as blobs";
        assert_eq!(short(100, 0, None).to_string(), left);
        assert_eq!(short(100, 0, Some(NoAnswer::CardLost)).to_string(), format!("the graphics card was lost: {left}"));
        assert_eq!(short(100, 0, Some(NoAnswer::NoMemory)).to_string(), format!("the PC ran out of memory, so close other programs before the next start: {left}"));
    }

    #[test]
    fn a_worker_that_made_progress_starts_the_count_again_and_blames_the_pipeline_it_was_at() {
        let mut runs = vec![
            // Made one, ended between pipelines: progress, no pause.
            (1, Some("ended".to_owned()), None),
            // Never began one: a pause.
            (0, Some("ended".to_owned()), None),
            // Began 3 and ended on it: bad, and the chunk goes on after it.
            (0, Some("crash".to_owned()), Some(3)),
            // The rest is made.
            (1, None, None),
        ]
        .into_iter();
        let (mut seen, mut waits, mut blamed) = (Vec::new(), Vec::new(), Vec::new());
        let stop = drive(
            &[1, 2, 3, 4],
            true,
            &AtomicBool::new(false),
            &mut Vec::new(),
            || false,
            |rest| {
                seen.push(rest.to_vec());
                runs.next().unwrap()
            },
            |n, why| blamed.push((n, why.to_owned())),
            |d| waits.push(d.as_secs()),
        );
        assert_eq!(stop, Drive::Done);
        assert_eq!(seen, [vec![1, 2, 3, 4], vec![2, 3, 4], vec![2, 3, 4], vec![4]]);
        assert_eq!(waits, [2]);
        assert_eq!(blamed, [(3, "crash".to_owned())]);
    }

    #[test]
    fn without_the_switch_the_first_pipeline_left_is_blamed_whatever_ended_the_process() {
        let mut blamed = Vec::new();
        let mut runs = vec![(0, Some("exit code: 0xc0000142".to_owned()), None), (1, None, None)].into_iter();
        let stop = drive(
            &[7, 8],
            false,
            &AtomicBool::new(false),
            &mut Vec::new(),
            || false,
            |_| runs.next().unwrap(),
            |n, _| blamed.push(n),
            |_| panic!("no pause"),
        );
        assert_eq!(stop, Drive::Done);
        assert_eq!(blamed, [7]);
    }

    /// A process that was interrupted (STATUS_CONTROL_C_EXIT: Ctrl+C, its console closed) is no
    /// pipeline's fault, not even of the one it had begun: none is noted bad, with
    /// `LEONIDA_WARM_START_RETRY` or without, and the worker takes no more work (what is left is
    /// for the next precompile).
    #[test]
    fn an_interrupted_process_blames_no_pipeline_and_its_worker_stops() {
        use std::os::windows::process::ExitStatusExt;
        let interrupted = std::process::ExitStatus::from_raw(0xC000_013A).to_string();
        for (retry, at) in [(false, Some(7)), (false, None), (true, Some(7)), (true, None)] {
            let (mut calls, mut blamed) = (0, Vec::new());
            let stop = drive(
                &[7, 8, 9],
                retry,
                &AtomicBool::new(false),
                &mut Vec::new(),
                || false,
                |_| {
                    calls += 1;
                    (0, Some(interrupted.clone()), at)
                },
                |n, _| blamed.push(n),
                |_| panic!("no pause: retry {retry}, at {at:?}"),
            );
            assert!(blamed.is_empty(), "retry {retry}, at {at:?}: {blamed:?}");
            assert_eq!(stop, Drive::Stop, "retry {retry}, at {at:?}");
            assert_eq!(calls, 1, "retry {retry}, at {at:?}");
        }
    }

    /// A process the compiler crashed (an access violation) still has the pipeline it was at
    /// noted bad, with `LEONIDA_WARM_START_RETRY` or without, and the chunk goes on after it.
    #[test]
    fn a_crashed_process_still_blames_its_pipeline() {
        use std::os::windows::process::ExitStatusExt;
        let crashed = std::process::ExitStatus::from_raw(0xC000_0005).to_string();
        for retry in [false, true] {
            let mut blamed = Vec::new();
            let mut runs = vec![(0, Some(crashed.clone()), Some(7)), (2, None, None)].into_iter();
            let stop = drive(
                &[7, 8, 9],
                retry,
                &AtomicBool::new(false),
                &mut Vec::new(),
                || false,
                |_| runs.next().unwrap(),
                |n, why| blamed.push((n, why.to_owned())),
                |_| panic!("no pause"),
            );
            assert_eq!(stop, Drive::Done, "retry {retry}");
            assert_eq!(blamed, [(7, crashed.clone())], "retry {retry}");
        }
    }

    /// A process that was interrupted (Ctrl+C, its console closed) means the whole precompile is
    /// being stopped: its worker tells the others (`interrupted`), and from then on no worker
    /// starts a process, for a new chunk or for the rest of the one it is at, with
    /// `LEONIDA_WARM_START_RETRY` or without. What is left is for the next precompile.
    #[test]
    fn once_a_process_was_interrupted_no_worker_starts_another() {
        use std::os::windows::process::ExitStatusExt;
        let ended = |code: u32| std::process::ExitStatus::from_raw(code).to_string();
        for retry in [false, true] {
            // Its own process was interrupted: the other workers are told.
            let interrupted = AtomicBool::new(false);
            let stop = drive(
                &[7, 8, 9],
                retry,
                &interrupted,
                &mut Vec::new(),
                || false,
                |_| (0, Some(ended(0xC000_013A)), Some(7)),
                |n, _| panic!("retry {retry}: {n} blamed"),
                |_| panic!("retry {retry}: a pause"),
            );
            assert_eq!(stop, Drive::Stop, "retry {retry}");
            assert!(interrupted.load(Ordering::Relaxed), "retry {retry}: the others were not told");
            // Another worker's process was: none is started for a new chunk.
            let stop = drive(
                &[10, 11],
                retry,
                &interrupted,
                &mut Vec::new(),
                || false,
                |_| panic!("retry {retry}: a process was started for a new chunk"),
                |n, _| panic!("retry {retry}: {n} blamed"),
                |_| panic!("retry {retry}: a pause"),
            );
            assert_eq!(stop, Drive::Stop, "retry {retry}");
            // Nor for the rest of a chunk: a crash, as another worker's process is interrupted.
            let interrupted = AtomicBool::new(false);
            let (mut calls, mut blamed) = (0, Vec::new());
            let stop = drive(
                &[7, 8, 9],
                retry,
                &interrupted,
                &mut Vec::new(),
                || false,
                |_| {
                    calls += 1;
                    interrupted.store(true, Ordering::Relaxed);
                    (0, Some(ended(0xC000_0005)), Some(7))
                },
                |n, _| blamed.push(n),
                |_| panic!("retry {retry}: a pause"),
            );
            assert_eq!(stop, Drive::Stop, "retry {retry}");
            assert_eq!(calls, 1, "retry {retry}: a process was started for the rest of the chunk");
            // The crash came first: its pipeline is still noted.
            assert_eq!(blamed, [7], "retry {retry}");
        }
    }

    /// Processes that keep blobs, over a driver that crashes on `bad`: what each was given, how all of it ended, and the
    /// pipelines that got a process of their own.
    fn blobs_over(bad: &[usize], ends: impl Fn(u32) -> Option<String>) -> (Kept, Vec<usize>, Vec<usize>) {
        let (mut given, mut alone, mut runs) = (Vec::new(), Vec::new(), 0);
        let todo: Vec<usize> = (0..100).collect();
        let kept = keep_blobs(
            &todo,
            |these| {
                given.push(these.len());
                runs += 1;
                // (Four threads: what the others had in hand goes with the bad one.)
                let at = these.iter().position(|n| bad.contains(n)).map(|at| at / 4 * 4);
                let ended = at.and_then(|_| code(0xC000_0005)).or_else(|| ends(runs));
                let done = at.or(ended.is_some().then_some(8)).unwrap_or(these.len());
                let in_hand = if ended.is_some() { these[done..].iter().take(4).copied().collect() } else { Vec::new() };
                Pass { there: these[..done].to_vec(), refused: 0, ended, in_hand }
            },
            |n| {
                alone.push(n);
                bad.contains(&n).then(|| code(0xC000_0005)).flatten()
            },
            |_, _| (),
            |_| (),
        );
        (kept, given, alone)
    }

    /// The driver crashes on two pipelines while their blobs are kept: those are left out, after each had a process of its
    /// own, and all others are kept. (Before, one such crash was a list not made, and a second one gave it up.)
    #[test]
    fn a_crash_while_the_blobs_are_kept_costs_the_pipelines_it_is_over() {
        let (kept, given, alone) = blobs_over(&[17, 60], |_| None);
        assert_eq!((kept.ended, kept.there.len(), given), (None, 98, vec![100, 99, 98]));
        assert_eq!(kept.aside.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [17, 60]);
        assert!(kept.aside.iter().all(|(_, why)| why == "exit code: 0xc0000005"));
        assert_eq!(alone.len(), 8, "what was in hand at each of the two");
        assert_eq!(blobs_over(&[], |_| None).1, [100]);
    }

    /// There is an end: with a crash that no pipeline is found for, after three; with one pipeline after the other, after
    /// twenty. And what is no crash is not tried again.
    #[test]
    fn the_blobs_processes_have_an_end() {
        let (kept, given, _) = blobs_over(&[], |_| code(0xC000_0005));
        assert_eq!((given.len(), kept.aside.len(), kept.ended), (3, 0, code(0xC000_0005)));
        let every: Vec<usize> = (0..100).collect();
        let (kept, given, _) = blobs_over(&every, |_| None);
        assert_eq!((given.len(), kept.ended.is_some()), (20, true), "{given:?}");
        for why in [code(0xC000_013A).unwrap(), format!("exit code: {UNWRITTEN_FULL}"), format!("{NOT_STARTED}: no")] {
            let (kept, given, alone) = blobs_over(&[], |_| Some(why.clone()));
            assert_eq!((given.len(), alone.len(), kept.ended), (1, 0, Some(why)));
        }
        // The card is lost under them: the same again, a few times.
        assert_eq!(blobs_over(&[], |run| code(0x887A_0005).filter(|_| run < 3)).1, [100, 100, 100]);
        assert_eq!(blobs_over(&[], |_| code(0x887A_0005)).1.len(), STARTS as usize);
        // A process of its own that is stopped ends it all; one the card is lost under says nothing of its pipeline.
        let by_itself = |end: u32| {
            let (mut passes, mut processes) = (0, 0);
            let keep = |these: &[usize]| {
                passes += 1;
                Pass { ended: code(0xC000_0005).filter(|_| passes == 1), in_hand: vec![1, 2], there: these.to_vec(), ..Pass::default() }
            };
            let alone = |_| {
                processes += 1;
                code(end)
            };
            let kept = keep_blobs(&[0, 1, 2], keep, alone, |n, _| panic!("{n}"), |_| ());
            assert!(kept.aside.is_empty());
            (passes, processes, kept.ended)
        };
        assert_eq!(by_itself(0xC000_013A), (1, 1, code(0xC000_013A)));
        assert_eq!(by_itself(0x887A_0005), (2, 2, None));
    }

    /// Each process that hangs costs time before that is seen: a quarter of an hour where it keeps the blobs of many ([`STORE_SILENCE`]), three minutes where it
    /// has one ([`LONGEST`]). In all it is about half an hour at the worst, and what is found is told at once, for the player may not wait for the end.
    #[test]
    fn the_blobs_processes_do_not_hang_for_hours() {
        let todo: Vec<usize> = (0..200).collect();
        // How a pass ends, how one by itself does, how many it has in hand: the seconds waited, those found, the order of it all.
        let goes = |pass: &str, one: &dyn Fn(usize) -> bool, hand: usize| {
            let (waited, said) = (std::cell::Cell::new(0), std::cell::RefCell::new(Vec::new()));
            let keep = |these: &[usize]| {
                said.borrow_mut().push("pass".to_owned());
                waited.set(waited.get() + if pass.starts_with("hung") { STORE_SILENCE.as_secs() } else { 0 });
                Pass { ended: Some(pass.to_owned()), in_hand: these[..hand].to_vec(), ..Pass::default() }
            };
            let alone = |n: usize| {
                said.borrow_mut().push(format!("alone {n}"));
                one(n).then(|| {
                    waited.set(waited.get() + LONGEST.as_secs());
                    format!("hung for {} s", LONGEST.as_secs())
                })
            };
            let kept = keep_blobs(&todo, keep, alone, |n, _| said.borrow_mut().push(format!("bad {n}")), |_| ());
            assert!(kept.ended.is_some());
            (waited.get() / 60, kept.aside.len(), said.into_inner())
        };
        let hung = format!("hung for {} s", STORE_SILENCE.as_secs());
        // On everything; on one after the other; on nothing that can be told; and a crash whose pipelines hang by themselves.
        let all = [goes(&hung, &|_| true, 16), goes(&hung, &|_| true, 1), goes(&hung, &|_| false, 16), goes("exit code: 0xc0000005", &|_| true, 16)];
        assert_eq!(all.each_ref().map(|(minutes, found, _)| (*minutes, *found)), [(21, 2), (33, 1), (30, 0), (21, 7)]);
        assert_eq!(all[0].2, ["pass", "alone 0", "bad 0", "alone 1", "bad 1"], "each is told as soon as it is known");
    }

    /// What ended the process that keeps the blobs, and one of its own, is written down as any other end of a process: out of
    /// the game until the next precompile, and out for good the second time.
    #[test]
    fn a_pipeline_left_out_of_the_blobs_is_written_down_as_one_that_ended_a_process() {
        let keys = ["0".repeat(32), "1".repeat(32), "2".repeat(32)];
        let [first, again, translated] = [&*keys[0], &*keys[1], &*keys[2]];
        let (out, suspects, struck, fallen) = (Mutex::new(Vec::<u8>::new()), HashSet::from([again]), Mutex::default(), fallen(&|_| None));
        // (One whose replacement was given up, and that was made as translated.)
        lock(&fallen.of).insert(2, AsTranslated { programs: "compute 1".into(), why: "hung for 180 s".into(), ended: false, made: true });
        let strikes_now = Strikes { out: &out, suspects: &suspects, struck: &struck, fallen: &fallen };
        for (n, why) in [(0, "exit code: 0xc0000005"), (1, "hung for 180 s"), (2, "exit code: 0xc0000005")] {
            set_aside(&strikes_now, &keys, n, why, Some("00000000000000aa"));
        }
        let lines = String::from_utf8(out.into_inner().unwrap()).unwrap();
        let of = "fp=00000000000000aa";
        let wanted = format!("{first} {of} exit code: 0xc0000005\n{again} {of} hung for 180 s (twice)\n{translated} {of} exit code: 0xc0000005 (as translated)\n");
        assert_eq!(lines, wanted);
        let lines = lines.lines().take(2).map(|line| format!("{line}\n")).collect::<String>();
        assert_eq!(strikes(&lines, Some("00000000000000aa")), (HashSet::from([again]), HashSet::from([first])));
        assert!(bad_listed(&lines, Some("00000000000000bb")).is_empty(), "another driver tries them again");
    }

    /// A store whose process was interrupted (the precompile stopped by Ctrl+C, its console
    /// closed) is no failure: `library-failed.txt` gets no line for it. A store that ended badly
    /// gets its translation's fingerprint and why.
    #[test]
    fn an_interrupted_store_is_not_noted_as_failed() {
        use std::os::windows::process::ExitStatusExt;
        let fp = "00000000000000aa";
        let interrupted = std::process::ExitStatus::from_raw(0xC000_013A).to_string();
        let crashed = std::process::ExitStatus::from_raw(0xC000_0005).to_string();
        assert_eq!(failed_line(fp, &interrupted), None);
        assert_eq!(failed_line(fp, &crashed), Some(format!("{fp} {crashed}")));
        assert_eq!(failed_line(fp, "hung for 180 s"), Some(format!("{fp} hung for 180 s")));
    }

    /// Only stores of this translation that ended badly count against writing the library: not
    /// an interrupted one, not another translation's, and not a bare `<fingerprint>` line of an
    /// older build, which cannot tell an interrupt from a failure.
    #[test]
    fn only_real_failures_of_this_translation_stop_the_store() {
        let (fp, other) = ("00000000000000aa", "00000000000000bb");
        let text = format!(
            "{fp} exit code: 0xc0000005\n{fp} EXIT CODE: 0XC000013A\n{fp} exit code: 0xc000013a\n{other} exit code: 0xc0000005\n{fp}\n{fp} hung for 180 s\n"
        );
        assert_eq!(store_failures(&text, fp), 2);
        assert_eq!(store_failures(&text, other), 1);
        assert_eq!(store_failures(&format!("{fp}\n{fp}\n"), fp), 0);
        // What is written for two failed stores is read back as two; for interrupts, none.
        use std::os::windows::process::ExitStatusExt;
        let ended = |code: u32| std::process::ExitStatus::from_raw(code).to_string();
        let written = |code: u32| failed_line(fp, &ended(code)).map(|l| l + "\n").unwrap_or_default();
        assert_eq!(store_failures(&(written(0xC000_0005) + &written(0xC000_0005)), fp), 2);
        assert_eq!(store_failures(&(written(0xC000_013A) + &written(0xC000_013A)), fp), 0);
    }

    /// A line of a process that was interrupted keeps no pipeline out of the precompile, with
    /// `LEONIDA_WARM_BAD_FP` or without; a crash's line does.
    #[test]
    fn an_interrupted_line_keeps_no_pipeline_out_of_the_precompile() {
        let (a, b) = ("0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210");
        let (c, d) = ("00112233445566778899aabbccddeeff", "ffeeddccbbaa99887766554433221100");
        let fp = "00000000000000aa";
        let text = format!(
            "{a} exit code: 0xc000013a\n{b} exit code: 0xc0000005\n{c} fp={fp} exit code: 0xc000013a\n{d} fp={fp} hung for 180 s\n"
        );
        for fingerprint in [None, Some(fp)] {
            let bad = bad_listed(&text, fingerprint);
            assert!(!bad.contains(a) && !bad.contains(c), "{fingerprint:?}: {bad:?}");
            assert!(bad.contains(b) && bad.contains(d), "{fingerprint:?}: {bad:?}");
        }
    }

    /// What the precompile writes in `warm-bad.txt` for a process ([`bad_line`]) reads back
    /// ([`bad_listed`]) as it was meant, with the fingerprint (`LEONIDA_WARM_BAD_FP`) or without:
    /// the line of an interrupted process keeps nothing out, the line of a crashed one keeps its
    /// pipeline out.
    #[test]
    fn what_the_precompile_writes_for_an_interrupt_keeps_nothing_out_when_read_back() {
        use std::os::windows::process::ExitStatusExt;
        let ended = |code: u32| std::process::ExitStatus::from_raw(code).to_string();
        let (a, b) = ("0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210");
        for fingerprint in [None, Some("00000000000000aa")] {
            let text = format!(
                "{}\n{}\n",
                bad_line(a, &ended(0xC000_013A), fingerprint),
                bad_line(b, &ended(0xC000_0005), fingerprint)
            );
            let bad = bad_listed(&text, fingerprint);
            assert!(!bad.contains(a), "{fingerprint:?}: {text}");
            assert!(bad.contains(b), "{fingerprint:?}: {text}");
        }
    }

    #[test]
    fn pipelines_of_one_name_are_made_once() {
        let names: std::collections::HashMap<usize, String> =
            [(1, "a"), (2, "b"), (3, "a"), (5, "b"), (6, "c")].into_iter().map(|(n, s)| (n, s.to_owned())).collect();
        // 4 has no name: kept, as by_name keeps it.
        let (kept, twins) = without_twins(&[1, 2, 3, 4, 5, 6], &names);
        assert_eq!(kept, [1, 2, 4, 6]);
        assert_eq!(twins, [(1, 3), (2, 5)]);
        assert_eq!(without_twins(&[], &names), (Vec::new(), Vec::new()));
    }

    #[test]
    fn the_used_list_must_be_long_enough_to_warm_only_it() {
        let list: String = (0..1000).map(|n| format!("{n:032x}
")).collect();
        assert!(list_holds(&list, 1000));
        assert!(!list_holds(&list, 1001));
        assert!(!list_holds("", 1));
        assert!(!list_holds("

  
", 1));
        // Never "enough" with a list of none, however small the least: one at least.
        assert!(!list_holds("", 0));
        // Off unless the switch says 1: no look at the list.
        assert!(!auto_used(&list, None));
        assert!(!auto_used(&list, Some("0")));
        assert!(auto_used(&list, Some("1")));
        assert!(!auto_used("a
b
", Some("1")));
    }

    #[test]
    fn the_slowest_known_pipelines_go_first_and_the_unknown_keep_their_order() {
        let text = "
b 1500
a 4000
b 2500
broken
c nan
d x
";
        let ms = recorded_ms(text);
        // The longest of a key's lines counts; lines that do not read are left out.
        assert_eq!(ms.get("b"), Some(&2500.0));
        assert_eq!(ms.get("a"), Some(&4000.0));
        assert!(!ms.contains_key("c") && !ms.contains_key("d") && !ms.contains_key("broken"));
        let mut items = ["x", "b", "y", "a", "z"];
        let known = slow_first(&mut items, |k| ms.get(k).copied());
        assert_eq!(known, 2);
        assert_eq!(items, ["a", "b", "x", "y", "z"]);
        assert_eq!(slow_first(&mut Vec::<&str>::new(), |_| None), 0);
    }

    #[test]
    fn learned_pipelines_are_counted_after_the_book() {
        assert_eq!(learned_counts(10, 7, &[0, 6, 7, 9]), (3, 2));
        assert_eq!(learned_counts(10, 10, &[0, 9]), (0, 0), "nothing learned");
        assert_eq!(learned_counts(0, 0, &[]), (0, 0));
    }

    #[test]
    fn rounds_are_one_unless_asked_and_at_most_five() {
        assert_eq!(rounds_from(None), 1);
        assert_eq!(rounds_from(Some("")), 1);
        assert_eq!(rounds_from(Some("0")), 1);
        assert_eq!(rounds_from(Some("many")), 1);
        assert_eq!(rounds_from(Some(" 3 ")), 3);
        assert_eq!(rounds_from(Some("99")), 5);
    }

    #[test]
    fn a_round_keeps_what_was_not_answered() {
        let answered: HashSet<usize> = [1, 3].into_iter().collect();
        let mut todo = vec![1, 2, 3, 4];
        assert_eq!(next_round(&mut todo, &answered), Round::Again);
        assert_eq!(todo, [2, 4]);
        // Nothing of what is left was answered: another pass would do the same.
        assert_eq!(next_round(&mut todo, &answered), Round::Stuck);
        assert_eq!(todo, [2, 4]);
        let all: HashSet<usize> = [2, 4].into_iter().collect();
        assert_eq!(next_round(&mut todo, &all), Round::Done);
        assert!(todo.is_empty());
    }

    #[test]
    fn a_process_that_never_began_one_is_no_pipelines_fault() {
        let rest = [4, 5, 6];
        assert_eq!(after(&rest, false, Some(5)), After::Done);
        assert_eq!(after(&[], true, None), After::Done);
        assert_eq!(after(&rest, true, Some(5)), After::Blame(1));
        assert_eq!(after(&rest, true, None), After::Again);
        // A pipeline that is not among those left (made, or another chunk's) is no one's fault.
        assert_eq!(after(&rest, true, Some(9)), After::Again);
    }

    #[test]
    fn failed_starts_count_in_a_row_and_pauses_are_bounded() {
        assert_eq!(failed_in_a_row(0, 0), 1);
        assert_eq!(failed_in_a_row(3, 0), 4);
        assert_eq!(failed_in_a_row(3, 2), 0);
        assert_eq!(pause(1), Duration::from_secs(2));
        assert_eq!(pause(3), Duration::from_secs(8));
        assert_eq!(pause(5), Duration::from_secs(30));
        assert_eq!(pause(40), Duration::from_secs(30));
    }

    #[test]
    fn the_process_that_began_a_pipeline_tells_which() {
        // The fixture child prints "made 7" then "at 8" and ends badly.
        let at = AtomicUsize::new(NO_PIPELINE);
        let process = fixture_command("exit").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let (made, ended) = collect_child_quiet_at(process, 2, Duration::from_secs(8), &at, |_, _, _| {});
        assert_eq!(made, 1);
        assert!(ended.is_some());
        assert_eq!(at.load(Ordering::Relaxed), 8);
    }

    /// A real process that ends with STATUS_CONTROL_C_EXIT, read as the precompile reads its
    /// processes (`collect_child_at`), blames no pipeline and stops the precompile; one that ends
    /// with an access violation still blames the pipeline it was at, and the chunk goes on.
    #[test]
    fn a_real_interrupted_process_blames_nothing_and_a_crashed_one_its_pipeline() {
        for (mode, code) in [("interrupt", "0xc000013a"), ("crash", "0xc0000005")] {
            for retry in [false, true] {
                let interrupted = AtomicBool::new(false);
                let (mut started, mut blamed) = (0, Vec::new());
                let stop = drive(
                    &[7, 8, 9],
                    retry,
                    &interrupted,
                    &mut Vec::new(),
                    || false,
                    |rest| {
                        started += 1;
                        if started > 1 {
                            // After a crash the chunk goes on: here the rest is made.
                            return (rest.len(), None, None);
                        }
                        // The fixture child prints "made 7" then "at 8", and ends with the mode's code.
                        let at = AtomicUsize::new(NO_PIPELINE);
                        let process = fixture_command(mode)
                            .stdin(Stdio::null())
                            .stdout(Stdio::piped())
                            .stderr(Stdio::piped())
                            .spawn()
                            .unwrap();
                        let (made, ended) =
                            collect_child_quiet_at(process, rest.len(), Duration::from_secs(8), &at, |_, _, _| {});
                        (made, ended, Some(at.load(Ordering::Relaxed)).filter(|&n| n != NO_PIPELINE))
                    },
                    |n, why| blamed.push((n, why.to_owned())),
                    |_| panic!("{mode}, retry {retry}: a pause"),
                );
                let told = interrupted.load(Ordering::Relaxed);
                if mode == "interrupt" {
                    assert_eq!((&stop, started, told), (&Drive::Stop, 1, true), "{mode}, retry {retry}");
                    assert!(blamed.is_empty(), "{mode}, retry {retry}: {blamed:?}");
                } else {
                    assert_eq!((&stop, started, told), (&Drive::Done, 2, false), "{mode}, retry {retry}");
                    assert_eq!(blamed, [(8, format!("exit code: {code}"))], "{mode}, retry {retry}");
                }
            }
        }
    }

    #[test]
    fn warm_child_fixture() {
        let Ok(mode) = std::env::var("LEONIDA_TEST_WARM_CHILD") else {
            return;
        };
        if mode == "hold" {
            std::thread::sleep(Duration::from_secs(8));
            return;
        }
        println!("\nmade 7 2.00 1");
        println!("at 8");
        std::io::stdout().flush().unwrap();
        match mode.as_str() {
            "overflow" => {
                io::stderr().write_all(&[b'x'; 8192]).unwrap();
                eprintln!();
                eprintln!("thread 'main' (36) has overflowed its stack");
            }
            "overflow-exit" => {
                eprint!("thread 'main' (36) has overflowed its stack");
                io::stderr().flush().unwrap();
                std::process::exit(7);
            }
            "overflow-partial" => {
                eprint!("thread 'main' (36) has overflowed its stack");
                io::stderr().flush().unwrap();
            }
            "overflow-success" => {
                eprintln!("thread 'main' (36) has overflowed its stack");
                return;
            }
            "success" => {
                eprintln!("compiler status: thread 'main' has overflowed its stack counter");
                return;
            }
            "exit" => std::process::exit(7),
            // How a process ends that was interrupted (STATUS_CONTROL_C_EXIT), or that crashed.
            "interrupt" => std::process::exit(0xC000_013A_u32 as i32),
            "crash" => std::process::exit(0xC000_0005_u32 as i32),
            "lost" => unanswered(NoAnswer::CardLost),
            // Several threads, as the store has them: two of three are not done when it crashes.
            "in-hand" => {
                println!("at 9\nat 10\nmade 9 1.00 1");
                std::io::stdout().flush().unwrap();
                std::process::exit(0xC000_0005_u32 as i32)
            }
            "no-memory" => unanswered(NoAnswer::NoMemory),
            // Rust's own end where an allocation fails.
            "allocation" => {
                eprintln!("memory allocation of 1048576 bytes failed");
                std::process::exit(0xC000_0409_u32 as i32)
            }
            "inherited" => {
                #[expect(
                    clippy::zombie_processes,
                    reason = "the fixture must exit while the short-lived helper still owns stderr"
                )]
                let _helper = fixture_command("hold")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::inherit())
                    .spawn()
                    .unwrap();
                return;
            }
            _ => {}
        }
        // Simulate a process whose remaining threads stay alive after the diagnostic.
        loop {
            std::thread::park();
        }
    }

    /// The precompile's processes do not clean the shader cache: the process that starts them holds
    /// its folder (`LEONIDA_CACHE_CLEANUP=0` in their environment, store or not).
    #[test]
    fn the_precompile_processes_leave_the_shader_cache_alone() {
        for store in [false, true] {
            let command = child_command(PathBuf::from("leonida.exe"), "1,2", store);
            let set: Vec<_> = command.get_envs().filter(|(name, _)| *name == "LEONIDA_CACHE_CLEANUP").collect();
            assert_eq!(set, [(std::ffi::OsStr::new("LEONIDA_CACHE_CLEANUP"), Some(std::ffi::OsStr::new("0")))], "store {store}");
            // A compiler fault ends the process, and so names its pipeline.
            let unguarded = command.get_envs().any(|(name, value)| name == "LEONIDA_COMPILER_GUARD" && value == Some("0".as_ref()));
            assert!(unguarded, "store {store}");
        }
    }

    fn fixture_command(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "warm::tests::warm_child_fixture", "--nocapture"])
            .env("LEONIDA_TEST_WARM_CHILD", mode);
        command
    }

    fn run_fixture(mode: &str, quiet_limit: Duration) -> (usize, Option<String>) {
        let process = fixture_command(mode)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut reported = Vec::new();
        let result = collect_child(process, 2, quiet_limit, |n, ms, there| {
            reported.push((n, ms, there));
        });
        assert_eq!(reported, [(7, 2.0, true)]);
        result
    }

    #[test]
    fn reports_stack_overflow_before_waiting_for_the_timeout() {
        let quiet_limit = Duration::from_secs(8);
        let started = Instant::now();
        assert_eq!(
            run_fixture("overflow", quiet_limit),
            (1, Some("compiler process stack overflow".into()))
        );
        assert!(started.elapsed() < quiet_limit, "the watchdog had to stop the child");
    }

    #[test]
    fn reads_the_final_diagnostic_when_the_child_exits() {
        assert_eq!(
            run_fixture("overflow-exit", Duration::from_secs(8)),
            (1, Some("compiler process stack overflow".into()))
        );
    }

    #[test]
    fn reads_the_final_diagnostic_after_stopping_a_child() {
        assert_eq!(
            run_fixture("overflow-partial", Duration::from_secs(2)),
            (1, Some("compiler process stack overflow".into()))
        );
    }

    #[test]
    fn keeps_a_successful_exit_with_a_matching_stderr_line() {
        let mut process = fixture_command("overflow-success")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        assert!(process.wait().unwrap().success());
        let mut reported = Vec::new();
        let result = collect_child(process, 2, Duration::from_secs(8), |n, ms, there| {
            reported.push((n, ms, there));
        });
        assert_eq!(reported, [(7, 2.0, true)]);
        assert_eq!(result, (2, None));
    }

    #[test]
    fn a_process_that_takes_the_pcs_memory_is_ended_and_none_that_works() {
        const GB: u64 = 1 << 30;
        let away = |own: f64, free: u64, commit: u64| runs_away((own * GB as f64) as u64, free * GB, commit * GB);
        // As on any PC, and on one that is short of memory for other reasons.
        assert!(!away(0.6, 20, 30) && !away(2.9, 0, 0));
        assert!(!away(5.9, 2, 2) && away(6.0, 20, 30));
        assert!(away(3.0, 1, 30) && away(3.0, 20, 1));
        // What it goes by is known of a process of ours.
        let mut process = fixture_command("quiet").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let (own, free, commit) = memory_of(&process).unwrap();
        let _ = process.kill();
        let _ = process.wait();
        assert!((1..GB).contains(&own) && free > 0 && commit > 0, "{own} {free} {commit}");
    }

    /// A process whose card is lost, or that finds no memory, ends in a way the one that waits for it knows.
    #[test]
    fn a_process_that_cannot_answer_says_why_by_its_end() {
        for (mode, of) in [("lost", NoAnswer::CardLost), ("no-memory", NoAnswer::NoMemory)] {
            let (made, why) = run_fixture(mode, Duration::from_secs(20));
            let why = why.expect("it ended badly");
            assert_eq!((made, NoAnswer::ended(&why)), (1, Some(of)), "{mode}: {why}");
        }
    }

    /// Rust's word for a failed allocation is believed only where the PC had little memory, as a driver's is: one that asked for a senseless amount has the
    /// pipeline to blame.
    #[test]
    fn a_failed_allocation_is_want_of_memory_only_where_the_pc_had_little() {
        let status = "exit code: 0xc0000409";
        let of = |says, short| NoAnswer::ended(&end_of(status, says, || short));
        assert_eq!([of(true, true), of(true, false), of(false, true)], [Some(NoAnswer::NoMemory), None, None]);
        assert_eq!(end_of(status, true, || false), status, "as any other end");
    }

    #[test]
    fn silent_child_still_times_out() {
        assert_eq!(
            run_fixture("quiet", Duration::from_secs(2)),
            (1, Some("hung for 2 s".into()))
        );
    }

    #[test]
    fn a_child_past_its_deadline_is_ended() {
        let process = fixture_command("quiet").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let (at, begun) = (super::AtomicUsize::new(super::NO_PIPELINE), super::Mutex::default());
        let deadline = Some(super::awake() + 2.0);
        let watch = super::Watch { quiet_limit: Duration::from_secs(60), deadline, grows: true, at: &at, begun: &begun };
        let result = super::collect_child_at(process, 2, &watch, |_, _, _| {});
        assert_eq!(result, (1, Some(super::PAST_ITS_TIME.into())));
    }

    #[test]
    fn times_out_while_the_progress_callback_is_waiting() {
        use std::{ffi::c_void, os::windows::io::AsHandle};

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        }
        let process = fixture_command("quiet")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let handle = process.as_handle().try_clone_to_owned().unwrap();
        let result = collect_child(process, 2, Duration::from_secs(2), |_, _, _| {
            // SAFETY: the owned process handle remains valid throughout the wait.
            assert_eq!(unsafe { WaitForSingleObject(handle.as_raw_handle(), 5000) }, 0);
        });
        assert_eq!(result, (1, Some("hung for 2 s".into())));
    }

    #[test]
    fn keeps_status_for_ordinary_child_exits() {
        use std::os::windows::process::ExitStatusExt;

        let quiet_limit = Duration::from_secs(8);
        assert_eq!(run_fixture("success", quiet_limit), (2, None));
        let expected = std::process::ExitStatus::from_raw(7).to_string();
        assert_eq!(run_fixture("exit", quiet_limit), (1, Some(expected)));
    }

    /// Leonida (this base): a process the precompile started ends with the precompile's process, however that
    /// one ends (a closed console, a crash, a stop of the launcher's): its job ends it when its last handle is
    /// closed. Here the handle is dropped while the process still holds (8 s); Windows ends it with exit code 0,
    /// so what tells is that it ends at once.
    #[test]
    fn a_process_in_the_job_ends_when_the_job_is_closed() {
        let job = Job::new().expect("a job");
        let mut process = fixture_command("hold").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        assert!(job.take(&process), "the process put in the job");
        assert!(process.try_wait().unwrap().is_none(), "the fixture holds 8 s");
        let closed = Instant::now();
        drop(job);
        while process.try_wait().unwrap().is_none() {
            assert!(closed.elapsed() < Duration::from_secs(5), "the process outlived its job");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The tests that set or read whether a precompile was interrupted (a process-wide flag) run one at a time.
    pub(crate) static INTERRUPT_TESTS: Mutex<()> = Mutex::new(());

    /// Leonida (this base): whether the last precompile of this process was interrupted, for the first start's
    /// note (`first_start::note_after`): set by an interrupt, cleared by the next precompile.
    #[test]
    fn an_interrupt_is_told_to_the_first_start() {
        let _serial = INTERRUPT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        note_interrupted(true);
        assert!(was_interrupted());
        note_interrupted(false);
        assert!(!was_interrupted());
    }

    /// Leonida (this base): a store that was interrupted is told to the first start too, which then notes neither
    /// done nor failed; one that failed is noted in `library-failed.txt` and is no interrupt.
    #[test]
    fn an_interrupted_store_is_told_to_the_first_start() {
        let _serial = INTERRUPT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        note_interrupted(false);
        assert_eq!(after_store("00000000000000aa", "exit code: 0xc0000005"), Some("00000000000000aa exit code: 0xc0000005".to_owned()));
        assert!(!was_interrupted());
        // A lost card is no failure of the store, and no interrupt.
        assert_eq!(after_store("00000000000000aa", "exit code: 0x887a0005"), None);
        assert!(!was_interrupted());
        // But want of memory counts, however it shows: the step is given up after the second time, or a small PC would come back to it at every start.
        for why in [code(NoAnswer::NoMemory.code()).unwrap(), "could not start: The paging file is too small. (os error 1455)".to_owned()] {
            assert_eq!(after_store("00000000000000aa", &why), Some(format!("00000000000000aa {why}")));
        }
        assert!(!was_interrupted());
        assert_eq!(after_store("00000000000000aa", "exit code: 0xc000013a"), None);
        assert!(was_interrupted());
        note_interrupted(false);
    }

    /// Leonida (this base): after the game appended N records to the list (pipelines it learned), the next
    /// precompile plans exactly those N: the earlier ones keep their keys and their marks.
    #[test]
    fn only_the_pipelines_not_made_yet_are_planned() {
        let keys: Vec<String> = ["k0", "k1", "k2"].map(str::to_owned).to_vec();
        let done: HashSet<&str> = HashSet::from(["k0", "k1", "k2"]);
        let none = HashSet::new();
        assert!(planned(&keys, &done, &none, &none, &none, false, false).is_empty());
        let learned: Vec<String> = keys.iter().cloned().chain(["k3", "k4", "k5"].map(str::to_owned)).collect();
        assert_eq!(planned(&learned, &done, &none, &none, &none, false, false), [3, 4, 5]);
        // `--again`: every one; a pipeline in `warm-bad.txt`: never.
        assert_eq!(planned(&learned, &done, &none, &none, &none, true, false), [0, 1, 2, 3, 4, 5]);
        assert_eq!(planned(&learned, &done, &HashSet::from(["k4"]), &none, &none, false, false), [3, 5]);
        // Leonida (this base): a pipeline that ended a process once (unmarked in `warm-bad.txt`) is made again, with `--used`
        // too where earlier runs never drew with it; and marked made as well, for it may have ended the process that kept its
        // blob, and only another try lets it out of the list. Nor does its name do for it.
        let doubted = HashSet::from(["k4", "k1"]);
        assert_eq!(planned(&learned, &done, &none, &doubted, &none, false, false), [1, 3, 4, 5]);
        assert_eq!(planned(&learned, &done, &none, &doubted, &HashSet::from(["k5"]), false, true), [5, 1, 4]);
        assert_eq!(["k1", "k2"].map(|key| goes_by_name(key, &doubted, None)), [false, true]);
        assert_eq!(planned(&learned, &done, &none, &none, &HashSet::from(["k5"]), false, true), [5]);
    }

    /// Leonida (this base): the marks are not trusted without blobs in this device's blobs folder (deleted): every
    /// pipeline is looked at again. With blobs there (a precompile interrupted before its store), they are: only what
    /// is left is planned.
    #[test]
    fn the_marks_need_this_devices_blobs() {
        assert!(!again_now(false, Some(true)));
        assert!(again_now(false, Some(false)));
        assert!(again_now(true, Some(true)));
        let keys: Vec<String> = ["a", "b", "c"].map(str::to_owned).into();
        let done: HashSet<&str> = ["a", "b"].into();
        let none = HashSet::new();
        assert_eq!(
            planned(
                &keys,
                &done,
                &none,
                &none,
                &none,
                again_now(false, Some(true)),
                false
            ),
            vec![2]
        );
    }

    /// Leonida (this base): a precompile that left pipelines unmade, or that the store did not keep, ends with an
    /// error (the first start notes a failure); one that made and kept them all ends well. The store's count: none
    /// without a blobs folder to keep them in, all of them when it did not end well.
    #[test]
    fn a_precompile_that_left_pipelines_unmade_or_unkept_ends_with_an_error() {
        assert!(ended(0, 0).is_ok());
        assert!(ended(4, 0).is_err(), "workers stopped with pipelines left");
        assert!(ended(0, 3).is_err(), "the store did not keep them all");
        assert_eq!(unkept(10, 10, true, true, false), 0);
        assert_eq!(unkept(10, 7, true, true, false), 3);
        assert_eq!(
            unkept(10, 0, true, false, false),
            0,
            "no blobs folder to keep them in"
        );
        assert_eq!(unkept(10, 4, false, true, false), 10, "it did not end well");
        assert_eq!(
            unkept(10, 0, false, false, false),
            10,
            "it did not end well"
        );
    }

    /// Issue 4010 (an RTX 5090, 100,265 of 100,273 kept, the 8 others refused by the host at every start): what the host
    /// refuses fails no precompile; one more that was not kept still does, and so does a store that did not end well.
    #[test]
    fn what_the_host_refuses_fails_no_precompile() {
        let left = |of, refused, kept, well| unkept(to_keep(of, refused, well), kept, well, true, false);
        assert!(ended(0, left(100_273, 8, 100_265, true)).is_ok());
        assert_eq!(left(100_273, 7, 100_265, true), 1);
        assert_eq!(left(100_273, 0, 100_265, true), 8);
        assert_eq!(left(100_273, 8, 100_265, false), 100_273);
    }

    /// Leonida (this base, review A4 m1): with `LEONIDA_WARM_DONE_ALL=1` a pipeline with no host pipeline is marked
    /// made, as Mandy's switch does, and goes to the store, which keeps only a host pipeline's blob: what the store
    /// did not keep then fails no precompile (every first start was noted as failed, and gave up after two). A store
    /// that did not end well still counts all of them, and so do pipelines left unmade.
    #[test]
    fn with_done_all_what_the_store_did_not_keep_fails_no_precompile() {
        assert_eq!(
            unkept(10, 7, true, true, true),
            0,
            "pipelines with no host pipeline, marked made by the switch"
        );
        assert!(ended(0, unkept(10, 7, true, true, true)).is_ok());
        assert_eq!(unkept(10, 7, false, true, true), 10, "it did not end well");
        assert!(
            ended(2, unkept(10, 10, true, true, true)).is_err(),
            "pipelines left unmade"
        );
        assert_eq!(
            unkept(10, 7, true, true, false),
            3,
            "without the switch, as before"
        );
    }

    /// Leonida (this base): with no blobs folder at all (no adapter or driver
    /// identity) the marks are trusted, as Mandy's always were: nothing is ever kept there, so forcing every pipeline
    /// again made each precompile compile the whole list.
    #[test]
    fn with_no_blobs_folder_the_marks_are_trusted() {
        assert!(!again_now(false, None));
        assert!(again_now(true, None));
        let keys: Vec<String> = ["a", "b", "c"].map(str::to_owned).into();
        let done: HashSet<&str> = ["a", "b"].into();
        let none = HashSet::new();
        assert_eq!(
            planned(&keys, &done, &none, &none, &none, again_now(false, None), false),
            vec![2]
        );
    }

    /// Leonida (this base): a process that does not start is no pipeline's fault, the retry switch on or off: none is
    /// blamed (`warm-bad.txt` is left as it is), it is tried again after a pause, and the worker stops after `STARTS`
    /// in a row (as Mandy: a spawn that failed marked nothing and blamed nothing).
    #[test]
    fn a_process_that_does_not_start_blames_no_pipeline() {
        let dir =
            std::env::temp_dir().join(format!("leonida-warm-no-start-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad_file = dir.join("warm-bad.txt");
        std::fs::write(&bad_file, "").unwrap();
        let keys: Vec<String> = (0..4).map(|n| format!("{n:032}")).collect();
        let out = Mutex::new(
            std::fs::OpenOptions::new()
                .append(true)
                .open(&bad_file)
                .unwrap(),
        );
        let (answered, state) = (Mutex::new(HashSet::new()), Mutex::new((Vec::new(), 0, 0)));
        let (none, struck) = (HashSet::new(), Mutex::new(HashSet::new()));
        let fallen = fallen(&|_| None);
        let strikes_now = Strikes { out: &out, suspects: &none, struck: &struck, fallen: &fallen };
        let blame = blamer(&keys, &strikes_now, None, &answered, &state);
        for retry in [false, true] {
            let (mut tries, mut waits) = (0, 0);
            let ended = drive(
                &[1, 2, 3],
                retry,
                &AtomicBool::new(false),
                &mut Vec::new(),
                || false,
                |_| {
                    tries += 1;
                    not_started(io::Error::other("the commit limit is reached"))
                },
                &blame,
                |_| waits += 1,
            );
            assert_eq!(ended, Drive::Stop, "retry={retry}");
            assert_eq!((tries, waits), (STARTS, STARTS - 1), "retry={retry}");
            assert_eq!(
                std::fs::read_to_string(&bad_file).unwrap(),
                "",
                "retry={retry}: warm-bad.txt unchanged"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base): a pipeline that ended its process is said, written to `warm-bad.txt` (with the mark of a
    /// second end when an earlier precompile had it end a process already), answered and counted, as [`run`]'s
    /// workers do ([`blamer`]).
    #[test]
    fn a_pipeline_that_ended_its_process_is_marked_the_second_time() {
        let keys: Vec<String> = ["k0", "k1", "k2"].map(str::to_owned).into();
        let out = Mutex::new(Vec::<u8>::new());
        let suspects = HashSet::from(["k2"]);
        let struck = Mutex::new(HashSet::new());
        let fallen = fallen(&|_| None);
        let strikes_now = Strikes { out: &out, suspects: &suspects, struck: &struck, fallen: &fallen };
        let (answered, state) = (Mutex::new(HashSet::new()), Mutex::new((Vec::new(), 0, 0)));
        let blame = blamer(&keys, &strikes_now, None, &answered, &state);
        blame(1, "exit code: 0xffffffff");
        blame(2, "exit code: 0xc0000005");
        drop(blame);
        let written = String::from_utf8(out.into_inner().unwrap()).unwrap();
        assert_eq!(written, "k1 exit code: 0xffffffff\nk2 exit code: 0xc0000005 (twice)\n");
        assert_eq!(answered.into_inner().unwrap(), HashSet::from([1, 2]));
        assert_eq!(struck.into_inner().unwrap(), HashSet::from([1, 2]));
        assert_eq!(state.into_inner().unwrap().2, 2);
        // Read back: the second out for good, the first a doubted one; the game keeps both out.
        let (out, doubted) = strikes(&written, None);
        assert_eq!((out, doubted), (HashSet::from(["k2"]), HashSet::from(["k1"])));
        assert_eq!(bad_listed(&written, None), HashSet::from(["k1", "k2"]));
    }

    /// Leonida (this base): every line an earlier build wrote (no mark) is of a first end: a doubted one, made again; a
    /// key with a marked line is out for good, whatever its other lines. Comments and an interrupt's lines are no
    /// key; under a fingerprint, another's lines are not this precompile's.
    #[test]
    fn an_earlier_builds_lines_are_suspects_and_a_marked_one_is_out() {
        let (a, b, c, d) = (
            "0123456789abcdef0123456789abcdef",
            "fedcba9876543210fedcba9876543210",
            "00112233445566778899aabbccddeeff",
            "ffeeddccbbaa99887766554433221100",
        );
        let text = format!(
            "# {d}\n{a} exit code: 0xffffffff\n{b} exit code: 0xc000013a\n{c} hung for 180 s\n{c} exit code: 0xc0000005 (twice)\n"
        );
        let (out, doubted) = strikes(&text, None);
        assert_eq!(out, HashSet::from([c]));
        assert_eq!(doubted, HashSet::from([a]));
        let (now, then) = ("00000000000000aa", "00000000000000bb");
        let text = format!("{a} fp={then} exit code: 1 (twice)\n{a} fp={now} exit code: 1\n{b} fp={now} exit code: 1 (twice)\n");
        let (out, doubted) = strikes(&text, Some(now));
        assert_eq!((out, doubted), (HashSet::from([b]), HashSet::from([a])));
    }

    /// The pipelines `warm-bad.txt` keeps out are named by their shaders, a line each: their stages, the learned list's
    /// and a masked twin's too, with the last reason noted; those of another driver are not, and past twenty they are
    /// counted.
    #[test]
    fn the_pipelines_kept_out_are_named_by_their_shaders() {
        let dir = strikes_dir("said");
        // A record: its length, its key, its stages (number, hash of 32 bytes, a masked one's row), no graphics state.
        let record = |key: u8, stages: &[(u8, u8)]| {
            let mut entry = vec![key; 16];
            entry.push(stages.len() as u8);
            for &(stage, hash) in stages {
                entry.push(stage);
                entry.extend([hash; 32]);
                if stage & 0x80 != 0 {
                    entry.extend(u32::MAX.to_le_bytes());
                }
            }
            entry.push(0);
            [&(entry.len() as u32).to_le_bytes()[..], &entry].concat()
        };
        let key = |k: u8| format!("{k:02x}").repeat(16);
        let mut book: Vec<u8> = (1..=25).flat_map(|k| record(k, &[(5, k)])).collect();
        book.extend(record(0xb0, &[(0, 0x11), (0x81, 0x22)]));
        std::fs::write(dir.join("known-pipelines.bin"), book).unwrap();
        std::fs::write(dir.join("learned-pipelines.bin"), record(0xb1, &[(7, 0x33)])).unwrap();
        let (now, then) = ("00000000000000aa", "00000000000000bb");
        let (a, b, gone, other) = (key(0xb0), key(0xb1), key(0xb2), key(1));
        let text = format!(
            "{a} fp={now} exit code: 1\n{b} fp={now} hung for 180 s\n{a} fp={now} exit code: 1 (twice)\n{gone} fp={now} x\n{other} fp={then} x\n"
        );
        std::fs::write(dir.join(known::BAD_FILE), text).unwrap();
        let these = HashSet::from([a.as_str(), &b, &gone, &other]);
        assert_eq!(
            bad_said(&dir, &these, Some(now)),
            [
                format!("  bad: vertex 1111111111111111 pixel 2222222222222222 (pipeline {a}): exit code: 1 (twice)"),
                format!("  bad: mesh 3333333333333333 (pipeline {b}): hung for 180 s"),
                format!("  bad: shaders not known: not in the lists any more (pipeline {gone}): x"),
            ]
        );
        assert!(bad_said(&dir, &HashSet::new(), Some(now)).is_empty());
        let keys: Vec<String> = (1..=25).map(key).collect();
        std::fs::write(dir.join(known::BAD_FILE), keys.iter().map(|k| format!("{k} x\n")).collect::<String>()).unwrap();
        let said = bad_said(&dir, &keys.iter().map(String::as_str).collect(), Some(now));
        assert_eq!(said.len(), 21);
        assert_eq!(said[19], format!("  bad: compute 1414141414141414 (pipeline {}): x", key(20)));
        assert_eq!(said[20], "  and 5 more (warm-bad.txt)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A pipeline put out for good by a version that did not note under which driver and translation (up to 2.1.4)
    /// is kept out of the game until the next precompile has tried it once more, and loses its lines once it is made;
    /// put out for good again, it is under the driver and translation of now only.
    #[test]
    fn a_pipeline_put_out_by_an_earlier_version_gets_one_more_try() {
        let (a, b) = ("0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210");
        let (now, later) = ("00000000000000aa", "00000000000000bb");
        let text = format!("{a} exit code: 3\n{a} exit code: 3 (twice)\n{b} exit code: 0xc0000005\n{b} exit code: 0xc0000005 (twice)\n");
        assert_eq!(strikes(&text, Some(now)), (HashSet::new(), HashSet::from([a, b])));
        assert_eq!(bad_listed(&text, Some(now)), HashSet::from([a, b]), "kept out of the game meanwhile");
        // `a` is made, `b` ends its process again.
        let left = bad_left(&text, Some(now), |key| key != a);
        assert!(!left.contains(a) && left.contains(b), "{left}");
        let left = format!("{left}{}\n", bad_line(b, &format!("exit code: 0xc0000005 {}", known::TWICE), Some(now)));
        assert_eq!(strikes(&left, Some(now)), (HashSet::from([b]), HashSet::new()));
        assert_eq!(strikes(&left, Some(later)), (HashSet::new(), HashSet::from([b])), "a new driver: tried again");
        // The switch off: as before.
        assert_eq!(strikes(&text, None), (HashSet::from([a, b]), HashSet::new()));
    }

    /// Leonida (this base): after a precompile `warm-bad.txt` loses the lines of a first end of the pipelines it made
    /// or no longer knows; a line of a second end stays whatever, and so do comments and another fingerprint's lines.
    #[test]
    fn a_suspect_made_again_leaves_warm_bad() {
        let text = "aa exit code: 0xffffffff\n# kept\nbb hung for 180 s\ncc exit code: 1 (twice)\ndd exit code: 1\n";
        let left = bad_left(text, None, |key| key != "aa" && key != "cc");
        assert_eq!(left, "# kept\nbb hung for 180 s\ncc exit code: 1 (twice)\ndd exit code: 1\n");
        let (now, then) = ("00000000000000aa", "00000000000000bb");
        let k = "0123456789abcdef0123456789abcdef";
        let text = format!("{k} fp={then} exit code: 1\n{k} fp={now} exit code: 1\n");
        assert_eq!(bad_left(&text, Some(now), |_| false), format!("{k} fp={then} exit code: 1\n"));
        // On disk ([`tidy_bad`]): the made one goes, an unknown one too, the marked one stays.
        let dir = strikes_dir("tidy");
        let bad = dir.join(known::BAD_FILE);
        let keys: Vec<String> = ["k0", "k1", "k2"].map(str::to_owned).into();
        std::fs::write(&bad, "k0 exit code: 1\nk1 exit code: 1 (twice)\nk2 exit code: 1\nk9 exit code: 1\n").unwrap();
        let known: HashSet<&str> = keys.iter().map(String::as_str).collect();
        tidy_bad(&bad, None, &known, &HashSet::from(["k0", "k1"]));
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "k1 exit code: 1 (twice)\nk2 exit code: 1\n");
        // Nothing to clear: left as it is.
        tidy_bad(&bad, None, &known, &HashSet::new());
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "k1 exit code: 1 (twice)\nk2 exit code: 1\n");
        assert!(!dir.join("warm-bad.txt.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base, review M1/M2): a precompile clears what it answered (not what is only marked made: that may be a
    /// mark of before it ended the process that kept its blob), never a pipeline that ended a
    /// process in it, even one marked made before (`--again`, or the blobs folder gone). Were its own strikes cleared,
    /// none would ever reach a second end, and the game would make a real crash of the compiler.
    #[test]
    fn a_precompile_never_clears_what_it_struck() {
        let struck = HashSet::from(["s", "x"]);
        let cleared = cleared(["a", "s"], &struck);
        assert_eq!(cleared, HashSet::from(["a"]));
    }

    /// Leonida (this base, review minors): at its end a precompile takes out of `warm-bad.txt` the first-end lines of
    /// what it answered (k0), never of what ended a process in it (k1: answered too,
    /// and marked made by an earlier precompile), nor of what it did not answer (k3; k2, marked made before: this precompile was stopped before it tried it), nor of a learned pipeline while
    /// the learned list is left out (k9: nothing made it); an unknown one (k8) goes. It gives what ended a process.
    #[test]
    fn a_precompile_settles_its_strikes_in_warm_bad() {
        let dir = strikes_dir("settle");
        let bad = dir.join(known::BAD_FILE);
        let keys: Vec<String> = ["k0", "k1", "k2", "k3"].map(str::to_owned).into();
        let learned_out = vec!["k9".to_owned()];
        std::fs::write(
            &bad,
            "k0 exit code: 1\nk1 exit code: 1\nk2 exit code: 1\nk3 exit code: 1\nk8 exit code: 1\nk9 exit code: 1\nk1 exit code: 0xc0000005 (twice)\n",
        )
        .unwrap();
        let (answered, struck) = (HashSet::from([0, 1]), HashSet::from([1]));
        let struck = settle_strikes(&bad, None, &keys, &learned_out, &answered, &struck);
        assert_eq!(struck, HashSet::from(["k1"]));
        assert_eq!(
            std::fs::read_to_string(&bad).unwrap(),
            "k1 exit code: 1\nk2 exit code: 1\nk3 exit code: 1\nk9 exit code: 1\nk1 exit code: 0xc0000005 (twice)\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base, review minor): a blank line of `warm-bad.txt`, or one that begins with a space, names no
    /// pipeline: no doubted one, nothing kept out.
    #[test]
    fn a_blank_line_names_no_pipeline() {
        let text = "\n \n k1 exit code: 1\nk2 exit code: 1\n";
        assert_eq!(strikes(text, None), (HashSet::new(), HashSet::from(["k2"])));
        assert_eq!(bad_listed(text, None), HashSet::from(["k2"]));
    }

    /// [`super::strikes`] of a file whose pipelines run no replacement: those out for good, and the suspects.
    fn strikes<'a>(text: &'a str, fingerprint: Option<&str>) -> (HashSet<&'a str>, HashSet<&'a str>) {
        let listed = strikes_of(fallback::read(text, fingerprint), &Default::default(), true);
        assert!(listed.translated.is_empty());
        (listed.out, listed.doubted)
    }

    /// No replacement given up yet, `programs` the replaced programs of a pipeline.
    fn fallen<'a>(programs: &'a (dyn Fn(&str) -> Option<String> + Sync)) -> Fallen<'a> {
        Fallen { on: true, programs, of: Mutex::default(), todo: Mutex::default() }
    }

    /// One precompile over `warm-bad.txt` (`bad`): each of `ends` ended its process (why), then those whose replacement is
    /// given up are made as translated, or end theirs again when `translation` says why. Pipelines `k0` and `k1` run a
    /// replaced program, `k2` none.
    fn precompile_over(bad: &Path, on: bool, ends: &[(usize, &str)], translation: Option<&str>) -> Vec<usize> {
        let fp = Some("00000000000000aa");
        let keys: Vec<String> = (0..3).map(|n| format!("{n:032x}")).collect();
        let programs = |key: &str| (key != keys[2]).then(|| "compute 0123456789abcdef".to_owned());
        let replaced = keys.iter().filter_map(|key| Some((key.clone(), programs(key)?))).collect();
        let text = std::fs::read_to_string(bad).unwrap_or_default();
        let listed = strikes_of(fallback::read(&text, fp), &replaced, on);
        let out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(bad).unwrap());
        let of = keys.iter().enumerate().filter_map(|(n, key)| Some((n, listed.translated.get(key.as_str())?.clone())));
        let fallen = Fallen { on, programs: &programs, of: Mutex::new(of.collect()), todo: Mutex::default() };
        let struck = Mutex::new(HashSet::new());
        let (answered, state) = (Mutex::new(HashSet::new()), Mutex::new((Vec::new(), 0, 0)));
        let strikes_now = Strikes { out: &out, suspects: &listed.doubted, struck: &struck, fallen: &fallen };
        let blame = blamer(&keys, &strikes_now, fp, &answered, &state);
        // As planned: those given up before are made as translated from the start.
        let mut tried: Vec<usize> = lock(&fallen.of).iter().filter(|(_, of)| !of.made).map(|(&n, _)| n).collect();
        for &(n, why) in ends {
            blame(n, why);
        }
        tried.append(&mut lock(&fallen.todo));
        for &n in &tried {
            match translation {
                Some(why) => blame(n, why),
                None => {
                    lock(&answered).insert(n);
                    strikes_now.answered(&keys, n, 2, fp);
                }
            }
        }
        drop(blame);
        let mut struck = lock(&struck).clone();
        struck.extend(lock(&fallen.of).iter().filter(|(_, of)| !of.made).map(|(&n, _)| n));
        settle_strikes(bad, fp, &keys, &[], &lock(&answered), &struck);
        assert!(lock(&fallen.todo).is_empty());
        tried
    }

    /// How `k0`, `k1` and `k2` stand after it, as the next precompile and the game read `bad`.
    fn stand(bad: &Path, on: bool) -> [Option<Standing>; 3] {
        let text = std::fs::read_to_string(bad).unwrap();
        let ends = fallback::read(&text, Some("00000000000000aa"));
        [0, 1, 2].map(|n| Some(ends.get(format!("{n:032x}").as_str())?.standing(n != 2, on)))
    }

    const HUNG: &str = "hung for 180 s";
    const CRASHED: &str = "exit code: 0xc0000005";
    const MADE_SO: Option<Standing> = Some(Standing::Translated { proven: true });
    const TO_MAKE_SO: Option<Standing> = Some(Standing::Translated { proven: false });

    /// A pipeline whose replacement the driver's compiler does not come back from, or crashes on twice, is made as
    /// translated in the same precompile, and is the game's from then on. Nothing changes for the others: not for one of
    /// the same program that is not listed, nor for one without a replacement.
    #[test]
    fn a_replacement_given_up_is_made_as_translated_in_the_same_precompile() {
        let dir = strikes_dir("fallen");
        let bad = dir.join(known::BAD_FILE);
        assert_eq!(precompile_over(&bad, true, &[(0, HUNG), (2, HUNG)], None), [0]);
        assert_eq!(stand(&bad, true), [MADE_SO, None, Some(Standing::Doubted)]);
        let line = std::fs::read_to_string(&bad).unwrap();
        assert!(line.contains(&format!("{:032x} fp=00000000000000aa hung for 180 s (made as translated)\n", 0)), "{line}");
        // The next one makes the doubted one alone again; the other stays as it is.
        assert_eq!(precompile_over(&bad, true, &[(2, HUNG)], None), [0; 0]);
        assert_eq!(stand(&bad, true), [MADE_SO, None, Some(Standing::Out)]);

        // Ended with an exit code: it may have been ended from outside, so its replacement gets a second try.
        std::fs::remove_file(&bad).unwrap();
        assert_eq!(precompile_over(&bad, true, &[(1, CRASHED)], None), [0; 0]);
        assert_eq!(stand(&bad, true)[1], Some(Standing::Doubted));
        assert_eq!(precompile_over(&bad, true, &[(1, CRASHED)], None), [1]);
        assert_eq!(stand(&bad, true)[1], MADE_SO);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What 2.2.1 left (`(twice)`): the next precompile makes it as translated, without the replacement again.
    #[test]
    fn a_pipeline_already_out_for_its_replacement_is_made_as_translated_by_the_next_precompile() {
        let dir = strikes_dir("fallen-before");
        let bad = dir.join(known::BAD_FILE);
        let lines = |n: u8| format!("{n:032x} fp=00000000000000aa hung for 180 s\n{n:032x} fp=00000000000000aa hung for 180 s (twice)\n");
        std::fs::write(&bad, lines(0) + &lines(2)).unwrap();
        assert_eq!(stand(&bad, true), [TO_MAKE_SO, None, Some(Standing::Out)]);
        assert_eq!(stand(&bad, false), [Some(Standing::Out), None, Some(Standing::Out)], "switched off: as before");
        assert_eq!(precompile_over(&bad, false, &[], None), [0; 0]);
        assert_eq!(precompile_over(&bad, true, &[], None), [0]);
        assert_eq!(stand(&bad, true), [MADE_SO, None, Some(Standing::Out)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The translation ends its process too: not in the game, tried once more by the next precompile, then out for good
    /// and planned by none.
    #[test]
    fn a_translation_that_ends_its_process_too_is_out_after_its_second_end() {
        let dir = strikes_dir("fallen-twice");
        let bad = dir.join(known::BAD_FILE);
        assert_eq!(precompile_over(&bad, true, &[(0, HUNG)], Some(HUNG)), [0]);
        assert_eq!(stand(&bad, true)[0], TO_MAKE_SO);
        assert_eq!(precompile_over(&bad, true, &[], Some(CRASHED)), [0]);
        assert_eq!(stand(&bad, true)[0], Some(Standing::Out));
        let before = std::fs::read_to_string(&bad).unwrap();
        assert_eq!(precompile_over(&bad, true, &[], Some(HUNG)), [0; 0], "no precompile makes it again");
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), before);
        // One that comes to no pipeline counts as an end, so that it is not made at every start.
        let of = &mut AsTranslated { programs: String::new(), why: HUNG.into(), ended: false, made: false };
        assert_eq!(of.ended_too("no host pipeline"), "no host pipeline (as translated)");
        assert_eq!(of.ended_too("no host pipeline"), "no host pipeline (as translated) (twice)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An empty folder of its own for a test of two strikes.
    fn strikes_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("leonida-warm-strikes-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Leonida (this base): after the store, the pipelines it kept are marked once (a second store adds no line);
    /// a store that did not start, or was interrupted, writes no `library-failed.txt` line (two of those switch the
    /// blob step off); one that failed writes one.
    #[test]
    fn the_store_marks_once_and_notes_only_its_failures() {
        let _serial = INTERRUPT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let dir =
            std::env::temp_dir().join(format!("leonida-warm-store-end-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let keys: Vec<String> = ["a", "b", "c"].map(str::to_owned).into();
        assert!(store_ended(&dir, "fp", "m", &keys, &[0, 1], None));
        assert!(store_ended(&dir, "fp", "m", &keys, &[0, 1, 2], None));
        assert_eq!(
            std::fs::read_to_string(dir.join("warm-done.txt")).unwrap(),
            "m a\nm b\nm c\n"
        );
        let failed = dir.join("library-failed.txt");
        let not_started = not_started(io::Error::other("no such file")).1.unwrap();
        assert!(!store_ended(
            &dir,
            "fp",
            "m",
            &keys,
            &[],
            Some(&not_started)
        ));
        assert!(!store_ended(
            &dir,
            "fp",
            "m",
            &keys,
            &[],
            Some("exit code: 0xc000013a")
        ));
        assert!(
            !failed.exists(),
            "no failure noted for a store that did not start or was interrupted"
        );
        note_interrupted(false);
        assert!(!store_ended(
            &dir,
            "fp",
            "m",
            &keys,
            &[],
            Some("exit code: 0xc0000005")
        ));
        assert_eq!(
            store_failures(&std::fs::read_to_string(&failed).unwrap(), "fp"),
            1
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The store said its blobs kept when they were handed to the thread that writes them: with the disk full it ended
    /// well with none of them written, the list counted as made, and the version before lost its own.
    #[test]
    fn a_store_whose_files_were_not_written_does_not_end_well() {
        use leonida_gpu::disk::{Refused, is_full};
        let refused = |files, full| Some(Refused { files, full, drive: "C:".into(), why: "no".into() });
        assert_eq!(unwritten(None, 78_000), None);
        assert_eq!(unwritten(refused(3, false), 78_000), None, "a few held by another program: made again by the game");
        assert_eq!(unwritten(refused(1, true), 78_000), Some(UNWRITTEN_FULL));
        assert_eq!(unwritten(refused(5_000, false), 78_000), Some(UNWRITTEN));
        // As the process that waits for it reads its end.
        let ended = |code: i32| {
            let status = Command::new("cmd").args(["/c", &format!("exit {code}")]).status().unwrap();
            unwritten_said(&status.to_string())
        };
        assert_eq!(ended(UNWRITTEN_FULL).as_deref(), Some(DISK_FULL));
        assert!(ended(UNWRITTEN).is_some());
        assert_eq!(ended(1), None, "a crash is still one");
        assert!(is_full(&io::Error::new(io::ErrorKind::StorageFull, DISK_FULL)));
    }

    /// Leonida (this base): with no number asked, the precompile starts [`processes`] for this PC's logical
    /// processors within the game's memory cap, as the store sets its threads.
    #[test]
    fn the_precompile_starts_its_processes_within_the_memory() {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let cap = leonida_gpu::pipeline::precompile::compile_memory_cap();
        assert_eq!(default_jobs(None), processes(cores, cap));
        assert!(default_jobs(None) <= cap.max(1));
        assert_eq!(default_jobs(Some(3)), 3);
        assert_eq!(default_jobs(Some(0)), 1);
    }

    /// The launcher's bar is for a process the launcher started (`MANDY_LAUNCHER=1`), and only for it.
    #[test]
    fn the_progress_lines_go_to_the_launcher_only_when_it_started_us() {
        let _serial = INTERRUPT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let before = std::env::var_os("MANDY_LAUNCHER");
        // SAFETY: the tests that read this variable hold the lock above.
        unsafe { std::env::set_var("MANDY_LAUNCHER", "1") };
        let on = for_launcher();
        // SAFETY: as above.
        unsafe { std::env::set_var("MANDY_LAUNCHER", "0") };
        let zero = for_launcher();
        // SAFETY: as above.
        unsafe { std::env::remove_var("MANDY_LAUNCHER") };
        let unset = for_launcher();
        if let Some(before) = before {
            // SAFETY: as above.
            unsafe { std::env::set_var("MANDY_LAUNCHER", before) };
        }
        assert!(on && !zero && !unset, "{on} {zero} {unset}");
    }

    thread_local! {
        /// The processes the precompile's call sites started, each with whether it was in this process's job as
        /// they started it ([`child`], `first_start::start_and_wait`), on this thread.
        static STARTED_IN_JOB: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Notes whether the process a call site started is in this process's job (`started` is its start).
    pub(crate) fn note_started(started: &io::Result<Child>) {
        if let Ok(process) = started {
            let inside = in_job(process);
            STARTED_IN_JOB.with(|s| s.borrow_mut().push(inside));
        }
    }

    /// What [`note_started`] noted on this thread since the last call.
    pub(crate) fn started_in_job() -> Vec<bool> {
        STARTED_IN_JOB.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }

    /// Whether `process` is in this process's job ([`job`]).
    fn in_job(process: &Child) -> bool {
        let Some(job) = job() else { return false };
        let mut inside = 0;
        // SAFETY: the process's handle and the job's.
        let asked = unsafe {
            windows_sys::Win32::System::JobObjects::IsProcessInJob(
                process.as_raw_handle(),
                job.0,
                &mut inside,
            )
        };
        asked != 0 && inside != 0
    }

    /// Leonida (this base): the processes that make the pipelines are started in this process's job by [`child`]
    /// itself. (Here it is this test program, which ends at once on `warm --these`.)
    #[test]
    fn the_processes_child_starts_are_in_the_job() {
        let _ = started_in_job();
        let _ = child(&[0], None, |_, _, _| {});
        assert_eq!(started_in_job(), vec![true]);
    }

    /// Leonida (this base): a store that does not start writes no `library-failed.txt` line (two of those switch the
    /// blob step off), and is no interrupt.
    #[test]
    fn a_store_that_does_not_start_is_no_failure_of_the_store() {
        let _serial = INTERRUPT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        note_interrupted(false);
        let why = not_started(io::Error::other("no such file")).1.unwrap();
        assert_eq!(after_store("00000000000000aa", &why), None);
        assert!(!was_interrupted());
    }

    /// Leonida (this base): as many processes as two thirds of the logical processors, as Mandy had, but no more
    /// than the PC's memory lets compile at once (the game's own cap for its workers), one at least.
    #[test]
    fn the_processes_are_two_thirds_of_the_cores_within_the_memory() {
        assert_eq!(processes(32, 16), 16);
        assert_eq!(processes(24, 16), 16);
        assert_eq!(processes(12, 12), 8);
        assert_eq!(processes(16, 4), 4);
        assert_eq!(processes(1, 4), 1);
    }

    /// Leonida (this base): the store marks only the pipelines not marked yet: `warm-done.txt` does not grow by
    /// every pipeline kept at each start.
    #[test]
    fn a_store_marks_only_what_is_not_marked_yet() {
        let keys: Vec<String> = ["k0", "k1", "k2"].map(str::to_owned).to_vec();
        let done = "m k0\nother k1\nm k1\n";
        assert_eq!(new_marks(done, "m", &keys, &[0, 1]), "");
        assert_eq!(new_marks(done, "m", &keys, &[0, 1, 2]), "m k2\n");
        assert_eq!(new_marks("", "m", &keys, &[2, 0]), "m k2\nm k0\n");
    }

    /// Leonida (this base): a console gets a line every 1,000 pipelines; the launcher (`MANDY_LAUNCHER=1`) gets its
    /// `@progress` lines instead.
    #[test]
    fn the_progress_goes_to_the_console_or_to_the_launcher() {
        let of = first();
        let clock = Mutex::new(clock_of(&of, 5000));
        let work = WorkLeft::new(Pipelines { drawn: 0, others: 5000, at_once: 4, each: AT_ONCE }, 0.0, of.times());
        assert_eq!(progress_said(999, 5000, &work, 12.0, false, &clock), None);
        assert_eq!(progress_said(990, 5000, &work, 12.0, false, &clock), None);
        assert_eq!(progress_said(1000, 5000, &work, 12.0, false, &clock).as_deref(), Some("1000 of 5000, 12 s"));
        let first = progress_said(1, 5000, &work, 1.0, true, &clock).unwrap();
        assert!(first.starts_with("@progress pipelines 1 5000 "), "{first}");
        assert!(progress_said(1000, 5000, &work, 12.0, true, &clock).is_some_and(|l| l.starts_with("@progress")));
    }

    /// Leonida (this base): a pipeline that ended a process is written in `warm-bad.txt`, its key first.
    #[test]
    fn a_pipeline_that_ended_a_process_is_written_down() {
        let mut out = Vec::new();
        write_bad(&mut out, "0123456789abcdef0123456789abcdef", "exit code: 0xc0000005", None).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "0123456789abcdef0123456789abcdef exit code: 0xc0000005\n");
    }

    /// Leonida (this base): a process that could not be started made nothing and is no success.
    #[test]
    fn a_process_that_does_not_start_made_nothing() {
        let failed = not_started(io::Error::other("no such file"));
        assert_eq!(failed.0, 0);
        assert!(failed.1.is_some_and(|why| why.contains("no such file")));
    }

    /// Leonida (this base): a process [`child`] cannot start made nothing and says why: its pipelines are not counted
    /// made (Mandy counted them all made, ended well), and no pipeline is named.
    #[test]
    fn a_process_child_cannot_start_made_nothing() {
        let exe = std::env::temp_dir()
            .join("leonida-warm-no-such-exe")
            .join("leonida.exe");
        let mut told = 0;
        let (made, ended, at) = child_of(Ok(exe), &[3, 4, 5], None, |_, _, _| told += 1);
        assert_eq!((made, at, told), (0, None, 0));
        assert!(ended.is_some_and(|why| why.starts_with(NOT_STARTED)));
    }

    /// Leonida (this base): the store reads every pipeline it is given and waits for the blobs' writer before its
    /// last line: its silence limit is its own, not the 180 s of one pipeline.
    #[test]
    fn the_store_is_given_longer_than_one_pipeline() {
        assert_eq!(silence_limit(false), LONGEST);
        assert!(silence_limit(true) > Duration::from_secs(600), "the writer's wait is 600 s at most");
    }

    /// Leonida (this base): a process the precompile starts is in this process's job ([`spawn_in_job`]).
    #[test]
    fn a_started_process_is_in_the_job() {
        let mut command = fixture_command("hold");
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let mut process = spawn_in_job(&mut command).unwrap();
        let job = job().expect("a job");
        let mut inside = 0;
        // SAFETY: the live process's handle and the job's.
        let asked = unsafe {
            windows_sys::Win32::System::JobObjects::IsProcessInJob(process.as_raw_handle(), job.0, &mut inside)
        };
        let own = std::env::current_exe().unwrap();
        let own = own.file_name().unwrap().to_str().unwrap();
        let (listed, runs) = (job.processes().contains(&process.id()), runs_in_job(&own.to_uppercase()));
        let _ = process.kill();
        let _ = process.wait();
        assert!(asked != 0 && inside != 0, "the process is not in the job");
        assert!(listed && runs, "it is among the job's processes, and found by its program");
        assert!(!runs_in_job("no such program.exe"));
    }

    /// Leonida (this base): what the precompile's processes say on stderr goes into their log.
    #[test]
    fn the_processes_logs_are_kept() {
        let dir = std::env::temp_dir().join(format!("leonida-warm-children-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        keep_children_log(&dir);
        log_child_line(b"pipeline blobs saved: made from their blob 3");
        let text = std::fs::read_to_string(dir.join(CHILDREN_LOG)).unwrap();
        assert!(text.contains("pipeline blobs saved: made from their blob 3"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base, review B): a record the store cannot make is answered (`at`, then `made` with no host
    /// pipeline) as every other one: a crash on a later one is blamed on that one, on the default path and with
    /// retries.
    #[test]
    fn unmakeable_fixture() {
        if std::env::var_os("LEONIDA_TEST_UNMAKEABLE").is_none() {
            return;
        }
        println!("\nat 7");
        println!("made 7 0.00 0");
        println!("at 8");
        println!("made 8 1.00 1");
        println!("at 9");
        std::io::stdout().flush().unwrap();
        std::process::exit(0xC000_0005_u32 as i32);
    }

    /// What a process had in hand when it crashed: what it had begun and not told the end of.
    #[test]
    fn what_a_process_had_in_hand_is_known_when_it_crashes() {
        let process = fixture_command("in-hand").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let (at, begun) = (AtomicUsize::new(NO_PIPELINE), Mutex::default());
        let watch = Watch { quiet_limit: Duration::from_secs(60), deadline: None, grows: true, at: &at, begun: &begun };
        let (made, ended) = collect_child_at(process, 4, &watch, |_, _, _| ());
        assert_eq!((made, ended), (2, code(0xC000_0005)));
        let mut begun: Vec<usize> = begun.into_inner().unwrap().into_iter().collect();
        begun.sort_unstable();
        assert_eq!(begun, [8, 10]);
    }

    /// The process of [`a_making_process_ends_with_what_left_it_without_an_answer`].
    #[test]
    fn makes_and_ends_fixture() {
        let Some(dir) = std::env::var_os("LEONIDA_TEST_MAKES") else { return };
        println!();
        let lost = std::env::var_os("LEONIDA_TEST_MAKES_LOST").is_some();
        makes_and_ends(Path::new(&dir), &[0, 1], |_| lost.then_some(NoAnswer::CardLost));
    }

    /// A process that makes pipelines, as the precompile starts it, but for the device: its two cannot be made, for the book names programs that are nowhere.
    /// Where the card is lost over the first, nothing is told of it, the second is not begun, and its end says why. Else both are answered.
    #[test]
    fn a_making_process_ends_with_what_left_it_without_an_answer() {
        let dir = strikes_dir("makes");
        // (A key, one program of the first stage by its hash, no graphics state.)
        let record = |key: u8| [&(16u32 + 1 + 33 + 1).to_le_bytes()[..], &[key; 16], &[1, 0], &[key; 32], &[0]].concat();
        std::fs::write(dir.join("known-pipelines.bin"), [record(1), record(2)].concat()).unwrap();
        std::fs::write(dir.join("known-shaders.bin"), []).unwrap();
        assert_eq!(known::keys(&dir).len(), 2);
        for lost in [true, false] {
            let mut process = Command::new(std::env::current_exe().unwrap());
            process.args(["--exact", "warm::tests::makes_and_ends_fixture", "--nocapture"]).env("LEONIDA_TEST_MAKES", &dir);
            if lost {
                process.env("LEONIDA_TEST_MAKES_LOST", "1");
            }
            let process = process.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
            let (at, mut told) = (AtomicUsize::new(NO_PIPELINE), Vec::new());
            let (_, ended) = collect_child_quiet_at(process, 2, Duration::from_secs(60), &at, |n, _, came| told.push((n, came)));
            let at = at.into_inner();
            if lost {
                assert_eq!((told, ended.as_deref().and_then(NoAnswer::ended), at), (vec![], Some(NoAnswer::CardLost), 0), "{ended:?}");
            } else {
                assert_eq!((told, ended, at), (vec![(0, 0), (1, 0)], None, NO_PIPELINE));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The end of the store, from what came of its processes on: a pipeline that was set aside is written down and not counted as missing; where the card was
    /// lost, all of them are the next start's, the reason is handed on, and it is no failure of the store.
    #[test]
    fn the_stores_end_counts_and_notes_what_was_left() {
        let dir = strikes_dir("store-over");
        let bad_file = dir.join(known::BAD_FILE);
        let keys: Vec<String> = (0..5).map(|n| n.to_string().repeat(32)).collect();
        let (suspects, struck, fallen) = (HashSet::new(), Mutex::default(), fallen(&|_| None));
        let out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&bad_file).unwrap());
        let strikes_now = Strikes { out: &out, suspects: &suspects, struck: &struck, fallen: &fallen };
        let (of, mark) = ("00000000000000aa", "00000000000000aa-x");
        let crash = code(0xC000_0005);
        let keep = |these: &[usize]| match these.contains(&2) {
            true => Pass { ended: crash.clone(), in_hand: vec![1, 2], ..Pass::default() },
            // (One the host refuses.)
            false => Pass { there: these.iter().copied().filter(|n| *n != 4).collect(), refused: 1, ..Pass::default() },
        };
        let bad = |n: usize, why: &str| set_aside(&strikes_now, &keys, n, why, Some(of));
        let kept = keep_blobs(&[0, 1, 2, 3, 4], keep, |n| crash.clone().filter(|_| n == 2), bad, |_| ());
        let mut why = Some(NoAnswer::NoMemory);
        assert_eq!(store_over(&dir, of, mark, &keys, 5, kept, &mut why).unwrap(), (3, true), "0, 1 and 3");
        assert_eq!(why, None);
        let bad = std::fs::read_to_string(&bad_file).unwrap();
        assert_eq!(bad, format!("{} fp={of} exit code: 0xc0000005\n", keys[2]));
        let done = std::fs::read_to_string(dir.join("warm-done.txt")).unwrap();
        assert_eq!(marked(&done, mark), [0, 1, 3].map(|n: usize| keys[n].as_str()).into());
        let lost = Kept { there: vec![0], ended: code(NoAnswer::CardLost.code()), ..Kept::default() };
        assert_eq!(store_over(&dir, of, mark, &keys, 5, lost, &mut why).unwrap(), (5, false));
        assert_eq!(why, Some(NoAnswer::CardLost));
        assert!(!dir.join("library-failed.txt").exists(), "two of those lines and no store is run any more");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crash_after_a_record_that_cannot_be_made_is_blamed_right() {
        for retry in [false, true] {
            let mut blamed = Vec::new();
            let mut started = 0;
            drive(
                &[7, 8, 9],
                retry,
                &AtomicBool::new(false),
                &mut Vec::new(),
                || false,
                |rest| {
                    started += 1;
                    if started > 1 {
                        return (rest.len(), None, None);
                    }
                    let process = Command::new(std::env::current_exe().unwrap())
                        .args(["--exact", "warm::tests::unmakeable_fixture", "--nocapture"])
                        .env("LEONIDA_TEST_UNMAKEABLE", "1")
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()
                        .unwrap();
                    let at = AtomicUsize::new(NO_PIPELINE);
                    let (made, ended) = collect_child_quiet_at(process, rest.len(), Duration::from_secs(8), &at, |_, _, _| {});
                    (made, ended, Some(at.load(Ordering::Relaxed)).filter(|&n| n != NO_PIPELINE))
                },
                |n, _| blamed.push(n),
                |_| {},
            );
            assert_eq!(blamed, [9], "retry={retry}");
        }
    }

    #[test]
    fn returns_before_an_inherited_stderr_handle_closes() {
        let started = Instant::now();
        assert_eq!(run_fixture("inherited", Duration::from_secs(8)), (2, None));
        assert!(started.elapsed() < Duration::from_secs(6));
    }

    #[test]
    fn ensure_folder_makes_keeps_and_names_the_path() {
        let root = std::env::temp_dir().join(format!("leonida-warm-folder-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("pipelines");

        // Fresh: made, parents included.
        ensure_folder(&dir).unwrap();
        assert!(dir.is_dir());
        // Already there: left as it is.
        std::fs::write(dir.join("warm-done.txt"), "x").unwrap();
        ensure_folder(&dir).unwrap();
        assert!(dir.join("warm-done.txt").is_file());
        // A file in the way: the error says which path.
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dir, "").unwrap();
        let err = format!("{:#}", ensure_folder(&dir).unwrap_err());
        assert!(err.contains(&format!("creating {}", dir.display())), "{err}");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// `LEONIDA_WARM_DRIVER_BLOBS`: on by default for the early and slow pipelines; `all` for every one, `0` or `off`
    /// for none; any other value as the default.
    #[test]
    fn the_driver_blobs_switch_is_on_by_default_for_the_listed_ones() {
        use super::{Present, present_from, present_scope};
        assert_eq!(present_from(None), Present::Listed);
        assert_eq!(present_from(Some("1")), Present::Listed);
        assert_eq!(present_from(Some(" early ")), Present::Listed);
        assert_eq!(present_from(Some("yes")), Present::Listed);
        assert_eq!(present_from(Some("ALL")), Present::All);
        assert_eq!(present_from(Some("0")), Present::Off);
        assert_eq!(present_from(Some("off")), Present::Off);
        assert_eq!(present_scope(Present::Listed), "early");
        assert_eq!(present_scope(Present::All), "all");
    }

    /// The mark follows the executable (its path, size and time written) and the card and driver: another of any of
    /// them is another mark, the same ones the same mark.
    #[test]
    fn the_driver_blobs_mark_follows_the_executable_and_the_driver() {
        use super::{exe_identity, present_mark};
        let dir = std::env::temp_dir().join(format!("leonida-warm-driver-blobs-mark-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("copy")).unwrap();
        let exe = dir.join("leonida.exe");
        std::fs::write(&exe, b"build one").unwrap();
        let one = exe_identity(&exe).unwrap();
        assert_eq!(exe_identity(&exe).unwrap(), one, "read twice, the same");
        assert_eq!(present_mark(&one, "blobs-10de-2684-a"), present_mark(&one, "blobs-10de-2684-a"));
        assert_eq!(present_mark(&one, "blobs-10de-2684-a").len(), 16);
        // A new driver (its version is in the blobs folder's name).
        assert_ne!(present_mark(&one, "blobs-10de-2684-a"), present_mark(&one, "blobs-10de-2684-b"));
        // A new build put over it: another size.
        std::fs::write(&exe, b"build number two").unwrap();
        let two = exe_identity(&exe).unwrap();
        assert_ne!(two, one);
        assert_ne!(present_mark(&two, "blobs-10de-2684-a"), present_mark(&one, "blobs-10de-2684-a"));
        // The same size, written again later.
        let file = std::fs::File::options().write(true).open(&exe).unwrap();
        file.set_modified(std::time::SystemTime::now() + Duration::from_secs(60)).unwrap();
        drop(file);
        assert_ne!(exe_identity(&exe).unwrap(), two, "another time written");
        // A copy in another folder, the same bytes and time.
        let copy = dir.join("copy").join("leonida.exe");
        std::fs::copy(&exe, &copy).unwrap();
        let file = std::fs::File::options().write(true).open(&copy).unwrap();
        file.set_modified(std::fs::metadata(&exe).unwrap().modified().unwrap()).unwrap();
        drop(file);
        assert_ne!(exe_identity(&copy).unwrap(), exe_identity(&exe).unwrap(), "another path");
        // The case of the path does not count.
        let upper = PathBuf::from(exe.to_string_lossy().to_uppercase());
        assert_eq!(exe_identity(&upper).unwrap(), exe_identity(&exe).unwrap());
        assert!(exe_identity(&dir.join("none.exe")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The step is done again for a mark not noted (a new executable or driver), done for one noted `all`, or noted
    /// `early` when only those are asked; given up after two bad ends under that mark, an interrupt not counted.
    #[test]
    fn the_driver_blobs_step_is_done_once_per_mark() {
        use super::{Present, PresentDue, present_due};
        let (a, b) = ("aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb");
        assert_eq!(present_due("", a, Present::Listed), PresentDue::Due);
        let text = format!("{b} all # other exe\n");
        assert_eq!(present_due(&text, a, Present::Listed), PresentDue::Due, "another executable or driver");
        assert_eq!(present_due(&text, b, Present::Listed), PresentDue::Done("all"));
        assert_eq!(present_due(&text, b, Present::All), PresentDue::Done("all"));
        let text = format!("{a} early # C:\\leonida\\leonida.exe blobs-10de\n");
        assert_eq!(present_due(&text, a, Present::Listed), PresentDue::Done("early"));
        assert_eq!(present_due(&text, a, Present::All), PresentDue::Due, "every pipeline asked: the rest is due");
        let once = format!("{a} failed exit code: 0xc0000005\n");
        assert_eq!(present_due(&once, a, Present::Listed), PresentDue::Due);
        let twice = format!("{once}{once}");
        assert_eq!(present_due(&twice, a, Present::Listed), PresentDue::GaveUp);
        assert_eq!(present_due(&twice, b, Present::Listed), PresentDue::Due, "the failures of another mark");
        let interrupted = format!("{once}{a} failed exit code: 0xc000013a\n");
        assert_eq!(present_due(&interrupted, a, Present::Listed), PresentDue::Due, "an interrupt is no failure");
        assert_eq!(present_due(&format!("{twice}{a} all\n"), a, Present::Listed), PresentDue::Done("all"));
    }

    /// Early first, then slow, then (with `all`) the rest; the longest known first in each, then by key; those
    /// `warm-bad.txt` keeps out or suspects left out; a key twice in the book once.
    #[test]
    fn the_driver_blobs_go_early_then_slow_then_the_rest() {
        use super::present_order;
        let keys: Vec<String> = ["r2", "s1", "e2", "x", "e1", "s2", "r1", "e3", "q", "e1"].iter().map(|k| k.to_string()).collect();
        let at = |key: &str| keys.iter().position(|k| k == key).unwrap();
        let early: HashSet<&str> = ["e1", "e2", "e3", "gone"].into_iter().collect();
        let slow: std::collections::HashMap<&str, f64> =
            [("s1", 1200.0), ("s2", 4000.0), ("e3", 2500.0), ("x", 9000.0), ("q", 1500.0)].into_iter().collect();
        let out: HashSet<&str> = ["x"].into_iter().collect();
        let doubted: HashSet<&str> = ["q"].into_iter().collect();
        let (order, counts) = present_order(&keys, &early, &slow, &out, &doubted, false);
        let named: Vec<&str> = order.iter().map(|&n| keys[n].as_str()).collect();
        assert_eq!(named, ["e3", "e1", "e2", "s2", "s1"]);
        assert_eq!(counts, [3, 2, 0]);
        assert_eq!(order[1], at("e1"), "the first of a key twice in the book");
        let (order, counts) = present_order(&keys, &early, &slow, &out, &doubted, true);
        let named: Vec<&str> = order.iter().map(|&n| keys[n].as_str()).collect();
        assert_eq!(named, ["e3", "e1", "e2", "s2", "s1", "r1", "r2"]);
        assert_eq!(counts, [3, 2, 2]);
        let none = HashSet::new();
        let (order, _) = present_order(&keys, &none, &std::collections::HashMap::new(), &none, &none, false);
        assert!(order.is_empty(), "no list: nothing unless all");
    }

    /// The step's line: how many were made from their blob, made again (blob refused or damaged), not made, passed
    /// over and left, of those asked; the time, and the longest by key.
    #[test]
    fn the_driver_blobs_line_names_the_longest() {
        let mut done = super::Presented::default();
        for (key, ms, came) in [("a", 2.0, 1), ("b", 1687.0, 1), ("c", 25.0, 1), ("d", 0.5, 1), ("r", 900.0, 2), ("p", 0.1, 0), ("q", 0.1, 0)] {
            assert!(!done.take(key, ms, came));
        }
        let line = super::present_said(&mut done, 10, 3.04);
        assert!(
            line.starts_with("4 of 10 made from their blob in 3.0 s (1 refused or damaged, made again and replaced; 0 not made though their blob is kept, set aside; 2 passed over: no blob kept; 3 left for the next start)"),
            "{line}"
        );
        assert!(line.contains("20 ms or more 2, 1 s or more 1"), "{line}");
        assert!(line.ends_with("longest: b 1687, c 25, a 2"), "{line}");
        assert!(super::present_said(&mut super::Presented::default(), 0, 0.0).ends_with("longest: none"));
    }

    /// The time the step has at a start: 120 s unless set, none with `0`.
    #[test]
    fn the_driver_blobs_step_has_120_s_unless_set() {
        use super::present_cap;
        assert_eq!(present_cap(None), Some(Duration::from_secs(120)));
        assert_eq!(present_cap(Some("soon")), Some(Duration::from_secs(120)));
        assert_eq!(present_cap(Some(" 30 ")), Some(Duration::from_secs(30)));
        assert_eq!(present_cap(Some("0")), None);
    }

    /// How far the step went: the first place not answered, whatever order the threads end them in, the places
    /// gone over at an earlier start counted.
    #[test]
    fn the_driver_blobs_step_goes_on_from_the_first_unanswered() {
        let mut reached = super::Reached::new(2, 6);
        assert_eq!(reached.next, 2);
        assert_eq!(reached.answer(3), 2, "the one before is not answered yet");
        assert_eq!(reached.answer(2), 4);
        assert_eq!(reached.answer(5), 4);
        assert_eq!(reached.answer(4), 6, "the end");
        assert_eq!(reached.answer(9), 6, "a place out of the order changes nothing");
        assert_eq!(super::Reached::new(9, 3).next, 3);
    }

    /// At the time limit: the place reached is noted, the step not marked done; the next start goes on from it while
    /// the key is still at its place, else from the start (m3: a key put before it is not passed over). At the end it
    /// is marked done. An interrupt keeps the place. A slice (`--limit`) notes nothing.
    #[test]
    fn the_driver_blobs_step_stops_at_its_limit_and_goes_on_at_the_next_start() {
        use super::{Present, PresentDue, PresentEnd, present_due, present_notes, present_resume};
        let mark = "aaaaaaaaaaaaaaaa";
        let order = ["e1", "e2", "s1", "s2", "s3"];
        let notes = |end: &PresentEnd, next: usize, limit: Option<usize>, aside: &[usize]| {
            present_notes(mark, "early", end, next, &order, limit, "# x", aside)
        };
        // Stopped at the limit with 2 gone over.
        let capped = notes(&PresentEnd::Well, 2, None, &[]);
        assert_eq!(capped, [format!("{mark} at 2 s1")]);
        let text = format!("{}\n", capped.join("\n"));
        assert_eq!(present_due(&text, mark, Present::Listed), PresentDue::Due, "not done");
        assert_eq!(present_resume(&text, mark, &order), 2);
        // Notes while it runs, then a later one: the last counts.
        let going = notes(&PresentEnd::Going, 3, None, &[]);
        assert_eq!(going, [format!("{mark} at 3 s2")]);
        let text = format!("{text}{}\n", going[0]);
        assert_eq!(present_resume(&text, mark, &order), 3);
        // The early list grew since: the key is not at its place, so from the start (the new key is not passed over).
        assert_eq!(present_resume(&text, mark, &["e0", "e1", "e2", "s1", "s2", "s3"]), 0);
        // Its key gone: from the start. Another mark's place: not ours.
        assert_eq!(present_resume(&text, mark, &["e1", "e2"]), 0);
        assert_eq!(present_resume(&text, "bbbbbbbbbbbbbbbb", &order), 0);
        assert_eq!(present_resume("", mark, &order), 0);
        // The end reached: done.
        let whole = notes(&PresentEnd::Well, 5, None, &[]);
        assert_eq!(whole, [format!("{mark} early # x")]);
        let text = format!("{text}{}\n", whole[0]);
        assert_eq!(present_due(&text, mark, Present::Listed), PresentDue::Done("early"));
        // Interrupted: the place, no failure, nothing set aside. Nothing gone over: nothing.
        let stopped = PresentEnd::Ended("exit code: 0xc000013a".to_owned());
        assert_eq!(notes(&stopped, 1, None, &[0]), [format!("{mark} at 1 e2")], "nothing set aside after an interrupt");
        assert!(notes(&stopped, 0, None, &[]).is_empty());
        assert!(notes(&PresentEnd::Going, 0, None, &[]).is_empty());
        // A process that did not start: no failure.
        let unstarted = PresentEnd::Ended(format!("{}: refused", super::NOT_STARTED));
        assert!(notes(&unstarted, 0, None, &[]).is_empty());
        // `--limit`: a slice notes nothing, whole, stopped or failed.
        let crashed = PresentEnd::Ended("exit code: 0xc0000005".to_owned());
        for end in [PresentEnd::Well, PresentEnd::Going, crashed, stopped] {
            for next in [0, 2, 5] {
                assert!(notes(&end, next, Some(2), &[2]).is_empty(), "{end:?} {next}");
            }
        }
    }

    /// m4: a process that ended well short of its pipelines before its time limit failed (towards giving up); one
    /// stopped at the limit, or that reached the end, ended well.
    #[test]
    fn a_driver_blobs_process_that_ends_short_before_its_limit_failed() {
        use super::{Present, PresentDue, PresentEnd, present_due, present_end, present_notes};
        assert_eq!(present_end(None, 10, 10, false), PresentEnd::Well, "all answered");
        assert_eq!(present_end(None, 4, 10, true), PresentEnd::Well, "the time limit");
        assert_eq!(present_end(Some("exit code: 3".to_owned()), 10, 10, false), PresentEnd::Ended("exit code: 3".to_owned()));
        let short = present_end(None, 4, 10, false);
        let none = present_end(None, 4, 10, false);
        assert!(matches!(&short, PresentEnd::Ended(why) if why.contains("before its time limit")), "{short:?}");
        let mark = "aaaaaaaaaaaaaaaa";
        let order: Vec<String> = (0..10).map(|i| format!("k{i}")).collect();
        let order: Vec<&str> = order.iter().map(String::as_str).collect();
        // No progress at all (next == from), twice: given up, never "stopped at the time limit".
        let lines = present_notes(mark, "early", &none, 4, &order, None, "# x", &[]);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0], format!("{mark} at 4 k4"));
        assert!(lines[1].starts_with(&format!("{mark} failed ended well at 4 of 10")), "{lines:?}");
        let text = format!("{}\n{}\n", lines.join("\n"), lines.join("\n"));
        assert_eq!(present_due(&text, mark, Present::Listed), PresentDue::GaveUp);
    }

    /// m5: a pipeline not made though its blob is kept (its process then ends in error, code 3) is not counted as
    /// passed over and not marked done: it is set aside, the place noted.
    #[test]
    fn a_pipeline_not_made_with_its_blob_kept_fails_the_step() {
        use super::{Present, PresentDue, present_aside, present_due, present_end, present_notes};
        let mut done = super::Presented::default();
        assert!(done.take("k2", 5.0, 3), "set aside");
        assert_eq!((done.passed, done.not_made), (0, 1));
        assert!(super::present_said(&mut done, 3, 1.0).contains("1 not made though their blob is kept, set aside; 0 passed over"));
        assert_eq!(super::came_of("3"), 3);
        let end = present_end(Some(format!("exit code: {}", super::PRESENT_FAILED)), 3, 3, false);
        let mark = "aaaaaaaaaaaaaaaa";
        let order = ["k0", "k1", "k2", "k3"];
        // k0, k1 made, k2 not made (set aside, answered): the next start goes on at k3, its place without k2.
        let lines = present_notes(mark, "early", &end, 3, &order, None, "# x", &[2]);
        assert_eq!(lines, [format!("{mark} at 2 k3"), format!("{mark} aside k2")]);
        let text = format!("{}\n", lines.join("\n"));
        assert_eq!(present_due(&text, mark, Present::Listed), PresentDue::Due, "not done, not given up");
        assert_eq!(present_aside(&text, mark), ["k2"].into_iter().collect());
        // The next start's order leaves k2 out: the place is found.
        assert_eq!(super::present_resume(&text, mark, &["k0", "k1", "k3"]), 2);
    }

    /// m6: a crash or a process ended past its time sets aside the pipelines it was making, instead of a failure, so
    /// the step goes on without them; a crash with none to blame is a failure. Fifty set aside under a mark: given up.
    #[test]
    fn a_crash_sets_aside_what_was_being_made() {
        use super::{Present, PresentDue, PresentEnd, present_aside, present_due, present_notes, present_order};
        let mark = "aaaaaaaaaaaaaaaa";
        let order = ["e1", "e2", "s1", "s2"];
        let crashed = PresentEnd::Ended("exit code: 0xc0000005".to_owned());
        // Being made: e2 and s1; e1 made. All three answered: next 3.
        let lines = present_notes(mark, "early", &crashed, 3, &order, None, "# x", &[2, 1]);
        assert_eq!(lines, [format!("{mark} at 1 s2"), format!("{mark} aside e2"), format!("{mark} aside s1")]);
        let past = PresentEnd::Ended(super::PAST_ITS_TIME.to_owned());
        assert_eq!(present_notes(mark, "early", &past, 1, &order, None, "# x", &[0]), [format!("{mark} at 0 e2"), format!("{mark} aside e1")]);
        // None being made: a failure.
        assert_eq!(present_notes(mark, "early", &crashed, 0, &order, None, "# x", &[]), [format!("{mark} failed exit code: 0xc0000005")]);
        // Crashes that set aside count no failure: never given up for them alone.
        let text = format!("{}\n{}\n{}\n", lines.join("\n"), lines.join("\n"), lines.join("\n"));
        assert_eq!(present_due(&text, mark, Present::Listed), PresentDue::Due);
        // The next start leaves them out.
        let aside = present_aside(&text, mark);
        let keys: Vec<String> = order.iter().map(|k| k.to_string()).collect();
        let early: HashSet<&str> = ["e1", "e2"].into_iter().collect();
        let slow: std::collections::HashMap<&str, f64> = [("s1", 2000.0), ("s2", 1000.0)].into_iter().collect();
        let (kept, _) = present_order(&keys, &early, &slow, &aside, &HashSet::new(), false);
        let kept: Vec<&str> = kept.iter().map(|&n| keys[n].as_str()).collect();
        assert_eq!(kept, ["e1", "s2"]);
        assert_eq!(super::present_resume(&text, mark, &kept), 1);
        // Fifty set aside: given up for that mark.
        let many: String = (0..super::PRESENT_ASIDE_MOST).map(|i| format!("{mark} aside k{i}\n")).collect();
        assert_eq!(present_due(&many, mark, Present::Listed), PresentDue::GaveUp);
    }

    /// m8: the file is kept short: the last 20 marks, of each what is read (its `all` line alone when done; else its
    /// last `early` and `at` lines, its `aside` lines once each, its failures), in their order.
    #[test]
    fn the_driver_blobs_file_is_kept_short() {
        use super::{Present, PresentDue, present_aside, present_compact, present_due, present_resume};
        let (a, b) = ("aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb");
        let text = format!(
            "{a} at 2 k2\n{b} at 1 x1\n{a} aside k9\n{a} at 5 k5\n{a} aside k9\n{a} failed exit code: 0xc0000005\n{b} at 3 x3\n{b} all # exe\n{a} at 7 k7\nnot a line\n"
        );
        let short = present_compact(&text);
        assert_eq!(
            short,
            format!("{a} aside k9\n{a} failed exit code: 0xc0000005\n{b} all # exe\n{a} at 7 k7\n")
        );
        // What is read is the same.
        for mark in [a, b] {
            assert_eq!(present_due(&short, mark, Present::Listed), present_due(&text, mark, Present::Listed));
            assert_eq!(present_aside(&short, mark), present_aside(&text, mark));
        }
        let order: Vec<String> = (0..10).map(|i| format!("k{i}")).collect();
        let order: Vec<&str> = order.iter().map(String::as_str).collect();
        assert_eq!(present_resume(&short, a, &order), 7);
        assert_eq!(present_due(&short, b, Present::All), PresentDue::Done("all"));
        // The last 20 marks.
        let many: String = (0..25).map(|i| format!("{i:016x} early # exe\n")).collect();
        let short = present_compact(&many);
        assert_eq!(short.lines().count(), super::PRESENT_MARKS_KEPT);
        assert!(short.starts_with(&format!("{:016x} early", 5)), "{short}");
        assert_eq!(present_compact(&short), short, "short already");
    }

    /// The third word of a process's `made` line: 1 made (from its blob), 2 made again after a refused blob, 3 not made
    /// though its blob is kept, 4 refused by the host, else 0.
    #[test]
    fn a_made_line_tells_how_the_pipeline_came() {
        assert_eq!(super::came_of("1"), 1);
        assert_eq!(super::came_of("2"), 2);
        assert_eq!(super::came_of("3"), 3);
        assert_eq!(super::came_of("4"), super::REFUSED);
        assert_eq!(super::came_of("0"), 0);
        assert_eq!(super::came_of("x"), 0);
    }

    /// A pipeline the driver made only as translated, its replacement refused, is made (its key is noted) but not
    /// under its name, which the replacement's code is part of: a later translation of the same names would take the
    /// replacement for made.
    #[test]
    fn a_pipeline_made_as_translated_is_not_noted_under_its_replacements_name() {
        let name = "0f1e2d3c4b5a69788796a5b4c3d2e1f0".to_owned();
        assert_eq!(super::made_by_content(1, Some(&name)), Some(&name));
        assert_eq!(super::made_by_content(2, Some(&name)), None);
        assert_eq!(super::made_by_content(0, Some(&name)), None, "none made");
        assert_eq!(super::made_by_content(1, None), None);
    }

    /// The step's process is the store's, with `--present`: not idle, the store's silence limit.
    #[test]
    fn the_driver_blobs_process_is_the_stores_with_present() {
        let command = super::child_command(PathBuf::from("leonida.exe"), "@list", true);
        let args: Vec<String> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["warm", "--these", "@list", "--store"]);
    }
}
