//! Everything compiled before play (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! What the driver makes of a pipeline is of use to that driver alone. So in a first start, with a new driver or with new programs, the game would
//! stand still at every first sight of something, for hours of play. As other games of the PC do, the start then has everything compiled that the
//! engine is known to create, and shows how far that is ([`waiting`]). Whoever does not want to wait goes on at once, and the next start goes on where
//! this one stopped.
//!
//! A process of its own does it ([`compile_everything`]), so that what the compiler takes and leaves behind is not the game's. It is this program once
//! more, from the same place: half of what is compiled Windows keeps for the program's path alone ([`driver`]), and says nowhere for what, so that is written
//! down here ([`Finished`]). The two processes share a [`Sheet`].
//!
//! Where there is no list of what the engine creates, what a program alone makes is compiled ([`alone`]): that is known from the pack.
//!
//! Whether something is missing takes two seconds to find out. So once nothing is, that is written down with all it depends on ([`Ready`]).
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Deref;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use leonida_time_left::{Countdown, Pace, Times, awake, step, tells};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT};
use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, GetCurrentThread, OpenProcess, PROCESS_SYNCHRONIZE, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, WaitForSingleObject,
};

use super::ahead::{Wanted, in_order};
use super::broken::{self, InHand};
use super::compiled::{self, NAMELESS, Name};
use super::desc::{Pipeline, Stage};
use super::driver::Place;
use super::filling::{self, Memory};
use super::finished::{self, Finished, Mark};
use super::pack::Pack;
use super::pipelines::{Missing, Pipelines, QUAD_MASK_SHADER};
use super::start::{Places, broken as known_broken, folder, kept, known};
use super::{card, created, driver, renewed, trial, unused, usual};
use crate::panels::waiting::{self, Wish};
use crate::system::{gone, log_beside, roomy};

/// So many threads do it (1: all of the processor's but two), and then the process ends.
const COMPILES: &str = "LEONIDA_NATIVE_RENDER_COMPILE";
/// `only`: this start makes what is missing and ends; no game begins (the launcher's "Compile", on a Mac). `0`: the start does not look whether something is missing. `later: <why>`: nor does it, for leonida.exe did just before; the starts after it that
/// the menu makes have that too, but for one that is to look ([`begins_again`]).
const LOOKS: &str = "LEONIDA_NATIVE_RENDER_PREPARE";
/// For the process that compiles: so many times half of the threads, because the ones before it ran out of memory.
const FEWER: &str = "LEONIDA_NATIVE_COMPILE_FEWER";
/// So many of what a process had in hand when it crashed the game's log names.
const NAMED: usize = 24;
/// For the process that compiles: handles of the sheet and of the game's process.
const SHARED: &str = "LEONIDA_NATIVE_SHARED";

/// With less to do than this there is no window: it would be gone before anybody had read it. (See [`Far::work`]; here that is four seconds.)
const SEEN: u32 = 60_000;
/// Nor when it takes no longer than this. (On a slow drive it may take longer only to find out what is missing.)
const LONG: Duration = Duration::from_secs(6);
/// Until it says how much there is to do, the other process gives a sign of life within this time, or it is taken for one that hangs.
const SILENT: Duration = Duration::from_secs(120);
/// What a pipeline costs whose programs the driver has just had, as [`Pipelines::work`] counts.
const AGAIN: u32 = 3;
/// And one of which the first half is kept: so many times less than the whole.
const REST: u32 = 6;
/// How often each process looks at what the other says, and how often the log says how far it is.
const LOOK: Duration = Duration::from_millis(50);
const SAID: Duration = Duration::from_secs(10);
/// And how often the launcher hears it.
const TELLS: Duration = Duration::from_millis(250);
/// How long the other process has to end what it has begun when nobody wants to wait any more. (A few pipelines take the driver seconds.)
const PATIENCE: Duration = Duration::from_secs(12);
/// How long the driver's own threads are waited for at the end.
const BETTERED: Duration = Duration::from_secs(30);
/// The same behind a pipeline that is made alone because it may be the one the driver crashes on.
const CALM: Duration = Duration::from_secs(5);
/// When so many could not be written, there is no room on the disk, and the rest would be compiled for nothing.
const LOST: u64 = 64;

// ---- Whether there is anything to do -----------------------------------------------------------------------------------------------------

/// What says that nothing is missing: for which card, driver and Direct3D, programs and lists that was so.
struct Ready {
    folder: PathBuf,
    /// One for each path the program is started from ([`Place`]).
    file: PathBuf,
    of: Name,
}

impl Ready {
    /// (2 did not know which pipelines fade in a first start, 4 not all of them: [`super::ahead::in_order`]. 3 was also said where Windows kept nothing: [`super::finished`].
    /// And 5 where the card had been lost on the way: nothing behind that was made. So every start looks once more, which takes seconds; only what is
    /// missing is made.)
    const TAG: &[u8; 8] = b"HPCDONE6";

    /// `head`: names the card and what belongs to it ([`compiled::card`]). `files`: a file that is another one has another length or time.
    fn new(folder: &Path, program: &Path, head: &[u8], files: &[PathBuf]) -> Ready {
        let program = compiled::name(NAMELESS, program.to_string_lossy().to_lowercase().as_bytes());
        let of = files.iter().fold(compiled::name(NAMELESS, head), |of, file| {
            let is = std::fs::metadata(file).ok();
            let time = is.as_ref().and_then(|m| m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_nanos());
            compiled::name(compiled::name(of, &is.map_or(u64::MAX, |m| m.len()).to_le_bytes()), &time.to_le_bytes())
        });
        Ready { folder: folder.to_owned(), file: folder.join(format!("ready-{:016x}.bin", program as u64)), of }
    }

    /// How long the list of what is kept is now.
    fn kept(&self) -> u64 {
        std::fs::metadata(self.folder.join(compiled::LIST)).map_or(0, |m| m.len())
    }

    /// (Somebody may have deleted what is kept: then the list is shorter than it was, or Windows' file is another one.)
    fn is(&self) -> bool {
        self.place().is_some()
    }

    /// If nothing is missing: where the finished half is (without a name: nobody knows).
    fn place(&self) -> Option<Place> {
        self.said().filter(|place| place.name.is_empty() || self.is_there(place.clone()))
    }

    /// Where it was when nothing was missing. What is there of it now is another question.
    fn said(&self) -> Option<Place> {
        let have = std::fs::read(&self.file).unwrap_or_default();
        let have = have.strip_prefix(Self::TAG).and_then(|have| have.strip_prefix(&self.of.to_le_bytes()));
        let Some(([len, made, bytes], name)) = have.and_then(|have| have.split_first_chunk::<24>()).map(|(numbers, name)| {
            let [len, made, bytes] = [0, 8, 16].map(|at| u64::from_le_bytes(numbers[at..at + 8].try_into().expect("eight bytes")));
            ([len, made, bytes], String::from_utf8_lossy(name).into_owned())
        }) else {
            return None;
        };
        let place = Place { name, made, bytes, ..Default::default() };
        (len > 0 && self.kept() >= len).then_some(place)
    }

    fn is_there(&self, mut place: Place) -> bool {
        place.read_sizes(&self.folder).is_some() && place.is_there()
    }

