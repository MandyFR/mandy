//! How much of the card's memory the game may take, and what goes beside it when that is not enough (`docs/PC_RENDER.md`, "A limit for the card's
//! memory").
//!
//! Windows says what it gives us of the card. The player may want less than all of it in use ([`set_most`]): of the whole card, as the system's own tools
//! show it, so what other programs hold comes off it ([`others_hold`]); a card of 12 GB with 8 asked for had 8.9 in use else. And with [`set_beside`] the textures of the
//! files go into ordinary memory where the card would come nearer than a tenth to that: the card reads them there over the bus, which is slow, but
//! what it draws into and its structures for rays keep their places. (Without it Windows chooses what goes, and brings it back late.)
//!
//! Unasked they go there only from a card that has more in use than Windows gives, and stays so ([`Fullness`]).
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_CUSTOM, D3D12_MEMORY_POOL_L0};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// Bytes the player wants in use on the card at the most (0: what Windows gives).
static MOST: AtomicU64 = AtomicU64::new(0);
/// Bytes of the card that other programs hold, as last taken.
static HELD: AtomicU64 = AtomicU64::new(0);
/// They follow by steps of this at the least: what others hold goes up and down a little all the time.
const STEP: u64 = 128 << 20;
static BESIDE: AtomicBool = AtomicBool::new(false);
/// The card has been over its limit for a while: textures go beside it though nobody asked for that. (origin: NOTICE.md)
static OVER: AtomicBool = AtomicBool::new(false);
/// So much too many is nothing yet, for so long; and with [`FAR`] too many it does not take that long.
const MARGIN: u64 = 64 << 20;
const LASTS: Duration = Duration::from_secs(3);
pub(super) const FAR: u64 = 256 << 20;
const LASTS_FAR: Duration = Duration::from_millis(500);
/// It ends when so much has been free for so long.
const ROOMY: u64 = 1 << 30;
const ROOMY_LASTS: Duration = Duration::from_secs(20);
/// Unasked, only what does not fit goes, for each of them costs time there: so much stays free, and they come back with so much more.
const CLOSE: u64 = 64 << 20;
const COMFORT_CLOSE: i64 = 64 << 20;
/// So much stays free under the limit at the least.
const FREE: u64 = 512 << 20;
/// So much of the PC's memory, and of what Windows can promise of it, is left to others.
const OTHERS: u64 = 2 << 30;
/// On a Mac this part of its memory is, if that is more: macOS packs memory up, and unpacks it again, long before nothing is free. (WinMac saw it do so
/// all the time with 14 % free of 24 GB.)
const OTHERS_OF_A_MAC: u64 = 8;

/// Macs with no more memory than this have half of it for the card where the player says nothing. D3DMetal gives the card four fifths of any Mac's memory, but the
/// game's own has to go there as well, some 8 GiB. A game that begins with less also wants less of the world at once (`system::small_card`). It has to be so
/// from the start: what D3DMetal once had it keeps (WinMac's docs/macos.md).
const SMALL_MAC: u64 = 18 << 30;

fn for_a_small_mac(all: u64) -> Option<u64> {
    (all <= SMALL_MAC).then_some(all / 2)
}

/// The limit that counts: the `player`'s, else a `small_mac`'s (0: none).
fn most_of(player: u64, small_mac: u64) -> u64 {
    if player == 0 { small_mac } else { player }
}

fn most() -> u64 {
    most_of(MOST.load(Relaxed), small_macs())
}

/// Whether this is a Mac with little memory, whatever limit the player sets.
pub(crate) fn on_a_small_mac() -> bool {
    small_macs() != 0
}

/// What such a Mac has for the card; 0: this is none.
fn small_macs() -> u64 {
    static SMALL: OnceLock<u64> = OnceLock::new();
    let small = || {
        // (`LEONIDA_NATIVE_MAC_GIB`: as if the Mac had so much memory, to try on a large one what a small one does.)
        let said = std::env::var("LEONIDA_NATIVE_MAC_GIB").ok().and_then(|v| v.trim().parse::<u64>().ok()).map(|gib| gib << 30);
        let all = said.or_else(|| of_the_pc().map(|all| all.ullTotalPhys));
        let small = crate::panels::on_mac().then_some(all).flatten().and_then(for_a_small_mac).unwrap_or(0);
        if small != 0 {
            tracing::info!("PC renderer: the card's memory: {} MiB at the most, as this Mac has {} GiB in all", small >> 20, all.unwrap_or(0) >> 30);
        }
        small
    };
    *SMALL.get_or_init(small)
}
/// Bytes of the PC's memory that old pictures have by now ([`super::asleep`]).
static ASLEEP: AtomicU64 = AtomicU64::new(0);

