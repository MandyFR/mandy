//! What held a long frame up (`docs/PC_RENDER.md`, "Long frames").
//!
//! A player feels the few long frames, not the many usual ones. Whatever of ours may hold one up notes how long it did, each kind in a sum of its own
//! ([`On`]). When the window shows a frame that took much longer than those before it, the log says how much of each kind there was since the last.
//! Together that can be more than the frame took, for many threads work on one; and what the engine itself was slow with is not in it: a long frame
//! with next to nothing noted is the engine's (or Windows').
//!
//! What each thread waited in one frame is in [`super::whose`]: many short waits of one thread hold a frame up as one long one does.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::panic::Location;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{busy, whose};

/// What can hold a frame up.
#[derive(Clone, Copy)]
pub(crate) enum On {
    /// A draw waits for its graphics program.
    Programs,
    /// Work the engine does only once waits for a texture of the files.
    Textures,
    /// A texture of the files gets its memory on the card.
    Making,
    /// Memory is shown to the card.
    Mapping,
    /// Heaps that had not been made ahead. (Part of [`On::Mapping`].)
    Heaps,
    /// The engine's buffers are followed.
    Buffers,
    /// A context gets a page for the frame's data.
    Pages,
    /// Lists go to the card.
    Lists,
    /// A thread of the engine's sleeps until the card is so far.
    Card,
    /// The picture goes to the window.
    Screen,
    /// The engine gets memory from Windows, or gives it back.
    Memory,
    /// The driver takes its time with a draw or a dispatch (known only while its calls are timed).
    Driver,
    /// The driver compiles a pipeline that is not on disk. (A draw that waits for it is in [`On::Programs`] too.)
    Compiled,
    /// A pipeline from disk whose thread stood still most of the time: at the lock of Windows' file ([`super::driver`]).
    Stood,
    /// The renderer's many lines for the log are put together.
    Report,
    /// Somebody else has the books of the files' textures.
    TextureBooks,
    /// Somebody else has the books of the engine's memory on the card.
    SpaceBooks,
    /// Windows gets memory of the card's back.
    Freeing,
    /// A job's textures give their old levels up, are made and asked for (`tex_mip_residency_update_q`).
    AskedFor,
}

/// How many kinds there are.
pub(crate) const KINDS: usize = 19;

const NAMES: [&str; KINDS] = [
    "waiting for graphics programs",
    "waiting for textures",
    "making textures",
    "mapping memory",
    "making memory for that",
    "buffers",
    "pages",
    "handing lists over",
    "asleep until the card was so far",
    "handing the picture over",
    "memory from Windows",
    "long calls of the driver",
    "compiling programs",
    "programs from disk that stood still",
    "lines for the log",
    "waiting for the textures' books",
    "waiting for the memory's books",
    "giving memory back",
    "textures asked for",
];
/// What a wait of this kind is called.
pub(crate) fn called(kind: usize) -> &'static str {
    NAMES[kind]
}

/// How many of the longest are told of at a time.
const TOLD: usize = 4;
/// Less than this of anything is not worth a word.
const LITTLE: Duration = Duration::from_micros(300);

/// How long (nanoseconds), and how often, of each kind since the start.
static SPENT: [[AtomicU64; 2]; NAMES.len()] = [const { [const { AtomicU64::new(0) }; 2] }; NAMES.len()];

/// The longest of each kind (nanoseconds) since the last frame.
static LONGEST: [AtomicU64; NAMES.len()] = [const { AtomicU64::new(0) }; NAMES.len()];
/// A frame of the world that takes longer than this has a line of its own, unless [`felt`] is told otherwise.
const FELT: Duration = Duration::from_millis(50);

/// From how long on a frame has a line of its own. `LEONIDA_NATIVE_LONG_FRAMES=<ms>`: for a card whose long frames are all shorter than 50 ms.
fn felt() -> Duration {
    static AT: OnceLock<Duration> = OnceLock::new();
    *AT.get_or_init(|| felt_from(std::env::var("LEONIDA_NATIVE_LONG_FRAMES").ok().as_deref()))
}

/// What `said` asks for, in whole milliseconds. Nothing, nought and what is no number leave it as it is.
fn felt_from(said: Option<&str>) -> Duration {
    said.and_then(|v| v.trim().parse::<u64>().ok()).filter(|&ms| ms > 0).map_or(FELT, Duration::from_millis)
}

/// A frame may have been held up since `began`, by the calling thread's wait. How long that was.
pub(crate) fn spent(on: On, began: Instant) -> Duration {
    let over = Instant::now();
    let time = over.saturating_duration_since(began);
    noted(on, time);
    // (The first two are work of threads beside the frame. Whoever waits for it says so himself. The third is work in the frame, with waits of its own in it.)
    if !matches!(on, On::Compiled | On::Stood | On::AskedFor) {
        whose::waited(on as usize, began, over);
    }
    time
}

fn noted(on: On, time: Duration) {
    LONGEST[on as usize].fetch_max(time.as_nanos() as u64, Relaxed);
    beside(on, time);
}

/// The same for a thread that no frame waits for: it is in the sum of all threads alone.
fn beside(on: On, time: Duration) {
    let [all, times] = &SPENT[on as usize];
    all.fetch_add(time.as_nanos() as u64, Relaxed);
    times.fetch_add(1, Relaxed);
}

/// So much waits to go back at the most. With more, whoever has the next one lets it go himself: the card is to have its memory.
const GOES_BACK: usize = 64;
/// How many wait.
static GOING: AtomicUsize = AtomicUsize::new(0);

/// Lets go of memory of the card's, on a thread for that. Windows takes a few milliseconds to take a heap back, and some hundred or more while it moves
/// memory about on a full card; the threads that find out that nothing uses one any more are those a frame waits for. While the card's memory is short it
/// goes at once: whatever is made next is to find the room, and not to be put beside the card for a heap that is about to go.
pub(super) fn freed<T: Send + 'static>(it: T) {
    // (Tests count what is there right behind.)
    if cfg!(test) || super::card::short() {
        let began = Instant::now();
        drop(it);
        spent(On::Freeing, began);
        return;
    }
    goes_beside(it);
}