    /// `place`: where Windows (or AMD's driver) keeps its half, if that is known.
    fn say(&self, place: Option<&Place>) -> std::io::Result<()> {
        if let Some(place) = place {
            place.remember_sizes(&self.folder)?;
        }
        let (name, made, bytes) = place.map_or(("", 0, 0), |p| (&*p.name, p.made, p.bytes));
        let numbers = [self.kept(), made, bytes].map(u64::to_le_bytes).concat();
        std::fs::write(&self.file, [&Self::TAG[..], &self.of.to_le_bytes(), &numbers, name.as_bytes()].concat())
    }

    fn no_longer(&self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

/// For a start the player asked for in the menu: `look`: whether everything is there is looked at again; `clear`: and nothing of what was compiled
/// for this card stays.
pub(crate) const ANEW: &str = "LEONIDA_NATIVE_RENDER_AGAIN";

/// Does what [`ANEW`] says, once: the starts after this one have it no more. Nobody else is at the files yet.
pub(crate) fn begins_again(places: &Places) {
    let Ok(what) = std::env::var(ANEW) else { return };
    // SAFETY: the start's thread; nobody of ours reads the environment beside it yet.
    unsafe { std::env::remove_var(ANEW) };
    let (Some(folder), what @ ("look" | "clear")) = (folder(places), what.trim()) else { return };
    if std::env::var(LOOKS).is_ok_and(|v| not_now(&v).is_some()) {
        // SAFETY: as above.
        unsafe { std::env::remove_var(LOOKS) };
    }
    // (What leonida.exe wrote down of it beside this program: if the player waits for nothing now, its next start has to look, too.)
    if let Some(note) = std::env::current_exe().ok().and_then(|own| Some(own.parent()?.join(DONE))) {
        let _ = std::fs::remove_file(note);
    }
    match gone_from(&folder, what == "clear") {
        Ok(n) => tracing::info!("PC renderer: the player wants the pipelines looked at again ({what}): {n} files are gone from {}", folder.display()),
        Err(why) => tracing::warn!("PC renderer: {}: {why}; what is kept stays", folder.display()),
    }
}

/// `apps/an earlier port`'s note that everything is made (its `native/prepare.rs` has the same name).
const DONE: &str = "prepared.txt";

/// Why leonida.exe, which has just looked, wants no other look in this start.
fn not_now(asked: &str) -> Option<&str> {
    asked.trim().strip_prefix("later:").map(str::trim)
}

/// Nothing else is wanted of this start: the game does not begin behind it.
fn nothing_else(asked: &str) -> bool {
    asked.trim() == "only"
}

/// Removes what says that nothing is missing, or that what was lost was looked for once ([`Mark`]), and with `all` what was compiled, the names of what is
/// finished and of what the driver crashes on. The lists of what to compile stay.
fn gone_from(folder: &Path, all: bool) -> std::io::Result<usize> {
    let ours = |name: &str| {
        let numbered = |of: &str| name.starts_with(of) && name.ends_with(".bin");
        numbered("ready-") || numbered("repaired-") || all && (numbered("finished-") || numbered("stale-") || [compiled::CODE, compiled::LIST, broken::FILE].contains(&name))
    };
    let mut n = 0;
    for file in std::fs::read_dir(folder)?.flatten().filter(|file| file.file_name().to_str().is_some_and(ours)) {
        std::fs::remove_file(file.path())?;
        n += 1;
    }
    Ok(n)
}

/// How many threads compile before play; nought: all but two.
static THREADS: AtomicU32 = AtomicU32::new(0);

/// The same as a number.
fn threads_to_compile() -> u32 {
    let all = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
    match THREADS.load(Relaxed) {
        0 => all.saturating_sub(2).max(1),
        n => n,
    }
}

pub(crate) fn set_threads(n: u32) {
    THREADS.store(n, Relaxed);
}

// ---- What the two processes tell each other ----------------------------------------------------------------------------------------------

/// How far it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Far {
    /// So many of those the engine creates have been looked at, to find out what is missing.
    looked: u32,
    /// So many pipelines have to be compiled, and so many of them are.
    missing: u32,
    made: u32,
    /// The same by what they cost ([`Pipelines::work`]): half of them take the driver a few seconds, and one alone may take it fifteen.
    work: u32,
    done: u32,
}

/// (Noughts at first.)
#[repr(C)]
struct Sheet {
    /// [`Far`], in its order.
    far: [AtomicU32; 5],
    /// The game wants to begin now.
    stop: AtomicU32,
    /// Everything is kept that can be.
    whole: AtomicU32,
    /// The files the driver and Windows keep something of it in: so many bytes, a line for each.
    len: AtomicU32,
    text: [AtomicU8; 16 << 10],
    /// So many pipelines were found that the driver's compiler crashes on, by all processes that had this sheet.
    listed: AtomicU32,
    /// What each thread compiles. It is read by the next process when this one crashed.
    hand: InHand,
}
/// (`apps/an earlier port` has the same number.)
const _: () = assert!(size_of::<Sheet>() == 31_784);

impl Sheet {
    fn is(&self, far: Far) {
        let Far { looked, missing, made, work, done } = far;
        self.far.iter().zip([looked, missing, made, work, done]).for_each(|(to, n)| to.store(n, Release));
    }

    fn far(&self) -> Far {
        let [looked, missing, made, work, done] = std::array::from_fn(|i| self.far[i].load(Acquire));
        Far { looked, missing, made, work, done }
    }

    /// (As many of them as there is room for.)
    fn write(&self, names: &[String]) {
        let mut len = 0;
        for name in names.iter().map(|n| format!("{n}\n")) {
            let Some(room) = self.text.get(len..len + name.len()) else { break };
            room.iter().zip(name.bytes()).for_each(|(to, byte)| to.store(byte, Relaxed));
            len += name.len();
        }
        self.len.store(len as u32, Release);
    }

    fn names(&self) -> Vec<String> {
        let len = (self.len.load(Acquire) as usize).min(self.text.len());
        let text: Vec<u8> = self.text[..len].iter().map(|b| b.load(Relaxed)).collect();
        String::from_utf8_lossy(&text).lines().map(str::to_owned).collect()
    }
}

/// A handle that goes with its owner.
struct Owned(HANDLE);
// SAFETY: a number for something of Windows' that any thread may use.
unsafe impl Send for Owned {}
// SAFETY: as above.
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: ours, once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Owned {
    /// Its number, for a process that inherits it.
    fn number(&self) -> usize {
        self.0.0 as usize
    }
}

/// The sheet in this process, for as long as this lives.
struct Shared {
    memory: Owned,
    at: *const Sheet,
}
// SAFETY: a view of memory that is all atomics.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

impl Shared {
    /// A new one. A process started from here on can have it, too.
    fn new() -> Result<Shared, String> {
        let inherited = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, bInheritHandle: true.into(), ..Default::default() };
        // SAFETY: a plain creation: memory without a file or a name.
        let memory = unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, Some(&inherited), PAGE_READWRITE, 0, size_of::<Sheet>() as u32, None) };
        Self::of(Owned(memory.map_err(|e| format!("memory for two processes: {e}"))?))
    }

    fn of(memory: Owned) -> Result<Shared, String> {
        // SAFETY: a view of all of it.
        let at = unsafe { MapViewOfFile(memory.0, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, size_of::<Sheet>()) }.Value;
        if at.is_null() {
            return Err(format!("memory of two processes: {}", windows::core::Error::from_thread()));
        }
        Ok(Shared { memory, at: at.cast() })
    }
}

