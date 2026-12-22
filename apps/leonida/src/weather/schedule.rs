//! The season's weather goes on after a script has changed it (`LEONIDA_WEATHER_FIX`, on by
//! default).
//!
//! The title's weather follows a schedule: seasons, their days, and in each day a list of weathers
//! with their hours. A script can put a weather in its place, at once or over a time, and says
//! whether it is to be held. Over a time, build 1.0.2.1 does not pass that on: the weather is held
//! whatever the script said, the schedule is no longer looked at, and it stays until another
//! script lets it go. That is a weather stuck for hours of play. Around it:
//!
//! - what the script says is passed on ([`WeatherSchedule::timed`]). Missions and the story's own
//!   storms have come to rely on the weather being held, so it still is for them ([`stays_held`]);
//! - letting go while the change is still under way is remembered ([`let_go`]);
//! - to go on from a weather, the title looks it up in the season's days, by the season's own name
//!   for it. Scripts say the general one (rain, clouds): it is not found, and the weather stays
//!   held. It is now looked for by both ([`look_up`]), and where the season has no such weather at
//!   all another of its own comes ([`hand_over`]);
//! - a day found behind today is taken a round of the season later, and the day before a season's
//!   first is its last ([`day_before`]): the title counts wrong below 0. A wait for an hour that is
//!   past, or more than a day away, is dropped;
//! - what the title is asked about the hours ahead starts from where the schedule was moved to
//!   ([`ahead`]);
//! - a season the story has already left gives way to the story's ([`Watch::season`]);
//! - a weather a mission left held goes after a little while, and one held in free roam after ten
//!   minutes of the game's clock ([`patience`]). Not one that was asked for here: by the player's
//!   menu, or by the host of a game played together.
//!
//! Adapted from a GPL-3.0 port, itself after a community fix (see docs/credits.md).

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use leonida_game::hooks::{Function, Weather, WeatherSchedule, WeatherState};

/// The most weather types, and the seasons of the year: two to each of the title's first four sets.
const TYPES: usize = 256;
const SEASONS: usize = 8;

/// How long a weather left held by a mission stays, and any held in free roam.
const AFTER_A_MISSION: Duration = Duration::from_secs(15);
const IN_FREE_ROAM: Duration = Duration::from_secs(600);
/// The clock runs while it moved within this.
const CLOCK_MOVES: Duration = Duration::from_secs(5);
/// The longest one frame counts for, how often the story is looked at, and how long after a save is loaded for the
/// first time: until then what the story says may be the last game's.
const FRAME: Duration = Duration::from_millis(250);
const STORY_EVERY: Duration = Duration::from_secs(1);
const STORY_AFTER: Duration = Duration::from_secs(10);

/// A date of the title's.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Date {
    weekday: i32,
    day: i32,
    month: i32,
    year: i32,
    hour: i32,
    minute: i32,
    second: i32,
    ms: i32,
}

impl Date {
    fn valid(&self) -> bool {
        (1970..2600).contains(&self.year)
            && (0..12).contains(&self.month)
            && (1..=31).contains(&self.day)
            && (0..24).contains(&self.hour)
            && (0..60).contains(&self.minute)
            && (0..60).contains(&self.second)
    }

    /// The part of the day that is over.
    fn of_day(&self) -> f32 {
        let hours = self.hour as f32
            + self.minute as f32 / 60.0
            + self.second as f32 / 3600.0
            + self.ms as f32 / 3_600_000.0;
        hours / 24.0
    }
}

/// A set of seasons, a season, and a day of one, as the title keeps them.
#[repr(C)]
struct Set {
    name: u32,
    _pad: u32,
    seasons: *const Season,
    count: u16,
    _room: [u8; 6],
}

#[repr(C)]
struct Season {
    name: u32,
    _first_day: i32,
    /// The places of its days among all the days, one after the other.
    days: *const u32,
    count: u16,
    _room: [u8; 22],
}

#[repr(C)]
struct Day {
    _head: [u8; 16],
    /// The day's weathers by their general names, and by the season's own: places among the types.
    general: *const u32,
    general_count: u16,
    _room: [u8; 6],
    own: *const u32,
    own_count: u16,
    _room2: [u8; 6],
    /// When each is there, as a part of the day.
    times: *const f32,
    times_count: u16,
    _room3: [u8; 22],
}

const _: () = assert!(size_of::<Set>() == 24 && size_of::<Season>() == 40 && size_of::<Day>() == 80);
const _: () = assert!(size_of::<Date>() == 32);

/// The title's tables, once they are loaded: they stay as they are from then on.
#[derive(Clone, Copy)]
struct Tables<'a> {
    sets: &'a [Set],
    days: &'a [Day],
}

/// `count` of the title's at `at`; none without an address.
///
/// # Safety
/// `at` is null or has `count` of them, unchanged for as long as they are used.
unsafe fn list<'a, T>(at: *const T, count: u16) -> &'a [T] {
    if at.is_null() {
        return &[];
    }
    // SAFETY: by the caller.
    unsafe { std::slice::from_raw_parts(at, usize::from(count)) }
}