/// [`freed`] on the thread for that.
fn goes_beside<T: Send + 'static>(it: T) {
    static BACK: OnceLock<Option<mpsc::Sender<Box<dyn Send>>>> = OnceLock::new();
    let back = BACK.get_or_init(|| {
        let (back, gone) = mpsc::channel::<Box<dyn Send>>();
        let goes = move || {
            for it in gone {
                let began = Instant::now();
                drop(it);
                GOING.fetch_sub(1, Relaxed);
                beside(On::Freeing, began.elapsed());
            }
        };
        std::thread::Builder::new().name("pc-frees".into()).spawn(goes).ok().map(|_| back)
    });
    let mut it: Option<Box<dyn Send>> = Some(Box::new(it));
    if let Some(back) = back
        && GOING.load(Relaxed) < GOES_BACK
    {
        GOING.fetch_add(1, Relaxed);
        it = back.send(it.take().expect("just put there")).err().map(|e| e.0);
    }
    if it.is_some() {
        let began = Instant::now();
        drop(it);
        spent(On::Freeing, began);
    }
}

/// Locks books, and counts the time if somebody else has them.
#[inline]
pub(super) fn locked<T>(books: &std::sync::Mutex<T>, on: On) -> std::sync::MutexGuard<'_, T> {
    match books.try_lock() {
        Ok(books) => books,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            let began = Instant::now();
            let books = books.lock().unwrap_or_else(|e| e.into_inner());
            spent(on, began);
            books
        }
    }
}

/// Locks something for somebody who must not stand still for it. `None`: another has it, and still had it after all these tries (9 microseconds on a
/// fast PC).
pub(super) fn free<T>(it: &std::sync::Mutex<T>) -> Option<std::sync::MutexGuard<'_, T>> {
    for _ in 0..200 {
        match it.try_lock() {
            Ok(it) => return Some(it),
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => std::hint::spin_loop(),
        }
    }
    None
}

/// A lock that everybody who draws needs, and that remembers where in the code it was locked last. Whoever waits for it can only say how long: this says
/// who had it ([`kept_long`]). With `LEONIDA_NATIVE_LOCKS_HELD=1` it also counts how long it is held, by place in the code.
pub(super) struct Kept<T> {
    what: &'static str,
    on: Option<On>,
    /// Where: a place in the code.
    by: AtomicPtr<Location<'static>>,
    /// Whether how long it is held is counted ([`times_holds`]).
    timed: bool,
    /// How many are blocked on it just now ([`Kept::let_in`]).
    waiting: AtomicUsize,
    /// Tests: how often it was locked.
    #[cfg(test)]
    takes: AtomicUsize,
    /// Tests: [`Kept::let_in`] does not give up soon.
    #[cfg(test)]
    patient: AtomicBool,
    it: Mutex<T>,
}

/// One of them locked.
#[must_use]
pub(super) struct Held<'a, T> {
    // (In this order: the lock is free before its time is noted.)
    it: MutexGuard<'a, T>,
    since: Option<Since>,
}

/// From when on a lock is held, and from where, if that is counted.
struct Since {
    what: &'static str,
    at: &'static Location<'static>,
    began: Instant,
    over: Option<Instant>,
}

impl<T> std::ops::Deref for Held<'_, T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        &self.it
    }
}

impl<T> std::ops::DerefMut for Held<'_, T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut T {
        &mut self.it
    }
}

impl<T> Drop for Held<'_, T> {
    #[inline]
    fn drop(&mut self) {
        // (The time ends here. The fields go after this, the lock first.)
        if let Some(since) = &mut self.since {
            since.over = Some(Instant::now());
        }
    }
}

impl Drop for Since {
    fn drop(&mut self) {
        let Some(over) = self.over else { return };
        let took = over.saturating_duration_since(self.began);
        HOLDS.lock().unwrap_or_else(|e| e.into_inner()).entry(self.what).or_default().add(self.at, took);
    }
}

/// Whether the locks say how long they are held (`LEONIDA_NATIVE_LOCKS_HELD=1`).
fn times_holds() -> bool {
    static TIMES: OnceLock<bool> = OnceLock::new();
    *TIMES.get_or_init(|| std::env::var("LEONIDA_NATIVE_LOCKS_HELD").is_ok_and(|v| v.trim() == "1"))
}

/// So many places are told of for a lock: those that held it longest in all.
const PLACES: usize = 6;

/// How often a lock was held from one place, how long in all, and how long at the most.
#[derive(Default)]
struct Hold {
    times: u64,
    all: Duration,
    longest: Duration,
}