impl Deref for Shared {
    type Target = Sheet;

    fn deref(&self) -> &Sheet {
        // SAFETY: a view as large as a sheet, there as long as this; whatever its bytes are, they are one.
        unsafe { &*self.at }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: the view made in `of`, once.
        let _ = unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.at.cast_mut().cast() }) };
    }
}

// ---- The game's side ---------------------------------------------------------------------------------------------------------------------

/// Before the game begins: has everything compiled that is missing for this card, its driver and these programs. Whatever comes of it, the game can
/// begin behind this; what is not kept is compiled when it is first drawn with. Whether nothing is missing.
pub(super) fn before_play(device: &ID3D12Device, places: &Places) -> bool {
    let whole = makes_what_is_missing(device, places);
    if std::env::var(LOOKS).is_ok_and(|asked| nothing_else(&asked)) {
        tracing::info!("PC renderer: nothing else was asked of this start ({LOOKS}=only): the game does not begin");
        gone(0);
    }
    whole
}

fn makes_what_is_missing(device: &ID3D12Device, places: &Places) -> bool {
    let amd = card::amds_driver();
    if amd && BEFORE_THE_CARD.load(Relaxed) {
        return NOTHING_IS_MISSING.load(Relaxed);
    }
    // (Why there is no card to name is said where what is kept is opened.)
    let Ok(head) = compiled::card(device) else { return false };
    compiled_for(&head, places, &depends(places), amd)
}

/// `0`: on AMD's cards, too, what is missing is compiled when the game has its device already.
const AMD_FIRST: &str = "LEONIDA_NATIVE_RENDER_AMD_FIRST";
/// [`before_the_card`] saw to it.
static BEFORE_THE_CARD: AtomicBool = AtomicBool::new(false);
/// And found, or made, all there is.
static NOTHING_IS_MISSING: AtomicBool = AtomicBool::new(false);

/// [`before_play`] for a PC whose first card is one of AMD's. Call it before this process has a device.
///
/// AMD's driver gives each process that has the card open at the same time an archive of its own, by a number (`….0.parc`, `….1.parc`), and keeps nothing
/// of one that had to make its archive while another had the first: all of the game's pipelines were compiled for minutes before play, and the
/// game compiled them once more while one played. (From an earlier port, origin: NOTICE.md.)
pub fn before_the_card(places: &Places) {
    if std::env::var(AMD_FIRST).is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let Some(head) = card::amd_comes_first() else { return };
    // (Direct3D's build is only known behind the first device: so the file it comes from is looked at.)
    let direct3d = std::env::current_exe().ok().and_then(|program| Some(program.parent()?.join(r"D3D12\D3D12Core.dll")));
    let files: Vec<PathBuf> = depends(places).into_iter().chain(direct3d).collect();
    BEFORE_THE_CARD.store(true, Relaxed);
    NOTHING_IS_MISSING.store(compiled_for(&head, places, &files, true), Relaxed);
}

/// `head` names the card, `files` are what the pipelines are made of. `amd`: it is one of AMD's.
/// Whether nothing is missing.
fn compiled_for(head: &[u8], places: &Places, files: &[PathBuf], amd: bool) -> bool {
    let Some(folder) = folder(places) else { return false };
    let Ok(program) = std::env::current_exe() else { return false };
    let ready = Ready::new(&folder, &program, &goes_by(head), files);
    let (said, place) = (ready.said(), ready.place());
    let is = place.is_some();
    let mark = said.as_ref().and_then(|place| Mark::of(&folder, head, place));
    let asked = std::env::var(LOOKS).unwrap_or_default();
    if asked.trim() == "0" {
        tracing::info!("PC renderer: whether pipelines are missing is not looked at before play ({LOOKS}=0)");
        finished::watch(mark.filter(|_| is));
        return is;
    }
    if let Some(why) = not_now(&asked) {
        tracing::info!("PC renderer: pipelines that are missing are not made before play: {why}");
        finished::watch(mark.filter(|_| is));
        return is;
    }
    let lost = mark.as_ref().zip(said.as_ref()).is_some_and(|(mark, was)| finished::repairs() && mark.is_stale(was));
    // (Without room for more what is there has to do.)
    if let Some(place) = place.filter(|_| !lost || !roomy(&folder)) {
        finished::watch(mark);
        reads_ahead(place);
        return true;
    }
    if !roomy(&folder) {
        tracing::warn!("PC renderer: whether pipelines are missing is not looked at: there is too little room for them in {}", folder.display());
        return false;
    }
    ready.no_longer();
    if lost && mark.is_some_and(|mark| mark.settle()) {
        tracing::info!("PC renderer: some of what the driver had finished is gone: all pipelines are looked at again before play, and what is missing is made");
    }
    // (What earlier starts took, beside the folder of the pipelines: `apps/game/src/play.rs` goes by it, too.)
    let times = places.pipelines.with_file_name(Times::FILE);
    let mac = crate::panels::on_mac();
    let known = Times::read(&times).each(step::NATIVE_PIPELINES);
    let (began, from, mut speed) = (Instant::now(), awake(), if mac { Speed::on_a_mac(known, threads_to_compile()) } else { Speed::new(known) });
    let (mut tried, mut shown, mut said, mut last) = (false, false, false, Far::default());
    // The launcher that started all this shows it too (`apps/game/src/play.rs` hands it on).
    let shows = std::env::var("MANDY_LAUNCHER").is_ok_and(|v| v.trim() == "1");
    let mut told = None;
    let mut look = |far: Far| {
        last = far;
        if !tried && (far.work >= SEEN || began.elapsed() >= LONG) {
            tried = true;
            // (Where the launcher shows it, a second window would only say it again.)
            shown = !shows && waiting::open();
        }
        if !said && far.missing > 0 {
            said = true;
            let n = far.missing;
            tracing::info!("PC renderer: {n} of the engine's pipelines are not finished for this driver, these programs and this place: that is done before play");
        }
        let left = (shows || shown).then(|| speed.left(awake() - from, far)).flatten();
        // (On a Mac also while the large ones take their time and none is done: the time goes on.)
        let news = |(at, was): (Instant, Far)| was != far && at.elapsed() >= TELLS || mac && at.elapsed() >= Duration::from_secs(1);
        if shows && far.missing > 0 && tried && told.is_none_or(news) {
            told = Some((Instant::now(), far));
            // (Whoever reads it may be gone. On a Mac it is also told how much of the time is over: how many are made says nothing of that.)
            let share = left.filter(|_| mac).map_or(String::new(), |left| format!(" {}", speed.share(awake() - from, left)));
            let left = left.map_or(0, |left| left.as_secs());
            let _ = std::io::Write::write_all(&mut std::io::stdout(), format!("@progress pipelines {} {} {left}{share}\n", far.made, far.missing).as_bytes());
        }
        if !shown {
            return true;
        }
        waiting::at(far.done as f32 / far.work.max(1) as f32, left);
        let wish = waiting::wish();
        // (What the other process has begun may take some more seconds.)
        match wish {
            Wish::Wait => {}
            Wish::GoOn => waiting::begins(),
            Wish::End => waiting::over(),
        }
        wish == Wish::Wait
    };
    let mut other = Command::new(&program);
    // (`1` is what the other process calls all but two.)
    let threads = match THREADS.load(Relaxed) {
        0 => "1".to_owned(),
        1 => "one".to_owned(),
        n => n.to_string(),
    };
    other.env(COMPILES, threads).envs(card::chosen().map(|which| (card::CHOSEN_BY, which)));
    let came = by_another(other, &mut look);
    let whole = matches!(came, Ok((true, _)));
    let (Far { looked, missing, made, work, done }, minutes) = (last, began.elapsed().as_secs_f64() / 60.0);
    match came {
        Ok((true, names)) => {
            tracing::info!("PC renderer: everything is compiled before play: {missing} pipelines, {minutes:.1} minutes");
            let _ = Times::add(&times, &took(last, awake() - from));
            let place = Place::among(&names, amd);
            if amd && place.is_none() && driver::of_amd(&names) {
                tracing::warn!("PC renderer: AMD's driver had no first archive for what was compiled: the next start looks again");
            } else if let Err(why) = ready.say(place.as_ref()) {
                tracing::warn!("PC renderer: {}: {why}; the next start looks again", folder.display());
            }
            finished::watch(place.as_ref().and_then(|place| Mark::of(&folder, head, place)));
            // (Compiling wrote many times what Windows keeps in memory: what came first is on the drive alone by now.)
            place.into_iter().for_each(reads_ahead);
        }
        Ok(_) if missing == 0 => {
            tracing::info!("PC renderer: {looked} pipelines were looked at in {minutes:.1} minutes, and nobody waited for the rest; the next start looks again");
        }
        Ok(_) => {
            let part = f64::from(done) / f64::from(work.max(1)) * 100.0;
            tracing::info!(
                "PC renderer: {made} of {missing} pipelines ({part:.0} % of the work) are compiled before play, {minutes:.1} minutes; the next start goes \
                 on there"
            );
        }
        Err(why) => tracing::warn!(why, "PC renderer: pipelines are not compiled before play"),
    }
    if shown && waiting::wish() == Wish::End {
        tracing::info!("the player closed the window before the game had begun");
        gone(0);
    }
    // (It goes when the game's own window is there.)
    waiting::begins();
    whole
}

