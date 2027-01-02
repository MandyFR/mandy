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
use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use leonida_time_left::{Countdown, Pace, Times, awake, plausible, step, tells};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT};
use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, GetCurrentThread, OpenProcess, PROCESS_SYNCHRONIZE, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, WaitForSingleObject,
};

use super::ahead::{Wanted, in_order};
use super::broken::{self, Broken, InHand};
use super::compiled::{self, Compiled, NAMELESS, Name};
use super::desc::{Pipeline, Stage};
use super::driver::Place;
use super::filling::{self, Memory};
use super::finished::{self, Finished, Mark};
use super::pack::Pack;
use super::pipelines::{Missing, Pipelines, QUAD_MASK_SHADER};
use super::start::{NOT_WHOLE, ONLY_PREPARES, Places, broken as known_broken, folder, kept, known};
use super::{card, created, driver, renewed, stuck, trial, unused, usual};
use crate::panels::waiting::{self, Wish};
use crate::system::{free_on_disk, gone, lacking, log_beside};

/// So many threads do it (1: all of the processor's but two), and then the process ends.
const COMPILES: &str = "LEONIDA_NATIVE_RENDER_COMPILE";
/// `only`: this start makes what is missing and ends; no game begins (the launcher's "Compile", on a Mac). `0`: the start does not look whether something is missing. `later: <why>`: nor does it, for leonida.exe did just before; the starts after it that
/// the menu makes have that too, but for one that is to look ([`begins_again`]).
const LOOKS: &str = "LEONIDA_NATIVE_RENDER_PREPARE";
/// For the process that compiles: so many times half of the threads, because the ones before it ran out of memory.
const FEWER: &str = "LEONIDA_NATIVE_COMPILE_FEWER";
/// For the process that compiles: the names of what it is not to make, because the driver was at it for too long already.
const GIVEN_UP: &str = "LEONIDA_NATIVE_COMPILE_GIVEN_UP";
/// And of what it is to make behind all others, because the driver was at it for too long at a start before.
const LAST: &str = "LEONIDA_NATIVE_COMPILE_LAST";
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
    /// And 5 where the card had been lost on the way: nothing behind that was made. 6 where a pipeline had been left out for one loss of the card, whoever had
    /// brought it down ([`super::broken`]). 7 was in no version: the list of what the driver crashes on was in the old file then ([`broken::BEFORE`]). So every start
    /// looks once more, which takes seconds; only what is missing is made.)
    const TAG: &[u8; 8] = b"HPCDONE8";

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
        numbered("ready-") || numbered("repaired-") || all && (numbered("finished-") || numbered("stale-") || [compiled::CODE, compiled::LIST, broken::FILE, broken::BEFORE, broken::SLOW].contains(&name))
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
    if (amd || crate::panels::on_mac()) && BEFORE_THE_CARD.load(Relaxed) {
        return NOTHING_IS_MISSING.load(Relaxed);
    }
    // (Why there is no card to name is said where what is kept is opened.)
    let Ok(head) = compiled::card(device) else { return false };
    compiled_for(&head, places, &depends(places), amd)
}

/// `0`: on AMD's cards and on a Mac, too, what is missing is compiled when the game has its device already.
const AMD_FIRST: &str = "LEONIDA_NATIVE_RENDER_AMD_FIRST";
/// [`before_the_card`] saw to it.
static BEFORE_THE_CARD: AtomicBool = AtomicBool::new(false);
/// And found, or made, all there is.
static NOTHING_IS_MISSING: AtomicBool = AtomicBool::new(false);