/// No more than so many MiB of the card's memory are to be in use; none: what Windows gives the game. Counts at once.
pub(crate) fn set_most(mib: Option<u64>) {
    let bytes = mib.unwrap_or(0) << 20;
    if MOST.swap(bytes, Relaxed) != bytes {
        // (What it was before is no limit that fell: lowered and raised again, it would be held low for two minutes.)
        *seen() = None;
        tracing::info!("PC renderer: the card's memory: {}", mib.map_or("as much as Windows gives".into(), |mib| format!("{mib} MiB at the most")));
    }
}

/// Textures of the files go into ordinary memory when the card's comes near its limit. Counts at once.
pub(crate) fn set_beside(on: bool) {
    if BESIDE.swap(on, Relaxed) != on {
        tracing::info!("PC renderer: textures go beside the card when its memory comes near the limit: {}", if on { "yes" } else { "no" });
    }
}

pub(crate) fn beside() -> bool {
    BESIDE.load(Relaxed) || OVER.load(Relaxed)
}

/// Whether the card has room for what comes quicker than it has to ([`super::gdeflate_loader`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pressure {
    Normal,
    Tight,
}

pub(super) fn pressure() -> Pressure {
    if beside() { Pressure::Tight } else { Pressure::Normal }
}

/// Whether they go there only because the card is over its limit.
fn unasked() -> bool {
    OVER.load(Relaxed) && !BESIDE.load(Relaxed)
}

/// How much has to be free besides before textures come back, where those who asked for it want `asked`.
pub(super) fn comfort(asked: i64) -> i64 {
    if unasked() { COMFORT_CLOSE } else { asked }
}

/// Since when the card has been over its limit, or roomy again.
#[derive(Default)]
pub(super) struct Fullness {
    over: bool,
    since: Option<Instant>,
}

impl Fullness {
    /// With `used` bytes of a limit of `room` at `now`: whether the card counts as too full.
    fn step(&mut self, [used, room]: [u64; 2], now: Instant) -> bool {
        let (turns, lasts) = match self.over {
            true => (used + ROOMY <= room, ROOMY_LASTS),
            false => (used > room + MARGIN, if used > room + FAR { LASTS_FAR } else { LASTS }),
        };
        if !turns {
            self.since = None;
        } else if now.saturating_duration_since(*self.since.get_or_insert(now)) >= lasts {
            *self = Fullness { over: !self.over, since: None };
        }
        self.over
    }

    /// The same for the game (`LEONIDA_NATIVE_CARD_RELIEF=1`: only then).
    pub(super) fn look(&mut self, memory: [u64; 2]) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("LEONIDA_NATIVE_CARD_RELIEF").is_ok_and(|v| v.trim() == "1") && !super::card::shares_memory()) {
            return;
        }
        let over = self.step(memory, Instant::now());
        if OVER.swap(over, Relaxed) != over {
            let [used, room] = memory.map(|bytes| bytes >> 20);
            let what = if over { "too full: textures of the files go beside it until the rest fits" } else { "roomy again: they stay on it" };
            tracing::info!("PC renderer: the card's memory ({used} of {room} MiB) is {what}");
        }
    }
}

/// What Windows gives us of the card, held low for a while after it fell.
///
/// Another program that takes memory of the card's lowers it at once, and what we have beyond it then goes out while the picture stands still (a port
/// measured 1.7 to 3 s for 512 MiB, on a card filled up to the limit from before). Such programs come and go: a video, a window, an overlay. Whoever fills
/// the card again as soon as one has gone is over the limit again with the next.
#[derive(Default)]
struct Steady {
    /// The most there was in each of the last three half seconds, the newest first, and when that began: a limit that is lower for less than this has
    /// not fallen, it only wavers.
    steps: [u64; 3],
    began: Option<Instant>,
    level: u64,
    /// The falls that still count, with what was left after each and when that was: the oldest and deepest first, each later one less deep than the one
    /// before it. (One that is as deep or deeper takes the place of those, and it takes a second at the least to fall: so there are never many.)
    low: Vec<(u64, Instant)>,
}

