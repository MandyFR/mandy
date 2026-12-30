//! How a present goes with the screen's refreshes (`docs/PC_RENDER.md`, "Pace"), as the player wants it: at once, on every so many of them
//! (`sync_interval`, or `LEONIDA_NATIVE_VSYNC=1` for each), or evenly (`pace`).
//!
//! Frames come out of the card at uneven times, and a screen without a variable rate shows each for as many refreshes as that happens to take. With a
//! pace each frame of the world stays for the same number of them: the present waits for the refresh its frame is due after. One that comes later
//! goes at once, and it is counted from the refresh that was before it. From Mandy's `refreshpace.rs` (GPL-3.0-or-later).
//!
//! `auto` holds frames only where that costs few of them ([`Auto`]). (It began near 30 frames a second and came down by a refresh at a time. Each try
//! that failed made the next one wait longer, whatever had changed since: at 144 Hz a PC that made 51 stood at 29 or 36 for minutes.)
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::{IDXGIOutput, IDXGISwapChain3};
use windows::core::Interface;

/// Nought: not at all; less: where it costs little ([`Auto`]).
static PACE: AtomicI32 = AtomicI32::new(0);
static INTERVAL: AtomicU32 = AtomicU32::new(0);

pub(crate) fn set_pace(refreshes: i32) {
    PACE.store(refreshes.clamp(-1, 64), Relaxed);
}

/// Presents wait for the screen here now, evenly or not.
pub(super) fn sees_to_it() -> bool {
    holds_at(PACE.load(Relaxed), HOLDS.load(Relaxed), interval())
}