/// [`before_play`] for a PC whose first card is one of AMD's, and for a Mac. Call it before this process has a device.
///
/// AMD's driver gives each process that has the card open at the same time an archive of its own, by a number (`….0.parc`, `….1.parc`), and keeps nothing
/// of one that had to make its archive while another had the first: all of the game's pipelines were compiled for minutes before play, and the
/// game compiled them once more while one played. (From an earlier port, origin: NOTICE.md.)
///
/// Apple's D3DMetal does the same: the first process of a program's name to make a device has the store `…_0`, the next beside it `…_1`, and each reads its own
/// alone. To list the cards opens none. (Seen with two small programs on an M4 Max, D3DMetal 4.0b4. In a game whose 109,956 pipelines were compiled beside it
/// just before, draws waited 133 times for the compiler within five minutes, 47 s in all.)
pub fn before_the_card(places: &Places) {
    if std::env::var(AMD_FIRST).is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let Some(head) = card::comes_first() else { return };
    // (Direct3D's build is only known behind the first device: so the file it comes from is looked at.)
    let direct3d = std::env::current_exe().ok().and_then(|program| Some(program.parent()?.join(r"D3D12\D3D12Core.dll")));
    let files: Vec<PathBuf> = depends(places).into_iter().chain(direct3d).collect();
    BEFORE_THE_CARD.store(true, Relaxed);
    NOTHING_IS_MISSING.store(compiled_for(&head, places, &files, !crate::panels::on_mac()), Relaxed);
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
    // (What is kept for another driver goes when the files are opened ([`Compiled::open`]): that room counts.)
    let roomy = || lacking(free_on_disk(&folder).saturating_add(compiled::goes_at_open(&folder, head))) == 0;
    // (Without room for more what is there has to do.)
    if let Some(place) = place.filter(|_| !lost || !roomy()) {
        Broken::gone_over(&folder);
        finished::watch(mark);
        reads_ahead(place);
        return true;
    }
    if !roomy() {
        tracing::warn!("PC renderer: whether pipelines are missing is not looked at: there is too little room for them in {}", folder.display());
        let free = free_on_disk(&folder).saturating_add(compiled::goes_at_open(&folder, head));
        if let Some([about, text]) = told_of_room(&folder, free) {
            crate::panels::lasting_notice(about, text);
        }
        return false;
    }
    ready.no_longer();
    if lost && mark.is_some_and(|mark| mark.settle()) {
        tracing::info!("PC renderer: some of what the driver had finished is gone: what is missing is made before play");
    }
    // (What earlier starts took, beside the folder of the pipelines: `apps/game/src/play.rs` goes by it, too.)
    let times = places.pipelines.with_file_name(Times::FILE);
    let mac = crate::panels::on_mac();
    let (began, from, mut speed) = (Instant::now(), awake(), Speed::of(&Times::read(&times)));
    let (mut tried, mut shown, mut said, mut last) = (false, false, false, Far::default());
    // The launcher that started all this shows it too (`apps/game/src/play.rs` hands it on).
    let shows = std::env::var("MANDY_LAUNCHER").is_ok_and(|v| v.trim() == "1");
    let only_prepares = std::env::var(ONLY_PREPARES).is_ok_and(|v| v.trim() == "1");
    let (mut told, mut stood_still, mut stood) = (None, Stands::default(), false);
    let mut look = |far: Far| {
        last = far;
        let stands = stood_still.at(far, awake());
        if stood_still.is_enough() {
            tracing::warn!("PC renderer: the driver stood still for two hours in all: the game begins without the rest, and what is done is kept");
            waiting::begins();
            return false;
        }
        if !tried && (far.work >= SEEN || began.elapsed() >= LONG) {
            tried = true;
            // (Where the launcher shows it, a second window would only say it again.)
            shown = !shows && waiting::open(only_prepares);
        }
        // But the launcher's bar only stands still while the driver is at one for very long, and nobody can say there that it is enough.
        if !stood && stands.is_some() {
            stood = true;
            shown = shown || waiting::open(only_prepares);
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
        waiting::at(far.done as f32 / far.work.max(1) as f32, left, stands);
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
    let slow = Broken::slow(&folder, head);
    let [once, twice] = slow.notes().map(|of| of.len());
    if once + twice > 0 {
        tracing::info!("PC renderer: the driver took too long over some pipelines before: {once} are made once more, behind all others, and {twice} are the game's, unless they are there");
    }
    let came = by_another(other, Some(&slow), &mut look);
    let (whole, says) = (matches!(came, Ok((true, ..))), told_after(&came));
    let (Far { looked, missing, made, work, done }, minutes) = (last, began.elapsed().as_secs_f64() / 60.0);
    match came {
        Ok((true, names, _)) => {
            Broken::gone_over(&folder);
            tracing::info!("PC renderer: everything is compiled before play: {missing} pipelines, {minutes:.1} minutes");
            let _ = Times::take(&times, &took(last, awake() - from));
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
        Err(why) => {
            tracing::warn!(why, "PC renderer: pipelines are not compiled before play");
        }
    }
    // (The disk may have filled while they were made: then the process that compiles kept no more of them.)
    if let Some([about, text]) = told_of_room(&folder, free_on_disk(&folder)).filter(|_| !whole) {
        crate::panels::lasting_notice(about, text);
    }
    if let Some([about, text]) = says.map(|keys| keys.map(leonida_native_usual::words)) {
        crate::panels::lasting_notice(about, text);
    }
    if shown && waiting::wish() == Wish::End {
        tracing::info!("the player closed the window before the game had begun");
        gone(closed_with(only_prepares, whole));
    }
    // (It goes when the game's own window is there.)
    waiting::begins();
    whole
}

/// What of this program a preparation goes by, besides the files ([`depends`]). A new version has other programs of its own and other lists: without those
/// here it would take the last one's preparation for whole, and compile them in the middle of play. `finer` ([`super::samplers::programs_finer`]):
/// pipelines with other samplers have other names. (Without it nothing is added: that preparation is whole already.) `listed` ([`super::list_bias::wanted`]): so
/// have shadows that are kept without their depth bias. (Whether the card can, nobody knows yet here. Where it cannot they are all there, and that is seen at once.)
/// `leaves` ([`renewed::leaves_asked_for`]): as with the samplers, and nothing where nobody asked.
pub(super) fn goes_by(head: &[u8]) -> Vec<u8> {
    goes_by_with(head, super::samplers::programs_finer(), super::list_bias::wanted(), renewed::leaves_asked_for())
}

fn goes_by_with(head: &[u8], finer: bool, listed: bool, leaves: &[u8]) -> Vec<u8> {
    let bias: &[u8] = if listed { b"the depth bias in lists" } else { b"" };
    let aniso = if finer { [b"16 texels in programs but compute", &super::sampler_places::mark()[..]].concat() } else { Vec::new() };
    [head, usual::NAMES, created::ELSEWHERE, &(created::elsewhere().len() as u64).to_le_bytes(), &renewed::named().to_le_bytes(), &super::shorter::named().to_le_bytes(), &super::rectangles::named().to_le_bytes(), QUAD_MASK_SHADER, bias, &aniso, leaves].concat()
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
    std::iter::once(places.programs.clone()).chain(more).chain(places.packed().and_then(Result::ok)).chain(places.woven().and_then(Result::ok)).chain(known(places).into_iter().filter(|list| *list != own)).collect()
}

/// This PC's own list ([`super::met`]).
pub(super) fn own_list(places: &Places) -> PathBuf {
    places.pipelines.join("pc").join(super::met::PIPELINES)
}

/// The processes that compile, one after another: when one crashes, the next goes on, and how far they are counts for all of them together.
#[derive(Default)]
struct Runs {
    crashes: u32,
    /// Those of them that ended because the driver waited for good: over a pipeline made beside others, and over one made alone.
    stood: [u32; 2],
    /// So many of them one after another that made nothing and found nothing out: over a pipeline, and because the card was lost or no memory left.
    idle: [u32; 2],
    listed: u32,
    /// So many times half of the threads the next one has.
    fewer: u32,
    /// What those that crashed had made, and the same by what it costs.
    made: u32,
    done: u32,
    /// So many of those there was no memory for ([`Self::none_for`]), and how long this start waited for some to be free.
    without: u32,
    waited: Duration,
    shown: Far,
}

impl Runs {
    /// With more crashes than this it is the driver or the PC, and not some pipelines.
    const MOST: u32 = 30;
    const IDLE: u32 = 3;
    /// So many that ended because the driver waited for good, over one of several or over one alone, are followed by another: each costs five minutes.
    const STOOD: u32 = 3;
    /// So many where the card was lost, or no memory was left: that may pass.
    const LOST: u32 = 5;

    /// How far all of them are, when this one is so far. `over`: it has ended, and not because somebody wanted that.
    fn far(&mut self, now: Far, over: bool) -> Far {
        let Far { looked, missing, made, work, done } = now;
        // (While another one looks for what is missing, it stays as it was.)
        if self.crashes == 0 || missing > 0 || over && looked > 0 {
            self.shown = Far { looked, missing: self.made + missing, made: self.made + made, work: self.done + work, done: self.done + done };
        }
        self.shown
    }

    /// One crashed that was so far; `listed` pipelines were found to be the cause by now. Whether to start another. `answers`: it was over a pipeline.
    fn again(&mut self, now: Far, listed: u32, answers: bool) -> bool {
        self.crashes += 1;
        if now.made > 0 || listed > self.listed {
            self.idle = [0; 2];
        } else {
            self.idle[usize::from(!answers)] += 1;
        }
        (self.listed, self.made, self.done) = (listed, self.made + now.made, self.done + now.done);
        self.crashes < Self::MOST && self.idle[0] < Self::IDLE && self.idle[1] < Self::LOST
    }

    /// There was no memory for `so_many`, though each was made alone. They were gone through and count as [`Self::made`], but nothing came of them.
    fn none_for(&mut self, so_many: u32) {
        self.without += so_many;
    }

    /// Whether the next process waits still, `since` the last one ended with `code` ([`rests`]). For memory a start waits [`FOR_MEMORY`] in all.
    fn rests(&self, code: u32, since: Duration, short: &dyn Fn() -> bool) -> bool {
        let before = if code == CARD_LOST { Duration::ZERO } else { self.waited };
        rests(code, self.idle[1], self.made.saturating_sub(self.without), before + since, short)
    }

    /// It waited so long.
    fn rested(&mut self, code: u32, waited: Duration) {
        if code != CARD_LOST {
            self.waited += waited;
        }
    }

    /// One ended because the driver did not come back from a pipeline, made `alone` or beside others: it waits for good. Whether to start another.
    fn stood(&mut self, alone: bool) -> bool {
        let stood = &mut self.stood[usize::from(alone)];
        *stood += 1;
        *stood <= Self::STOOD
    }

    /// One crashed because it had no memory left: the next has half of its threads. If it was over one pipeline `alone`, that is left out from now on,
    /// and the crash before, with that one among others, says nothing against so many threads.
    fn ran_out(&mut self, alone: bool) {
        self.fewer = if alone { self.fewer.saturating_sub(1) } else { self.fewer + 1 };
    }
}

/// With this a process ends whose card is gone (DXGI_ERROR_DEVICE_REMOVED).
const CARD_LOST: u32 = 0x887a_0005;
/// So long the next process waits behind one whose card is gone, and twice as long for each that made nothing, up to [`LONGEST_REST`]. (An eighth of it in
/// the tests' processes.)
const AFTER_A_LOSS: Duration = Duration::from_millis(4_000 / QUICKER);
const LONGEST_REST: Duration = Duration::from_millis(30_000 / QUICKER);
const QUICKER: u64 = if cfg!(test) { 8 } else { 1 };
/// At the most so long a start waits for memory, behind all of its processes together.
const FOR_MEMORY: Duration = Duration::from_secs(60);

/// Whether the end of a process says nothing about a pipeline: the card was lost, or the driver found no memory.
fn says_nothing(ended: ExitStatus) -> bool {
    ended.code().is_some_and(|code| [CARD_LOST, filling::NONE_LEFT].contains(&(code as u32)))
}

/// Whether the next process waits still, `since` the last one ended with `code`: Windows takes some seconds to start a driver again, and what found no
/// memory would find none at once (`short`: the PC still has little). `idle`: so many before it made nothing. `made`: so many were made at this start; with none a
/// PC that never has the memory would wait at every start, up to four minutes, for nothing.
fn rests(code: u32, idle: u32, made: u32, since: Duration, short: &dyn Fn() -> bool) -> bool {
    match code {
        CARD_LOST => since < (AFTER_A_LOSS * 2u32.pow(idle.min(3))).min(LONGEST_REST),
        filling::NO_MEMORY | filling::NONE_LEFT => made > 0 && since < FOR_MEMORY && short(),
        _ => false,
    }
}

/// Whether a process that ended so crashed: Windows ended it for an error (0xc...), or the driver's compiler gave up by itself (the C library's `abort`, a
/// stop for a debugger). One that was ended from outside, or ended itself, has another code; a console that was closed and a session that ends have these three.
fn crashed(ended: ExitStatus) -> bool {
    const FROM_OUTSIDE: [u32; 3] = [0xc000_013a, 0xc000_0142, 0xc000_026b];
    const GAVE_UP: [u32; 2] = [3, 0x8000_0003];
    ended.code().map(|code| code as u32).is_some_and(|code| code == CARD_LOST || GAVE_UP.contains(&code) || code >> 30 == 3 && !FROM_OUTSIDE.contains(&code))
}

/// The compiler ends with its parent even if it is blocked inside the driver.
fn compiler_job() -> windows::core::Result<Owned> {
    // SAFETY: this unnamed job has a non-inheritable handle.
    let job = Owned(unsafe { CreateJobObjectW(None, None)? });
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the live job and the information structure match the requested class.
    unsafe { SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32)? };
    Ok(job)
}

fn assign_compiler(job: &Owned, child: &Child) -> windows::core::Result<()> {
    // SAFETY: both handles stay live for the call.
    unsafe { AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle())) }
}