const WAVERS: Duration = Duration::from_millis(500);
const FELL: u64 = 64 << 20;
const STAYS_LOW: Duration = Duration::from_secs(120);

impl Steady {
    /// What to go by at `now`, with a limit of `room`: never more than that.
    fn step(&mut self, room: u64, now: Instant) -> u64 {
        match self.began.map(|began| now.saturating_duration_since(began)) {
            Some(passed) if passed < WAVERS => self.steps[0] = self.steps[0].max(room),
            Some(passed) if passed < 3 * WAVERS => (self.steps, self.began) = ([room, self.steps[0], self.steps[1]], Some(now)),
            _ => (self.steps, self.began) = ([room; 3], Some(now)),
        }
        let level = self.steps.into_iter().max().unwrap_or(room);
        let fell = level + FELL <= std::mem::replace(&mut self.level, level);
        self.low.retain(|&(_, since)| now.saturating_duration_since(since) < STAYS_LOW);
        // (Where it sinks a little at a time that is no fall, and the last one that is not deeper keeps its time.)
        let mut since = fell.then_some(now);
        while let Some((_, at)) = self.low.pop_if(|&mut (low, _)| level <= low) {
            since = since.or(Some(at));
        }
        self.low.extend(since.map(|since| (level, since)));
        self.low.first().map_or(room, |&(low, _)| low.min(room))
    }
}

/// What Windows gave us of a card of 8 GB while the game's window was in front.
///
/// As soon as another window is, it gives some 750 MiB less, also with memory free all over the card; and it need not take anything away. The textures went
/// by that, and by [`Steady`] for two minutes more once the game was in front again. So what there was in front counts on, unless memory of ours lies
/// outside the card: then Windows wants it for somebody, and what it says counts until the game has been in front for a while. (origin: NOTICE.md)
#[derive(Default)]
struct Front {
    room: u64,
    /// When another window was last seen in front.
    away: Option<Instant>,
    /// Something was moved out since.
    moved: bool,
}

const EIGHT: std::ops::RangeInclusive<u64> = 7680 << 20..=8704 << 20;
/// Windows takes a moment to give all of it back.
const BACK: Duration = Duration::from_secs(5);

impl Front {
    fn sees(&mut self, room: u64, in_front: bool, outside: u64, now: Instant) {
        if !in_front {
            self.away = Some(now);
        }
        if self.away.is_none_or(|at| now.saturating_duration_since(at) >= BACK) {
            *self = Front { room, away: None, moved: false };
        } else {
            self.moved |= outside >= super::strayed::WORTH_A_WORD;
        }
    }

    /// What counts where Windows gives `room`. (With a quarter less than in front somebody else has the card.)
    fn gives(&self, room: u64) -> u64 {
        let counts_on = self.away.is_some() && !self.moved && room >= self.room / 4 * 3;
        if counts_on { room.max(self.room) } else { room }
    }
}

static FRONT: std::sync::Mutex<Option<Front>> = std::sync::Mutex::new(None);

/// Whether this is a card for that. (Nobody says under Wine what was moved out. `LEONIDA_NATIVE_CARD_BEHIND=0`: the limit as Windows says it.)
fn counts_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let Some(card) = super::card::get() else { return false };
    *ON.get_or_init(|| EIGHT.contains(&card.memory) && !super::card::shares_memory() && !crate::panels::on_wine() && super::stays_on("LEONIDA_NATIVE_CARD_BEHIND"))
}

fn in_front() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut whose = 0;
    // SAFETY: plain questions.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut whose) };
    whose == std::process::id()
}

fn seen() -> std::sync::MutexGuard<'static, Option<Steady>> {
    static SEEN: std::sync::Mutex<Option<Steady>> = std::sync::Mutex::new(None);
    SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The same for the game. `LEONIDA_NATIVE_CARD_STEADY=0`: the limit as it is at the moment.