fn holds_at(pace: i32, holds: bool, interval: u32) -> bool {
    pace != 0 && holds || interval != 0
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

/// `auto`: frames are held only where that costs few of them. How fast they come is seen while none is held. If they come nearly as fast as a whole
/// number of refreshes, each is held for that number; if that would cost more than [`Auto::COSTS`], none is. A hold ends as soon as more than one of
/// four frames misses its refresh.
#[derive(Debug, Default)]
struct Auto {
    /// The longest hold, in refreshes (0: any).
    most: u32,
    /// A frame stays for so many refreshes. 0: none is held.
    refreshes: u32,
    /// Since the last look: frames; how many refreshes each took to come, while none is held; and how many were late, while they are.
    frames: u32,
    came: Vec<f32>,
    late: u32,
    /// Looks until frames may be held again, and how many that were after the last hold that did not go well.
    rest: u32,
    again: u32,
    /// Looks they have been held for; after how many it is seen anew what the PC can do; and for how many at least although the card has time to spare.
    looks: u32,
    until: u32,
    least: u32,
    /// How many refreshes they were held for last, and whether that ended because the card had time to spare.
    before: u32,
    spared: bool,
    /// Frames are looked at right after a hold.
    anew: bool,
}

impl Auto {
    /// Frames to a look, while none is held and while they are; and to one that only sees whether what was held a moment ago is right still.
    const FREE: u32 = 96;
    const HELD: u32 = 48;
    const AGAIN: u32 = 32;
    /// So many of these come in time, of five.
    const FOUR: usize = 4;
    /// So much longer frames may take for being held; and so much of the time the card may have to spare then.
    const COSTS: f32 = 0.12;
    const SPARES: f32 = 0.15;
    /// The longest rest; how long a hold lasts, at first and at the most, and at the most although the card has time to spare. In looks.
    const REST: u32 = 16;
    const SOON: u32 = 32;
    const LONG: u32 = 256;
    const LEAST: u32 = 16;

    /// One more frame, `came` refreshes after the one before. `works`: how many the card works for one lately, while they are held (none: nobody knows).
    /// How many refreshes each stays for from now on (0: it is shown as it comes), if that is another number.
    fn frame(&mut self, came: f32, late: bool, works: impl FnOnce() -> Option<f32>) -> Option<u32> {
        self.frames += 1;
        if self.refreshes == 0 {
            self.came.push(came);
            return if self.frames < if self.anew { Self::AGAIN } else { Self::FREE } { None } else { self.free() };
        }
        self.late += u32::from(late);
        if self.frames >= Self::AGAIN && self.late * 4 > self.frames {
            // (One that went well for a while says nothing against the next.)
            self.again = if self.looks < 2 { (self.again * 2).clamp(1, Self::REST) } else { 1 };
            (self.rest, self.before, self.spared) = (self.again, 0, false);
            return self.let_go();
        }
        if self.frames < Self::HELD {
            return None;
        }
        (self.frames, self.late) = (0, 0);
        self.looks += 1;
        // The screen shows no more than one at each refresh: there is nothing to gain.
        if self.refreshes == 1 {
            return None;
        }
        // (The scene became lighter, or somebody changed a setting.)
        let spares = works().is_some_and(|works| works < self.refreshes as f32 * (1.0 - Self::SPARES));
        self.spared = spares && self.looks >= self.least;
        self.anew = self.spared || self.looks >= self.until;
        if self.anew { self.let_go() } else { None }
    }

    /// The end of a look while none is held.
    fn free(&mut self) -> Option<u32> {
        self.frames = 0;
        let (mut came, anew) = (std::mem::take(&mut self.came), std::mem::take(&mut self.anew));
        if self.rest > 0 {
            self.rest -= 1;
            return None;
        }
        came.sort_by(f32::total_cmp);
        let hold = (came[came.len() * Self::FOUR / 5] - 0.1).ceil().max(1.0);
        // (One that takes longer by itself is not made longer. More than the screen shows are no loss.)
        let (free, held): (f32, f32) = (came.iter().sum(), came.iter().map(|came| came.max(hold)).sum());
        // (What it was held for last is kept: a rate that goes to and fro over that line is not held and let go for ever.)
        if hold > 1.0 && held > free * (1.0 + Self::COSTS) || self.most > 0 && hold > self.most as f32 {
            // (But not for longer: a heavy place now and then would be held for longer each time, and the light one behind it with it.)
            if !anew {
                self.before = 0;
            }
            return None;
        }
        self.refreshes = hold as u32;
        // It came to the same as before: it is seen less often what the PC can do. Where the card had time to spare and frames came no faster without
        // the hold, the processor is the limit, and that time says nothing.
        let same = self.refreshes == self.before;
        self.until = if same && anew { (self.until * 2).clamp(Self::SOON, Self::LONG) } else { Self::SOON };
        self.least = if same && self.spared { (self.least * 2).clamp(2, Self::LEAST) } else { 1 };
        (self.before, self.late, self.looks) = (self.refreshes, 0, 0);
        Some(self.refreshes)
    }

    fn let_go(&mut self) -> Option<u32> {
        (self.refreshes, self.frames, self.late) = (0, 0, 0);
        Some(0)
    }
}

/// Frames are held now, by `auto` or by a number.
static HOLDS: AtomicBool = AtomicBool::new(false);

/// A screen's refreshes, and the time. (A test has its own.)
trait Screen {
    fn now(&self) -> Instant;
    /// Waits for the next refresh. Whether it could.
    fn next(&mut self) -> bool;
    /// Waits for a time that is less than a refresh away.
    fn until(&mut self, then: Instant);
    /// How long the card worked for a frame since this was asked last.
    fn works(&mut self) -> Option<Duration>;
}

impl Screen for IDXGIOutput {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn next(&mut self) -> bool {
        // SAFETY: a wait on a live object.
        unsafe { self.WaitForVBlank() }.is_ok()
    }

    fn until(&mut self, then: Instant) {
        while Instant::now() < then {
            std::hint::spin_loop();
        }
    }

    fn works(&mut self) -> Option<Duration> {
        super::work::lately()
    }
}

/// The same where Windows `says` how many there are in a second (0: it does not): if it comes to something else they are waited for once more, and the
/// nearer one counts. If both are too long Windows' own does: one that is too long would never be noticed, for with it no frame is late.
fn measured_as(says: u32, screen: &mut impl Screen) -> Option<Duration> {
    let first = measured(screen)?;
    let away = |refresh: Duration| (refresh.as_secs_f64() * f64::from(says)).ln().abs();
    // (Windows says 1 for a screen's own usual rate.)
    if says < 2 || away(first) < 0.1 {
        return Some(first);
    }
    let second = measured(screen)?;
    tracing::info!("pace: a refresh took {first:?} and then {second:?}, and Windows says there are {says} a second");
    let nearer = if away(second) < away(first) { second } else { first };
    let windows = Duration::from_secs_f64(1.0 / f64::from(says));
    Some(if nearer > windows && away(nearer) >= 0.1 { windows } else { nearer })
}

/// How long a refresh takes, by a few that are waited for.
fn measured(screen: &mut impl Screen) -> Option<Duration> {
    let mut took = Vec::new();
    // (The first wait begins anywhere.)
    let mut last: Option<Instant> = None;
    for _ in 0..9 {
        if !screen.next() {
            return None;
        }
        let now = screen.now();
        took.extend(last.replace(now).map(|last| now - last));
    }
    each(&took)
}

/// The same of the times between them. Some hear of a refresh late, and of the next one soon after, or miss one: they are counted together, by what
/// is usual. One that ends at once was none.
fn each(took: &[Duration]) -> Option<Duration> {
    let mut took: Vec<_> = took.iter().map(Duration::as_secs_f64).filter(|took| *took > 0.0005).collect();
    took.sort_by(f64::total_cmp);
    let usual = *took.get(took.len().checked_sub(1)? / 2)?;
    let (all, refreshes) = took.iter().fold((0.0, 0.0), |(all, n), took| (all + took, n + (took / usual).round()));
    Some(Duration::from_secs_f64(all / refreshes))
}

/// Which frames wait, and for which refresh.
struct Held {
    /// As the settings have it ([`PACE`]).
    wish: i32,
    refresh: Duration,
    /// The refresh the last frame went after.
    shown: Option<Instant>,
    /// When it came, held or not.
    came: Option<Instant>,
    /// A frame stays for so many of them; 0: none is held.
    refreshes: u32,
    auto: Auto,
}

impl Held {
    /// What takes longer to come than this is a load, or a menu, and says nothing of the others.
    const LONG: Duration = Duration::from_millis(100);
    /// `auto` holds no frame longer: so few a second are not made even by it, and it has to see in time when they could be more.
    const SLOW: Duration = Duration::from_millis(60);

    fn new(wish: i32, refresh: Duration) -> Held {
        let most = Self::SLOW.as_nanos().checked_div(refresh.as_nanos()).unwrap_or(1).max(1) as u32;
        Held { wish, refresh, shown: None, came: None, refreshes: wish.max(0) as u32, auto: Auto { most, ..Auto::default() } }
    }

    /// Waits until this frame is due, if they are held. How many refreshes each stays for from now on, if that is another number; an error if the
    /// refreshes cannot be waited for.
    fn frame(&mut self, world: bool, screen: &mut impl Screen) -> Result<Option<u32>, ()> {
        let ready = screen.now();
        let (Some(shown), true) = (self.shown, world) else {
            // (Menus and the pictures while the game loads go at once.)
            (self.shown, self.came) = (world.then_some(ready), None);
            return Ok(None);
        };
        let mut late = false;
        self.shown = Some(match self.refreshes {
            0 => ready,
            n => {
                let at = self.due(shown + self.refresh * n, ready, n, screen).ok_or(())?;
                late = at.1;
                at.0
            }
        });
        let before = self.came.replace(ready);
        if self.wish >= 0 {
            return Ok(None);
        }
        let refresh = self.refresh.as_secs_f32();
        let Some(before) = before else {
            // (What the card did for a menu says nothing of the world's frames.)
            if self.refreshes > 1 {
                let _ = screen.works();
            }
            return Ok(None);
        };
        let came = ready - before;
        if came >= Self::LONG {
            return Ok(None);
        }
        let now = self.auto.frame(came.as_secs_f32() / refresh, late, || screen.works().map(|works| works.as_secs_f32() / refresh));
        if let Some(n) = now {
            self.refreshes = n;
            // (The card's work is timed from now on: what was before says nothing of a hold. One at each refresh is not let go for that.)
            if n > 1 {
                let _ = screen.works();
            }
        }
        Ok(now)
    }

    /// Waits for the refresh a frame is `due` after. The one it goes after, and whether that is a later one.
    ///
    /// What goes after a refresh is seen at the next. So one that comes a little after its refresh is seen as soon as one that waited for it, and is
    /// not late; and one that comes a little before has to wait, or it would be seen too early.
    fn due(&self, due: Instant, ready: Instant, refreshes: u32, screen: &mut impl Screen) -> Option<(Instant, bool)> {
        if ready >= due {
            let gone = (ready - due).as_secs_f64() / self.refresh.as_secs_f64();
            return Some((due + self.refresh * gone as u32, gone >= 1.0));
        }
        // (So near, the refresh itself may be over: to wait for one would be to wait for the next.)
        if due - ready < self.refresh / 10 {
            screen.until(due);
            return Some((due, false));
        }
        for _ in 0..refreshes + 2 {
            if !screen.next() {
                return None;
            }
            if screen.now() + self.refresh / 2 >= due {
                break;
            }
        }
        // (More than half a refresh after its time it was not the one that was meant.)
        let now = screen.now();
        Some((now, now.saturating_duration_since(due) > self.refresh / 2))
    }
}

/// How often the window's screen, or its rate, has been another.
static SCREENS: AtomicU32 = AtomicU32::new(0);
/// How many pictures a second Windows says it shows.
static HERTZ: AtomicU32 = AtomicU32::new(0);

/// The screen the window is on, by its name, and how many pictures a second Windows says it shows. If that is another its refreshes are measured anew.
pub(crate) fn screen_is(name: &str, hertz: u32) {
    static IS: Mutex<(String, u32)> = Mutex::new((String::new(), 0));
    let mut is = IS.lock().unwrap_or_else(PoisonError::into_inner);
    if (is.0.as_str(), is.1) != (name, hertz) {
        *is = (name.to_owned(), hertz);
        HERTZ.store(hertz, Relaxed);
        SCREENS.fetch_add(1, Relaxed);
    }
}

/// Somebody begins or ends to move the window. While it lies on two screens Windows and DXGI may each name another one: if it went to one meanwhile, that
/// is measured once more where it stays.
pub(crate) fn moves(begins: bool) {
    static BEGAN: AtomicU32 = AtomicU32::new(0);
    let screens = SCREENS.load(Relaxed);
    if begins {
        BEGAN.store(screens, Relaxed);
    } else if BEGAN.swap(screens, Relaxed) != screens {
        SCREENS.fetch_add(1, Relaxed);
    }
}

/// The screen a window is on, and its frames.
struct Paced<S> {
    chain: usize,
    /// As [`SCREENS`] was.
    screens: u32,
    /// None: its refreshes cannot be waited for, since then.
    screen: Option<S>,
    since: Instant,
    held: Held,
    /// How often `auto` changed its mind: with many the log has only some.
    changes: u32,
}

// SAFETY: an object of DXGI's, which any thread may use; one at a time does, behind the lock.
unsafe impl Send for Paced<IDXGIOutput> {}

impl Paced<IDXGIOutput> {
    /// `again`: there was one whose refreshes could not be waited for, and the log says so.
    fn new(chain: &IDXGISwapChain3, screens: u32, wish: i32, again: bool) -> Paced<IDXGIOutput> {
        // SAFETY: a plain question.
        let mut screen = unsafe { chain.GetContainingOutput() }.ok();
        let refresh = screen.as_mut().and_then(|screen| measured_as(HERTZ.load(Relaxed), screen));
        match refresh {
            Some(refresh) if wish < 0 => tracing::info!("pace: frames are held to the screen's refreshes of {refresh:?} where that costs few of them"),
            Some(refresh) => tracing::info!("pace: each frame stays for {wish} refreshes of {refresh:?}"),
            None if again => {}
            None => tracing::warn!("pace: the screen's refreshes cannot be waited for: frames are shown as they come until they can"),
        }
        let held = Held::new(wish, refresh.unwrap_or_default());
        Paced { chain: chain.as_raw() as usize, screens, screen: screen.filter(|_| refresh.is_some()), since: Instant::now(), held, changes: 0 }
    }
}

/// What is to be done before a present.
#[derive(Debug, PartialEq)]
enum Next {
    /// It goes on with the screen there is.
    GoesOn,
    /// The screen is another, and its refreshes are measured.
    Measures,
    /// They are to be measured, but the window is `small`: DXGI may name another screen than the one it comes back to, and nobody would hear of that.
    Waits,
}

fn next<S: Screen>(now: Option<&Paced<S>>, stands: impl FnOnce(&Paced<S>) -> bool, small: impl FnOnce() -> bool) -> Next {
    match now {
        Some(paced) if stands(paced) => Next::GoesOn,
        _ if small() => Next::Waits,
        _ => Next::Measures,
    }
}

/// What became of a present.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Went {
    /// It is to be one that cannot tear. (All are for as long as the screen can be waited for: with `auto` they would tear and not tear by turns.)
    whole: bool,
    /// Frames are held.
    holds: bool,
}