/// What of this program a preparation goes by, besides the files ([`depends`]). A new version has other programs of its own and other lists: without those
/// here it would take the last one's preparation for whole, and compile them in the middle of play. `finer` ([`super::samplers::programs_finer`]):
/// pipelines with other samplers have other names. (Without it nothing is added: that preparation is whole already.)
fn goes_by(head: &[u8]) -> Vec<u8> {
    goes_by_with(head, super::samplers::programs_finer())
}

fn goes_by_with(head: &[u8], finer: bool) -> Vec<u8> {
    let aniso = if finer { [b"16 texels in programs but compute", &super::sampler_places::mark()[..]].concat() } else { Vec::new() };
    [head, usual::NAMES, created::ELSEWHERE, &(created::elsewhere().len() as u64).to_le_bytes(), &renewed::named().to_le_bytes(), &super::shorter::named().to_le_bytes(), &super::rectangles::named().to_le_bytes(), QUAD_MASK_SHADER, &aniso].concat()
}

/// What was met on other PCs ([`created::elsewhere`]) and this pack has the programs of.
pub(super) fn elsewhere(pack: &Pack) -> impl Iterator<Item = &'static Pipeline> {
    created::elsewhere().iter().filter(|of| {
        let programs = [(of.compute, Stage::Compute), (of.mesh, Stage::Mesh), (of.vertex, Stage::Vertex), (of.pixel, Stage::Pixel)];
        programs.into_iter().all(|(hash, stage)| hash.is_none_or(|hash| pack.has(hash, stage)))
    })
}

/// `0`: the finished programs are read from the drive one by one, as draws want them.
const READS: &str = "LEONIDA_NATIVE_RENDER_READ_FINISHED";

/// Has Windows keep the finished programs in memory if there is room beside everything else: a draw that wants one no run drew with before waits for the
/// drive otherwise. (AMD's driver reads its archives itself.)
fn reads_ahead(place: Place) {
    if place.name.is_empty() || place.is_amd() || std::env::var(READS).is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let read = move || {
        // (The drive goes on with what the game reads first.)
        // SAFETY: this thread, until it ends.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
        let began = Instant::now();
        match place.read_ahead() {
            Ok(Some(bytes)) => tracing::info!("PC renderer: the finished programs' {} MiB are read ahead, in {:.0} ms", bytes >> 20, began.elapsed().as_secs_f64() * 1000.0),
            Ok(None) => tracing::info!("PC renderer: the finished programs are not read ahead: the PC has too little free memory for that"),
            Err(why) => tracing::info!("PC renderer: the finished programs are not read ahead: {why}"),
        }
    };
    let _ = std::thread::Builder::new().name("pc-reads-programs".into()).spawn(read);
}

/// What the names of kept pipelines come from: the programs, and the lists that do not grow while the game runs. (This PC's own is looked at beside
/// the game: [`Programs::keep`](super::programs::Programs::keep).)
fn depends(places: &Places) -> Vec<PathBuf> {
    let own = own_list(places);
    // (Named only where it is: nobody without mods looks through everything again for it.)
    let more = Some(places.more()).filter(|more| more.is_file());
    std::iter::once(places.programs.clone()).chain(more).chain(places.packed()).chain(known(places).into_iter().filter(|list| *list != own)).collect()
}

/// This PC's own list ([`super::met`]).
pub(super) fn own_list(places: &Places) -> PathBuf {
    places.pipelines.join("pc").join(super::met::PIPELINES)
}

/// The processes that compile, one after another: when one crashes, the next goes on, and how far they are counts for all of them together.
#[derive(Default)]
struct Runs {
    crashes: u32,
    /// So many of them one after another that made nothing and found nothing out.
    idle: u32,
    listed: u32,
    /// So many times half of the threads the next one has.
    fewer: u32,
    /// What those that crashed had made, and the same by what it costs.
    made: u32,
    done: u32,
    shown: Far,
}

impl Runs {
    /// With more crashes than this it is the driver or the PC, and not some pipelines.
    const MOST: u32 = 30;
    const IDLE: u32 = 3;

    /// How far all of them are, when this one is so far. `over`: it has ended, and not because somebody wanted that.
    fn far(&mut self, now: Far, over: bool) -> Far {
        let Far { looked, missing, made, work, done } = now;
        // (While another one looks for what is missing, it stays as it was.)
        if self.crashes == 0 || missing > 0 || over && looked > 0 {
            self.shown = Far { looked, missing: self.made + missing, made: self.made + made, work: self.done + work, done: self.done + done };
        }
        self.shown
    }

    /// One crashed that was so far; `listed` pipelines were found to be the cause by now. Whether to start another. `answers`: it was over a pipeline. (A
    /// card that is lost whatever is made would else have one after the other listed.)
    fn again(&mut self, now: Far, listed: u32, answers: bool) -> bool {
        self.crashes += 1;
        self.idle = if now.made > 0 || answers && listed > self.listed { 0 } else { self.idle + 1 };
        (self.listed, self.made, self.done) = (listed, self.made + now.made, self.done + now.done);
        self.crashes < Self::MOST && self.idle < Self::IDLE
    }

