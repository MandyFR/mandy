//! How a present goes with the screen's refreshes (`docs/PC_RENDER.md`, "Pace"), as the player wants it: at once, on every so many of them
//! (`sync_interval`, or `LEONIDA_NATIVE_VSYNC=1` for each), or evenly (`pace`).
//!
//! Frames come out of the card at uneven times, and a screen without a variable rate shows each for as many refreshes as that happens to take. With a
//! pace each frame of the world stays for the same number of them: the present waits for the refresh its frame is due after. One that is late goes at
//! once, and it is counted from there. `auto` begins with as many as come closest to 30 frames a second. While nearly all frames would be there a
//! refresh earlier it goes down by one every 48 of them, until one fewer does not hold. From then on: when more than a quarter of 192 frames were late,
//! each stays for one more; now and then one fewer is tried, and kept if no more than a sixth is late. From Mandy's `refreshpace.rs`
//! (GPL-3.0-or-later).
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::{IDXGIOutput, IDXGISwapChain3};
use windows::core::Interface;

/// Nought: not at all; less: as few as go.
static PACE: AtomicI32 = AtomicI32::new(0);
static INTERVAL: AtomicU32 = AtomicU32::new(0);

pub(crate) fn set_pace(refreshes: i32) {
    PACE.store(refreshes.clamp(-1, 64), Relaxed);
}

/// Presents wait for the screen here, evenly or not.
pub(super) fn sees_to_it() -> bool {
    PACE.load(Relaxed) != 0 || interval() != 0
}

/// Every present waits for so many refreshes; nothing: as `LEONIDA_NATIVE_VSYNC` has it.
pub(crate) fn set_interval(refreshes: Option<u32>) {
    INTERVAL.store(refreshes.unwrap_or(0).min(4), Relaxed);
}

/// How many refreshes a present waits for (0: none).
pub(super) fn interval() -> u32 {
    match INTERVAL.load(Relaxed) {
        0 => unsaid(),
        n => n,
    }
}

/// How long the engine's frames are to be, in microseconds ([`super::pace`]); 0: nobody said yet.
static LENGTH: AtomicU64 = AtomicU64::new(0);

pub(super) fn frames_are(long: Duration) {
    LENGTH.store(long.as_micros() as u64, Relaxed);
}

/// For how many refreshes each picture stays on a Mac's screen. The engine's frames, and those generated between them, are sent at even steps, but the card
/// is at the next frame then and comes to them early or late, by up to a step: at 120 refreshes a second, one in three was seen for one too few or too
/// many (measured, `docs/macos.md`). A present that says how long it stays is kept until then by the system, whenever the card was through with it.
///
/// By how long frames are to be, not by how long they took: a picture that stays holds up those behind it, and what holds them up would be taken for their
/// own length. Frames that take longer are shown as they come.
#[derive(Default)]
pub(super) struct Stays {
    shown: u32,
}

impl Stays {
    /// The most a present can say.
    const MOST: f64 = 4.0;
    /// One in so many stays for one fewer. What a late picture, or a screen a little slower than it says, has put behind catches up by that.
    const CATCHES_UP: u32 = 128;

    /// One more picture, with `each` generated to every frame, on a screen of `hertz` (0: not known). 0: it goes as it comes.
    pub(super) fn next(&mut self, each: u32, hertz: u32) -> u32 {
        self.of(LENGTH.load(Relaxed), each, hertz)
    }

    fn of(&mut self, microseconds: u64, each: u32, hertz: u32) -> u32 {
        let refreshes = microseconds as f64 / 1e6 / f64::from(each + 1) * f64::from(hertz);
        // (The lower number: more than the frames bring would hold them up. A little below a whole one is that one still.)
        let stays = (refreshes + 0.1).min(Self::MOST) as u32;
        self.shown = self.shown.wrapping_add(1);
        stays.saturating_sub(u32::from(stays > 1 && self.shown.is_multiple_of(Self::CATCHES_UP)))
    }
}

/// The same while the settings say nothing. (The title's own number for it, which waits at its console's screen, is not read here.)
pub(crate) fn unsaid() -> u32 {
    static ALWAYS: OnceLock<bool> = OnceLock::new();
    u32::from(*ALWAYS.get_or_init(|| super::screen::on("LEONIDA_NATIVE_VSYNC")))
}