/// By place in the code: file, line, column.
type Places = BTreeMap<(&'static str, u32, u32), Hold>;

/// What nobody has told of yet of how long one lock was held.
#[derive(Default)]
struct Holds {
    places: Places,
    /// Since when it is counted.
    since: Option<Instant>,
}

/// By the lock's name.
static HOLDS: Mutex<BTreeMap<&'static str, Holds>> = Mutex::new(BTreeMap::new());

impl Holds {
    fn add(&mut self, at: &'static Location<'static>, took: Duration) {
        let hold = self.places.entry((at.file(), at.line(), at.column())).or_default();
        hold.times += 1;
        hold.all += took;
        hold.longest = hold.longest.max(took);
    }

    /// What there is to tell of, if it is time: taken out, and nothing more is done with it here.
    fn due(&mut self, now: Instant) -> Option<Due> {
        // (The first line, too, comes after a while.)
        let since = *self.since.get_or_insert(now);
        let over = now.saturating_duration_since(since);
        if over < SELDOM || self.places.is_empty() {
            return None;
        }
        self.since = Some(now);
        Some(Due { places: std::mem::take(&mut self.places), over })
    }
}

/// What is to be told of one lock, and of how long a time.
struct Due {
    places: Places,
    over: Duration,
}

impl Due {
    fn line(self, what: &str) -> String {
        let over = self.over;
        let mut places: Vec<_> = self.places.into_iter().collect();
        places.sort_by_key(|(_, hold)| std::cmp::Reverse(hold.all));
        let all: Duration = places.iter().map(|(_, hold)| hold.all).sum();
        let times: u64 = places.iter().map(|(_, hold)| hold.times).sum();
        let mut line = format!("{what} were held {:.1} ms in {times} takes over {:.0} s; the longest in all:", ms(all), over.as_secs_f64());
        for ((file, at, _), hold) in places.iter().take(PLACES) {
            let file = file.rsplit(['/', '\\']).next().unwrap_or_default();
            let _ = write!(line, " {file}:{at} {} takes {:.1} ms, the longest {} µs;", hold.times, ms(hold.all), hold.longest.as_micros());
        }
        line.pop();
        line
    }
}

/// So long at the most [`Kept::let_in`] stands aside.
const HAND_OVER: Duration = Duration::from_millis(1);
/// Somebody waited for so long for one of them: that is worth a line.
const LONG: Duration = Duration::from_millis(50);
/// There is one line for a lock in so long at the most.
const SELDOM: Duration = Duration::from_secs(15);

/// Somebody waited for long.
pub(super) struct Waited {
    what: &'static str,
    took: Duration,
    /// When it was over, by the clock the log goes by.
    over: SystemTime,
    /// Where he waited, and where it had been locked when he began to.
    pub(super) here: &'static Location<'static>,
    pub(super) by: Option<&'static Location<'static>>,
    /// Where it was locked last before he had it, if that is another place: somebody came in between.
    last: Option<&'static Location<'static>>,
}

/// The longest wait for one of them that nobody has told of yet, how many there were, and when somebody last did.
#[derive(Default)]
struct Waits {
    longest: Option<Waited>,
    all: u32,
    told: Option<Instant>,
}

/// By the lock's name: whoever has one may stand at the other, and then the longer wait is not the one that says who is behind both.
static WAITS: Mutex<BTreeMap<&'static str, Waits>> = Mutex::new(BTreeMap::new());

/// The longest wait for this one that nobody has told of yet. All that was noted of it is gone then.
#[cfg(test)]
pub(super) fn waited_for(what: &str) -> Option<Waited> {
    WAITS.lock().unwrap().remove(what)?.longest
}

impl Waits {
    fn add(&mut self, one: Waited) {
        self.all += 1;
        if self.longest.as_ref().is_none_or(|l| l.took < one.took) {
            self.longest = Some(one);
        }
    }

    fn line(&mut self, now: Instant) -> Option<String> {
        if self.told.is_some_and(|told| now.saturating_duration_since(told) < SELDOM) {
            return None;
        }
        let Waited { what, took, over, here, by, last } = self.longest.take()?;
        let all = std::mem::take(&mut self.all);
        self.told = Some(now);
        // (The file's name says which it is.)
        let place = |l: &Location| format!("{}:{}", l.file().rsplit(['/', '\\']).next().unwrap_or_default(), l.line());
        let mut line = format!("{what} were waited for {:.1} ms at {}, until {}", ms(took), place(here), of_the_day(over));
        if let Some(by) = by {
            let _ = write!(line, "; when that began they had been locked at {}", place(by));
        }
        if let Some(last) = last {
            let _ = write!(line, ", and last at {}", place(last));
        }
        if all > 1 {
            let _ = write!(line, " (the longest of {all} such waits)");
        }
        Some(line)
    }
}

/// Who had such a lock while somebody waited long for it, a line for each there is to tell of: asked for with each frame. Where holds are counted, so is
/// a line for each lock now and then: how long it was held, from where.
pub(super) fn kept_long() -> Vec<String> {
    let mut lines: Vec<String> = WAITS.lock().unwrap_or_else(|e| e.into_inner()).values_mut().filter_map(|waits| waits.line(Instant::now())).collect();
    // (Off, which it is by itself, nothing is taken for this.)
    if times_holds() {
        // (Every release of such a lock takes this one, some while it has another of them: sorted and written out after it is free.)
        let due: Vec<(&str, Due)> = {
            let mut holds = HOLDS.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            holds.iter_mut().filter_map(|(&what, holds)| Some((what, holds.due(now)?))).collect()
        };
        lines.extend(due.into_iter().map(|(what, due)| due.line(what)));
    }
    lines
}

impl<T> Kept<T> {
    /// `what`: its name for the log. `on`: what a wait for it counts as in a long frame.
    pub(super) fn new(what: &'static str, on: Option<On>, it: T) -> Kept<T> {
        Kept {
            what,
            on,
            by: AtomicPtr::default(),
            timed: times_holds(),
            waiting: AtomicUsize::new(0),
            #[cfg(test)]
            takes: AtomicUsize::new(0),
            #[cfg(test)]
            patient: AtomicBool::new(false),
            it: Mutex::new(it),
        }
    }

    /// Locks it, however long that takes.
    #[inline]
    #[track_caller]
    pub(super) fn lock(&self) -> Held<'_, T> {
        let here = Location::caller();
        let it = match self.it.try_lock() {
            Ok(it) => it,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return self.wait(here),
        };
        self.locked_at(here);
        self.held(it, here)
    }

    /// As [`free`].
    #[track_caller]
    pub(super) fn free(&self) -> Option<Held<'_, T>> {
        let here = Location::caller();
        let it = free(&self.it)?;
        self.locked_at(here);
        Some(self.held(it, here))
    }

    #[inline]
    fn held<'a>(&self, it: MutexGuard<'a, T>, at: &'static Location<'static>) -> Held<'a, T> {
        let since = self.timed.then(|| Since { what: self.what, at, began: Instant::now(), over: None });
        Held { it, since }
    }

    /// Tests: how often it was locked.
    #[cfg(test)]
    pub(super) fn takes(&self) -> usize {
        self.takes.load(Relaxed)
    }

    /// For somebody who has just let it go and means to take it again at once. A lock of the system's goes to whoever asks first, and that would be he,
    /// not one who was blocked and has yet to wake. So while somebody is, he stands aside until there is one fewer, [`HAND_OVER`] at the most: after that
    /// the other may still be waiting. With nobody blocked this costs nothing. (The caller holds nothing that whoever has this lock could wait for.)
    pub(super) fn let_in(&self) {
        let waiting = self.waiting.load(Relaxed);
        if waiting == 0 {
            return;
        }
        #[cfg(test)]
        let most = if self.patient.load(Relaxed) { Duration::from_secs(10) } else { HAND_OVER };
        #[cfg(not(test))]
        let most = HAND_OVER;
        let began = Instant::now();
        while self.waiting.load(Relaxed) >= waiting && began.elapsed() < most {
            std::thread::yield_now();
        }
    }

    /// Tests: how many are blocked on it.
    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        self.waiting.load(Relaxed)
    }

    /// Tests: from now on [`Kept::let_in`] waits as long as a busy PC may take.
    #[cfg(test)]
    pub(super) fn be_patient(&self) {
        self.patient.store(true, Relaxed);
    }

    #[inline]
    fn locked_at(&self, here: &'static Location<'static>) {
        #[cfg(test)]
        self.takes.fetch_add(1, Relaxed);
        self.by.store(std::ptr::from_ref(here).cast_mut(), Relaxed);
    }

    #[cold]
    fn wait(&self, here: &'static Location<'static>) -> Held<'_, T> {
        // SAFETY: nought, or a place in the code, which is there for good.
        let locked = || unsafe { self.by.load(Relaxed).as_ref() };
        let (by, began) = (locked(), Instant::now());
        self.waiting.fetch_add(1, Relaxed);
        let it = self.it.lock().unwrap_or_else(|e| e.into_inner());
        self.waiting.fetch_sub(1, Relaxed);
        let it = self.held(it, here);
        // (At once: whoever begins to wait from now on waits for this one.)
        let last = locked().filter(|&last| Some(last) != by);
        self.locked_at(here);
        let took = self.on.map_or_else(|| began.elapsed(), |on| spent(on, began));
        if took >= LONG {
            let one = Waited { what: self.what, took, over: SystemTime::now(), here, by, last };
            WAITS.lock().unwrap_or_else(|e| e.into_inner()).entry(self.what).or_default().add(one);
        }
        it
    }
}