impl<'a> Tables<'a> {
    fn season(&self, set: u32, season: u32) -> Option<&'a Season> {
        let set = self.sets.get(set as usize)?;
        // SAFETY: a list of the title's tables.
        let season = unsafe { list(set.seasons, set.count) }.get(season as usize)?;
        (!season.days.is_null() && season.count > 0).then_some(season)
    }

    fn day(&self, season: &Season, day: usize) -> Option<&'a Day> {
        // SAFETY: a list of the title's tables.
        let days = unsafe { list(season.days, season.count) };
        self.days.get(*days.get(day)? as usize)
    }

    /// The first day from `today` on with the weather `kind` by its general name, as how many days away it is, and
    /// the time from `now` to it: to the nearest to now, where the day has it more than once.
    fn general(&self, season: &Season, kind: u32, today: usize, now: f32) -> Option<(i32, f32)> {
        let count = usize::from(season.count);
        (0..count).find_map(|ahead| {
            let day = self.day(season, (today + ahead) % count)?;
            // SAFETY: lists of the title's tables.
            let (kinds, times) = unsafe { (list(day.general, day.general_count), list(day.times, day.times_count)) };
            let away = kinds
                .iter()
                .zip(times)
                .filter(|(k, _)| **k == kind)
                .map(|(_, time)| time - now)
                .min_by(|a, b| a.abs().total_cmp(&b.abs()))?;
            Some((ahead as i32, if away.abs() < 0.01 { 0.0 } else { away }))
        })
    }
}

/// Which weathers of a season are which general ones, from the days: they name both.
struct Names {
    /// Each type's general one, and each general one's in each season; -1 for none.
    general: [i16; TYPES],
    own: [[i16; SEASONS]; TYPES],
    /// In some season's days, under either name.
    scheduled: [bool; TYPES],
}

impl Names {
    fn new(tables: &Tables) -> Self {
        let mut names = Self { general: [-1; TYPES], own: [[-1; SEASONS]; TYPES], scheduled: [false; TYPES] };
        for rank in 0..SEASONS {
            let Some(season) = tables.season(rank as u32 / 2, rank as u32 % 2) else { continue };
            for day in (0..usize::from(season.count)).filter_map(|d| tables.day(season, d)) {
                // SAFETY: lists of the title's tables.
                let (general, own) = unsafe { (list(day.general, day.general_count), list(day.own, day.own_count)) };
                for &kind in general.iter().chain(own) {
                    if let Some(there) = names.scheduled.get_mut(kind as usize) {
                        *there = true;
                    }
                }
                for (&general, &own) in general.iter().zip(own) {
                    let (general, own) = (general as usize, own as usize);
                    if general < TYPES && own < TYPES {
                        if names.general[own] < 0 {
                            names.general[own] = general as i16;
                        }
                        if names.own[general][rank] < 0 {
                            names.own[general][rank] = own as i16;
                        }
                    }
                }
            }
        }
        names
    }

    /// The season's own weather for `kind`, a general one or another season's.
    fn in_season(&self, kind: usize, rank: usize) -> Option<i32> {
        let own = |general: usize| self.own.get(general)?.get(rank).filter(|&&k| k >= 0).map(|&k| i32::from(k));
        own(kind).or_else(|| own(self.general_of(kind)? as usize))
    }

    /// The general name of a season's weather.
    fn general_of(&self, kind: usize) -> Option<u32> {
        self.general.get(kind).and_then(|&k| u32::try_from(k).ok())
    }

    /// Whether only scripts bring this weather: a type no season has (a storm of the story).
    fn only_scripts(&self, kind: i32) -> bool {
        self.scheduled.contains(&true)
            && usize::try_from(kind).ok().and_then(|k| self.scheduled.get(k)).is_some_and(|there| !there)
    }
}

/// `days` away, made not to be behind today, nor before the calendar's first day with `time` before its midnight.
/// `today` is the days since then, `round` those of the season.
fn ahead_by(days: i32, time: f32, today: i32, round: i32) -> i32 {
    let days = if days < 0 { days.rem_euclid(round) } else { days };
    if today.saturating_add(days) <= 0 && time < 0.0 { days + round } else { days }
}

/// What the title has in the schedule's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Now {
    /// A mission, or an atmosphere a mission or a cutscene asks for.
    mission: bool,
    /// The weather held, and the one a change over time goes to; -1 for none.
    held: i32,
    over: i32,
    /// The change is to end held; the way back is under way.
    over_held: bool,
    returning: bool,
    /// The weather is stopped as it is.
    stopped: bool,
    /// A script mixes two weathers itself.
    mixing: bool,
    /// A weather put in the place of the schedule's.
    instead: i32,
    /// The set of the season.
    set: u32,
    /// The weather held (or gone to, with none held) is one only scripts bring.
    only_scripts: bool,
}

/// Whether a change over time that ends now, and that its script did not ask to be held, is held all the same: under
/// a mission, and for a weather only scripts bring, unless a script has let it go meanwhile.
fn stays_held(now: &Now, only_scripts: bool, let_go: bool) -> bool {
    now.over >= 0 && !now.over_held && !now.returning && !let_go && (now.mission || only_scripts)
}

/// Whether the held weather, which was not found in the season's days, is to give way to another of them.
fn moves_on(now: &Now) -> bool {
    now.held >= 0 && now.over == -1 && !now.mission && !now.only_scripts
}

/// Whether the season may be changed under what is there.
fn season_may_change(now: &Now) -> bool {
    let free = now.held < 0 && now.over == -1 && !now.stopped && !now.mixing && now.instead < 0;
    free && !now.mission && now.set < 4
}