/// How even it is to be, and has been.
#[derive(Debug, Default)]
struct Count {
    /// A frame stays for so many refreshes.
    refreshes: u32,
    frames: u32,
    late: u32,
    /// So many of them would have been in time with one refresh fewer.
    spare: u32,
    /// Frames until one fewer may be tried, and how long that is after a try that failed.
    hold: u32,
    again: u32,
    tries: bool,
    /// No try has failed yet: one fewer is tried as soon as the frames have the time for it. (Only now and then, a fast PC with a screen of 100 Hz stood
    /// at 33 frames a second for half a minute, and one of 240 Hz took a minute and a half to get to its rate.)
    quick: bool,
}

impl Count {
    const SOON: u32 = 384;
    const LATER: u32 = 2048;
    const LATEST: u32 = 16384;
    /// So many frames say enough of whether one fewer goes.
    const FEW: u32 = 48;

    fn from(refreshes: u32) -> Count {
        Count { refreshes, hold: Self::LATER / 2, again: Self::LATER, quick: true, ..Default::default() }
    }

    /// One more frame; `spare`: it would have been in time with one refresh fewer. How many refreshes from now on, if that is another number.
    fn frame(&mut self, late: bool, spare: bool) -> Option<u32> {
        self.frames += 1;
        self.late += u32::from(late);
        self.spare += u32::from(spare);
        self.hold = self.hold.saturating_sub(1);
        let fails = self.tries && (self.frames >= Self::FEW && self.late * 3 > self.frames || self.frames >= 192 && self.late * 6 > self.frames);
        let was = self.refreshes;
        if fails {
            self.refreshes += 1;
            self.tries = false;
            if std::mem::take(&mut self.quick) {
                self.hold = Self::LATER / 2;
            } else {
                self.again = (self.again * 2).min(Self::LATEST);
                self.hold = self.again;
            }
        } else if self.quick && self.refreshes > 1 && self.frames >= Self::FEW && self.spare * 16 >= self.frames * 15 {
            self.refreshes -= 1;
            self.tries = true;
        } else if self.frames >= 192 {
            if self.tries {
                (self.tries, self.again, self.hold) = (false, Self::LATER, Self::SOON);
            } else if self.late * 4 > self.frames && self.refreshes < 64 {
                self.refreshes += 1;
                (self.again, self.hold) = (Self::LATER, Self::SOON);
            } else if self.hold == 0 && self.refreshes > 1 {
                self.refreshes -= 1;
                self.tries = true;
            }
            (self.frames, self.late, self.spare) = (0, 0, 0);
        }
        if self.refreshes == was {
            return None;
        }
        (self.frames, self.late, self.spare) = (0, 0, 0);
        Some(self.refreshes)
    }
}

/// The screen a window is on, and what was shown on it last.
struct Paced {
    chain: usize,
    wish: i32,
    /// None: its refreshes cannot be waited for.
    screen: Option<IDXGIOutput>,
    refresh: Duration,
    shown: Option<Instant>,
    count: Count,
}

// SAFETY: an object of DXGI's, which any thread may use; one at a time does, behind the lock.
unsafe impl Send for Paced {}

/// How long a refresh takes: the shortest of a few that are waited for.
fn measured(screen: &IDXGIOutput) -> Option<Duration> {
    let mut last: Option<Instant> = None;
    let mut shortest: Option<Duration> = None;
    for _ in 0..7 {
        // SAFETY: a wait on a live object.
        unsafe { screen.WaitForVBlank() }.ok()?;
        let now = Instant::now();
        // (The first wait begins anywhere; one that ends at once was none.)
        let took = last.replace(now).map(|last| now - last).filter(|took| *took > Duration::from_micros(500));
        shortest = shortest.into_iter().chain(took).min();
    }
    shortest
}

impl Paced {
    fn new(chain: &IDXGISwapChain3, wish: i32) -> Paced {
        // SAFETY: a plain question.
        let screen = unsafe { chain.GetContainingOutput() }.ok();
        let refresh = screen.as_ref().and_then(measured);
        let refreshes = match (refresh, wish) {
            (Some(refresh), ..0) => (1.0 / 30.0 / refresh.as_secs_f64()).round().max(1.0) as u32,
            _ => wish.max(1) as u32,
        };
        match refresh {
            Some(refresh) => tracing::info!("pace: each frame stays for {refreshes} refreshes of {refresh:?}{}", if wish < 0 { ", until more or fewer go better" } else { "" }),
            None => tracing::warn!("pace: the screen's refreshes cannot be waited for: frames are shown as they come"),
        }
        let (screen, refresh) = (screen.filter(|_| refresh.is_some()), refresh.unwrap_or_default());
        Paced { chain: chain.as_raw() as usize, wish, screen, refresh, shown: None, count: Count::from(refreshes) }
    }