pub(super) fn steady(room: u64) -> u64 {
    if counts_on() {
        FRONT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_default().sees(room, in_front(), super::strayed::bytes(), Instant::now());
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("LEONIDA_NATIVE_CARD_STEADY").map_or(true, |v| v.trim() != "0")) {
        return room;
    }
    let mut seen = seen();
    let seen = seen.get_or_insert_default();
    let was = seen.low.first().map(|low| low.0);
    let goes_by = seen.step(room, Instant::now());
    let is = seen.low.first().map(|low| low.0);
    // (It fell, the lowest is over and another counts, or all are. Not where it only sinks further.)
    if is > was || is.is_none() && was.is_some() {
        let (room, goes_by) = (room >> 20, goes_by >> 20);
        tracing::info!("PC renderer: Windows gives {room} MiB of the card; the textures go by {goes_by}{}", if is.is_none() { " again" } else if was.is_some() { " still: a later fall counts" } else { " for two minutes: it fell" });
    }
    goes_by
}

/// Whether there is one: the player's, or a small Mac's.
pub(crate) fn is_set() -> bool {
    most() != 0
}

/// Other programs hold so many bytes of the card now.
pub(crate) fn others_hold(bytes: u64) {
    let was = HELD.load(Relaxed);
    if bytes.abs_diff(was) < STEP {
        return;
    }
    HELD.store(bytes, Relaxed);
    if is_set() {
        tracing::info!("PC renderer: the card's memory: other programs hold {} MiB, {} are the game's", bytes >> 20, of(u64::MAX) >> 20);
    }
}

/// Of so many bytes that there are, those the game may have.
pub(crate) fn of(bytes: u64) -> u64 {
    let bytes = if counts_on() { FRONT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().map_or(bytes, |front| front.gives(bytes)) } else { bytes };
    match most() {
        0 => bytes,
        most => bytes.min(ours(most, HELD.load(Relaxed))),
    }
}

/// What the game may have of the card's memory, with `used` that it has and `given` by Windows ([`set_most`]). On a Mac less, as the Mac's memory fills up.
pub(super) fn room([used, given]: [u64; 2]) -> u64 {
    static MAC: OnceLock<bool> = OnceLock::new();
    let given = of(given);
    match MAC.get_or_init(crate::panels::on_mac).then(of_the_pc).flatten() {
        Some(mac) => of_a_macs(given, used, mac.ullAvailPhys, mac.ullTotalPhys),
        None => given,
    }
}

/// The same on a Mac with `free` of `all` its memory. The card has none of its own there: what the game's own memory takes, and other programs, is gone for
/// the card too, and the driver's figure (28 of 36 GiB, whatever happens) knows nothing of it.
fn of_a_macs(given: u64, used: u64, free: u64, all: u64) -> u64 {
    given.min((used + free).saturating_sub(OTHERS.max(all / OTHERS_OF_A_MAC)))
}

/// The game's part of `most` bytes for the whole card: less what `others` hold, an eighth at the most: what does not fit is taken
/// from the textures alone, which were at their coarsest with a quarter.
fn ours(most: u64, others: u64) -> u64 {
    most - others.min(most / 8)
}

/// What is left until textures go beside the card (below nought: what is over), with `used` bytes of a limit of `room`.
pub(super) fn left([used, room]: [u64; 2]) -> i64 {
    let line = room.saturating_sub((room / 10).max(FREE));
    line as i64 - used as i64
}

/// The same for the textures of the files, which only make as much room as it takes where nobody asked for more.
pub(super) fn left_for_files([used, room]: [u64; 2]) -> i64 {
    if unasked() { room.saturating_sub(CLOSE) as i64 - used as i64 } else { left([used, room]) }
}

/// Memory of the PC's own that only the card uses.
pub(super) fn ordinary() -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_CUSTOM,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE,
        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
        ..Default::default()
    }
}

fn of_the_pc() -> Option<MEMORYSTATUSEX> {
    // SAFETY: a plain question with a structure that says how large it is.
    unsafe {
        let mut all: MEMORYSTATUSEX = std::mem::zeroed();
        all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        let known = GlobalMemoryStatusEx(&mut all) != 0;
        // (What is held for the game is there for it.)
        all.ullAvailPageFile += super::page_file::held();
        known.then_some(all)
    }
}