/// When nothing was done for so long, what is being made is written down: nobody knows whether it ever comes to an end, and the player may go or the launcher
/// end it all at any moment. The next start would stand at the same place. (If it is done after all it is kept, and nobody asks for the note.)
const NOTED: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 120 });

/// Has another process compile ([`compile_everything`]), and one more when that crashes ([`Runs`]). `look` gets how far it is, again and again, and says
/// whether to go on. Then whether everything is finished that can be, the files the driver and Windows have of it, and for how many there was no memory.
/// `slow`: what the driver took too long over in a start before: it is made behind all others, or passed over if that was so twice. What it is at for
/// [`NOTED`] with nothing done meanwhile comes to it.
fn by_another(mut other: Command, slow: Option<&Broken>, look: &mut dyn FnMut(Far) -> bool) -> Result<(bool, Vec<String>, u32), String> {
    let sheet = Shared::new()?;
    // SAFETY: a handle of this process that says no more than whether it still runs; one started from here on can have it.
    let own = Owned(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, true, std::process::id()) }.map_err(|e| format!("a handle of this process: {e}"))?);
    other.env(SHARED, format!("{},{}", sheet.memory.number(), own.number())).creation_flags(BELOW_NORMAL_PRIORITY_CLASS.0);
    let job = compiler_job().inspect_err(|why| tracing::warn!("PC renderer: no compiler job: {why}")).ok();
    let [once, mut given_up] = slow.map_or_else(Default::default, Broken::notes);
    let names = |of: &[Name]| of.iter().map(|name| format!("{name:032x}")).collect::<Vec<_>>().join(",");
    other.env(LAST, names(&once));
    let mut start = move |fewer: u32, given_up: &[Name]| {
        other.env(FEWER, fewer.to_string()).env(GIVEN_UP, names(given_up));
        match log_beside("pipelines") {
            Some(log) => other.env("LEONIDA_NATIVE_LOG_FILE", log),
            None => other.env_remove("LEONIDA_NATIVE_LOG_FILE"),
        };
        let child = other.spawn().map_err(|e| format!("another process: {e}"))?;
        if let Some(job) = &job
            && let Err(why) = assign_compiler(job, &child)
        {
            tracing::warn!("PC renderer: could not assign the compiler to its job: {why}");
        }
        Ok::<_, String>(child)
    };
    let before = given_up.len();
    let mut other = start(0, &given_up)?;
    // (Each is noted once at a start: the second note is of another one.)
    let (mut still, mut noted) = ((0, awake()), HashSet::new());
    let ((mut heard, mut last), mut stopped, mut runs, mut hung) = ((Instant::now(), Far::default()), None::<Instant>, Runs::default(), false);
    let ended = loop {
        match other.try_wait() {
            Ok(None) => {}
            Ok(Some(ended)) if stopped.is_none() && !hung && crashed(ended) => {
                let far = sheet.far();
                let (code, held) = (ended.code().unwrap_or_default() as u32, sheet.hand.held());
                // (Such a one goes on nobody's list. The next process passes it over, and it is the game's.)
                if code == stuck::WORKS {
                    if let Some(slow) = slow {
                        sheet.hand.now().iter().for_each(|(name, of)| slow.takes_long(*name, of, true));
                    }
                    given_up.extend(sheet.hand.give_up());
                }
                // (Nor does what there was no memory for alone: the next one would begin with it again, and never come to the others.)
                let without = sheet.hand.without_memory();
                if !without.is_empty() {
                    tracing::warn!("PC renderer: there was no memory for {} pipelines, though each was made alone: this start passes them over, and the game makes them in play", without.len());
                }
                runs.none_for(without.len() as u32);
                given_up.extend(without);
                let found = sheet.listed.load(Acquire) + (given_up.len() - before) as u32;
                let came_back = code != stuck::WAITS || runs.stood(held.iter().any(|(alone, _)| *alone));
                let goes_on = runs.again(far, found, !says_nothing(ended)) && came_back;
                if [filling::NO_MEMORY, filling::NONE_LEFT].contains(&code) && filling::sees_to_room() {
                    runs.ran_out(held.iter().any(|(alone, _)| *alone));
                }
                if code == CARD_LOST {
                    sheet.hand.lost();
                }
                says_what_was_in_hand(&held, goes_on, code);
                if !goes_on {
                    tracing::warn!("PC renderer: the process that compiles crashed {} times, now with {ended}; it is not started again", runs.crashes);
                    break ended;
                }
                tracing::warn!("PC renderer: the process that compiles crashed ({ended}) when it had made {} of {}; another one goes on", far.made, far.missing);
                sheet.is(Far::default());
                let since = Instant::now();
                while runs.rests(code, since.elapsed(), &|| Memory::now().is_some_and(|now| now.is_short())) {
                    if !look(runs.shown) {
                        stopped = Some(Instant::now());
                        break;
                    }
                    std::thread::sleep(LOOK);
                }
                runs.rested(code, since.elapsed());
                if stopped.is_some() {
                    break ended;
                }
                (heard, last) = (Instant::now(), Far::default());
                other = start(runs.fewer, &given_up)?;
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
        if far.made != still.0 || far.missing == 0 {
            still = (far.made, awake());
        }
        if let Some(slow) = slow.filter(|_| awake() - still.1 >= NOTED.as_secs_f64()) {
            for (name, of) in sheet.hand.now().into_iter().filter(|(name, _)| noted.insert(*name)) {
                let twice = once.contains(&name);
                let then = if twice { "leaves it to the game" } else { "makes it once more, behind all others" };
                tracing::warn!("PC renderer: the driver is at {name:032x} {of} for long, and nothing else was done meanwhile: unless it is done after all, the next start {then}");
                slow.takes_long(name, &of, twice);
            }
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
    // (What there was no memory for was not made, and nothing is known of it: this is no whole start, or no later one would look again, and the old list of what
    // crashes the driver would go though not all of it was tried.)
    runs.none_for(sheet.hand.without_memory().len() as u32);
    if runs.without > 0 {
        tracing::warn!("PC renderer: {} pipelines were left for want of memory: the game makes them in play, and the next start looks again (closing other programs helps)", runs.without);
    }
    match (sheet.whole.load(Acquire) != 0 && runs.without == 0, ended.success() || stopped.is_some()) {
        (whole, true) => {
            slow.filter(|_| whole).inspect(|slow| slow.all_made(&given_up));
            Ok((whole, names, runs.without))
        }
        (_, false) => Err(format!("the process that compiles ended with {ended}")),
    }
}

/// What a process that crashed was making goes into the game's own log, too: that is the one players send.
fn says_what_was_in_hand(held: &[(bool, String)], goes_on: bool, code: u32) {
    for (alone, of) in held.iter().take(NAMED) {
        let what = match (alone, goes_on) {
            (_, false) => "the next start tries it again",
            _ if code == stuck::WORKS => "the driver works at it, and none was done for very long, so it is left to the game, which may have it made in play",
            (true, _) if code == CARD_LOST => "it was made alone; it is left out once the card was lost over it twice so, and is there again behind that",
            (true, _) => "it was made alone, so it is left out from now on",
            _ => "it was made beside others, so it is made alone next",
        };
        tracing::warn!("PC renderer: in hand at the crash: {of}: {what}");
    }
    if held.len() > NAMED {
        tracing::warn!("PC renderer: and {} more", held.len() - NAMED);
    }
}

/// The code the game ends with when the window is closed before it has begun. Where only the preparation was asked for, 0 says that all of it is done.
fn closed_with(only_prepares: bool, whole: bool) -> u32 {
    if only_prepares && !whole { NOT_WHOLE } else { 0 }
}

/// What the player reads where the disk of `folder`, with `free` bytes, has no room for the pipelines: how much is to be freed, and where. The usual engine's
/// texts, in every language.
fn told_of_room(folder: &Path, free: u64) -> Option<[String; 2]> {
    let lacks = Some(lacking(free)).filter(|&lacks| lacks > 0)?;
    // (Up to the next tenth: so much is enough.)
    let tenths = (lacks as f64 * 10.0 / f64::from(1 << 30)).ceil();
    let gigabytes = leonida_core::i18n::decimal(&format!("{:.1}", tenths / 10.0));
    let drive = match folder.components().next() {
        Some(std::path::Component::Prefix(drive)) => drive.as_os_str().to_string_lossy().trim_start_matches(r"\\?\").to_owned(),
        _ => folder.display().to_string(),
    };
    Some(["notice.disk.lacks", "notice.disk.free_some"].map(|key| leonida_core::i18n::format(key, &[&drive, &gigabytes])))
}

/// What the player reads behind the step before play that came to this ([`by_another`]), if anything.
fn told_after(came: &Result<(bool, Vec<String>, u32), String>) -> Option<[&'static str; 2]> {
    match came {
        Err(why) => Some(told_behind(why)),
        // (The next start looks again, and it helps to close other programs before it.)
        Ok((_, _, 1..)) => Some(MEMORY_IS_SHORT),
        Ok(_) => None,
    }
}

const MEMORY_IS_SHORT: [&str; 2] = ["f3.ram", "alert.close_programs"];

/// What the player reads when the step before play ended before its time (`why`), and what it is about: the keys of two texts of both engines.
fn told_behind(why: &str) -> [&'static str; 2] {
    let is_memory = [filling::NO_MEMORY, filling::NONE_LEFT].iter().any(|code| why.ends_with(&format!("{code:#x}")));
    if is_memory { MEMORY_IS_SHORT } else { ["notice.driver.title", "notice.prepare.goes_on"] }
}

/// What a start that compiled everything (`far`) in `secs` tells the next ones: nothing unless that was most of the list. (To look for what is missing
/// takes seconds, however little it is.)
fn took(far: Far, secs: f64) -> Vec<(&'static str, f64, f64)> {
    if !tells(far.missing as usize, far.looked as usize) {
        return Vec::new();
    }
    vec![(step::NATIVE_PIPELINES, secs, f64::from(far.work)), (step::NATIVE_LIST, secs, step::NATIVE_LIST_PARTS)]
}

/// For how long nothing more was made, once that is long.
#[derive(Default)]
struct Stands {
    /// So many were by then, and since when it is that many. (In seconds the PC was awake.)
    made: Option<(u32, f64)>,
    /// How long that was before, in all, and now.
    before: Duration,
    now: Duration,
}

impl Stands {
    /// (Eight times what the largest takes on the PC this was measured on.)
    const LONG: Duration = Duration::from_secs(120);
    /// With so much of it in all the step is over, as if the player had said so: the game begins, and the next start goes on. (A driver that comes to an end
    /// only now and then. One that does not at all is given 46 minutes: [`super::stuck`].)
    const ENOUGH: Duration = Duration::from_secs(2 * 60 * 60);

    fn at(&mut self, far: Far, now: f64) -> Option<Duration> {
        let long = |since: f64| Some(Duration::from_secs_f64((now - since).max(0.0))).filter(|stood| *stood >= Self::LONG);
        let since = match self.made {
            Some((made, since)) if made == far.made && made < far.missing => since,
            was => {
                self.before += was.and_then(|(_, since)| long(since)).unwrap_or_default();
                now
            }
        };
        // (While it is only looked at what is missing, and behind the last, nobody waits for one.)
        let waits = far.made < far.missing;
        self.made = waits.then_some((far.made, since));
        let stood = long(since).filter(|_| waits);
        self.now = stood.unwrap_or_default();
        stood
    }

    fn is_enough(&self) -> bool {
        self.before + self.now >= Self::ENOUGH
    }
}

/// How much of the time that `work` takes is over when `done` of it is, as so much of the work: for the whole list, whose first pipelines are the largest and whose
/// small ones come in one go. (Two starts of an M4 Max with nothing in D3DMetal's store, 368 and 333 s, went like this to within two in a hundred all the way. An
/// RTX 5070 Ti's of 583 s had 33, 68, 137 and 326 s behind it by this where it was at 31, 60, 120 and 300.)
fn over(done: u32, work: u32) -> u32 {
    const AT: [(f64, f64); 13] =
        [(0.0, 0.0), (0.05, 0.071), (0.1, 0.128), (0.2, 0.235), (0.3, 0.357), (0.4, 0.47), (0.5, 0.569), (0.6, 0.649), (0.7, 0.729), (0.72, 0.79), (0.8, 0.865), (0.9, 0.931), (1.0, 1.0)];
    let is = f64::from(done) / f64::from(work.max(1));
    let part = AT.windows(2).find(|two| is <= two[1].0).map_or(1.0, |two| {
        let ((from, low), (to, high)) = (two[0], two[1]);
        low + (high - low) * (is - from) / (to - from)
    });
    (part * f64::from(work)) as u32
}

/// How long it still takes: as it went on this PC before, and more and more as it goes now ([`Pace`]).
#[derive(Default)]
struct Speed {
    /// The seconds for a unit of the work, before.
    known: Option<f64>,
    goes: Option<Pace>,
    said: Countdown,
    /// When it began, and how much of the time was over when that was asked last ([`Self::share`]).
    began: Option<f64>,
    share: u32,
}

impl Speed {
    /// By what a start before took here, and by what the programs of this one tell, so that a time is known at a PC's first start, too
    /// (`apps/game/src/play.rs` notes it behind them).
    fn of(times: &Times) -> Speed {
        let (known, foreseen) = (times.each(step::NATIVE_PIPELINES), times.each(step::NATIVE_FORESEEN));
        Speed::new(foreseen.map_or(known, |foreseen| Some(plausible(known, foreseen))))
    }

    fn new(known: Option<f64>) -> Speed {
        Speed { known, ..Speed::default() }
    }

    /// How much of the time it takes is over at `secs` when so much is `left`, in thousandths. It never goes back.
    fn share(&mut self, secs: f64, left: Duration) -> u32 {
        let over = secs - *self.began.get_or_insert(secs);
        let share = if left.is_zero() { 1.0 } else { over / (over + left.as_secs_f64()) };
        self.share = self.share.max((share * 1000.0) as u32);
        self.share
    }

    /// How long the rest takes at `secs`; nothing: that is not known yet.
    fn left(&mut self, secs: f64, Far { done, work, missing, looked, .. }: Far) -> Option<Duration> {
        if work == 0 {
            return None;
        }
        if done >= work {
            return Some(Duration::ZERO);
        }
        // (Of a whole list it is known which part of the time is over when so much of the work is done.)
        let done = if tells(missing as usize, looked as usize) { over(done, work) } else { done };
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
    let mut compiled = compiled.filter(Compiled::keeps).ok_or("PC renderer: pipelines cannot be kept")?;
    let asked = unused::go().then(|| compiled.asked());
    let finished = finished(device, folder(places).as_deref());
    // (Without it nobody knows which of those that are kept AMD's driver has finished: then it is not said that all are.)
    let known_finished = finished.is_some() || !card::amds_driver();
    let pack = Pack::open(&places.programs)?.with_others(std::env::var_os("LEONIDA_NATIVE_RENDER_SWAP").map(Into::into)).with_more(&places.more());
    let pack = places.with_other_forms(pack);
    pack.read_ahead();
    let pack = Arc::new(pack);
    let broken = known_broken(device, folder(places).as_deref(), false);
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
    let sheet = game.as_ref().map(|g| &*g.sheet);
    let (suspects, twice) = game.as_ref().map(|g| after_a_crash(&pipelines, &g.sheet)).unwrap_or_default();
    let (said, whole) = all(&pipelines, pack, lists, drawn, threads, sheet, (&suspects, &twice), &|far| game.as_ref().is_none_or(|g| g.goes_on(far)))?;
    // (One the PC had no memory for has its other form now, and is missing in its usual one: the next start looks again.)
    let whole = whole && !pipelines.broken().is_some_and(Broken::has_stood_back);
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
/// The latter, with their places; and those the card was lost over twice so, which go on the list as soon as it does another ([`InHand::twice`]).
fn after_a_crash(pipelines: &Pipelines, sheet: &Sheet) -> (HashMap<Name, usize>, Vec<(Name, String, usize)>) {
    let suspects = sheet.hand.left(&mut |name, of| {
        tracing::warn!("PC renderer: the driver's compiler crashed on this pipeline again, took too much memory or waited for good, when it was made alone, so it is left out from now on: {name:032x} {of}");
        if let Some(broken) = pipelines.broken() {
            broken.add(name, of);
        }
        sheet.listed.fetch_add(1, Release);
    });
    if !suspects.is_empty() {
        tracing::warn!("PC renderer: the process that compiled before crashed; {} pipelines that were in hand then are made first, one at a time:", suspects.len());
        suspects.iter().for_each(|(name, &at)| tracing::warn!("PC renderer: was in hand: {name:032x} {}", sheet.hand.called(at)));
    }
    (suspects, sheet.hand.twice())
}

/// Compiles every pipeline the engine is known to create (`lists`: [`created`]; one that is not there is passed over) that is not kept on disk yet.
/// It can be broken off at any time: what is written stays. `look` gets how far it is, again and again, and says whether to go on. What came of it, in
/// words, and whether nothing is missing now. (Without a list nobody knows that: [`alone`].) `sheet`: where it says what each thread compiles; `suspects`: what
/// goes first, one at a time, with its places there, and `twice`: what goes on the list once the card is seen to be well ([`after_a_crash`]).
#[allow(clippy::too_many_arguments)]
fn all(
    pipelines: &Pipelines,
    pack: &Pack,
    lists: &[PathBuf],
    drawn: Vec<Wanted>,
    threads: usize,
    sheet: Option<&Sheet>,
    (suspects, twice): (&HashMap<Name, usize>, &[(Name, String, usize)]),
    look: &dyn Fn(Far) -> bool,
) -> Result<(String, bool), String> {
    let hand = sheet.map(|sheet| &sheet.hand);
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
    let (first, never, least) = (Mutex::new(HashMap::<usize, usize>::new()), AtomicUsize::new(0), Mutex::new(None));
    let mut looks = |n: usize| look(Far { looked: n as u32, ..Far::default() });
    let [given_up, once] = [GIVEN_UP, LAST].map(|of| -> HashSet<Name> {
        std::env::var(of).unwrap_or_default().split(',').filter_map(|name| Name::from_str_radix(name, 16).ok()).collect()
    });
    let behind = Mutex::new(HashSet::<usize>::new());
    let shadows = Mutex::new(HashSet::<Name>::new());
    let looked = each(wanted.len(), threads, &mut looks, &|i| match pipelines.missing(&wanted[i].1.0, wanted[i].1.1) {
        Ok((Missing::Nothing, _)) => {
            // (The least of them, for whoever has to know whether the card is well.)
            if !(suspects.is_empty() && twice.is_empty()) {
                let mut least = lock(&least);
                *least = Some((pipelines.work(&wanted[i].1.0), i)).into_iter().chain(*least).min();
            }
        }
        Ok((Missing::Never, _)) => drop(never.fetch_add(1, Relaxed)),
        Ok((_, name)) if given_up.contains(&name) => lock(&failed).push(format!("{name:032x}: it is left to the game, for the driver was at it for too long or there was no memory for it alone")),
        Ok((_, name)) if twice.iter().any(|(of, ..)| *of == name) => drop(never.fetch_add(1, Relaxed)),
        // (Of those that differ in their depth bias alone one is enough.)
        Ok((_, name)) if pipelines.listed(&wanted[i].1.0) && !lock(&shadows).insert(name) => {}
        Ok((what, name)) => {
            lock(&missing).push((i, what));
            if once.contains(&name) {
                lock(&behind).insert(i);
            }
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
    // What the card was lost over twice goes on the list as soon as the card is seen to be well.
    let told = AtomicBool::new(false);
    let lists = || {
        if told.swap(true, Relaxed) {
            return;
        }
        for (name, of, at) in twice {
            tracing::warn!("PC renderer: the card was lost twice when nothing but this pipeline was made, and is there now, so it is left out from now on: {name:032x} {of}");
            if let Some(broken) = pipelines.broken() {
                broken.add(*name, of);
            }
            if let Some(sheet) = sheet {
                sheet.hand.ends(*at);
                sheet.listed.fetch_add(1, Release);
            }
        }
    };
    // One that is there already tells it best, made once more: any that is missing may lose it as well.
    let asks = looked && !(first.is_empty() && twice.is_empty());
    let least = least.into_inner().unwrap_or_else(PoisonError::into_inner).filter(|_| asks);
    let mut is_well = false;
    if let Some((_, i)) = least {
        let (_, (of, quad)) = &wanted[i];
        let again = pipelines.makes_again(of, *quad);
        if pipelines.is_card_gone() {
            tracing::warn!("PC renderer: the card is lost over a pipeline that was made before: this process ends, and another one goes on");
            gone(CARD_LOST);
        }
        is_well = again.is_ok();
    }
    // Where none is there, one that is no suspect goes before them, alone too: if it is made, the card is well. (The last of all, which is the smallest: so that
    // is known soon.) And where nothing else is left at all, it has to do that this process got its device: no start would come to an end else.
    let others = turn.len() > first.len();
    if is_well || !others && looked {
        lists();
    }
    let control = others && asks && !is_well;
    turn.rotate_right(usize::from(control));
    let alone = first.len() + usize::from(control);
    // (Behind all others: then those are done, whatever becomes of these.)
    let behind = behind.into_inner().unwrap_or_else(PoisonError::into_inner);
    turn[alone..].sort_by_key(|(i, _)| behind.contains(i));
    if let Some(hand) = hand.filter(|_| looked) {
        // (Made after all, before the crash, or not wanted any more.)
        suspects.values().filter(|at| !first.values().any(|a| a == *at)).for_each(|&at| hand.ends(at));
    }
    let work: u32 = turn.iter().map(|(_, work)| work).sum();
    let (done, took, began, no_room) = (AtomicU32::new(0), AtomicU32::new(0), Instant::now(), AtomicUsize::new(0));
    let said = |made: usize| {
        let (done, took, minutes, failed) = (done.load(Relaxed), took.load(Relaxed), began.elapsed().as_secs_f64() / 60.0, lock(&failed));
        format!(
            "{made} of {} compiled in {minutes:.1} minutes, {:.0} % of the work ({done} ms expected, {took} on {threads} threads), {there} of {} were \
             there, {} cannot be{}{}; {}{}",
            turn.len(),
            f64::from(done) / f64::from(work.max(1)) * 100.0,
            wanted.len(),
            failed.len(),
            Some(no_room.load(Relaxed)).filter(|n| *n > 0).map_or(String::new(), |n| format!(" (for {n} of them there was no memory: the game makes those in play)")),
            if never > 0 { format!(", {never} the driver's compiler crashes on") } else { String::new() },
            pipelines.kept(),
            failed.first().map_or(String::new(), |f| format!("; the first that cannot be: {f}"))
        )
    };
    // (What waits for room when nobody wants to wait any more is not begun, and then not everything is there.)
    let (turn_of, over, skipped) = (filling::Turn::default(), AtomicBool::new(false), AtomicUsize::new(0));
    let tight = || filling::sees_to_room() && Memory::now().is_some_and(|now| now.is_tight());
    let (mut last, mut at, mut stuck) = (Instant::now(), 0, stuck::Watch::new());
    let longest = || pipelines.broken()?.longest();
    let mut looks = |made: usize| {
        // (Without somebody who starts another process there is nothing to be won by an end of this one.)
        let now = || {
            stuck::Now { longest: longest().map(|(name, ..)| name), made }
        };
        if hand.is_some()
            && let Some((code, why)) = stuck.look(now)
        {
            let of = longest().map_or(String::new(), |(name, of, _)| format!("{name:032x} {of}"));
            tracing::warn!("PC renderer: the driver's compiler does not come back from {of}: {why}. This process ends, and another one goes on: {}", said(made));
            gone(code);
        }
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
    let make = |k: usize| {
        let (i, work) = turn[k];
        let Some(_begun) = turn_of.begins(&tight, &|| over.load(Relaxed)) else { return drop(skipped.fetch_add(1, Relaxed)) };
        let (_, (of, quad)) = &wanted[i];
        let (began, suspect) = (Instant::now(), first.get(&i).copied());
        let (mut place, mut without) = (None, false);
        let mut begins = |name, of: &dyn std::fmt::Display| {
            if let Some(hand) = hand {
                place = begins_form(hand, suspect, place, name, of);
            }
        };
        let kept = pipelines.keep_told(of, *quad, &mut begins);
        if kept.is_ok() {
            lists();
        }
        if let Err(why) = kept {
            // (That is not the pipeline's doing, or nobody knows. Counted as one that cannot be, it would never be made: and with the card gone neither
            // would any behind it, and all of them would count as done.)
            // (One there is no memory for alone either cannot be made here. In play it may well be.)
            let gone_by = pipelines.is_card_gone();
            let none_left = !gone_by && filling::says_none_left(&why) && filling::was_short(began);
            without = none_left && suspect.is_some();
            no_room.fetch_add(usize::from(without), Relaxed);
            let ends_with = if gone_by { Some(CARD_LOST) } else { (none_left && suspect.is_none()).then_some(filling::NONE_LEFT) };
            if let Some(code) = ends_with {
                tracing::warn!(why, "PC renderer: the card is lost, or the driver has no memory left: this process ends, and another one goes on");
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
        // (A suspect of which no form was begun still has its place.)
        match hand.zip(place.or(suspect)) {
            Some((hand, at)) if without => hand.has_no_memory(at),
            Some((hand, at)) => hand.ends(at),
            None => {}
        }
        done.fetch_add(work, Relaxed);
    };
    let whole = looked
        && (alone == 0 || each(alone, 1, &mut looks, &make))
        && each(turn.len() - alone, threads, &mut |made| looks(alone + made), &|k| make(alone + k))
        && skipped.load(Relaxed) == 0;
    // (What the driver refuses with the card there tells as much of the card as what it makes.)
    if whole && !pipelines.is_card_gone() {
        lists();
    }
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

/// The place in `hand` of the form `name` of a pipeline, which is begun now; `before` is that of the form tried before it, and is given back. A `suspect`'s
/// first form is the one it has its place for; every one is made alone.
fn begins_form(hand: &InHand, suspect: Option<usize>, before: Option<usize>, name: Name, of: &dyn std::fmt::Display) -> Option<usize> {
    if let (Some(at), None) = (suspect, before) {
        hand.alone(at);
        return suspect;
    }
    if let Some(at) = before {
        hand.ends(at);
    }
    let place = hand.begins(name, of);
    if let Some(at) = place.filter(|_| suspect.is_some()) {
        hand.alone(at);
    }
    place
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
        let all: Vec<_> = (0..threads.max(1)).map(|_| driver::thread().spawn_scoped(s, work).expect("a thread for pipelines")).collect();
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