    /// One crashed because it had no memory left: the next has half of its threads. If it was over one pipeline `alone`, that is left out from now on,
    /// and the crash before, with that one among others, says nothing against so many threads.
    fn ran_out(&mut self, alone: bool) {
        self.fewer = if alone { self.fewer.saturating_sub(1) } else { self.fewer + 1 };
    }
}

/// With this a process ends whose card is gone (DXGI_ERROR_DEVICE_REMOVED).
const CARD_LOST: u32 = 0x887a_0005;
/// So long the next process waits behind one whose card is gone, and longer when that one made nothing.
const AFTER_A_LOSS: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// At the most so long the next process waits for memory.
const FOR_MEMORY: Duration = Duration::from_secs(60);

/// Whether the end of a process says nothing about a pipeline: the card was lost, or the driver found no memory.
fn says_nothing(ended: ExitStatus) -> bool {
    ended.code().is_some_and(|code| [CARD_LOST, filling::NONE_LEFT].contains(&(code as u32)))
}

/// Whether the next process waits still, `since` the last one ended with `code`: Windows takes some seconds to start a driver again, and what found no
/// memory would find none at once (`short`: the PC still has little). `idle`: so many before it made nothing.
fn rests(code: u32, idle: u32, since: Duration, short: &dyn Fn() -> bool) -> bool {
    match code {
        CARD_LOST => since < AFTER_A_LOSS * 2u32.pow(idle.min(3)),
        filling::NO_MEMORY | filling::NONE_LEFT => since < FOR_MEMORY && short(),
        _ => false,
    }
}

/// Whether a process that ended so crashed: Windows ended it for an error (0xc...). One that was ended from outside, or ended itself, has another code;
/// a console that was closed and a session that ends have these three.
fn crashed(ended: ExitStatus) -> bool {
    const FROM_OUTSIDE: [u32; 3] = [0xc000_013a, 0xc000_0142, 0xc000_026b];
    ended.code().is_some_and(|code| code as u32 == CARD_LOST || code as u32 >> 30 == 3 && !FROM_OUTSIDE.contains(&(code as u32)))
}

/// Has another process compile ([`compile_everything`]), and one more when that crashes ([`Runs`]). `look` gets how far it is, again and again, and says
/// whether to go on. Then whether everything is finished that can be, and the files the driver and Windows have of it.
fn by_another(mut other: Command, look: &mut dyn FnMut(Far) -> bool) -> Result<(bool, Vec<String>), String> {
    let sheet = Shared::new()?;
    // SAFETY: a handle of this process that says no more than whether it still runs; one started from here on can have it.
    let own = Owned(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, true, std::process::id()) }.map_err(|e| format!("a handle of this process: {e}"))?);
    other.env(SHARED, format!("{},{}", sheet.memory.number(), own.number())).creation_flags(BELOW_NORMAL_PRIORITY_CLASS.0);
    let mut start = move |fewer: u32| {
        other.env(FEWER, fewer.to_string());
        match log_beside("pipelines") {
            Some(log) => other.env("LEONIDA_NATIVE_LOG_FILE", log),
            None => other.env_remove("LEONIDA_NATIVE_LOG_FILE"),
        };
        other.spawn().map_err(|e| format!("another process: {e}"))
    };
    let mut other = start(0)?;
    let ((mut heard, mut last), mut stopped, mut runs, mut hung) = ((Instant::now(), Far::default()), None::<Instant>, Runs::default(), false);
    let ended = loop {
        match other.try_wait() {
            Ok(None) => {}
            Ok(Some(ended)) if stopped.is_none() && !hung && crashed(ended) => {
                let far = sheet.far();
                let (goes_on, held) = (runs.again(far, sheet.listed.load(Acquire), !says_nothing(ended)), sheet.hand.held());
                let code = ended.code().unwrap_or_default() as u32;
                if [filling::NO_MEMORY, filling::NONE_LEFT].contains(&code) && filling::sees_to_room() {
                    runs.ran_out(held.iter().any(|(alone, _)| *alone));
                }
                says_what_was_in_hand(&held, goes_on);
                if !goes_on {
                    tracing::warn!("PC renderer: the process that compiles crashed {} times, now with {ended}; it is not started again", runs.crashes);
                    break ended;
                }
                tracing::warn!("PC renderer: the process that compiles crashed ({ended}) when it had made {} of {}; another one goes on", far.made, far.missing);
                sheet.is(Far::default());
                let since = Instant::now();
                while rests(code, runs.idle, since.elapsed(), &|| Memory::now().is_some_and(|now| now.is_short())) {
                    if !look(runs.shown) {
                        stopped = Some(Instant::now());
                        break;
                    }
                    std::thread::sleep(LOOK);
                }
                if stopped.is_some() {
                    break ended;
                }
                (heard, last) = (Instant::now(), Far::default());
                other = start(runs.fewer)?;
            }
            Ok(Some(ended)) => break ended,
            Err(e) => {
                let _ = other.kill();
                return Err(format!("the process that compiles: {e}"));
            }
        }
        let far = sheet.far();
        if far != last {
            (heard, last) = (Instant::now(), far);
        }
        if !look(runs.far(far, false)) && stopped.is_none() {
            sheet.stop.store(1, Release);
            stopped = Some(Instant::now());
        }
        // (Later on one pipeline alone may take a slow processor longer than that, and there is a window to say so.)
        hung |= far.missing == 0 && heard.elapsed() > SILENT;
        if hung || stopped.is_some_and(|since| since.elapsed() > PATIENCE) {
            let _ = other.kill();
        }
        std::thread::sleep(LOOK);
    };
    look(runs.far(sheet.far(), stopped.is_none()));
    let names = sheet.names();
    let freed = driver::forget(&names);
    if freed > 0 {
        tracing::info!("PC renderer: {} MiB that the driver had kept of the same are deleted", freed >> 20);
    }
    match (sheet.whole.load(Acquire) != 0, ended.success() || stopped.is_some()) {
        (whole, true) => Ok((whole, names)),
        (_, false) => Err(format!("the process that compiles ended with {ended}")),
    }
}

/// What a process that crashed was making goes into the game's own log, too: that is the one players send.
fn says_what_was_in_hand(held: &[(bool, String)], goes_on: bool) {
    for (alone, of) in held.iter().take(NAMED) {
        let what = match (alone, goes_on) {
            (_, false) => "the next start tries it again",
            (true, _) => "it was made alone, so it is left out from now on",
            _ => "it was made beside others, so it is made alone next",
        };
        tracing::warn!("PC renderer: in hand at the crash: {of}: {what}");
    }
    if held.len() > NAMED {
        tracing::warn!("PC renderer: and {} more", held.len() - NAMED);
    }
}

/// What a start that compiled everything (`far`) in `secs` tells the next ones: nothing unless that was most of the list. (To look for what is missing
/// takes seconds, however little it is.)
fn took(far: Far, secs: f64) -> Vec<(&'static str, f64, f64)> {
    if !tells(far.missing as usize, far.looked as usize) {
        return Vec::new();
    }
    vec![(step::NATIVE_PIPELINES, secs, f64::from(far.work)), (step::NATIVE_LIST, secs, step::NATIVE_LIST_PARTS)]
}