/// How long the weather held, or stopped, may stay; `None` for as long as it likes. `ours`: it was asked for here;
/// `left`: a mission that has ended left it.
fn patience(now: &Now, ours: bool, left: bool) -> Option<Duration> {
    let there = now.held >= 0 || now.stopped;
    let moving = now.returning || now.mixing || (now.over != -1 && !now.over_held);
    if !there || ours || now.mission || moving || now.set >= 4 || (now.only_scripts && !left) {
        return None;
    }
    Some(if left && !now.only_scripts { AFTER_A_MISSION } else { IN_FREE_ROAM })
}

/// Whether the title ends a change over time at this step: its own sum.
fn ends_now(left_ms: f32, length_ms: f32, frame_s: f32) -> bool {
    let left = (left_ms - 1000.0 * frame_s) / length_ms;
    left < 0.0 || 1.0 - left.min(1.0) >= 1.0
}

/// What is kept from one frame to the next.
struct Watch {
    mission: bool,
    /// What was held, or stopped, when a mission ended.
    left: Option<(i32, bool)>,
    /// What is now, and for how long the clock has run under it.
    there: Option<(i32, bool)>,
    since: Duration,
    /// The time of day, and when it moved last.
    clock: (i32, Option<Instant>),
    frame: Option<Instant>,
    /// How long the game has run since the save was loaded, and when the story is looked at next.
    played: Duration,
    story_at: Duration,
    /// The story's season, and whether the season may have to be brought to it.
    story: i32,
    behind: bool,
}

impl Watch {
    const fn new() -> Self {
        Self {
            mission: false,
            left: None,
            there: None,
            since: Duration::ZERO,
            clock: (-1, None),
            frame: None,
            played: Duration::ZERO,
            story_at: STORY_AFTER,
            story: -1,
            behind: true,
        }
    }

    /// Whether the weather held has been there for long enough: `clock` is the title's time of day, in seconds.
    /// Called once a frame.
    fn release(&mut self, now: &Now, ours: bool, clock: i32, at: Instant) -> bool {
        let frame = self.frame.replace(at).map_or(Duration::ZERO, |last| at.saturating_duration_since(last).min(FRAME));
        self.played += frame;
        let there = (now.held >= 0 || now.stopped).then_some((now.held, now.stopped));
        if std::mem::replace(&mut self.mission, now.mission) && !now.mission {
            self.left = there;
        }
        if there != self.there {
            (self.there, self.since) = (there, Duration::ZERO);
        }
        if self.left != there {
            self.left = None;
        }
        if clock != self.clock.0 {
            self.clock = (clock, Some(at));
        }
        let Some(patience) = patience(now, ours, self.left.is_some()) else {
            self.since = Duration::ZERO;
            return false;
        };
        if self.clock.1.is_some_and(|moved| at.saturating_duration_since(moved) < CLOCK_MOVES) {
            self.since += frame;
        }
        let long = self.since >= patience;
        if long {
            (self.since, self.left) = (Duration::ZERO, None);
        }
        long
    }

    /// Whether to look at the story at this frame.
    fn looks(&mut self) -> bool {
        let due = self.played >= self.story_at;
        if due {
            self.story_at = self.played + STORY_EVERY;
        }
        due
    }

    /// The season the weather is to be brought to: the story's, once it is past the one there is. (Both as twice the
    /// set and the place in it.) A season is never taken back.
    fn season(&mut self, now: &Now, season: i32, story: i32) -> Option<i32> {
        self.behind |= story > std::mem::replace(&mut self.story, story);
        if now.set < 4 && story <= season {
            self.behind = false;
        }
        let change = self.behind && season_may_change(now);
        self.behind &= !change;
        change.then_some(story)
    }
}

struct Title {
    base: usize,
    s: WeatherState,
    w: WeatherSchedule,
}

static TITLE: OnceLock<Title> = OnceLock::new();
static NAMES: OnceLock<Box<Names>> = OnceLock::new();
static WATCH: Mutex<Watch> = Mutex::new(Watch::new());
/// The weather a change over time goes to that a script has let go while it was under way; -1 for none.
static LET_GO: AtomicI32 = AtomicI32::new(-1);

/// The hooked functions as they were.
static TIMED_STEP: AtomicUsize = AtomicUsize::new(0);
static LETTING_GO: AtomicUsize = AtomicUsize::new(0);
static LOOK_UP: AtomicUsize = AtomicUsize::new(0);
static HAND_OVER: AtomicUsize = AtomicUsize::new(0);
static AHEAD: AtomicUsize = AtomicUsize::new(0);
static DAY_BEFORE: AtomicUsize = AtomicUsize::new(0);
static LOADED: AtomicUsize = AtomicUsize::new(0);

fn title() -> &'static Title {
    TITLE.get().expect("set before the hooks are placed")
}

/// Calls the title's function at `$at`.
macro_rules! call {
    ($at:expr, ($($a:expr => $t:ty),*) $(-> $r:ty)?) => {{
        // SAFETY: the title's function at this address of the mapped image takes these and gives that.
        let f = unsafe { std::mem::transmute::<usize, extern "system" fn($($t),*) $(-> $r)?>($at) };
        f($($a),*)
    }};
}

impl Title {
    fn at(&self, rva: usize) -> usize {
        self.base + rva
    }

    /// A value of the title's.
    fn get<T: Copy>(&self, rva: usize) -> T {
        // SAFETY: the table's places are aligned data of this exact image, of the types they are read as here.
        unsafe { (self.at(rva) as *const T).read_volatile() }
    }