/// How long since the start, of each kind (nanoseconds, all threads together).
pub(super) fn sums() -> [u64; KINDS] {
    SPENT.each_ref().map(|[all, _]| all.load(Relaxed))
}

/// Whether the calls into the driver are timed.
static TIMED: AtomicBool = AtomicBool::new(false);
/// A call of the driver's that takes this long is one to tell of. (Usually it is a microsecond.)
const HELD: Duration = Duration::from_millis(1);
/// So many are told of one by one.
const MOST: u64 = 500;

/// From now on the calls into the driver are timed.
pub(super) fn time_calls() {
    TIMED.store(true, Relaxed);
}

/// A call into the driver begins: when, if anybody wants to know.
#[inline]
pub(super) fn begins() -> Option<Instant> {
    TIMED.load(Relaxed).then(Instant::now)
}

/// It is over. `says`: what it was, if it took long.
#[inline]
pub(super) fn is_over(began: Option<Instant>, says: impl FnOnce() -> String) {
    let Some(began) = began.filter(|b| b.elapsed() >= HELD) else { return };
    let took = spent(On::Driver, began);
    if SPENT[On::Driver as usize][1].load(Relaxed) <= MOST {
        tracing::info!("PC renderer: the driver took {:.1} ms {}", ms(took), says());
    }
}

/// Of each kind how long (nanoseconds) and how often.
pub(super) type Sums = [[u64; 2]; KINDS];

/// A frame that took long.
struct Long {
    number: u64,
    took: Duration,
    /// When it was over, by the clock the log goes by.
    over: SystemTime,
    of: Sums,
}

/// The long frames of some seconds.
#[derive(Default)]
pub(super) struct Slow {
    before: Sums,
    longest: Vec<Long>,
}

/// From when on a frame is one a player feels, when one usually takes `usual`.
pub(super) fn late(usual: Duration) -> Duration {
    (usual * 3 / 2).max(usual + Duration::from_millis(6))
}

/// Whether one that took so long is (nobody knows, if nobody knows what is usual: nought).
fn is_long(took: Duration, usual: Duration) -> bool {
    !usual.is_zero() && took > late(usual)
}

impl Slow {
    /// A frame is over. If a player felt it: what it went to, in a line.
    pub(super) fn frame(&mut self, number: u64, took: Duration, usual: Duration) -> Option<String> {
        let longest = LONGEST.each_ref().map(|n| Duration::from_nanos(n.swap(0, Relaxed)));
        let over = whose::BOOKS.next(whose::clock(Instant::now()));
        // (Each picture has its own, whether it took long or not.)
        let round = crate::engine::round::next();
        let now = SPENT.each_ref().map(|s| s.each_ref().map(|n| n.load(Relaxed)));
        let mut of = now;
        for (new, old) in of.iter_mut().flatten().zip(self.before.iter().flatten()) {
            *new -= old;
        }
        self.before = now;
        if !is_long(took, usual) {
            return None;
        }
        let at = self.longest.partition_point(|l| l.took >= took);
        if at < TOLD {
            self.longest.insert(at, Long { number, took, over: SystemTime::now(), of });
            self.longest.truncate(TOLD);
        }
        (took > felt()).then(|| {
            let most = whose::BOOKS.threads(over).into_iter().find(|(thread, _)| !busy::beside(*thread));
            let (named, round) = crate::engine::round::told(round);
            let line = went_to(number, took, usual, &longest, &of, most.map(|(thread, waited)| (name(thread), waited)).as_ref(), named);
            round.map_or_else(|| line.clone(), |round| format!("{line}; {round}"))
        })
    }

    /// The longest since the last call, one a line.
    pub(super) fn told(&mut self) -> Vec<String> {
        std::mem::take(&mut self.longest).iter().map(Long::to_string).collect()
    }
}

/// The longest frames since the world was there, told again and again: a player's report keeps the log's last minute, and who has just been held up
/// opens a menu first. What held those up stood in the part that was left out.
#[derive(Default)]
pub(super) struct Worst {
    /// How many had a line of their own, and how many of those took twice as long as that asks for.
    felt: u32,
    twice: u32,
    longest: Vec<(Duration, String)>,
    told: Option<Instant>,
}

impl Worst {
    /// So many are kept, with so many letters of each line.
    const KEPT: usize = 5;
    const LETTERS: usize = 1400;
    const EVERY: Duration = Duration::from_secs(30);

    /// One that took so long had this line.
    pub(super) fn add(&mut self, took: Duration, line: &str) {
        self.felt += 1;
        self.twice += u32::from(took > 2 * felt());
        let at = self.longest.partition_point(|l| l.0 >= took);
        if at < Self::KEPT {
            self.longest.insert(at, (took, line.chars().take(Self::LETTERS).collect()));
            self.longest.truncate(Self::KEPT);
        }
    }