/// How long it still takes: as it went on this PC before, and more and more as it goes now ([`Pace`]).
#[derive(Default)]
struct Speed {
    /// The seconds for a unit of the work, before.
    known: Option<f64>,
    goes: Option<Pace>,
    said: Countdown,
    /// On a Mac: the seconds for a unit to begin with, and what was done when, lately.
    mac: Option<f64>,
    seen: VecDeque<(f64, u32)>,
    first: Option<f64>,
    /// When it began, and how much of the time was over when that was asked last.
    began: Option<f64>,
    share: u32,
}

impl Speed {
    fn new(known: Option<f64>) -> Speed {
        Speed { known, ..Speed::default() }
    }

    /// On a Mac the first are the largest, and they count once they are done: what goes by the last seconds has it wrong by twice as much and more. So it
    /// begins with what a start before took there, else with what an M4 Max does (a quarter of a millisecond of a thread for each of [`Pipelines::work`]),
    /// and goes over to what this one does within some minutes.
    fn on_a_mac(known: Option<f64>, threads: u32) -> Speed {
        const OF_A_THREAD: f64 = 0.25e-3;
        let known = known.filter(|secs| (1e-7..1.0).contains(secs));
        Speed { mac: Some(known.unwrap_or(OF_A_THREAD / f64::from(threads.max(1)))), ..Speed::default() }
    }

    /// How much of the time it takes is over at `secs` when so much is `left`, in thousandths. It never goes back.
    fn share(&mut self, secs: f64, left: Duration) -> u32 {
        let over = secs - *self.began.get_or_insert(secs);
        let share = if left.is_zero() { 1.0 } else { over / (over + left.as_secs_f64()) };
        self.share = self.share.max((share * 1000.0) as u32);
        self.share
    }

    /// How long the rest takes at `secs`; nothing: that is not known yet.
    fn left(&mut self, secs: f64, Far { done, work, .. }: Far) -> Option<Duration> {
        if work == 0 {
            return None;
        }
        if done >= work {
            return Some(Duration::ZERO);
        }
        if let Some(each) = self.mac {
            const GOES_OVER: f64 = 120.0;
            const BACK: f64 = 60.0;
            let over = secs - *self.first.get_or_insert(secs);
            if self.seen.back().is_none_or(|(then, _)| secs - then >= 1.0) {
                self.seen.push_back((secs, done));
            }
            // (The half of the time so far: a minute says little where the large ones come first.)
            while self.seen.get(1).is_some_and(|(then, _)| secs - then >= BACK.max(over / 2.0)) {
                self.seen.pop_front();
            }
            let &(then, was) = self.seen.front()?;
            // What it began with counts less and less.
            let begun = GOES_OVER * GOES_OVER / (GOES_OVER + over);
            let speed = (f64::from(done.saturating_sub(was)) + begun / each) / (secs - then + begun);
            return Duration::try_from_secs_f64(f64::from(work - done) / speed).ok();
        }
        let pace = self.goes.get_or_insert_with(|| Pace::new(self.known, f64::from(work), secs));
        let left = pace.left(secs, f64::from(done), f64::from(work - done));
        // (0: it never was known.)
        Some(self.said.say(secs, left)).filter(|said| *said > 0.0).and_then(|said| Duration::try_from_secs_f64(said).ok())
    }
}

// ---- The other process -------------------------------------------------------------------------------------------------------------------

/// Whether this process only compiles, and on how many threads.
pub fn only_compiles() -> Option<usize> {
    let threads = threads_of(&std::env::var(COMPILES).ok()?, std::thread::available_parallelism().map_or(6, |n| n.get()))?;
    Some(halved(threads, std::env::var(FEWER).ok().and_then(|n| n.trim().parse().ok()).unwrap_or(0)))
}

/// What [`COMPILES`] says on a processor with so many threads.
fn threads_of(asked: &str, all: usize) -> Option<usize> {
    if asked.trim() == "one" {
        return Some(1);
    }
    match asked.trim().parse().ok()? {
        0 => None,
        1 => Some(all.saturating_sub(2).max(1)),
        n => Some(n),
    }
}

fn halved(threads: usize, times: u32) -> usize {
    threads.checked_shr(times).unwrap_or(0).max(1)
}

/// The game that started this process.
struct ByGame {
    sheet: Shared,
    process: Owned,
}

impl ByGame {
    /// (Without one somebody started the step by hand.)
    fn handed() -> Option<ByGame> {
        let of = std::env::var(SHARED).ok()?;
        let (sheet, process) = of.split_once(',')?;
        let [sheet, process] = [sheet, process].map(|n| n.parse::<usize>().ok().map(|n| Owned(HANDLE(n as *mut _))));
        Some(ByGame { sheet: Shared::of(sheet?).inspect_err(|why| tracing::warn!(why, "nobody hears how far it is")).ok()?, process: process? })
    }

    /// Tells it how far it is. Whether it wants more. (If it is gone, so is this process.)
    fn goes_on(&self, far: Far) -> bool {
        self.sheet.is(far);
        // SAFETY: a handle that is ours.
        if unsafe { WaitForSingleObject(self.process.0, 0) } != WAIT_TIMEOUT {
            tracing::info!("the game that wanted this is gone");
            gone(0);
        }
        self.sheet.stop.load(Acquire) == 0
    }
}

/// Compiles everything that is missing. This is all such a process does; behind [`super::card`].
pub fn compile_everything(places: &Places, threads: usize) -> Result<(), String> {
    filling::watch(Memory::is_too_much);
    let card::Card { device, graphics, .. } = card::get().ok_or("PC renderer: there is no device")?;
    let threads = match Memory::now().filter(|_| card::intel() == Some(card::Intel::First) && filling::sees_to_room()) {
        Some(memory) => filling::at_once(threads, memory.whole()),
        None => threads,
    };
    tracing::info!("PC renderer: {threads} threads compile");
    let (compiled, _, drawn) = kept(device, graphics, folder(places).as_deref());
    let mut compiled = compiled.ok_or("PC renderer: pipelines cannot be kept")?;
    let asked = unused::go().then(|| compiled.asked());
    let finished = finished(device, folder(places).as_deref());
    // (Without it nobody knows which of those that are kept AMD's driver has finished: then it is not said that all are.)
    let known_finished = finished.is_some() || !card::amds_driver();
    let pack = Pack::open(&places.programs)?.with_others(std::env::var_os("LEONIDA_NATIVE_RENDER_SWAP").map(Into::into)).with_more(&places.more()).with_packed(places.packed().as_deref()).with_woven(places.woven().as_deref());
    pack.read_ahead();
    let pack = Arc::new(pack);
    let broken = known_broken(device, folder(places).as_deref());
    let pipelines = Pipelines::with(device, pack.clone(), 0, Some(compiled))?.finishing(finished).without(broken);
    if let Some(over) = trial::asked(&pipelines, &drawn, &known(places), threads) {
        return over;
    }
    let whole = work(pipelines, &pack, &known(places), drawn, threads, ByGame::handed(), known_finished)?;
    if let Some((asked, folder)) = asked.filter(|_| whole).zip(folder(places)) {
        let asked = std::mem::take(&mut *lock(&asked));
        // (Whatever comes of it, everything is compiled.)
        match compiled::card(device).and_then(|head| unused::gone(&folder, head, made_for(&head, places), asked)) {
            Ok(Some(said)) => tracing::info!("PC renderer: {said}"),
            Ok(None) => {}
            Err(why) => tracing::warn!(why, "PC renderer: what no version asks for any more stays"),
        }
    }
    Ok(())
}