    fn put<T>(&self, rva: usize, value: T) {
        // SAFETY: as [`Self::get`]; written on the title's weather thread or under its lock, where it writes them.
        unsafe { (self.at(rva) as *mut T).write_volatile(value) };
    }

    fn tables(&self) -> Option<Tables<'static>> {
        let w = &self.w;
        // SAFETY: the title's lists with the counts it keeps beside them, loaded once and for good.
        let tables = unsafe {
            Tables {
                sets: list(self.get(w.sets), self.get(w.sets_count)),
                days: list(self.get(w.days), self.get(w.days_count)),
            }
        };
        (tables.sets.len() >= 4 && !tables.days.is_empty()).then_some(tables)
    }

    /// The season there is: its set and its place in it.
    fn season(&self) -> (u32, u32) {
        (self.get(self.w.set), self.get(self.w.season))
    }

    fn names(&self) -> Option<&'static Names> {
        if let Some(names) = NAMES.get() {
            return Some(names);
        }
        let tables = self.tables()?;
        Some(NAMES.get_or_init(|| Box::new(Names::new(&tables))))
    }

    fn only_scripts(&self, kind: i32) -> bool {
        self.names().is_some_and(|n| n.only_scripts(kind))
    }

    fn now(&self) -> Now {
        let (s, w) = (&self.s, &self.w);
        let (held, over) = (self.get::<i32>(s.held), self.get::<i32>(w.over));
        Now {
            mission: self.get::<u8>(s.on_mission) != 0 || self.atmospheres() != 0,
            held,
            over,
            over_held: self.get::<u8>(w.over_held) == 1,
            returning: self.get::<u8>(w.returning) != 0,
            stopped: self.get::<u8>(w.stopped) != 0,
            mixing: w.mixed.iter().all(|&at| self.get::<i32>(at) != -1),
            instead: self.get(s.instead),
            set: self.season().0,
            only_scripts: self.only_scripts(if held >= 0 { held } else { over }),
        }
    }

    /// How many atmospheres missions and cutscenes ask for.
    fn atmospheres(&self) -> u32 {
        match self.get::<usize>(self.s.atmospheres) {
            0 => 0,
            // SAFETY: the title's own object, made once.
            at => unsafe { ((at + 4) as *const u32).read_volatile() },
        }
    }

    /// The clock's date, when it is one.
    fn clock(&self) -> Option<Date> {
        Some(self.get::<Date>(self.w.clock)).filter(Date::valid)
    }

    fn days_since_1970(&self, date: &Date) -> i32 {
        call!(self.at(self.w.calls.days_since), (date => *const Date, 1970 => u32) -> i32)
    }

    /// The seconds since 1970 of where the schedule is now: the clock, and what it was moved by.
    fn moved_clock(&self, clock: Date) -> i64 {
        let (c, mut date) = (&self.w.calls, clock);
        let (days, seconds) = (self.get::<i32>(self.w.moved_days), self.get::<f32>(self.w.moved_time) * 86_400.0);
        call!(self.at(c.add_days), (&mut date => *mut Date, days => i32) -> u64);
        call!(self.at(c.add_seconds), (&mut date => *mut Date, seconds as i32 => i32) -> u64);
        i64::from(call!(self.at(c.seconds_since), (&date => *const Date, 1970 => u32) -> i32))
    }

    /// The season the story has reached, as twice its set and its place in it; 0 without a story.
    fn story(&self) -> i32 {
        let w = &self.w;
        if self.get::<u32>(w.story_slots) == 0 || self.get::<usize>(w.story_table) == 0 {
            return 0;
        }
        let reached = |name: u32| call!(self.at(w.calls.story_has), (name => u32) -> u8) != 0;
        w.story.iter().find(|s| reached(s.0)).map_or(0, |s| (s.1 * 2 + s.2) as i32)
    }

    /// `f` under a lock of the title's.
    fn locked(&self, lock: usize, f: impl FnOnce()) {
        let calls = &self.w.calls;
        call!(self.at(calls.lock), (self.at(lock) => usize));
        f();
        call!(self.at(calls.unlock), (self.at(lock) => usize));
    }

    /// The held weather goes, and the schedule goes on.
    fn release(&self) {
        let w = &self.w;
        self.locked(w.script_lock, || {
            self.put(w.stopped, 0u8);
            self.put(w.returning, 0u8);
            if self.get::<i32>(w.over) != -1 {
                self.put(w.over_held, 0u8);
            }
            let_go();
            self.clear_if_held();
        });
    }

    /// Where a weather is still held with nothing under way: gone, as the title does it.
    fn clear_if_held(&self) {
        if self.get::<i32>(self.s.held) >= 0 && self.get::<i32>(self.w.over) == -1 {
            call!(self.at(self.w.calls.clear), () -> u64);
        }
    }

    fn change_season(&self, to: i32) {
        let (set, place) = (to as u32 / 2, to as u32 % 2);
        let Some(tables) = self.tables() else { return };
        let (Some(names), Some(season)) = (tables.sets.get(set as usize), tables.season(set, place)) else { return };
        let was = self.season();
        self.locked(self.w.weather_lock, || {
            call!(self.at(self.w.calls.set_season), (names.name => u32, season.name => u32));
        });
        tracing::info!(
            "weather: the season {was:?}, which the story has left, gives way to {:?} (LEONIDA_WEATHER_FIX)",
            (set, place)
        );
    }

    /// A weather the look-up found `days` and `time` away, made to be ahead ([`ahead_by`]).
    fn found(&self, days: *mut i32, time: *mut f32) -> u8 {
        let (set, place) = self.season();
        let round = self.tables().and_then(|t| Some(i32::from(t.season(set, place)?.count)));
        if let (Some(round), Some(clock), false) = (round, self.clock(), days.is_null() || time.is_null()) {
            let today = self.days_since_1970(&clock);
            // SAFETY: the look-up's two results.
            unsafe { days.write(ahead_by(days.read(), time.read(), today, round)) };
        }
        1
    }
}