    /// Waits until the frame is due. Whether it is paced at all.
    fn wait(&mut self, world: bool) -> bool {
        let Some(screen) = &self.screen else { return false };
        let (Some(shown), true) = (self.shown, world) else {
            // (Menus and the pictures while the game loads go at once.)
            self.shown = world.then(Instant::now);
            return true;
        };
        let (due, half, ready) = (shown + self.refresh * self.count.refreshes, self.refresh / 2, Instant::now());
        for _ in 0..self.count.refreshes + 2 {
            if Instant::now() + half >= due {
                break;
            }
            // SAFETY: a wait on a live object.
            if unsafe { screen.WaitForVBlank() }.is_err() {
                self.screen = None;
                return false;
            }
        }
        self.shown = Some(Instant::now());
        let before = self.count.refreshes;
        if self.wish < 0
            && let Some(now) = self.count.frame(ready > due + half, ready + self.refresh <= due + half)
        {
            tracing::info!("pace: each frame stays for {now} refreshes and no longer for {before}: {:.1} a second", 1.0 / (self.refresh.as_secs_f64() * f64::from(now)));
        }
        true
    }
}

/// Whether the frames are the world's, by how much is drawn for them.
struct World {
    is: bool,
    /// Frames in a row that say otherwise.
    other: u32,
}

impl World {
    /// Menus and the pictures while the game loads have fewer draws.
    const DRAWS: u64 = 200;
    /// (With the map open a frame has about as many: taken one by one, some were paced and their neighbours not, and the rate jumped.)
    const LASTS: u32 = 30;

    fn frame(&mut self, draws: u64) -> bool {
        self.other = if (draws >= Self::DRAWS) == self.is { 0 } else { self.other + 1 };
        if self.other >= Self::LASTS {
            (self.is, self.other) = (!self.is, 0);
        }
        self.is
    }
}