/// A name for what a preparation is of: this program's own, and its files. (Not for where the program is, as [`Ready`] has it.)
fn made_for(head: &[u8], places: &Places) -> Name {
    Ready::new(Path::new(""), Path::new(""), &goes_by(head), &depends(places)).of
}

/// What Windows has finished of what is kept in `folder`, for this program.
fn finished(device: &ID3D12Device, folder: Option<&Path>) -> Option<Finished> {
    let folder = folder?;
    // (It is opened when something is compiled.)
    driver::wake(device).inspect_err(|why| tracing::warn!(why, "PC renderer: the driver's compiler")).ok()?;
    let Some(place) = Place::among(&driver::files(), card::amds_driver()) else {
        tracing::info!("PC renderer: neither Windows nor the driver has a place for what is finished");
        return None;
    };
    let opened = compiled::card(device).and_then(|head| Finished::open(folder, &head, &place).map_err(|e| e.to_string()));
    opened.inspect_err(|why| tracing::warn!(why, "PC renderer: what is finished cannot be written down")).ok()
}

/// Whether everything there is to make is there now.
fn work(pipelines: Pipelines, pack: &Pack, lists: &[PathBuf], drawn: Vec<Wanted>, threads: usize, game: Option<ByGame>, known_finished: bool) -> Result<bool, String> {
    let hand = game.as_ref().map(|g| &g.sheet.hand);
    let (suspects, found) = game.as_ref().map(|g| after_a_crash(&pipelines, &g.sheet)).unwrap_or_default();
    let (said, whole) = all(&pipelines, pack, lists, drawn, threads, hand, (&suspects, &found), &|far| game.as_ref().is_none_or(|g| g.goes_on(far)))?;
    // (While they are open.)
    let files = driver::files();
    // Behind this all of it is on disk.
    drop(pipelines);
    if let Some(game) = &game {
        game.sheet.write(&files);
        game.sheet.whole.store((whole && (known_finished || !driver::of_amd(&files))).into(), Release);
    }
    tracing::info!("PC renderer: the driver and Windows have something of it in: {}", files.join("; "));
    let end = if whole { "every pipeline is compiled and there is nothing else to do" } else { "not every pipeline is compiled" };
    tracing::info!("PC renderer: {end}: {said}");
    Ok(whole)
}

/// What the process before this one left when it crashed: the pipeline it crashed on alone goes on the list, those it had in hand are to be made alone.
/// Both, those to be made with their places.
fn after_a_crash(pipelines: &Pipelines, sheet: &Sheet) -> (HashMap<Name, usize>, Vec<Name>) {
    let mut found = Vec::new();
    let suspects = sheet.hand.left(&mut |name, of| {
        found.push(name);
        tracing::warn!("PC renderer: the driver's compiler crashed on this pipeline again, lost the card or took too much memory, when it was made alone, so it is left out from now on: {name:032x} {of}");
        if let Some(broken) = pipelines.broken() {
            broken.add(name, of);
        }
        sheet.listed.fetch_add(1, Release);
    });
    if !suspects.is_empty() {
        tracing::warn!("PC renderer: the process that compiled before crashed; {} pipelines that were in hand then are made first, one at a time:", suspects.len());
        suspects.iter().for_each(|(name, &at)| tracing::warn!("PC renderer: was in hand: {name:032x} {}", sheet.hand.called(at)));
    }
    (suspects, found)
}