/// In place of what lets a held weather go: also while the change to it is under way, which then ends free.
extern "system" fn let_go() {
    let t = title();
    let over = t.get::<i32>(t.w.over);
    if over != -1 {
        LET_GO.store(over, Ordering::Release);
        if t.get::<i32>(t.s.held) < 0 {
            t.put(t.w.over_held, 0u8);
        }
    }
    call!(LETTING_GO.load(Ordering::Acquire), ());
}

/// In place of the look-up of a weather in the season's days: whether it is there, and how many days and what part
/// of one away.
extern "system" fn look_up(kind: i32, days: *mut i32, time: *mut f32) -> u8 {
    let t = title();
    let by_the_title =
        |kind: i32| call!(LOOK_UP.load(Ordering::Acquire), (kind => i32, days => *mut i32, time => *mut f32) -> u8) != 0;
    if by_the_title(kind) {
        return t.found(days, time);
    }
    let (Ok(index), (set, place)) = (usize::try_from(kind), t.season()) else { return 0 };
    let (Some(tables), Some(names), Some(clock)) = (t.tables(), t.names(), t.clock()) else { return 0 };
    let Some(season) = tables.season(set, place) else { return 0 };
    let today = t.days_since_1970(&clock).max(0) as usize % usize::from(season.count);
    let by_general = |kind: u32| tables.general(season, kind, today, clock.of_day());
    // By its general name, then by the season's own for it, then by the general name of another season's.
    let mut found = by_general(index as u32);
    if found.is_none() {
        let own = names.in_season(index, (set * 2 + place) as usize);
        if own.is_some_and(|own| own != kind && by_the_title(own)) {
            return t.found(days, time);
        }
        found = names.general_of(index).and_then(by_general);
    }
    let (Some((day, away)), false) = (found, days.is_null() || time.is_null()) else { return 0 };
    // SAFETY: the caller's two results.
    unsafe {
        days.write(day);
        time.write(away);
    }
    t.found(days, time)
}

/// In place of what makes the schedule go on from a weather: where the title gives up (`other` is 0) and one stays
/// held, another of the season's comes.
extern "system" fn hand_over(kind: i32, other: u8) {
    let go_on = |other: u8| call!(HAND_OVER.load(Ordering::Acquire), (kind => i32, other => u8));
    go_on(other);
    let t = title();
    if other == 0 && moves_on(&t.now()) {
        go_on(1);
        t.clear_if_held();
        tracing::info!("weather: no day of the season has type {kind}, another of the season's comes (LEONIDA_WEATHER_FIX)");
    }
}

/// In place of what the weather is in some hours: from where the schedule was moved to, as the title's own update.
extern "system" fn ahead(hours: f32, out: *mut u8) {
    let t = title();
    let moved = t.get::<f32>(t.w.moved_time) * 24.0;
    call!(AHEAD.load(Ordering::Acquire), (hours + moved => f32, out => *mut u8));
}

/// In place of the look-up of the day before one (its set, its season and its place in it): before the first comes
/// the last, where the title goes below 0 and lands on some other day.
extern "system" fn day_before(day: *const [u32; 3]) -> usize {
    let original = |day: *const [u32; 3]| call!(DAY_BEFORE.load(Ordering::Acquire), (day => *const [u32; 3]) -> usize);
    if day.is_null() {
        return original(day);
    }
    // SAFETY: the caller's three numbers.
    let [set, season, place] = unsafe { day.read() };
    let last = (place == 0).then(|| title().tables()?.season(set, season).map(|s| u32::from(s.count))).flatten();
    match last {
        Some(count) => original(&[set, season, count]),
        None => original(day),
    }
}

/// In place of one step of a change over time, which may end at it with `may_end`. Whether it is at its end.
extern "system" fn timed_step(may_end: u8) -> u8 {
    let t = title();
    let step = || call!(TIMED_STEP.load(Ordering::Acquire), (may_end => u8) -> u8);
    let (w, over) = (&t.w, t.get::<i32>(t.w.over));
    if LET_GO.load(Ordering::Acquire) != over {
        LET_GO.store(-1, Ordering::Release);
    }
    if over == -1 {
        return step();
    }
    // A change that takes no time: the title divides by it.
    let mut length = t.get::<f32>(w.over_length);
    if length.is_nan() || length <= 0.0 {
        length = 1.0;
        t.put(w.over_length, length);
        t.put(w.over_left, 0.0f32);
    }
    let before = t.now();
    let ends = may_end != 0 && ends_now(t.get(w.over_left), length, t.get(w.frame_time));
    let holds = ends && stays_held(&before, t.only_scripts(over), LET_GO.load(Ordering::Acquire) == over);
    if holds {
        t.put(w.over_held, 1u8);
    }
    let ended = step();
    if ended == 0 || may_end == 0 {
        if holds {
            t.put(w.over_held, 0u8);
        }
        return ended;
    }
    LET_GO.store(-1, Ordering::Release);
    if !holds && !before.over_held && !before.returning && moves_on(&t.now()) {
        // What was held before the change still is, and the change's own was not found: another comes.
        call!(HAND_OVER.load(Ordering::Acquire), (over => i32, 1 => u8));
        t.clear_if_held();
    }
    if !holds && !before.over_held {
        tracing::info!("weather: the change to type {over} has ended and is not held, the season goes on (LEONIDA_WEATHER_FIX)");
    }
    ended
}