/// How many bytes Windows can still promise anybody.
pub(super) fn commit_left() -> Option<u64> {
    of_the_pc().map(|all| all.ullAvailPageFile)
}

/// How many bytes of the PC's memory nobody has, for the tests. (Wine on a Mac counts as vm_stat does: what is free and what is inactive, and what the card has is neither.)
#[cfg(test)]
pub(super) fn free() -> Option<u64> {
    of_the_pc().map(|all| all.ullAvailPhys)
}

/// The PC's memory in bytes: all there is, what is free of it, and what Windows can still promise.
fn pcs() -> Option<[u64; 3]> {
    of_the_pc().map(|all| [all.ullTotalPhys, all.ullAvailPhys, all.ullAvailPageFile])
}

/// Old pictures have so many bytes of it now.
pub(super) fn set_asleep(bytes: u64) {
    ASLEEP.store(bytes, Relaxed);
}

#[cfg(test)]
pub(super) fn asleep() -> u64 {
    ASLEEP.load(Relaxed)
}

/// Whether the PC has so many bytes of its memory for the card, with enough left for everybody else.
pub(super) fn ordinary_has(bytes: u64) -> bool {
    pcs().is_some_and(|pc| fits(pc, ASLEEP.load(Relaxed), bytes))
}

/// `asleep`: what old pictures have. They may go below [`OTHERS`], and as much of it as they may take counts as free here: else nobody would have room for
/// anything more once they are there, and the engine's textures would stay small on a card that has room again.
fn fits([all, free, promise]: [u64; 3], asleep: u64, bytes: u64) -> bool {
    (free + asleep.min(OTHERS - free_beside_asleep(all))).min(promise) >= bytes + OTHERS
}

/// The same for an old picture ([`super::asleep`]), which may take what the textures kept in the PC's memory leave free.
pub(super) fn ordinary_has_for_asleep(bytes: u64) -> bool {
    pcs().is_some_and(|pc| fits_asleep(pc, bytes))
}

fn fits_asleep([all, free, promise]: [u64; 3], bytes: u64) -> bool {
    // (What Windows can promise is another matter: at the end of that the game stops, however much is free.)
    free >= bytes + free_beside_asleep(all) && promise >= bytes + OTHERS
}

/// So much of a PC's memory stays free beside old pictures: a sixteenth, which is 1 GiB of 16, and [`OTHERS`] from 32 on. The textures kept for later
/// ([`super::host_cache`]) fill the memory until [`OTHERS`] are free, so by that line there was next to never room on a PC with 16 GB, and old pictures
/// stayed on a full card. Those textures give way to what comes here. (Windows says a little less than what is built in. origin: NOTICE.md)
/// `LEONIDA_NATIVE_PICTURES_SLEEP_CLOSER=0`: [`OTHERS`] on every PC.
fn free_beside_asleep(all: u64) -> u64 {
    static CLOSER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *CLOSER.get_or_init(|| super::stays_on("LEONIDA_NATIVE_PICTURES_SLEEP_CLOSER")) { sixteenth(all) } else { OTHERS }
}