/// Compiles every pipeline the engine is known to create (`lists`: [`created`]; one that is not there is passed over) that is not kept on disk yet.
/// It can be broken off at any time: what is written stays. `look` gets how far it is, again and again, and says whether to go on. What came of it, in
/// words, and whether nothing is missing now. (Without a list nobody knows that: [`alone`].) `hand`: where it says what each thread compiles; `suspects`: what
/// goes first, one at a time, with its places there, and `found`: what has just gone on the list ([`after_a_crash`]).
#[allow(clippy::too_many_arguments)]
fn all(
    pipelines: &Pipelines,
    pack: &Pack,
    lists: &[PathBuf],
    drawn: Vec<Wanted>,
    threads: usize,
    hand: Option<&InHand>,
    (suspects, found): (&HashMap<Name, usize>, &[Name]),
    look: &dyn Fn(Far) -> bool,
) -> Result<(String, bool), String> {
    let mut listed = Vec::new();
    for list in lists.iter().filter(|l| l.exists()) {
        match created::pipelines(list) {
            Ok(some) => listed.extend(some),
            Err(why) => tracing::warn!(why, "PC renderer: a list of pipelines is passed over"),
        }
    }
    // (A first start with nobody's list: the engine shows them while it runs, and [`super::met`] writes them down.)
    let has_list = !listed.is_empty();
    if !has_list {
        listed = alone(pack);
        tracing::info!("PC renderer: no list of the engine's pipelines is there yet: the {} of compute programs are compiled, which need none", listed.len());
    } else {
        // (In the lists of some PCs they are, too: each is compiled once.)
        listed.extend(elsewhere(pack).cloned());
    }
    // (Behind this PC's own: also in the form for what fades, where that is what runs draw with.)
    let others = usual::among(&listed, &drawn);
    let wanted = in_order(listed, [drawn, others].concat());
    let (failed, missing) = (Mutex::new(Vec::<String>::new()), Mutex::new(Vec::<(usize, Missing)>::new()));
    let (first, never) = (Mutex::new(HashMap::<usize, usize>::new()), AtomicUsize::new(0));
    let mut looks = |n: usize| look(Far { looked: n as u32, ..Far::default() });
    let looked = each(wanted.len(), threads, &mut looks, &|i| match pipelines.missing(&wanted[i].1.0, wanted[i].1.1) {
        Ok((Missing::Nothing, _)) => {}
        Ok((Missing::Never, _)) => drop(never.fetch_add(1, Relaxed)),
        Ok((what, name)) => {
            lock(&missing).push((i, what));
            if let Some(&at) = suspects.get(&name) {
                lock(&first).insert(i, at);
            }
        }
        Err(why) => lock(&failed).push(why),
    });
    if pipelines.is_card_gone() {
        // (Without it no root signature is made either: what was looked at since would count as what cannot be made, and nothing would be missing.)
        tracing::warn!("PC renderer: the card is lost while what is missing is looked for: this process ends, and another one looks again");
        gone(CARD_LOST);
    }
    let mut missing = missing.into_inner().unwrap_or_else(PoisonError::into_inner);
    missing.sort_unstable_by_key(|(i, _)| *i);
    let never = never.into_inner();
    let there = wanted.len() - missing.len() - lock(&failed).len() - never;
    let mut turn = in_turn(&wanted, &missing, &|of| pipelines.work(of));
    let first = first.into_inner().unwrap_or_else(PoisonError::into_inner);
    turn.sort_by_key(|(i, _)| !first.contains_key(i));
    if let Some(hand) = hand.filter(|_| looked) {
        // (Made after all, before the crash, or not wanted any more.)
        suspects.values().filter(|at| !first.values().any(|a| a == *at)).for_each(|&at| hand.ends(at));
    }
    let work: u32 = turn.iter().map(|(_, work)| work).sum();
    let (done, took, began) = (AtomicU32::new(0), AtomicU32::new(0), Instant::now());
    let said = |made: usize| {
        let (done, took, minutes, failed) = (done.load(Relaxed), took.load(Relaxed), began.elapsed().as_secs_f64() / 60.0, lock(&failed));
        format!(
            "{made} of {} compiled in {minutes:.1} minutes, {:.0} % of the work ({done} ms expected, {took} on {threads} threads), {there} of {} were \
             there, {} cannot be{}; {}{}",
            turn.len(),
            f64::from(done) / f64::from(work.max(1)) * 100.0,
            wanted.len(),
            failed.len(),
            if never > 0 { format!(", {never} the driver's compiler crashes on") } else { String::new() },
            pipelines.kept(),
            failed.first().map_or(String::new(), |f| format!("; the first that cannot be: {f}"))
        )
    };
    // (What waits for room when nobody wants to wait any more is not begun, and then not everything is there.)
    let (turn_of, over, skipped) = (filling::Turn::default(), AtomicBool::new(false), AtomicUsize::new(0));
    let tight = || filling::sees_to_room() && Memory::now().is_some_and(|now| now.is_tight());
    let (mut last, mut at) = (Instant::now(), 0);
    let mut looks = |made: usize| {
        let made = made.saturating_sub(skipped.load(Relaxed));
        at = made;
        if last.elapsed() >= SAID {
            last = Instant::now();
            tracing::info!("PC renderer: compiling before play: {}", said(made));
        }
        let far = Far { looked: wanted.len() as u32, missing: turn.len() as u32, made: made as u32, work, done: done.load(Relaxed) };
        let goes_on = look(far) && pipelines.not_kept() < LOST;
        over.fetch_or(!goes_on, Relaxed);
        goes_on
    };
    let any = AtomicBool::new(false);
    let make = |k: usize| {
        let (i, work) = turn[k];
        let Some(_begun) = turn_of.begins(&tight, &|| over.load(Relaxed)) else { return drop(skipped.fetch_add(1, Relaxed)) };
        let (_, (of, quad)) = &wanted[i];
        let (began, suspect) = (Instant::now(), first.get(&i).copied());
        let mut place = suspect;
        let mut begins = |name, of: &dyn std::fmt::Display| {
            if let Some(hand) = hand {
                match suspect {
                    Some(at) => hand.alone(at),
                    None => place = hand.begins(name, of),
                }
            }
        };
        let kept = pipelines.keep_told(of, *quad, &mut begins);
        any.fetch_or(kept.is_ok(), Relaxed);
        if let Err(why) = kept {
            // (That is not the pipeline's doing, or nobody knows. Counted as one that cannot be, it would never be made: and with the card gone neither
            // would any behind it, and all of them would count as done.)
            let none_left = || filling::says_none_left(&why) && filling::was_short(began);
            let ends_with = if pipelines.is_card_gone() { Some(CARD_LOST) } else { none_left().then_some(filling::NONE_LEFT) };
            if let Some(code) = ends_with {
                tracing::warn!(why, "PC renderer: the card is lost, or the driver has no memory left: this process ends, and another one goes on");
                // (Nothing was made without those either: it is the card, and in play they would be missing for nothing. But where only suspects are left
                // to make, nothing ever would tell the two apart, and no start would come to an end.)
                if let Some(broken) = pipelines.broken().filter(|_| !found.is_empty() && !any.load(Relaxed) && turn.len() > first.len()) {
                    broken.forget(found);
                }
                gone(code);
            }
            lock(&failed).push(why);
        }
        took.fetch_add(began.elapsed().as_millis() as u32, Relaxed);
        if suspect.is_some() {
            // (The driver's own threads may be the ones that crash on it.)
            let since = Instant::now();
            driver::quiet(&mut |_| since.elapsed() < CALM);
        }
        if let Some((hand, at)) = hand.zip(place) {
            hand.ends(at);
        }
        done.fetch_add(work, Relaxed);
    };
    let alone = turn.iter().filter(|(i, _)| first.contains_key(i)).count();
    let whole = looked
        && (alone == 0 || each(alone, 1, &mut looks, &make))
        && each(turn.len() - alone, threads, &mut |made| looks(alone + made), &|k| make(alone + k))
        && skipped.load(Relaxed) == 0;
    if whole && !turn.is_empty() {
        // (What it gives Windows it betters behind everybody's back.)
        let since = Instant::now();
        driver::quiet(&mut |_| since.elapsed() < BETTERED && looks(turn.len()));
    }
    if pipelines.not_kept() >= LOST {
        tracing::warn!("PC renderer: what is compiled cannot be written: is the disk full?");
    }
    Ok((said(at), whole && has_list))
}

/// The pipelines that are a program of the pack and nothing else: those of compute. (What draws has a state besides, which only the engine says.) The
/// engine creates one of each, and of what a first session has compiled they are most of the work (`docs/PC_RENDER.md`).
fn alone(pack: &Pack) -> Vec<Pipeline> {
    let of = |hash| Pipeline { compute: Some(hash), mesh: None, vertex: None, pixel: None, graphics: None };
    pack.programs().filter(|(_, stage)| *stage == Stage::Compute).map(|(hash, _)| of(hash)).collect()
}

/// The order to compile `missing` in (places in `wanted`: [`in_order`]), each with what it costs.
///
/// When the driver has just had the programs of a pipeline it is through with it in no time; but two threads with the same programs at the same time do
/// all of it twice. So of what is wanted alike, one with each pair of programs goes first, and of these the largest: the game would stand still for
/// longest because of them, and at the end the last of them would keep everybody waiting for one thread.
fn in_turn(wanted: &[(u8, Wanted)], missing: &[(usize, Missing)], work: &dyn Fn(&Pipeline) -> u32) -> Vec<(usize, u32)> {
    let mut known = HashSet::new();
    let costs = |&(i, what): &(usize, Missing)| {
        let (of, quad) = &wanted[i].1;
        let new = known.insert(([of.compute, of.mesh, of.vertex, of.pixel], *quad));
        let whole = if new { work(of).max(AGAIN) } else { AGAIN };
        (i, if what == Missing::Rest { whole.div_ceil(REST) } else { whole })
    };
    let mut turn: Vec<_> = missing.iter().map(costs).collect();
    turn.sort_by_key(|&(i, work)| (wanted[i].0, Reverse(work)));
    turn
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Does something for every number below `n`, on so many threads. Meanwhile `look` gets how many are done and says whether to go on; if not, what
/// is begun is brought to its end. Whether all were done.
fn each(n: usize, threads: usize, look: &mut dyn FnMut(usize) -> bool, does: &(dyn Fn(usize) + Sync)) -> bool {
    let (next, done, goes_on) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(true));
    std::thread::scope(|s| {
        let work = || {
            while goes_on.load(Relaxed) {
                let i = next.fetch_add(1, Relaxed);
                if i >= n {
                    break;
                }
                does(i);
                done.fetch_add(1, Relaxed);
            }
        };
        let all: Vec<_> = (0..threads.max(1)).map(|_| s.spawn(work)).collect();
        while all.iter().any(|t| !t.is_finished()) {
            if !look(done.load(Relaxed)) {
                goes_on.store(false, Relaxed);
            }
            std::thread::sleep(LOOK);
        }
    });
    look(done.load(Relaxed));
    done.load(Relaxed) == n
}

#[cfg(test)]
#[path = "prepare_tests.rs"]
mod tests;