/// In place of the reading of the clock and the season from a save.
extern "system" fn loaded(save: usize) -> u64 {
    let r = call!(LOADED.load(Ordering::Acquire), (save => usize) -> u64);
    LET_GO.store(-1, Ordering::Release);
    *WATCH.lock().unwrap_or_else(|e| e.into_inner()) = Watch::new();
    r
}

/// Right before the title's update of its weather, on its thread: a wait that is over, or that no clock reaches
/// within a day, is dropped.
pub fn before_update() {
    let Some(t) = TITLE.get() else { return };
    let until = i64::from(t.get::<i32>(t.w.wait_until));
    if until <= 0 {
        return;
    }
    let Some(clock) = t.clock() else { return };
    let now = t.moved_clock(clock);
    if !(now..=now + 86_400).contains(&until) {
        t.put(t.w.wait_until, 0i32);
    }
}

/// Right after it: the season kept with the story, and a weather nobody lets go of let go.
pub fn after_update() {
    let Some(t) = TITLE.get() else { return };
    let (Some(clock), Some(_)) = (t.clock(), t.names()) else { return };
    let now = t.now();
    let together = leonida_hle::online::active();
    let ours = together || crate::game_actions::weather_held() == Some(now.held);
    let time = clock.hour * 3600 + clock.minute * 60 + clock.second;
    let (release, season) = {
        let mut watch = WATCH.lock().unwrap_or_else(|e| e.into_inner());
        let release = watch.release(&now, ours, time, Instant::now());
        let (set, place) = t.season();
        let season = if !together && watch.looks() { watch.season(&now, (set * 2 + place) as i32, t.story()) } else { None };
        (release, season)
    };
    if let Some(to) = season {
        t.change_season(to);
    }
    if release {
        t.release();
        tracing::info!(
            "weather: type {}{} was left with nobody to let it go, the season goes on (LEONIDA_WEATHER_FIX)",
            now.held,
            if now.stopped { ", stopped," } else { "" }
        );
    }
}