fn sixteenth(all: u64) -> u64 {
    (all.next_multiple_of(4 << 30) / 16).clamp(1 << 30, OTHERS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_behind_another_window_keeps_its_limit_while_nothing_is_moved_out() {
        const MIB: u64 = 1 << 20;
        assert!([7899, 8018, 8188].iter().all(|mib| EIGHT.contains(&(mib * MIB))) && [6141, 10_053, 12_282].iter().all(|mib| !EIGHT.contains(&(mib * MIB))));
        let begun = Instant::now();
        let at = |seconds| begun + Duration::from_secs(seconds);
        let mut front = Front::default();
        assert_eq!(front.gives(7041 * MIB), 7041 * MIB, "nothing was seen yet");
        front.sees(7041 * MIB, true, 0, at(0));
        assert_eq!([7041, 7300, 6309].map(|mib| front.gives(mib * MIB) / MIB), [7041, 7300, 6309], "in front it is what Windows says");
        // Another window, and back: until Windows has given all of it back.
        let mut went = at(0);
        for second in 1..200 {
            front.sees(front.gives(6309 * MIB), false, 0, at(second));
            went = at(second);
            assert_eq!([6309, 7300, 5000, 0].map(|mib| front.gives(mib * MIB) / MIB), [7041, 7300, 5000, 0]);
        }
        front.sees(front.gives(6309 * MIB), true, 0, went + Duration::from_secs(4));
        assert_eq!(front.gives(6309 * MIB), 7041 * MIB);
        front.sees(7050 * MIB, true, 0, went + BACK);
        assert_eq!(front.gives(6309 * MIB), 6309 * MIB, "in front for good");
        // Something was moved out: what Windows says counts, until the game was in front for a while, also where it is back before.
        front.sees(6309 * MIB, false, 0, at(300));
        assert_eq!(front.gives(6309 * MIB), 7050 * MIB);
        for outside in [super::super::strayed::WORTH_A_WORD, 0] {
            front.sees(6309 * MIB, false, outside, at(301));
            assert_eq!(front.gives(6309 * MIB), 6309 * MIB);
        }
        front.sees(7045 * MIB, true, 0, at(306));
        front.sees(7045 * MIB, false, 0, at(307));
        assert_eq!(front.gives(6309 * MIB), 7045 * MIB);
    }

    #[test]
    fn the_game_gets_what_others_leave_and_seven_eighths_at_the_least() {
        const MIB: u64 = 1 << 20;
        assert_eq!([0, 900, 3000].map(|others| ours(8192 * MIB, others * MIB) / MIB), [8192, 7292, 7168]);
    }

    /// Old pictures may go into the memory of a PC with 16 GB as well, and never into the last of what Windows can promise.
    #[test]
    fn a_pc_with_less_memory_keeps_less_of_it_free_beside_old_pictures() {
        const MIB: u64 = 1 << 20;
        // (Windows says a little less than what is built in.)
        for (built_in, stays) in [(8, 1024), (16, 1024), (24, 1536), (32, 2048), (64, 2048)] {
            let all = built_in * 1024 * MIB - 150 * MIB;
            let fits = |free: u64, promise: u64| fits_asleep([all, free * MIB, promise * MIB], 32 * MIB);
            assert_eq!([fits(stays + 31, 8192), fits(stays + 32, 8192)], [false, true], "{built_in} GB");
            assert_eq!([fits(6144, 2048 + 31), fits(6144, 2048 + 32)], [false, true], "{built_in} GB, by what Windows promises");
        }
    }

    /// What they have does not count against anybody else, down to where they stop themselves and no further.
    #[test]
    fn old_pictures_take_no_room_from_others() {
        const MIB: u64 = 1 << 20;
        for (built_in, asleep, stays) in [(16, 0, 2048), (16, 512, 1536), (16, 1024, 1024), (16, 4096, 1024), (24, 4096, 1536), (32, 4096, 2048)] {
            let has = |free: u64, promise: u64| fits([built_in * 1024 * MIB - 150 * MIB, free * MIB, promise * MIB], asleep * MIB, 32 * MIB);
            assert_eq!([has(stays + 31, 8192), has(stays + 32, 8192)], [false, true], "{built_in} GB, {asleep} MiB of them");
            assert_eq!([has(6144, 2048 + 31), has(6144, 2048 + 32)], [false, true], "{built_in} GB, by what Windows promises");
        }
    }

    #[test]
    fn a_card_that_stays_over_its_limit_is_too_full_until_it_has_been_roomy() {
        const ROOM: u64 = 5845;
        let begins = Instant::now();
        let mut card = Fullness::default();
        let mut at = |used: u64, ms: u64| card.step([used << 20, ROOM << 20], begins + Duration::from_millis(ms));
        assert!(!at(ROOM + 60, 0) && !at(ROOM + 60, 60_000), "within the margin");
        assert!(!at(ROOM + 100, 61_000) && !at(ROOM, 63_000) && !at(ROOM + 100, 64_000) && !at(ROOM + 100, 66_900), "it passed once: anew");
        assert!(at(ROOM + 100, 67_000));
        assert!(at(ROOM - 500, 70_000) && at(ROOM - 500, 200_000), "that is not roomy");
        assert!(at(ROOM - 1024, 201_000) && at(ROOM - 1024, 220_900) && !at(ROOM - 1024, 221_000));
        // As a player's card was.
        assert!(!at(ROOM + 525, 230_000) && !at(ROOM + 525, 230_400) && at(ROOM + 525, 230_500));
    }

    #[test]
    fn a_limit_that_fell_counts_for_two_minutes_and_one_that_wavers_does_not() {
        let begins = Instant::now();
        let mut seen = Steady::default();
        // Asked every tenth of a second.
        let mut until = |room: u64, from: u64, to: u64| (from..to).map(|t| seen.step(room << 20, begins + Duration::from_millis(100 * t)) >> 20).last().unwrap();
        assert_eq!(until(6000, 0, 100), 6000);
        assert_eq!(until(5800, 100, 102), 5800, "never more than there is");
        assert_eq!(until(6000, 102, 200), 6000, "that was nothing");
        assert_eq!(until(5500, 200, 300), 5500);
        assert_eq!(until(6000, 300, 1300), 5500, "back, and not gone by yet");
        assert_eq!(until(5300, 1300, 1400), 5300);
        assert_eq!(until(6000, 1400, 2500), 5300, "anew from the second fall");
        assert_eq!(until(6000, 2500, 2700), 6000);
        assert_eq!(until(6400, 2700, 2800), 6400, "more is taken at once");
    }

    /// One that fell far once and wavers a little from then on is held as low as it was then for two minutes, not for as long as it wavers.
    #[test]
    fn a_fall_counts_for_its_own_two_minutes_whatever_comes_after_it() {
        let begins = Instant::now();
        // The limits in MiB, each up to a second, asked ten times in each; what is gone by at the end of each.
        let goes_by = |limits: &[(u64, u64)]| {
            let (mut seen, mut at) = (Steady::default(), 0);
            limits.iter().map(|&(room, until)| (10 * std::mem::replace(&mut at, until)..10 * until).map(|t| seen.step(room << 20, begins + Duration::from_millis(100 * t)) >> 20).last().unwrap()).collect::<Vec<_>>()
        };
        // Something small comes once a minute, for ten seconds.
        let wavers = goes_by(&[(7168, 10), (4096, 20), (7168, 70), (7065, 80), (7168, 130), (7065, 140), (7168, 190), (7065, 200), (7168, 250), (7065, 260), (7168, 370), (7168, 390)]);
        assert_eq!(wavers, [7168, 4096, 4096, 4096, 4096, 7065, 7065, 7065, 7065, 7065, 7065, 7168]);
        // As deep once more: from then on.
        assert_eq!(goes_by(&[(7168, 10), (4096, 20), (7168, 110), (4096, 120), (7168, 220), (7168, 240)]), [7168, 4096, 4096, 4096, 4096, 7168]);
        // Deeper: the same, and the first is not come back to.
        assert_eq!(goes_by(&[(7168, 10), (6144, 20), (7168, 110), (4096, 120), (7168, 220), (7168, 240)]), [7168, 6144, 6144, 4096, 4096, 7168]);
        // Less deep just before the first is over: that one counts for its own two minutes.
        assert_eq!(goes_by(&[(7168, 10), (4096, 20), (7168, 110), (6144, 120), (7168, 130), (7168, 140), (7168, 230), (7168, 250)]), [7168, 4096, 4096, 4096, 4096, 6144, 6144, 7168]);
        // Less deep than the first and deeper than the second: the second is forgotten, the first is not.
        assert_eq!(
            goes_by(&[(7168, 10), (4096, 20), (7168, 50), (6144, 60), (7168, 90), (5120, 100), (7168, 125), (7168, 140), (7168, 205), (7168, 220)]),
            [7168, 4096, 4096, 4096, 4096, 4096, 4096, 5120, 5120, 7168]
        );
        // It sinks by less than a fall at a time: as low as it came, and no longer than the fall counts.
        assert_eq!(goes_by(&[(7168, 10), (4096, 20), (4050, 30), (4000, 40), (7168, 120), (7168, 140)]), [7168, 4096, 4050, 4000, 4000, 7168]);
    }

    /// However often it falls, few of the falls are kept: one of all that are as deep, and of those that are each less deep no more than two minutes hold.
    #[test]
    fn few_falls_are_kept_however_often_it_falls() {
        let begins = Instant::now();
        let most = |depth: &dyn Fn(u64) -> u64| {
            let mut seen = Steady::default();
            // Up for two seconds and down for two, for ten minutes.
            (0..6000).map(|t| {
                let room = if t / 20 % 2 == 0 { 7168 } else { depth(t / 40) };
                seen.step(room << 20, begins + Duration::from_millis(100 * t));
                seen.low.len()
            }).max()
        };
        assert_eq!(most(&|_| 4096), Some(1));
        assert_eq!(most(&|n| 6000 - n), Some(1), "each deeper than all before it");
        assert_eq!(most(&|n| 4096 + n), Some(30), "each less deep: those of two minutes");
    }

    /// The player lowers the number and raises it again: that is no limit that fell.
    #[test]
    fn a_number_the_player_changes_is_not_held_low() {
        // (Numbers no card has, so that no test beside this one goes by them.)
        let most = |tib: u64| set_most(Some(tib << 20));
        let fell = || Some(Steady { steps: [5500 << 20; 3], began: Some(Instant::now()), level: 5500 << 20, low: vec![(5500 << 20, Instant::now())] });
        most(2);
        *seen() = fell();
        most(2);
        assert!(seen().as_ref().is_some_and(|seen| !seen.low.is_empty()), "the same number changes nothing");
        most(1);
        assert!(seen().as_ref().is_none_or(|seen| seen.low.is_empty()), "lowered");
        *seen() = fell();
        set_most(None);
        assert!(seen().as_ref().is_none_or(|seen| seen.low.is_empty()), "and taken away");
    }

    #[test]
    fn a_tenth_stays_free_and_half_a_gigabyte_at_the_least() {
        const GIB: u64 = 1 << 30;
        assert_eq!(left([4 * GIB, 10 * GIB]), 5 * GIB as i64);
        assert_eq!(left([4 * GIB, 4 * GIB]), -(FREE as i64));
        assert_eq!(left([GIB, 0]), -(GIB as i64));
    }

    /// A Mac with 16 or 18 GB says it has more for the card than it can do without; the larger ones are left as they are.
    #[test]
    fn a_small_mac_has_half_its_memory_for_the_card() {
        const GIB: u64 = 1 << 30;
        assert_eq!([8, 16, 18].map(|all| for_a_small_mac(all * GIB)), [4, 8, 9].map(|card| Some(card * GIB)));
        assert_eq!([24, 32, 36, 128].map(|all| for_a_small_mac(all * GIB)), [None; 4]);
        // (Windows' count of the memory may be a little less than there is.)
        assert_eq!(for_a_small_mac(16 * GIB - 1), Some(8 * GIB - 1));
        assert_eq!([most_of(0, 8 * GIB), most_of(20 * GIB, 8 * GIB), most_of(6 * GIB, 0), most_of(0, 0)], [8 * GIB, 20 * GIB, 6 * GIB, 0], "what the player says counts");
    }

    /// A Mac's card has no memory of its own: what the game's own memory and other programs take is not there for the card either.
    #[test]
    fn a_macs_card_may_have_what_nobody_else_has() {
        const GIB: u64 = 1 << 30;
        // Plenty is free: as much as the driver gives.
        assert_eq!(of_a_macs(24 * GIB, GIB, 30 * GIB, 32 * GIB), 24 * GIB);
        // It has 12 GiB, and 6 are free: it may have 2 more, and an eighth of the Mac's 32 is left to others.
        assert_eq!(of_a_macs(24 * GIB, 12 * GIB, 6 * GIB, 32 * GIB), 14 * GIB);
        // A small Mac leaves them 2 GiB all the same.
        assert_eq!(of_a_macs(6 * GIB, 3 * GIB, 3 * GIB, 8 * GIB), 4 * GIB);
        // Less is free than they are left: it has too much already.
        assert_eq!(of_a_macs(24 * GIB, 12 * GIB, GIB, 32 * GIB), 9 * GIB);
        assert_eq!(of_a_macs(24 * GIB, GIB, GIB, 32 * GIB), 0);
    }
}