impl<S: Screen> Paced<S> {
    /// After so long a screen that could not be waited for is tried again: it was off, or the PC slept.
    const AGAIN: Duration = Duration::from_secs(5);

    /// Whether it is still the one for these.
    fn stands(&self, chain: usize, screens: u32, wish: i32, now: Instant) -> bool {
        (self.chain, self.screens, self.held.wish) == (chain, screens, wish) && (self.screen.is_some() || now.saturating_duration_since(self.since) < Self::AGAIN)
    }

    /// Waits until the frame is due, if they are held.
    fn wait(&mut self, world: bool) -> Went {
        let Some(screen) = &mut self.screen else { return Went::default() };
        let Ok(change) = self.held.frame(world, screen) else {
            tracing::warn!("pace: the screen's refreshes can be waited for no longer: frames are shown as they come until they can");
            (self.screen, self.since) = (None, Instant::now());
            return Went::default();
        };
        if let Some(now) = change {
            self.changes += 1;
            if self.changes <= 40 || self.changes.is_multiple_of(50) {
                match now {
                    0 => tracing::info!("pace: frames are shown as they come (change {})", self.changes),
                    _ => tracing::info!("pace: each frame stays for {now} refreshes, {:.1} a second (change {})", 1.0 / (self.held.refresh.as_secs_f64() * f64::from(now)), self.changes),
                }
            }
        }
        // (Menus are not held: whoever sees to the frames otherwise does it there.)
        Went { whole: true, holds: world && self.held.refreshes != 0 }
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

/// Presents do not come by here now (somebody else shows them): nothing is held.
pub(super) fn elsewhere() {
    HOLDS.store(false, Relaxed);
}

/// Before a present; `drawn`: all draws so far. Whether the present is to be one that cannot tear.
pub(super) fn wait(chain: &IDXGISwapChain3, drawn: u64) -> bool {
    static NOW: Mutex<Option<Paced<IDXGIOutput>>> = Mutex::new(None);
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    static WORLD: Mutex<World> = Mutex::new(World { is: false, other: 0 });
    let draws = drawn.saturating_sub(DRAWN.swap(drawn, Relaxed));
    let world = WORLD.lock().unwrap_or_else(PoisonError::into_inner).frame(draws);
    let wish = PACE.load(Relaxed);
    let mut now = NOW.lock().unwrap_or_else(PoisonError::into_inner);
    if wish == 0 {
        *now = None;
        HOLDS.store(false, Relaxed);
        return false;
    }
    let screens = SCREENS.load(Relaxed);
    match next(now.as_ref(), |p| p.stands(chain.as_raw() as usize, screens, wish, Instant::now()), crate::system::window::small) {
        Next::GoesOn => {}
        Next::Measures => {
            HOLDS.store(false, Relaxed);
            let again = now.as_ref().is_some_and(|p| p.screen.is_none());
            *now = Some(Paced::new(chain, screens, wish, again));
        }
        Next::Waits => {
            HOLDS.store(false, Relaxed);
            return true;
        }
    }
    let went = now.as_mut().map(|p| p.wait(world)).unwrap_or_default();
    HOLDS.store(went.holds, Relaxed);
    went.whole
}

/// How often the screen has been another, for a test that has it to itself.
#[cfg(test)]
pub(crate) fn screens() -> u32 {
    SCREENS.load(Relaxed)
}

#[cfg(test)]
pub(crate) fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// So many frames, each `came` refreshes after the one before, of which every `nth` is late (0: none), and the card `works` so long for one: what
    /// came of it last.
    fn frames(a: &mut Auto, n: u32, came: f32, nth: u32, works: Option<f32>) -> Option<u32> {
        (1..=n).filter_map(|i| a.frame(came, nth > 0 && i % nth == 0, || works)).last()
    }

    #[test]
    fn frames_are_held_only_where_that_costs_few_of_them() {
        let free = |hertz: f32, rate: f32| frames(&mut Auto::default(), Auto::FREE, hertz / rate, 0, None);
        // 51 a second at 144 Hz are 48, evenly. 44 are not held at 36, nor 33 at 29; 29.5 are.
        assert_eq!([51.0, 44.0, 33.0, 29.5].map(|rate| free(144.0, rate)), [Some(3), None, None, Some(5)]);
        // At 120 Hz 44 are 40, and 51 are not.
        assert_eq!([44.0, 51.0].map(|rate| free(120.0, rate)), [Some(3), None]);
        // At 60 Hz: 58 are held as they come in time, 50 are not held at 30, and more than the screen shows are.
        assert_eq!([58.0, 50.0, 31.0, 90.0, 300.0].map(|rate| free(60.0, rate)), [Some(1), None, Some(2), Some(1), Some(1)]);
        // A few that take long do not count: four of five are in time.
        let mut a = Auto::default();
        assert_eq!((0..96).filter_map(|i| a.frame(if i % 8 == 0 { 4.5 } else { 2.7 }, false, || None)).last(), Some(3));
        // Nor do they make the others look slower than they are: 60 a second would be 48.
        let mut a = Auto::default();
        assert_eq!((0..96).filter_map(|i| a.frame(if i % 19 == 0 { 8.3 } else { 2.4 }, false, || None)).last(), None);
    }

    /// At 144 Hz a PC that made 51 frames a second was held at 29 and then at 36 for minutes.
    #[test]
    fn a_rate_is_found_at_once_and_after_a_heavy_place_too() {
        let mut a = Auto::default();
        assert_eq!(frames(&mut a, 96, 2.82, 0, None), Some(3));
        // 32 a second: they are all late, and shown as they come until the place is over.
        assert_eq!(frames(&mut a, 32, 4.5, 1, None), Some(0));
        assert_eq!(frames(&mut a, 960, 4.4, 0, None), None);
        assert_eq!(frames(&mut a, 96, 2.82, 0, None), Some(3));
    }

    #[test]
    fn a_hold_ends_as_the_card_has_time_to_spare() {
        let mut a = Auto::default();
        assert_eq!(frames(&mut a, 96, 4.88, 0, None), Some(5));
        // 28.8 a second, and the card works for each nearly as long: it stays. Then it could do 42.
        assert_eq!(frames(&mut a, 48 * 8, 5.0, 0, Some(4.6)), None);
        assert_eq!(frames(&mut a, 48, 5.0, 0, Some(3.4)), Some(0));
        // Where they come no faster without the hold, the processor is the limit: it is tried less and less often.
        let mut a = Auto::default();
        for (free, looks) in [(96, 1), (32, 2), (32, 4), (32, 8), (32, 16), (32, 16)] {
            assert_eq!(frames(&mut a, free - 1, 3.8, 0, None), None, "{looks}");
            assert_eq!(frames(&mut a, 1, 3.8, 0, None), Some(4), "{looks}");
            assert_eq!(frames(&mut a, 48 * (looks - 1), 4.0, 0, Some(2.0)), None, "{looks}");
            assert_eq!(frames(&mut a, 48, 4.0, 0, Some(2.0)), Some(0), "{looks}");
        }
    }

    #[test]
    fn now_and_then_it_is_seen_what_the_pc_can_do() {
        let mut a = Auto::default();
        for looks in [32, 64, 128, 256, 256] {
            assert_eq!(frames(&mut a, if looks == 32 { 96 } else { 32 }, 2.8, 0, None), Some(3));
            assert_eq!(frames(&mut a, 48 * (looks - 1), 3.0, 0, None), None, "{looks}");
            assert_eq!(frames(&mut a, 48, 3.0, 0, None), Some(0), "{looks}");
        }
        // Another number: soon again.
        assert_eq!(frames(&mut a, 32, 1.9, 0, None), Some(2));
        assert_eq!(frames(&mut a, 48 * 32, 2.0, 0, None), Some(0));
    }

    #[test]
    fn one_at_each_refresh_is_let_go_only_for_being_late() {
        let mut a = Auto::default();
        assert_eq!(frames(&mut a, 96, 0.5, 0, None), Some(1));
        assert_eq!(frames(&mut a, 100_000, 1.0, 0, Some(0.4)), None);
        assert_eq!(frames(&mut a, 48 * 4, 1.0, 4, Some(1.0)), None, "a quarter of them");
        assert_eq!(frames(&mut a, 48, 1.0, 3, Some(1.0)), Some(0), "a third");
        assert_eq!(frames(&mut a, 96, 0.5, 0, None), None, "a rest");
        assert_eq!(frames(&mut a, 96, 0.5, 0, None), Some(1));
        assert_eq!(frames(&mut a, 48, 1.6, 2, Some(1.5)), Some(0));
    }

    #[test]
    fn a_hold_that_goes_badly_ends_soon_and_is_not_tried_again_at_once() {
        let mut a = Auto::default();
        for rest in [1, 2, 4, 8, 16, 16] {
            assert_eq!(frames(&mut a, 96, 2.8, 0, None), Some(3));
            assert_eq!(frames(&mut a, 31, 3.0, 2, None), None);
            assert_eq!(frames(&mut a, 1, 3.0, 1, None), Some(0), "{rest}");
            assert_eq!(frames(&mut a, 96 * rest, 2.8, 0, None), None, "{rest}");
        }
        // One that went well for a while is no such one.
        assert_eq!(frames(&mut a, 96, 2.8, 0, None), Some(3));
        assert_eq!(frames(&mut a, 96, 3.0, 0, None), None);
        assert_eq!(frames(&mut a, 32, 3.0, 1, None), Some(0));
        assert_eq!(a.rest, 1);
    }

    /// A screen that is not there. Whoever waits for a refresh hears of it a little late.
    struct There {
        from: Instant,
        now: Instant,
        every: Duration,
        /// So long the card works for a frame of the world's or a menu's; and what it worked for those since that was asked last.
        works: Option<Duration>,
        worked: Vec<Duration>,
        /// It was turned off.
        gone: bool,
        /// So many refreshes are missed by whoever waits for one, in turns.
        missed: std::collections::VecDeque<u32>,
    }

    impl There {
        fn new(hertz: f64) -> There {
            let from = Instant::now();
            There { from, now: from, every: Duration::from_secs_f64(1.0 / hertz), works: None, worked: Vec::new(), gone: false, missed: Default::default() }
        }

        /// The refresh a picture is seen at that is shown now: the next.
        fn seen(&self) -> u64 {
            ((self.now - self.from).as_secs_f64() / self.every.as_secs_f64()) as u64 + 1
        }

        /// So many frames that each take so many refreshes to make (`took`, in turns), after the one before has gone. How many refreshes each was seen
        /// for, and how many went a second.
        fn play(&mut self, held: &mut Held, n: usize, took: &[f64]) -> (Vec<u64>, f64) {
            let (from, mut last) = (self.now, self.seen());
            let seen = (0..n).map(|i| {
                self.now += self.every.mul_f64(took[i % took.len()]);
                self.worked.extend(self.works);
                held.frame(true, self).expect("a screen that can be waited for");
                let seen = self.seen();
                seen - std::mem::replace(&mut last, seen)
            });
            let seen = seen.collect();
            (seen, n as f64 / (self.now - from).as_secs_f64())
        }
    }

    impl Screen for There {
        fn now(&self) -> Instant {
            self.now
        }

        fn next(&mut self) -> bool {
            self.now = self.from + self.every * (self.seen() as u32 + self.missed.pop_front().unwrap_or(0)) + self.every / 50;
            !self.gone
        }

        fn until(&mut self, then: Instant) {
            self.now = self.now.max(then);
        }

        fn works(&mut self) -> Option<Duration> {
            let worked = std::mem::take(&mut self.worked);
            (worked.len() >= 30).then(|| worked.iter().sum::<Duration>() / worked.len() as u32)
        }
    }

    /// How many of them were seen for so many refreshes.
    fn seen_for(seen: &[u64], refreshes: u64) -> usize {
        seen.iter().filter(|n| **n == refreshes).count()
    }

    #[test]
    fn a_held_frame_waits_for_its_refresh_however_near_it_is() {
        for (took, n) in [(2.82, 3), (2.6, 3), (2.95, 3), (1.2, 3), (0.67, 1), (0.95, 1), (1.7, 2)] {
            let (mut there, mut held) = (There::new(144.0), Held::new(n, Duration::from_secs_f64(1.0 / 144.0)));
            there.play(&mut held, 4, &[took]);
            let (seen, rate) = there.play(&mut held, 500, &[took]);
            assert_eq!(seen_for(&seen, n as u64), 500, "{took}");
            assert!((rate - 144.0 / f64::from(n)).abs() < 0.5, "{took}: {rate}");
        }
    }

    #[test]
    fn one_that_comes_a_little_after_its_refresh_is_not_late_for_the_next() {
        let (mut there, mut held) = (There::new(144.0), Held::new(3, Duration::from_secs_f64(1.0 / 144.0)));
        there.play(&mut held, 4, &[2.8]);
        // They take 2.8 in the mean, and some more than 3.
        let (seen, rate) = there.play(&mut held, 500, &[2.4, 3.3, 2.7, 2.8]);
        assert_eq!(seen_for(&seen, 3), 500);
        assert!((rate - 48.0).abs() < 0.5, "{rate}");
        // A whole refresh late: the ones after it are counted from there.
        let (seen, _) = there.play(&mut held, 5, &[4.5, 2.8, 2.8, 2.8, 2.8]);
        assert_eq!(seen, [4, 3, 3, 3, 3]);
    }

    #[test]
    fn auto_holds_and_lets_go_on_a_screen() {
        let auto = |hertz: f64| (There::new(hertz), Held::new(-1, Duration::from_secs_f64(1.0 / hertz)));
        // 51 a second at 144 Hz: 48, evenly.
        let (mut there, mut held) = auto(144.0);
        there.play(&mut held, 98 + 4, &[2.82]);
        assert_eq!((held.refreshes, seen_for(&there.play(&mut held, 300, &[2.82]).0, 3)), (3, 300));
        // A place of 33 a second: they go as they come again, and at once.
        there.play(&mut held, 40, &[4.4]);
        assert_eq!(held.refreshes, 0);
        assert!(there.play(&mut held, 480, &[4.4]).1 > 32.6);
        // At 60 Hz 60 a second are held; as the scene gets heavier, 45 are not, at any number.
        let (mut there, mut held) = auto(60.0);
        there.play(&mut held, 98, &[0.98]);
        assert_eq!(held.refreshes, 1);
        there.play(&mut held, 48, &[1.33]);
        assert_eq!(held.refreshes, 0);
        assert!(there.play(&mut held, 2000, &[1.33]).1 > 45.0);
        // 31 are held at 30; of 26 nearly a third come late: that is seen in the look after this one at the latest.
        let (mut there, mut held) = auto(60.0);
        there.play(&mut held, 98 + 4, &[1.93]);
        assert_eq!((held.refreshes, seen_for(&there.play(&mut held, 300, &[1.93]).0, 2)), (2, 300));
        there.play(&mut held, (Auto::HELD + Auto::AGAIN) as usize, &[2.31]);
        assert_eq!(held.refreshes, 0);
    }

    #[test]
    fn a_menu_is_not_held_and_says_nothing_of_the_world() {
        let (mut there, mut held) = (There::new(60.0), Held::new(-1, Duration::from_secs_f64(1.0 / 60.0)));
        // (The card is the limit in the world, and has nearly nothing to do for the menu.)
        there.works = Some(there.every.mul_f64(1.9));
        there.play(&mut held, 98, &[1.93]);
        assert_eq!(held.refreshes, 2);
        let from = there.now;
        for _ in 0..600 {
            there.now += there.every / 4;
            there.worked.push(there.every / 10);
            assert_eq!(held.frame(false, &mut there), Ok(None));
        }
        assert!((there.now - from).abs_diff(there.every * 150) < there.every, "nothing waited");
        assert_eq!((held.refreshes, held.auto.late), (2, 0));
        there.play(&mut held, 4, &[1.93]);
        assert_eq!(seen_for(&there.play(&mut held, 200, &[1.93]).0, 2), 200);
    }

    /// What the card did for the frames before a hold says nothing of it: they were lighter.
    #[test]
    fn the_cards_work_is_timed_from_the_holds_beginning() {
        let (mut there, mut held) = (There::new(60.0), Held::new(-1, Duration::from_secs_f64(1.0 / 60.0)));
        there.works = Some(there.every);
        there.play(&mut held, 90, &[1.93]);
        there.works = Some(there.every.mul_f64(1.9));
        let mut free = (0..400).map(|_| {
            there.play(&mut held, 1, &[1.93]);
            held.refreshes == 0
        });
        assert_eq!((free.by_ref().take_while(|free| *free).count(), free.filter(|free| *free).count()), (7, 0), "held once, and not let go");
        // The scene became lighter: it is let go, and more frames come.
        there.works = Some(there.every.mul_f64(0.7));
        there.play(&mut held, 3 * Auto::HELD as usize, &[0.75]);
        assert!(there.play(&mut held, 480, &[0.75]).1 > 59.0);
    }

    /// At ten frames a second, or sixteen, a hold was not looked at any more, and stayed for good however light the scene became.
    #[test]
    fn a_few_frames_a_second_are_not_held() {
        for (hertz, took) in [(144.0, 14.2), (75.0, 7.4), (60.0, 5.9), (60.0, 3.7), (30.0, 1.9)] {
            let (mut there, mut held) = (There::new(hertz), Held::new(-1, Duration::from_secs_f64(1.0 / hertz)));
            there.play(&mut held, 600, &[took]);
            assert_eq!(held.refreshes, 0, "{hertz}: {took}");
        }
        // Eighteen and more are.
        let (mut there, mut held) = (There::new(144.0), Held::new(-1, Duration::from_secs_f64(1.0 / 144.0)));
        there.play(&mut held, 102, &[7.8]);
        assert_eq!(held.refreshes, 8);
    }

    /// The processor is the limit, and frames come now a little under what a hold may cost and now a little over: it changes less and less often.
    #[test]
    fn a_rate_at_the_edge_is_not_held_and_let_go_for_ever() {
        let mut a = Auto::default();
        let held = [1, 2, 4, 8, 16, 16].map(|looks| {
            assert_eq!(frames(&mut a, Auto::FREE, 2.69, 0, None), Some(3), "{looks}");
            let held = (1..=100).find(|_| frames(&mut a, Auto::HELD, 3.0, 0, Some(1.0)) == Some(0));
            assert_eq!(frames(&mut a, Auto::AGAIN, 2.66, 0, None), None, "{looks}");
            held
        });
        assert_eq!(held, [1, 2, 4, 8, 16, 16].map(Some));
    }

    /// At 60 Hz a card that made 31 a second in heavy places and 50 in light ones stayed at 30 in those too, from the fourth time on.
    #[test]
    fn a_heavy_place_now_and_then_is_not_held_for_longer_each_time() {
        let mut a = Auto::default();
        for round in 1..=12 {
            assert_eq!(frames(&mut a, Auto::FREE, 1.93, 0, None), Some(2), "{round}");
            assert_eq!(frames(&mut a, Auto::HELD - 1, 2.0, 0, Some(1.9)), None, "{round}");
            // The light place begins: its first look sees it.
            assert_eq!(frames(&mut a, 1, 2.0, 0, Some(1.2)), Some(0), "{round}");
            assert_eq!(frames(&mut a, Auto::AGAIN + 9 * Auto::FREE, 1.2, 0, None), None, "{round}");
        }
    }

    /// The length that was measured is never quite right. What is wrong of it does not add up.
    #[test]
    fn a_length_that_is_a_little_wrong_changes_nothing() {
        for wrong in [0.997, 1.003] {
            let (mut there, mut held) = (There::new(144.0), Held::new(3, Duration::from_secs_f64(wrong / 144.0)));
            there.play(&mut held, 4, &[2.8]);
            let (seen, rate) = there.play(&mut held, 3000, &[2.4, 2.9, 2.7, 2.8]);
            assert_eq!(seen_for(&seen, 3), 3000, "{wrong}");
            assert!((rate - 48.0).abs() < 0.1, "{wrong}: {rate}");
        }
        // One that is far off is seen by `auto`: they come late, and are let go.
        let (mut there, mut held) = (There::new(144.0), Held::new(-1, Duration::from_secs_f64(0.55 / 144.0)));
        let (_, rate) = there.play(&mut held, 4000, &[3.2]);
        assert!(rate > 43.0, "{rate}");
    }

    #[test]
    fn whoever_paces_otherwise_hears_whether_frames_are_held() {
        let refresh = Duration::from_secs_f64(1.0 / 60.0);
        let mut paced = paced(2);
        let mut frame = |world: bool, gone: bool| {
            let screen = paced.screen.as_mut().expect("a screen");
            (screen.gone, screen.now) = (gone, screen.now + refresh);
            (paced.wait(world), paced.screen.is_some())
        };
        let (held, free) = (Went { whole: true, holds: true }, Went { whole: true, holds: false });
        assert_eq!((frame(true, false), frame(true, false)), ((held, true), (held, true)));
        // Not in a menu, nor when the screen is gone.
        assert_eq!((frame(false, false), frame(true, false)), ((free, true), (held, true)));
        assert_eq!(frame(true, true), (Went::default(), false));
    }

    fn paced(wish: i32) -> Paced<There> {
        Paced { chain: 1, screens: 1, screen: Some(There::new(60.0)), since: Instant::now(), held: Held::new(wish, Duration::from_secs_f64(1.0 / 60.0)), changes: 0 }
    }

    /// Pictures would tear at times and at times not, as `auto` changes its mind.
    #[test]
    fn no_picture_tears_with_auto_held_or_not() {
        let mut paced = paced(-1);
        let went = (0..400).map(|_| {
            let screen = paced.screen.as_mut().expect("a screen");
            // (45 a second, which are not held, and then 60, which are.)
            screen.now += screen.every.mul_f64(if paced.changes == 0 && screen.now - screen.from < screen.every * 200 { 1.33 } else { 0.98 });
            paced.wait(true)
        });
        let went: Vec<_> = went.collect();
        assert!(went.iter().all(|went| went.whole));
        assert!(went.iter().any(|went| went.holds) && went.iter().any(|went| !went.holds));
    }

    #[test]
    fn another_window_screen_or_wish_begins_anew_and_a_screen_that_was_off_is_tried_again() {
        let mut paced = paced(-1);
        let now = paced.since;
        let day = Duration::from_secs(86_400);
        assert!(paced.stands(1, 1, -1, now) && paced.stands(1, 1, -1, now + day));
        assert!(![(2, 1, -1), (1, 2, -1), (1, 1, 2)].iter().any(|&(chain, screens, wish)| paced.stands(chain, screens, wish, now)));
        // Its refreshes cannot be waited for: some seconds later it is asked again, and not with every frame.
        paced.screen.as_mut().expect("a screen").gone = true;
        (paced.held.refreshes, paced.held.shown) = (2, Some(Instant::now()));
        assert_eq!(paced.wait(true), Went::default());
        let since = paced.since;
        assert!(paced.stands(1, 1, -1, since + Duration::from_secs(4)) && !paced.stands(1, 1, -1, since + Duration::from_secs(5)));
    }

    /// With two screens the length of the one stayed when the window came back on the other: it was measured while the window was minimised.
    #[test]
    fn nothing_is_measured_while_the_window_is_small() {
        let paced = paced(-1);
        let of = |now: Option<&Paced<There>>, stands: bool, small: bool| next(now, |_| stands, || small);
        assert_eq!([of(Some(&paced), true, false), of(Some(&paced), true, true)], [Next::GoesOn, Next::GoesOn]);
        assert_eq!([of(Some(&paced), false, true), of(None, false, true)], [Next::Waits, Next::Waits]);
        assert_eq!([of(Some(&paced), false, false), of(None, false, false)], [Next::Measures, Next::Measures]);
    }

    #[test]
    fn a_refresh_is_measured_by_eight_whole_ones() {
        let near = |took: Option<Duration>, hertz: f64| took.is_some_and(|took| (took.as_secs_f64() * hertz - 1.0).abs() < 0.001);
        let mut there = There::new(144.0);
        // (Whoever asks does so in the midst of one, which is no whole one.)
        there.now += there.every.mul_f64(0.7);
        let from = there.now;
        assert!(near(measured(&mut there), 144.0));
        assert!((there.now - from).abs_diff(there.every.mul_f64(8.32)) < there.every / 100);
        there.gone = true;
        assert_eq!(measured(&mut there), None);
        // Two are missed at each wait, and so all are three: Windows knows better, and they are waited for again.
        let missed = |says: u32, missed: usize| {
            let mut there = There::new(144.0);
            there.missed = std::iter::repeat_n(2, missed).collect();
            measured_as(says, &mut there)
        };
        assert!(near(missed(144, 9), 144.0) && near(missed(143, 9), 144.0));
        assert!(near(missed(0, 9), 48.0) && near(missed(1, 9), 48.0), "Windows does not say");
        // It is so again: Windows' own, for one that is too long would stay for good. One that is too short does not, and is what the screen does.
        assert!(near(missed(144, 18), 144.0));
        assert!(near(measured_as(60, &mut There::new(144.0)), 144.0));
        assert!(near(measured_as(100, &mut There::new(104.0)), 104.0) && near(measured_as(100, &mut There::new(96.0)), 96.0), "as near as that it is right");
    }

    #[test]
    fn another_screen_or_another_rate_is_measured_anew() {
        let _alone = alone();
        let changes = |name: &str, hertz: u32| {
            let before = SCREENS.load(Relaxed);
            screen_is(name, hertz);
            SCREENS.load(Relaxed) - before
        };
        assert_eq!([("a", 60), ("a", 60), ("a", 144), ("b", 144), ("b", 144)].map(|(name, hertz)| changes(name, hertz)), [1, 0, 1, 1, 0]);
        // Somebody moves the window: once more as it stays, if it went to another screen meanwhile.
        let moved = |name: &str| {
            let before = SCREENS.load(Relaxed);
            moves(true);
            screen_is(name, 144);
            moves(false);
            SCREENS.load(Relaxed) - before
        };
        assert_eq!([moved("b"), moved("a"), moved("a")], [0, 2, 0]);
    }

    #[test]
    fn a_refresh_is_as_long_as_most_say() {
        let ms = |v: &[f64]| each(&v.iter().map(|ms| Duration::from_secs_f64(ms / 1000.0)).collect::<Vec<_>>()).map(|each| (each.as_secs_f64() * 1e5).round() / 100.0);
        // Heard of a little late, or one missed: 144 Hz all the same.
        assert_eq!(ms(&[6.70, 7.19, 6.94, 6.95, 6.94, 6.94]), Some(6.94));
        assert_eq!(ms(&[6.94, 13.89, 6.94, 6.94, 6.95, 6.94]), Some(6.94));
        // So late that the next one comes soon after.
        assert_eq!(ms(&[6.94, 9.54, 4.34, 6.94, 6.94, 6.94]), Some(6.94));
        assert_eq!(ms(&[6.94, 10.94, 2.94, 6.94, 6.94, 6.94]), Some(6.94));
        assert_eq!((ms(&[0.1, 16.67, 16.67]), ms(&[0.1, 0.0]), ms(&[])), (Some(16.67), None, None));
    }

    #[test]
    fn who_paces_otherwise_does_it_while_nothing_is_held_here() {
        assert!([(0, false), (-1, false)].iter().all(|&(pace, holds)| !holds_at(pace, holds, 0)));
        assert!([(-1, true), (2, true)].iter().all(|&(pace, holds)| holds_at(pace, holds, 0)));
        assert!(!holds_at(2, false, 0), "a menu, or a screen that cannot be waited for");
        assert!(holds_at(0, false, 1) && holds_at(-1, false, 1), "each present waits for the screen");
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