    /// All of it in one line, now and then. `None`: it is not time, or there was none.
    pub(super) fn line(&mut self, now: Instant) -> Option<String> {
        if self.felt == 0 || self.told.is_some_and(|told| now.saturating_duration_since(told) < Self::EVERY) {
            return None;
        }
        self.told = Some(now);
        let lines: Vec<_> = self.longest.iter().map(|(_, line)| line.as_str()).collect();
        let (one, two) = (ms(felt()), ms(2 * felt()));
        Some(format!("so far {} frames took more than {one:.0} ms, {} of them more than {two:.0}; the longest: {}", self.felt, self.twice, lines.join(" | ")))
    }
}

/// How a long frame's line names the thread that waited most.
fn name(thread: u32) -> String {
    let main = crate::engine::waits::main_thread() == Some(thread);
    if main { format!("{thread}, the engine's main thread") } else { format!("{thread} {}", busy::name(thread)) }
}

/// What a long frame's time went to: of each kind the longest one, for those side by side do not add up, and how many there were. Then `most`, the
/// thread that waited most and what for, all its waits together: one after the other they do add up. What is left when the usual time and the longer
/// of the two, the longest wait of all or that thread's, are taken away is the engine's own, the card's or Windows'. So is not what has a name in the render
/// thread's round (`named`, [`crate::engine::round`]), if that is longer still.
fn went_to(number: u64, took: Duration, usual: Duration, longest: &[Duration; KINDS], of: &Sums, most: Option<&(String, Sums)>, named: Duration) -> String {
    /// A thread that waited less in all is not worth a word, and no more kinds of its waits are named.
    const LEAST: Duration = Duration::from_millis(1);
    const KINDS_NAMED: usize = 3;
    let mut held: Vec<_> = longest.iter().zip(of).zip(NAMES).map(|((&time, &[_, n]), name)| (time, n, name)).filter(|h| h.0 >= LITTLE).collect();
    held.sort_by_key(|h| std::cmp::Reverse(h.0));
    let waited = most.map_or(Duration::ZERO, |(_, waited)| Duration::from_nanos(waited.iter().map(|[time, _]| time).sum())).min(took);
    let left = took.saturating_sub(usual).saturating_sub(held.first().map_or(waited, |h| h.0.max(waited)).max(named));
    let mut line = format!("long frame {number}: {:.1} ms, usual {:.1}; the longest of each kind:", ms(took), ms(usual));
    for (time, n, name) in &held {
        let _ = write!(line, " {name} {:.1} ms ({n}),", ms(*time));
    }
    let _ = write!(line, " unexplained {:.1} ms", ms(left));
    if let Some((who, all)) = most.filter(|_| waited >= LEAST) {
        let mut kinds: Vec<_> = all.iter().zip(NAMES).map(|(&[time, n], name)| (Duration::from_nanos(time), n, name)).filter(|k| k.0 >= LITTLE).collect();
        kinds.sort_by_key(|k| std::cmp::Reverse(k.0));
        let kinds: Vec<_> = kinds.iter().take(KINDS_NAMED).map(|(time, n, name)| format!("{name} {:.1} ms ({n})", ms(*time))).collect();
        let times: u64 = all.iter().map(|[_, n]| n).sum();
        let _ = write!(line, "; waited most: thread {who}, {:.1} ms in {times} waits: {}", ms(waited), kinds.join(", "));
    }
    line
}

impl std::fmt::Display for Long {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "frame {} took {:.1} ms and was over at {}", self.number, ms(self.took), of_the_day(self.over))?;
        let mut held: Vec<_> = self.of.iter().zip(NAMES).map(|(&[ns, n], name)| (Duration::from_nanos(ns), n, name)).filter(|h| h.0 >= LITTLE).collect();
        held.sort_by_key(|h| std::cmp::Reverse(h.0));
        if held.is_empty() {
            return f.write_str("; nothing of ours held it up");
        }
        let mut all = String::new();
        for (time, n, name) in held {
            let _ = write!(all, ", {name} {:.1} ms ({n})", ms(time));
        }
        write!(f, "; meanwhile, all threads together: {}", &all[2..])
    }
}

/// By the clock the log goes by.
fn of_the_day(time: SystemTime) -> String {
    let day = time.duration_since(UNIX_EPOCH).unwrap_or_default().as_micros() % 86_400_000_000;
    let (s, us) = (day / 1_000_000, day % 1_000_000);
    format!("{:02}:{:02}:{:02}.{us:06}", s / 3600, s / 60 % 60, s % 60)
}

fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_when_on_a_frame_has_a_line_can_be_said() {
        assert_eq!(felt_from(None), FELT);
        assert_eq!(felt_from(Some("17")), Duration::from_millis(17));
        assert_eq!(felt_from(Some(" 30 ")), Duration::from_millis(30));
        for no in ["", "0", "-5", "soon"] {
            assert_eq!(felt_from(Some(no)), FELT, "{no:?}");
        }
    }

    /// Whoever finds out that something is used no more does not let it go himself.
    #[test]
    fn what_goes_back_goes_on_a_thread_of_its_own() {
        struct Heap(mpsc::Sender<std::thread::ThreadId>);
        impl Drop for Heap {
            fn drop(&mut self) {
                self.0.send(std::thread::current().id()).unwrap();
            }
        }
        let (gone, by) = mpsc::channel();
        let sum = || SPENT[On::Freeing as usize][1].load(Relaxed);
        let before = sum();
        goes_beside(vec![Heap(gone.clone()), Heap(gone)]);
        let by = [(); 2].map(|()| by.recv_timeout(Duration::from_secs(20)).expect("it goes"));
        assert_eq!(by[0], by[1]);
        assert_ne!(by[0], std::thread::current().id());
        // (Counted right behind.)
        let since = Instant::now();
        while sum() == before {
            assert!(since.elapsed() < Duration::from_secs(20), "it is in the sum of all threads");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_long_call_into_the_driver_is_told_of_once_somebody_asks() {
        let sum = || SPENT[On::Driver as usize].each_ref().map(|n| n.load(Relaxed));
        // How long, and how often.
        let after = |took: Duration| {
            let (before, began) = (sum(), begins());
            std::thread::sleep(took);
            is_over(began, || "for a test".to_owned());
            let now = sum();
            (began.is_some(), [now[0] - before[0], now[1] - before[1]])
        };
        // (Nobody else in here asks for it.)
        assert_eq!(after(2 * HELD), (false, [0, 0]));
        time_calls();
        let (timed, [time, times]) = after(2 * HELD);
        assert!(timed && times >= 1 && time >= 2 * HELD.as_nanos() as u64);
    }

    #[test]
    fn the_longest_frames_are_told_again() {
        let (ms, mut worst, began) = (Duration::from_millis, Worst::default(), Instant::now());
        assert_eq!(worst.line(began), None);
        for (took, line) in [(60, "a"), (170, "b"), (80, "c"), (101, "d"), (55, "e"), (90, "f"), (52, "g")] {
            worst.add(ms(took), line);
        }
        let line = "so far 7 frames took more than 50 ms, 2 of them more than 100; the longest: b | d | f | c | a";
        assert_eq!(worst.line(began).as_deref(), Some(line));
        assert_eq!(worst.line(began + ms(29_000)), None);
        assert_eq!(worst.line(began + ms(30_000)).as_deref(), Some(line), "and once more, with nothing new");
        worst.add(ms(400), &"x".repeat(2000));
        assert!(worst.line(began + ms(60_000)).is_some_and(|line| line.contains("longest: xxx") && line.len() < 1600));
    }

    #[test]
    fn a_long_frame_is_told_of_with_what_held_it_up() {
        let ms = Duration::from_millis;
        // (The sums are everybody's: other tests may add to them, so only what is told of the kinds used here is looked at.)
        let mut slow = Slow::default();
        slow.frame(1, ms(500), Duration::ZERO);
        assert!(slow.told().is_empty(), "nobody knows yet what is usual");
        noted(On::Programs, ms(7));
        slow.frame(2, ms(17), ms(16));
        assert!(slow.told().is_empty(), "a usual frame");
        // What was spent in the usual one is not the next one's.
        noted(On::Programs, ms(20));
        noted(On::Programs, ms(5));
        noted(On::Pages, Duration::from_micros(40));
        slow.frame(3, ms(48), ms(16));
        slow.frame(4, ms(70), ms(16));
        // One that is felt has a line at once, with the longest of each kind and not the sum. (Others' tests may add to what is unexplained here.)
        noted(On::Compiled, ms(300));
        noted(On::Compiled, ms(290));
        let line = slow.frame(5, ms(340), ms(16)).expect("a line");
        // (How many there were is not looked at: other tests compile, too.)
        assert!(line.starts_with("long frame 5: 340.0 ms, usual 16.0; the longest of each kind: compiling programs 300.0 ms ("), "{line}");
        assert!(line.contains(" unexplained 24.0 ms"), "{line}");
        assert!(slow.frame(6, ms(45), ms(16)).is_none(), "long, but not felt");
        slow.longest.retain(|l| l.number < 5);
        let told = slow.told();
        assert_eq!(told.len(), 2);
        assert!(told[0].starts_with("frame 4 took 70.0 ms and was over at "), "the longest comes first: {}", told[0]);
        assert!(!told[0].contains("graphics programs"), "{}", told[0]);
        assert!(told[1].contains("frame 3 took 48.0 ms") && told[1].contains("waiting for graphics programs 25.0 ms (2)"), "{}", told[1]);
        assert!(!told[1].contains("pages"), "too little for a word: {}", told[1]);
        assert!(slow.told().is_empty());
        // Only the longest few.
        (0..9).for_each(|i| drop(slow.frame(10 + i, ms(40 + i), ms(16))));
        let told = slow.told();
        assert_eq!(told.len(), TOLD);
        assert!(told[0].starts_with("frame 18 ") && told[TOLD - 1].starts_with("frame 15 "));
    }

    /// The line of a frame of 200 ms where 16.7 are usual, whose longest waits were these and which has one thread that waited so long, so often.
    fn line_of(longest: &[(On, f64)], thread: Option<&[(On, f64, u64)]>) -> String {
        line_with(longest, thread, 0.0)
    }

    /// The same where so much has a name in the render thread's round.
    fn line_with(longest: &[(On, f64)], thread: Option<&[(On, f64, u64)]>, named: f64) -> String {
        let time = |ms: f64| Duration::from_secs_f64(ms / 1000.0);
        let (mut each, mut of, mut waited) = ([Duration::ZERO; KINDS], Sums::default(), Sums::default());
        for &(on, ms) in longest {
            (each[on as usize], of[on as usize]) = (time(ms), [time(ms).as_nanos() as u64, 1]);
        }
        for &(on, ms, n) in thread.into_iter().flatten() {
            waited[on as usize] = [time(ms).as_nanos() as u64, n];
            of[on as usize][1] = n;
        }
        went_to(7, time(200.0), time(16.7), &each, &of, thread.map(|_| ("12 (engine: records lists)".to_owned(), waited)).as_ref(), time(named))
    }

    /// Each picture has its round, whether it took long or not: one that was late behind an ordinary picture is not told of with a later long one.
    #[test]
    fn a_long_frame_has_the_round_of_its_own_picture() {
        use crate::engine::round::tests::{begins_here, ends_here, made_up};
        let (ms, mut slow) = (Duration::from_millis, Slow::default());
        let mut frame = |number, took| slow.frame(number, ms(took), ms(16));
        // (Others' tests may note waits meanwhile, so that less is left: never more.)
        let left = |line: &str| line.split(" unexplained ").nth(1).and_then(|rest| rest.split(" ms").next()?.parse::<f64>().ok());
        begins_here(0, 1, 0, 0);
        for number in 0..31 {
            made_up(16, 5);
            assert_eq!(frame(number, 16), None);
        }
        made_up(65, 54);
        let line = frame(31, 66).expect("a line");
        assert!(left(&line).is_some_and(|left| left <= 1.1) && line.contains("; the render thread's round took 65.0 ms"), "{line}");
        let line = frame(32, 53).expect("a line");
        assert!(line.ends_with("; no round of the render thread's ended for this picture"), "{line}");
        made_up(70, 60);
        assert_eq!(frame(33, 17), None);
        let line = frame(34, 60).expect("a line");
        assert!(line.ends_with("; no round of the render thread's ended for this picture"), "{line}");
        ends_here();
        assert!(!frame(35, 60).expect("a line").contains("render thread's"));
    }

    #[test]
    fn what_has_a_name_in_the_render_threads_round_is_not_unexplained() {
        let left = |longest: &[(On, f64)], named| line_with(longest, None, named).split(" unexplained ").nth(1).map(str::to_owned);
        assert_eq!(left(&[(On::Programs, 10.3)], 0.0).as_deref(), Some("173.0 ms"));
        assert_eq!(left(&[(On::Programs, 10.3)], 9.0).as_deref(), Some("173.0 ms"), "they lie beside each other");
        assert_eq!(left(&[(On::Programs, 10.3)], 150.3).as_deref(), Some("33.0 ms"));
        assert_eq!(left(&[], 500.0).as_deref(), Some("0.0 ms"));
    }

    #[test]
    fn many_short_waits_of_one_thread_have_a_name() {
        let line = line_of(&[(On::Programs, 10.3), (On::Buffers, 0.5)], Some(&[(On::Programs, 177.0, 64), (On::Buffers, 1.6, 6)]));
        assert_eq!(
            line,
            "long frame 7: 200.0 ms, usual 16.7; the longest of each kind: waiting for graphics programs 10.3 ms (64), buffers 0.5 ms (6), unexplained 4.7 ms; \
             waited most: thread 12 (engine: records lists), 178.6 ms in 70 waits: waiting for graphics programs 177.0 ms (64), buffers 1.6 ms (6)"
        );
    }

    #[test]
    fn what_is_unexplained_stays_so() {
        assert_eq!(line_of(&[], None), "long frame 7: 200.0 ms, usual 16.7; the longest of each kind: unexplained 183.3 ms");
        // A thread that hardly waited is not worth a word.
        assert_eq!(line_of(&[], Some(&[(On::Buffers, 0.7, 90)])), "long frame 7: 200.0 ms, usual 16.7; the longest of each kind: unexplained 182.6 ms");
        // The longest wait of all may be another thread's, and longer than all of this one's together.
        let line = line_of(&[(On::Card, 100.0)], Some(&[(On::Textures, 20.0, 2)]));
        assert!(line.contains(" unexplained 83.3 ms; waited most: thread 12 (engine: records lists), 20.0 ms in 2 waits: waiting for textures 20.0 ms (2)"), "{line}");
        // Nobody waited longer than the frame took, and no more than three kinds are named.
        let line = line_of(&[], Some(&[(On::Lists, 100.0, 1), (On::Card, 90.0, 1), (On::Buffers, 80.0, 1), (On::Screen, 70.0, 1)]));
        assert!(line.contains(" unexplained 0.0 ms; ") && line.contains(", 200.0 ms in 4 waits: ") && line.ends_with(" 80.0 ms (1)"), "{line}");
    }

    /// One thread has it for so long, and another waits for it meanwhile. The lines of the code they lock it at, how long the other stood there at the most,
    /// and what is noted of that wait.
    fn one_waits(name: &'static str, has_it_for: Duration) -> ([u32; 2], Duration, Option<Waited>) {
        let it = &Kept::new(name, None, ());
        let ((has, held), (wants, wanted)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
        let (lines, stood) = std::thread::scope(|s| {
            let one = s.spawn(move || {
                let (at, _it) = (line!(), it.lock());
                has.send(()).expect("the other is there");
                wanted.recv().expect("he wants it");
                std::thread::sleep(has_it_for);
                at
            });
            held.recv().expect("he has it");
            let began = Instant::now();
            wants.send(()).expect("he is there");
            let (at, _it) = (line!(), it.lock());
            let stood = began.elapsed();
            ([one.join().expect("he goes on"), at], stood)
        });
        (lines, stood, waited_for(name))
    }

    #[test]
    fn who_has_a_lock_for_long_is_known_by_his_place_in_the_code() {
        let ([by, here], stood, waited) = one_waits("a lock kept for long", LONG * 2);
        let waited = waited.expect("a note of it");
        assert_eq!((waited.by.map(|l| (l.file(), l.line())), waited.here.file(), waited.here.line()), (Some((file!(), by)), file!(), here));
        assert!((LONG..=stood).contains(&waited.took), "{:?} of {stood:?}", waited.took);
        // (On a busy PC a moment may last: then once more.)
        let short = (0..50).map(|_| one_waits("a lock kept for a moment", LONG / 10)).find(|(_, stood, _)| *stood < LONG);
        assert!(short.expect("a short wait").2.is_none(), "nobody waited for long");
    }

    /// One has the jobs, one has the books and waits for the jobs, and one waits for the books: his is the longest wait, and the one at the jobs says who
    /// is behind both.
    #[test]
    fn of_two_locks_in_a_row_both_waits_are_known() {
        let (books, jobs) = (&Kept::new("the books of a row", None, ()), &Kept::new("the jobs of a row", None, ()));
        let ((has_jobs, jobs_held), (has_books, books_held)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
        let (wants_jobs, jobs_wanted) = std::sync::mpsc::channel();
        let lines = std::thread::scope(|s| {
            let behind_both = s.spawn(move || {
                let (at, _jobs) = (line!(), jobs.lock());
                has_jobs.send(()).expect("the next one is there");
                jobs_wanted.recv().expect("he wants them");
                std::thread::sleep(LONG * 2);
                at
            });
            let between = s.spawn(move || {
                jobs_held.recv().expect("he has them");
                let (at, _books) = (line!(), books.lock());
                has_books.send(()).expect("the last one is there");
                std::thread::sleep(LONG);
                wants_jobs.send(()).expect("he has them");
                drop(jobs.lock());
                at
            });
            books_held.recv().expect("he has them");
            drop(books.lock());
            [between, behind_both].map(|one| Some(one.join().expect("he goes on")))
        });
        assert_eq!(["the books of a row", "the jobs of a row"].map(|name| waited_for(name)?.by.map(|by| by.line())), lines);
    }

    /// Whoever begins to wait just when another gets the lock is to be told of that one, whatever he still does before he goes on.
    #[test]
    fn who_has_the_lock_is_known_before_his_own_wait_is_noted() {
        let it = &Kept::new("a lock that goes on", None, ());
        let at = |it: &Kept<()>| {
            // SAFETY: a place in the code.
            unsafe { it.by.load(Relaxed).as_ref() }.map(|l| l.line())
        };
        let (first, before) = (it.lock(), at(it));
        let (wants, wanted) = std::sync::mpsc::channel();
        let (now, his) = std::thread::scope(|s| {
            let next = s.spawn(move || {
                wants.send(()).expect("the other is there");
                let (at, _it) = (line!(), it.lock());
                at
            });
            wanted.recv().expect("he wants it");
            std::thread::sleep(LONG * 2);
            // (He cannot note anything now.)
            let notes = WAITS.lock().unwrap();
            drop(first);
            let began = Instant::now();
            while at(it) == before && began.elapsed() < LONG * 10 {
                std::thread::sleep(Duration::from_millis(1));
            }
            let now = at(it);
            drop(notes);
            (now, next.join().expect("he goes on"))
        });
        assert_eq!(now, Some(his));
        assert!(waited_for("a lock that goes on").is_some());
    }

    #[test]
    fn who_came_in_between_is_known_too() {
        let it = &Kept::new("a lock that goes round", None, ());
        let (first, between) = (it.lock(), Location::caller());
        let (wants, wanted) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            s.spawn(move || {
                wants.send(()).expect("the other is there");
                drop(it.lock());
            });
            wanted.recv().expect("he wants it");
            std::thread::sleep(LONG * 2);
            // (As if he had given it back, and another had been sooner than the one who waits.)
            it.locked_at(between);
            drop(first);
        });
        let waited = waited_for("a lock that goes round").expect("a note of it");
        assert_eq!(waited.last.map(|l| (l.line(), l.column())), Some((between.line(), between.column())));
        assert!(waited.by.is_some_and(|by| by != between));
        // Nobody did, and nobody is named.
        assert!(one_waits("a lock that stays", LONG * 2).2.is_some_and(|w| w.last.is_none()));
    }

    #[test]
    fn long_waits_for_locks_have_a_line_now_and_then_with_the_longest() {
        let here = Location::caller();
        let by = Location::caller();
        let here_too = Location::caller();
        let over = UNIX_EPOCH + Duration::from_millis(((365 * 24 + 7) * 60 + 9) * 60_000 + 41_994);
        let one = |ms: u64| Waited { what: "the books", took: Duration::from_millis(ms), over, here, by: Some(by), last: None };
        let mut waits = Waits::default();
        let began = Instant::now();
        assert_eq!(waits.line(began), None, "nobody waited");
        [60, 700, 90].map(one).into_iter().for_each(|w| waits.add(w));
        let [here, by, too] = [here, by, here_too].map(|l| format!("slow.rs:{}", l.line()));
        assert_eq!(
            waits.line(began),
            Some(format!("the books were waited for 700.0 ms at {here}, until 07:09:41.994000; when that began they had been locked at {by} (the longest of 3 such waits)"))
        );
        assert_eq!(waits.line(began), None, "it was told");
        // One that comes soon after waits for its line, and a longer one takes its place.
        waits.add(one(80));
        assert_eq!(waits.line(began + SELDOM / 2), None);
        waits.add(one(120));
        assert!(waits.line(began + SELDOM).is_some_and(|l| l.contains(" 120.0 ms ") && l.ends_with("(the longest of 2 such waits)")));
        // Somebody else had it last.
        waits.add(Waited { last: Some(here_too), ..one(70) });
        let line = waits.line(began + 2 * SELDOM);
        assert_eq!(line, Some(format!("the books were waited for 70.0 ms at {here}, until 07:09:41.994000; when that began they had been locked at {by}, and last at {too}")));
        // Who had it is not known where nobody had locked it before.
        waits.add(Waited { by: None, ..one(55) });
        assert_eq!(waits.line(began + 3 * SELDOM), Some(format!("the books were waited for 55.0 ms at {here}, until 07:09:41.994000")));
    }

    #[test]
    fn how_long_a_lock_is_held_is_noted_by_place_in_the_code() {
        let name = "a lock whose holds are counted";
        let mut it = Kept::new(name, None, 0);
        it.timed = true;
        let mut often = 0;
        for _ in 0..3 {
            let (at, mut held) = (line!(), it.lock());
            *held += 1;
            often = at;
        }
        let once = {
            let (at, _held) = (line!(), it.free().expect("nobody has it"));
            std::thread::sleep(Duration::from_millis(20));
            at
        };
        let holds = HOLDS.lock().unwrap_or_else(|e| e.into_inner()).remove(name).expect("they were noted");
        let places: Vec<_> = holds.places.iter().map(|(&(file, line, _), hold)| (file, line, hold.times)).collect();
        assert_eq!(places, [(file!(), often, 3), (file!(), once, 1)]);
        assert!(holds.places.values().next_back().is_some_and(|hold| hold.longest >= Duration::from_millis(20) && hold.all >= hold.longest));
    }

    #[test]
    fn the_holds_are_told_of_now_and_then_the_longest_first() {
        // (How long is given here, not waited for: a busy PC changes nothing.)
        let (a, often) = (line!(), Location::caller());
        let (b, once) = (line!(), Location::caller());
        let (mut holds, began) = (Holds::default(), Instant::now());
        for _ in 0..3 {
            holds.add(often, Duration::from_millis(1));
        }
        holds.add(once, Duration::from_millis(20));
        assert!(holds.due(began).is_none(), "the first comes after a while");
        let line = holds.due(began + SELDOM).expect("a line").line("the books");
        let want = format!(
            "the books were held 23.0 ms in 4 takes over 15 s; the longest in all: slow.rs:{b} 1 takes 20.0 ms, the longest 20000 µs; \
             slow.rs:{a} 3 takes 3.0 ms, the longest 1000 µs"
        );
        assert_eq!(line, want);
        assert!(holds.due(began + 2 * SELDOM).is_none(), "it was told");
    }

    #[test]
    fn switched_off_no_hold_is_counted() {
        let name = "a lock whose holds are not counted";
        let mut it = Kept::new(name, None, ());
        it.timed = false;
        assert!(it.lock().since.is_none());
        assert!(it.free().is_some_and(|held| held.since.is_none()));
        assert!(!HOLDS.lock().unwrap_or_else(|e| e.into_inner()).contains_key(name));
    }

    #[test]
    fn a_frame_is_long_when_one_feels_it() {
        let ms = Duration::from_millis;
        assert!(!is_long(ms(30), ms(24)) && is_long(ms(40), ms(24)));
        // At many frames a second half as much again is still little.
        assert!(!is_long(ms(10), ms(5)) && is_long(ms(12), ms(5)));
        assert!(!is_long(ms(900), Duration::ZERO));
    }
}