/// Before a present; `drawn`: all draws so far. Whether the present is to be one that cannot tear.
pub(super) fn wait(chain: &IDXGISwapChain3, drawn: u64) -> bool {
    static NOW: Mutex<Option<Paced>> = Mutex::new(None);
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    static WORLD: Mutex<World> = Mutex::new(World { is: false, other: 0 });
    let draws = drawn.saturating_sub(DRAWN.swap(drawn, Relaxed));
    let world = WORLD.lock().unwrap_or_else(PoisonError::into_inner).frame(draws);
    let wish = PACE.load(Relaxed);
    let mut now = NOW.lock().unwrap_or_else(PoisonError::into_inner);
    if wish == 0 {
        *now = None;
        return false;
    }
    if now.as_ref().is_none_or(|p| (p.chain, p.wish) != (chain.as_raw() as usize, wish)) {
        *now = Some(Paced::new(chain, wish));
    }
    now.as_mut().is_some_and(|p| p.wait(world))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// So many frames of which every `nth` is late (0: none): what came of it last.
    fn frames(c: &mut Count, n: u32, nth: u32) -> Option<u32> {
        (1..=n).filter_map(|i| c.frame(nth > 0 && i % nth == 0, false)).last()
    }

    /// Frames that take so many refreshes each, until `n` were shown: how many each stays for then.
    fn taking(c: &mut Count, n: u32, refreshes: f64) -> u32 {
        for _ in 0..n {
            let due = f64::from(c.refreshes) + 0.5;
            c.frame(refreshes > due, refreshes + 1.0 <= due);
        }
        c.refreshes
    }

    #[test]
    fn lasting_lateness_adds_a_refresh_and_a_quiet_stretch_tries_one_fewer() {
        let mut c = Count::from(8);
        assert_eq!(frames(&mut c, 192, 3), Some(9));
        // Too early to try one fewer; then it is tried, and holds.
        assert_eq!(frames(&mut c, 192, 0), None);
        assert_eq!(frames(&mut c, 192, 0), Some(8));
        assert!(c.tries);
        assert_eq!(frames(&mut c, 192, 0), None);
        assert!(!c.tries);
        // The next one does not hold: back at once, and longer until the next try.
        c.quick = false;
        assert_eq!(frames(&mut c, 384, 0), Some(7));
        assert_eq!(frames(&mut c, 48, 2), Some(8));
        assert_eq!((c.hold, c.again), (4096, 4096));
        // A few late frames are no lasting lateness.
        assert_eq!(frames(&mut c, 192, 19), None);
    }

    #[test]
    fn frames_with_time_to_spare_get_to_their_rate_within_seconds() {
        // 100 Hz, from 33 frames a second to 100; 240 Hz, from 30 to 240.
        for (from, frames) in [(3, 96), (8, 336)] {
            let mut c = Count::from(from);
            assert_eq!(taking(&mut c, frames, 0.6), 1);
            assert_eq!(taking(&mut c, 20_000, 0.6), 1, "and it stays there");
        }
        // One that keeps up with every fourth stays with that: nothing is tried that the frames have no time for.
        let mut c = Count::from(8);
        assert_eq!(taking(&mut c, 192, 3.8), 4);
        assert!(c.quick);
        // The processor is done early and the card is not, which shows only once fewer are tried: back at once, and not again soon.
        let mut c = Count::from(3);
        assert_eq!((1..=48).filter_map(|_| c.frame(false, true)).last(), Some(2));
        assert_eq!((1..=48).filter_map(|_| c.frame(true, false)).last(), Some(3));
        assert_eq!((c.quick, c.hold, c.again), (false, 1024, 2048));
        assert_eq!((1..=1000).filter_map(|_| c.frame(false, true)).last(), None);
        // The frames' own rate held by something else, as by a limit of 30: they have no time to spare, and nothing changes.
        let mut c = Count::from(3);
        assert_eq!(taking(&mut c, 900, 3.33), 3);
    }

    #[test]
    fn frames_about_as_full_as_a_menu_do_not_turn_the_pace_on_and_off() {
        let mut w = World { is: false, other: 0 };
        let mut go = |n: u32, draws: &[u64]| (0..n).map(|i| w.frame(draws[i as usize % draws.len()])).collect::<Vec<_>>();
        assert!(go(29, &[4000]).iter().all(|is| !is) && go(1, &[4000])[0]);
        // The map: some have a few more draws than the least of the world's, some fewer.
        assert!(go(998, &[190, 210, 150, 180, 199, 200]).iter().all(|is| *is));
        // A menu that stays: from its thirtieth frame on.
        assert!(go(29, &[60]).iter().all(|is| *is));
        assert!(go(100, &[60]).iter().all(|is| !is));
        assert!(go(1000, &[190, 210]).iter().all(|is| !is));
    }

    #[test]
    fn a_picture_stays_for_as_many_refreshes_as_its_step_has() {
        let stays = |every: u64, each, hertz| Stays::default().of(every, each, hertz);
        assert_eq!([(1, 120), (1, 60), (3, 120), (0, 120)].map(|(each, hertz)| stays(33_333, each, hertz)), [2, 1, 1, 4]);
        // Between two numbers it is the lower: more than the frames bring would hold them up.
        assert_eq!([40_000, 32_000, 28_000, 25_000].map(|every| stays(every, 1, 120)), [2, 2, 1, 1]);
        // More than the screen shows, a screen nothing is known of, and an engine that has not said anything.
        assert_eq!((stays(16_667, 1, 60), stays(33_333, 1, 0), stays(0, 1, 120)), (0, 0, 0));
    }

    #[test]
    fn frames_that_were_slow_hold_up_none_that_are_not() {
        // A screen of 120 that keeps each picture as long as it was told; the engine asks for 30 frames, and for 60 after a while.
        let (mut s, mut at, mut free) = (Stays::default(), 0.0f64, 0.0f64);
        let mut second = |every: u64, takes: f64| {
            let (began, mut n) = (at, 0);
            while at - began < 1e6 {
                at += takes.max(every as f64);
                let shown = at.max(free);
                free = shown + f64::from(s.of(every, 0, 120)) * 1e6 / 120.0;
                // (Whoever presents waits while two are ahead of his.)
                at = at.max(shown - 2e6 / 120.0);
                n += 1;
            }
            n
        };
        assert_eq!((second(33_333, 0.0), second(33_333, 50_000.0), second(33_333, 0.0), second(16_667, 0.0)), (31, 20, 31, 60));
    }

    #[test]
    fn now_and_then_one_stays_shorter_so_that_what_is_behind_catches_up() {
        let mut s = Stays::default();
        let all: Vec<u32> = (0..256).map(|_| s.of(33_333, 1, 120)).collect();
        assert_eq!((all.iter().filter(|n| **n == 2).count(), all.iter().filter(|n| **n == 1).count()), (254, 2));
        // (Not where that would be no time at all.)
        assert!((0..256).all(|_| s.of(33_333, 1, 60) == 1));
    }

    #[test]
    fn a_present_waits_only_if_it_is_asked_to() {
        set_interval(Some(3));
        assert_eq!(interval(), 3);
        set_interval(None);
        assert!(interval() <= 1);
    }
}