/// Places the hooks in the image at `base`. The title's code is changed last, and only with all of them in place:
/// without them the weathers missions rely on would not stay.
///
/// # Safety
/// `table` is for this exact image, mapped at `base`; no title code runs yet.
pub unsafe fn install(table: &Weather, base: usize) -> Result<(), String> {
    let w = table.schedule;
    let hooks: [(&str, Function, usize, &AtomicUsize); 7] = [
        ("a step of a change", w.timed_step, timed_step as *const () as usize, &TIMED_STEP),
        ("letting go", w.let_go, let_go as *const () as usize, &LETTING_GO),
        ("the look-up", w.look_up, look_up as *const () as usize, &LOOK_UP),
        ("going on", w.hand_over, hand_over as *const () as usize, &HAND_OVER),
        ("the hours ahead", w.ahead, ahead as *const () as usize, &AHEAD),
        ("the day before", w.day_before, day_before as *const () as usize, &DAY_BEFORE),
        ("the save's clock", w.loaded, loaded as *const () as usize, &LOADED),
    ];
    // SAFETY: by the caller.
    if let Some((name, ..)) = hooks.iter().find(|h| !unsafe { h.1.stands(base) }) {
        return Err(format!("{name}: not the code the table names"));
    }
    // SAFETY: by the caller.
    if unsafe { w.timed.old.read(base + w.timed.rva) }.is_none() {
        return Err("a change over time: not the code the table names".into());
    }
    let _ = TITLE.set(Title { base, s: table.state, w });
    for (name, f, hook, original) in hooks {
        // SAFETY: functions of this exact image (compared), with whole instructions and no branch at their entries;
        // each replacement has the function's signature.
        unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, hook, original) }
            .map_err(|e| format!("{name}: {e}"))?;
    }
    // SAFETY: one instruction of three bytes for another, compared with what is around it.
    unsafe { leonida_loader::patch_part(base + w.timed.rva, &w.timed.old, w.timed.at, w.timed.to) }
        .map_err(|e| format!("a change over time: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Now = Now {
        mission: false,
        held: -1,
        over: -1,
        over_held: false,
        returning: false,
        stopped: false,
        mixing: false,
        instead: -1,
        set: 0,
        only_scripts: false,
    };

    /// Four sets of two seasons of two days each. General weathers are 1 to 3; season `r`'s own for them are 10, 20
    /// and 30 and `r` more. Weather 3 is on the second day alone.
    struct Fake {
        _lists: Vec<Vec<u32>>,
        _times: Vec<Vec<f32>>,
        _seasons: Vec<Vec<Season>>,
        sets: Vec<Set>,
        days: Vec<Day>,
    }

    impl Fake {
        fn new() -> Self {
            let (mut lists, mut times, mut seasons, mut sets, mut days) = (vec![], vec![], vec![], vec![], vec![]);
            for set in 0..4u32 {
                let mut two = vec![];
                for place in 0..2u32 {
                    let rank = set * 2 + place;
                    let first = days.len() as u32;
                    for (kinds, at) in [(vec![1, 2, 1], vec![0.1f32, 0.5, 0.9]), (vec![2, 3], vec![0.2, 0.7])] {
                        let own: Vec<u32> = kinds.iter().map(|k| k * 10 + rank).collect();
                        days.push(Day {
                            _head: [0; 16],
                            general: kinds.as_ptr(),
                            general_count: kinds.len() as u16,
                            _room: [0; 6],
                            own: own.as_ptr(),
                            own_count: own.len() as u16,
                            _room2: [0; 6],
                            times: at.as_ptr(),
                            times_count: at.len() as u16,
                            _room3: [0; 22],
                        });
                        lists.extend([kinds, own]);
                        times.push(at);
                    }
                    let places = vec![first, first + 1];
                    two.push(Season { name: 100 + rank, _first_day: 0, days: places.as_ptr(), count: 2, _room: [0; 22] });
                    lists.push(places);
                }
                sets.push(Set { name: 50 + set, _pad: 0, seasons: two.as_ptr(), count: 2, _room: [0; 6] });
                seasons.push(two);
            }
            Self { _lists: lists, _times: times, _seasons: seasons, sets, days }
        }

        fn tables(&self) -> Tables<'_> {
            Tables { sets: &self.sets, days: &self.days }
        }
    }

    #[test]
    fn a_general_weather_is_found_in_the_season_s_days() {
        let fake = Fake::new();
        let t = fake.tables();
        let season = t.season(1, 1).expect("the season");
        assert_eq!(season.name, 103);
        // Today has it twice: the nearer one.
        assert_eq!(t.general(season, 1, 0, 0.25), Some((0, 0.1 - 0.25)));
        assert_eq!(t.general(season, 1, 0, 0.85), Some((0, 0.9 - 0.85)));
        assert_eq!(t.general(season, 1, 0, 0.895), Some((0, 0.0)), "it is there already");
        // Tomorrow, and past the last day round to the first.
        assert_eq!(t.general(season, 3, 0, 0.5), Some((1, 0.7 - 0.5)));
        assert_eq!(t.general(season, 1, 1, 0.5).map(|f| f.0), Some(1));
        assert_eq!(t.general(season, 13, 0, 0.5), None, "a season's own name is not a general one");
        assert!(t.season(4, 0).is_none() && t.season(0, 2).is_none());
    }

    #[test]
    fn the_days_say_which_weathers_are_the_same() {
        let fake = Fake::new();
        let names = Names::new(&fake.tables());
        assert_eq!(names.in_season(1, 3), Some(13));
        assert_eq!(names.in_season(25, 3), Some(23), "another season's is this season's own");
        assert_eq!((names.general_of(25), names.general_of(2)), (Some(2), None));
        assert_eq!((names.in_season(99, 3), names.in_season(1, 8), names.in_season(4000, 0)), (None, None, None));
        assert!(names.only_scripts(99) && !names.only_scripts(3) && !names.only_scripts(37));
        assert!(!names.only_scripts(-1) && !names.only_scripts(TYPES as i32));
        let none = Names::new(&Tables { sets: &[], days: &[] });
        assert!(!none.only_scripts(99), "nothing is said before the tables are there");
    }

    #[test]
    fn a_day_behind_today_is_a_round_later() {
        assert_eq!(ahead_by(3, -0.2, 100, 10), 3);
        assert_eq!(ahead_by(-8, 0.1, 100, 10), 2);
        assert_eq!(ahead_by(-20, 0.1, 100, 10), 0);
        // The calendar's first day, before its midnight.
        assert_eq!(ahead_by(0, -0.2, 0, 10), 10);
        assert_eq!(ahead_by(0, 0.2, 0, 10), 0);
        assert_eq!(ahead_by(0, -0.2, 1, 10), 0);
    }

    #[test]
    fn missions_and_the_story_s_storms_keep_the_weather_they_change_to() {
        let change = Now { over: 12, ..NOW };
        assert!(!stays_held(&change, false, false), "in free roam the script is believed");
        assert!(stays_held(&Now { mission: true, ..change }, false, false));
        assert!(stays_held(&change, true, false));
        assert!(!stays_held(&Now { mission: true, ..change }, true, true), "let go meanwhile");
        assert!(!stays_held(&Now { returning: true, ..change }, true, false));
        assert!(!stays_held(&Now { over_held: true, ..change }, true, false), "it is held already");
        assert!(!stays_held(&NOW, true, false));
    }

    #[test]
    fn only_a_weather_nobody_needs_gives_way() {
        let held = Now { held: 7, ..NOW };
        assert!(moves_on(&held));
        for now in [
            NOW,
            Now { mission: true, ..held },
            Now { only_scripts: true, ..held },
            Now { over: 3, ..held },
        ] {
            assert!(!moves_on(&now), "{now:?}");
        }
        assert!(season_may_change(&NOW));
        for now in [
            held,
            Now { over: 4, ..NOW },
            Now { stopped: true, ..NOW },
            Now { mixing: true, ..NOW },
            Now { instead: 5, ..NOW },
            Now { mission: true, ..NOW },
            Now { set: 4, ..NOW },
        ] {
            assert!(!season_may_change(&now), "{now:?}");
        }
    }

    #[test]
    fn a_weather_asked_for_here_stays_for_as_long_as_it_likes() {
        let held = Now { held: 7, ..NOW };
        assert_eq!(patience(&held, false, false), Some(IN_FREE_ROAM));
        assert_eq!(patience(&held, false, true), Some(AFTER_A_MISSION));
        assert_eq!(patience(&Now { stopped: true, ..NOW }, false, false), Some(IN_FREE_ROAM));
        // The story's storm: only once a mission has left it, and not at once.
        let storm = Now { only_scripts: true, ..held };
        assert_eq!((patience(&storm, false, false), patience(&storm, false, true)), (None, Some(IN_FREE_ROAM)));
        assert_eq!(patience(&held, true, true), None, "the player's menu or a host asked for it");
        for now in [
            NOW,
            Now { mission: true, ..held },
            Now { set: 4, ..held },
            Now { returning: true, ..held },
            Now { mixing: true, ..held },
            Now { over: 4, ..held },
        ] {
            assert_eq!(patience(&now, false, true), None, "{now:?}");
        }
    }

    #[test]
    fn a_change_ends_where_the_title_ends_it() {
        assert!(!ends_now(1000.0, 5000.0, 0.016));
        assert!(ends_now(16.0, 5000.0, 0.016) && ends_now(10.0, 5000.0, 0.016) && ends_now(0.0, 1.0, 0.0));
    }

    /// Frames of 50 ms with the clock running, or stopped.
    struct Frames {
        watch: Watch,
        at: Instant,
        clock: i32,
    }

    impl Frames {
        fn new() -> Self {
            Self { watch: Watch::new(), at: Instant::now(), clock: 0 }
        }

        /// How many of `count` frames under `now` let the weather go.
        fn run(&mut self, now: Now, ours: bool, count: u32, runs: bool) -> u32 {
            (0..count)
                .filter(|_| {
                    self.at += Duration::from_millis(50);
                    self.clock += i32::from(runs);
                    self.watch.release(&now, ours, self.clock, self.at)
                })
                .count() as u32
        }
    }

    #[test]
    fn a_weather_a_mission_left_goes_after_a_while_and_another_after_ten_minutes() {
        let held = Now { held: 7, ..NOW };
        let seconds = |s: u32| s * 20;
        let mut f = Frames::new();
        assert_eq!(f.run(Now { mission: true, ..held }, false, seconds(700), true), 0);
        assert_eq!(f.run(held, false, seconds(14), true), 0);
        assert_eq!(f.run(held, false, seconds(2), true), 1);
        assert_eq!(f.run(NOW, false, 1, true), 0);
        // Held in free roam since: its ten minutes, of the clock's running.
        assert_eq!(f.run(held, false, seconds(590), true), 0);
        f.run(held, false, seconds(600), false);
        assert_eq!(f.run(Now { held: 8, ..NOW }, false, seconds(590), true), 0, "another one begins again");
        assert_eq!(f.run(Now { held: 8, ..NOW }, false, seconds(20), true), 1);
        // Asked for here: never.
        assert_eq!(f.run(held, true, seconds(2000), true), 0);
    }

    #[test]
    fn a_stopped_clock_and_a_long_frame_do_not_count() {
        let held = Now { held: 7, ..NOW };
        let mut f = Frames::new();
        f.run(held, false, 1, true);
        // The clock counts as running for a few seconds after it moved.
        assert_eq!(f.run(held, false, 20 * 900, false), 0);
        assert!(f.watch.since <= CLOCK_MOVES);
        let since = f.watch.since;
        f.at += Duration::from_secs(3600);
        assert_eq!(f.run(held, false, 1, true), 0);
        assert!(f.watch.since <= since + FRAME);
    }

    #[test]
    fn the_season_follows_the_story_and_never_goes_back() {
        let mut w = Watch::new();
        // Level with the story: nothing. Ahead of it: nothing.
        assert_eq!(w.season(&NOW, 0, 0), None);
        assert_eq!(w.season(&NOW, 5, 2), None);
        // The story goes on and its scripts change the season themselves.
        assert_eq!(w.season(&NOW, 3, 3), None);
        // They did not: it is changed once.
        assert_eq!(w.season(&NOW, 3, 4), Some(4));
        assert_eq!(w.season(&NOW, 3, 4), None);
        // Under a mission it waits for the mission's end.
        assert_eq!(w.season(&Now { mission: true, ..NOW }, 4, 6), None);
        assert_eq!(w.season(&NOW, 4, 6), Some(6));
        // A save far behind its story, right after it was loaded.
        assert_eq!(Watch::new().season(&NOW, 0, 5), Some(5));
    }

    #[test]
    fn the_story_is_looked_at_once_a_second_and_not_right_after_a_load() {
        let mut f = Frames::new();
        let mut looks = 0;
        for _ in 0..20 * 9 {
            f.run(NOW, false, 1, true);
            looks += u32::from(f.watch.looks());
        }
        assert_eq!(looks, 0);
        for _ in 0..20 * 5 {
            f.run(NOW, false, 1, true);
            looks += u32::from(f.watch.looks());
        }
        assert!((3..=5).contains(&looks), "{looks}");
    }
}
