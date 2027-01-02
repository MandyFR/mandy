//! Our lists on the card's queues, in the engine's order (`docs/PC_RENDER.md`, "Submission").
//!
//! The engine takes lists, closes them, publishes them in batches, and a thread of its own gives those to its queues. It still does, but the
//! lists and queues it has are ours ([`super::objects`]). A list of the engine's is no more than an order: which lists of ours run, which
//! word it waits for, which it writes behind that ([`Order`]). Its five queues are five of the card's, and each gets that order as it is.
//! (With one of the card's for the four that only have dispatches a frame took as long; and what waits there for a word that is written later
//! has to be held back here, for a queue that waits does nothing else.)
//!
//! **Words.** The engine's queues wait for each other with words in memory whose values only rise. On the card each is a fence
//! ([`Signals`]): the write is a signal, the wait a wait, and either may come first. The memory follows when the card has come that far,
//! which a thread sees to ([`Submission::work`]): the engine's processor looks at some, and at the words of the batches.
//!
//! A list and its memory are used again when the card is through with their batch. What was used last is used next, so that few are in use. To begin
//! them anew takes the driver up to half a millisecond after a long list, so a thread of its own does it ahead ([`Submission::make_ready`]).
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, INFINITE, SetEvent, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_HIGHEST, WaitForSingleObject, WaitOnAddress,
    WakeByAddressAll,
};
use windows::core::Interface;

use super::arrived::{Behind, Marks};
use super::clock;
use super::files::word;
use super::fresh;
use super::labels;
use super::mapper::Mapper;
use super::noted::{self, Noting};
use super::objects;
use super::queues::Queue;
use super::recorder::{Lists, Open};
use super::slow::{self, On};
use super::stood::soon;
use super::suns_rays::suns;
use super::unbuilt;
use super::views::Bound;
use crate::d3d::err;

/// The engine's queues: the one for graphics, four for dispatches alone.
pub(crate) const QUEUES: usize = 5;
/// How often words are looked at that no signal of a batch tells of (milliseconds).
const LOOK: u32 = 1;

/// How long [`Submission::still`] waits for the card, and for lists that are not sent yet: another thread may be about to.
const THROUGH: Duration = Duration::from_millis(500);
const UNSENT: Duration = Duration::from_millis(20);

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// One thing the engine's list has its queue do.
pub(crate) enum Order {
    /// Run a list of ours.
    Run(Open),
    /// Go on when the word there is at least so much.
    Wait { address: u64, value: u64 },
    /// Write it when all before is done. Others may wait for it.
    Write { address: u64, value: u64 },
    /// The same for a word nobody waits for: it may be late.
    Note { address: u64, value: u32 },
}

/// So many calls in a row the card did not run to their end: it takes none of ours any more. (Some frames' worth.)
const IGNORED: u64 = 60;
/// So many of the calls it gave up are told of one by one.
const TOLD: u64 = 8;

/// The most a thread sleeps on a word before it looks again by itself (milliseconds): should nobody wake it, that costs a moment and not the game.
const ASLEEP: u32 = 25;

/// How the engine's threads waited for words of ours: over at once, soon, by our call, by the time ([`ASLEEP`]); how long they slept in all.
static WAITS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static SLEPT: AtomicU64 = AtomicU64::new(0);

/// A word of ours that the engine's processor looks at: how far a queue is.
#[repr(C, align(64))]
#[derive(Default)]
pub(crate) struct Word {
    value: AtomicU64,
    /// Events that somebody wants to be set, and from what value on.
    events: Mutex<Vec<(u64, usize)>>,
}

impl Word {
    pub(crate) fn address(&self) -> u64 {
        self.value.as_ptr() as u64
    }

    pub(crate) fn now(&self) -> u64 {
        self.value.load(Acquire)
    }

    pub(crate) fn reached(&self, value: u64) {
        self.value.store(value, Release);
        // Threads sleep on the word until it changes ([`Word::wait`]): Windows tells them, not the store.
        // SAFETY: an address is all this is: nothing is read there.
        unsafe { WakeByAddressAll(self.value.as_ptr().cast()) };
        lock(&self.events).retain(|&(from, event)| from > value || !set(event));
    }

    /// The calling thread sleeps until the word is at least `value`, compared as the engine does it: 56 bits, which may begin anew.
    pub(crate) fn wait(&self, value: u64) {
        let there = |now: u64| now.wrapping_sub(value) & 1 << 55 == 0;
        let over = |how: usize| {
            WAITS[how].fetch_add(1, Relaxed);
        };
        if there(self.now()) {
            return over(0);
        }
        // (Going to sleep and being woken takes longer than what is left of many of these waits.)
        for _ in 0..64 {
            std::hint::spin_loop();
            if there(self.now()) {
                return over(1);
            }
        }
        let since = Instant::now();
        let _asleep = super::crawl::asleep();
        let mut late = false;
        loop {
            let now = self.now();
            if there(now) {
                break;
            }
            // SAFETY: the word, and what it was, for as long as the call takes. (It comes back at once if that is not what is there any more.)
            late = unsafe { WaitOnAddress(self.value.as_ptr().cast(), (&raw const now).cast(), 8, Some(ASLEEP)) }.is_err();
        }
        SLEPT.fetch_add(since.elapsed().as_micros() as u64, Relaxed);
        slow::spent(On::Card, since);
        over(if late { 3 } else { 2 });
    }

    /// `event` is set as soon as the word is at least `value`.
    pub(crate) fn tell(&self, value: u64, event: usize) {
        let mut events = lock(&self.events);
        // (Under the lock: what is reached meanwhile finds it there.)
        if self.now() >= value {
            set(event);
        } else {
            events.push((value, event));
        }
    }
}

/// Sets an event of the engine's. `true`: it is done with.
fn set(event: usize) -> bool {
    // SAFETY: an event the engine gave us for this.
    let _ = unsafe { SetEvent(HANDLE(event as *mut _)) };
    true
}

/// A list and the memory its commands are in.
struct Pair {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList7,
    kind: usize,
    /// It is begun, and the card is not through with it; and whether it was sent to a queue.
    begun: bool,
    sent: bool,
    since: Instant,
    /// What stands for the list while it is noted, once it was; and whether it is this time ([`super::noted`]).
    stands: Option<(&'static Noting, ID3D12GraphicsCommandList7)>,
    noted: bool,
}

/// A list that went out.
struct Ran {
    pair: usize,
    /// What was in it ([`Open::marks`]).
    marks: Vec<u64>,
    /// Its heap of views is its own until the card is through with it, on whatever queue ([`super::views`]).
    heap: Option<Bound>,
}

/// What goes out with the next call, and what is told of with the next signal.
#[derive(Default)]
struct Going {
    group: Vec<Option<ID3D12CommandList>>,
    /// Which job of the engine's each of them is of, and which one may go beside others ([`Open::aside`]).
    jobs: Vec<Option<usize>>,
    aside: Option<usize>,
    /// What those lists are called ([`Open::name`]).
    names: Vec<u64>,
    ran: Vec<Ran>,
    notes: Vec<(u64, u32)>,
    marks: Vec<Behind>,
    signalled: u64,
}

/// What happens when a queue has come to signal `n`.
struct Landing {
    n: u64,
    /// The lists whose pairs are free again.
    ran: Vec<Ran>,
    notes: Vec<(u64, u32)>,
    /// What says that the card came to the end of each call.
    marks: Vec<Behind>,
    word: Arc<Word>,
    value: u64,
}

/// A word that a queue was told to wait for, behind so many signals of its own.
struct Held {
    behind: u64,
    address: u64,
    value: u64,
    fence: ID3D12Fence,
}

impl Held {
    fn is_there(&self) -> bool {
        // SAFETY: a plain query. (A device that is gone says that everything is.)
        unsafe { self.fence.GetCompletedValue() >= self.value }
    }
}

/// Who has a word say something: one of the queues, behind so many of its signals, or the engine's processor.
#[derive(Clone, Copy)]
enum By {
    Queue(usize, u64),
    Processor,
}

/// The last value a word was given, and by whom, where it is on its way.
struct Comes(u64, By);

impl std::fmt::Display for Comes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.1 {
            By::Queue(0, n) => write!(f, "the graphics queue writes {} there behind its signal {n}", self.0),
            By::Queue(which, n) => write!(f, "compute queue {which} writes {} there behind its signal {n}", self.0),
            By::Processor => write!(f, "the processor has written {} there, and the card is still to hear of it", self.0),
        }
    }
}

/// One of the card's queues.
struct Card {
    queue: Queue,
    kind: usize,
    done: ID3D12Fence,
    /// What it may stand at, in its order: those in front that are there are let go when the next one comes.
    held: Mutex<VecDeque<Held>>,
    going: Mutex<Going>,
    landing: Mutex<VecDeque<Landing>>,
}

/// A queue beside the one for graphics ([`Submission::along`]).
struct Beside {
    queue: Queue,
    /// What it waits for, and what waits for it: each call has the next value.
    before: ID3D12Fence,
    behind: ID3D12Fence,
    calls: AtomicU64,
}

/// Whether there is a queue beside: on a Mac, unless `LEONIDA_NATIVE_QUEUE_BESIDE=0`; on any other card only with `1`, for nobody has measured it there.
fn has_one_beside(mac: bool, said: Option<&str>) -> bool {
    if mac { !super::is_off(said) } else { said.is_some_and(|said| said.trim() == "1") }
}

/// Since the start.
#[derive(Default)]
pub(crate) struct Counts {
    ran: [AtomicU64; QUEUES],
    calls: [AtomicU64; QUEUES],
    signals: AtomicU64,
    /// Lists that never ran: the engine's began anew or was none of ours, or they are of the wrong kind for the queue.
    stale: AtomicU64,
    nowhere: AtomicU64,
    wrong: AtomicU64,
    /// Those that were noted and did not close.
    broken: AtomicU64,
    /// Time in the queues' `ExecuteCommandLists`.
    microseconds: AtomicU64,
    /// The longest time from a list's beginning until the card was through with it, in microseconds, since the last line. (What lists use is given
    /// back some frames after its last use: they have to be through by then.)
    longest: AtomicU64,
    /// Lists that were begun anew when somebody wanted one, not ahead of that, and the microseconds that took.
    unready: AtomicU64,
    waited: AtomicU64,
    /// Calls the card gave up ([`super::arrived`]), and how many of them there were since it ran one to its end.
    pub(super) given_up: AtomicU64,
    pub(super) in_a_row: AtomicU64,
    /// Batches it left something out of, whether it ran their end or not ([`super::crash::left_out`]).
    gaps: AtomicU64,
}

/// See the module.
pub(crate) struct Submission {
    device: ID3D12Device1,
    /// Who puts memory behind addresses our lists use: the queues wait for it.
    mapper: Arc<Mapper>,
    pairs: Mutex<Vec<Pair>>,
    /// Pairs nobody uses, by kind: as the card left them, and begun anew.
    free: [Mutex<Vec<usize>>; 2],
    ready: [Mutex<Vec<usize>>; 2],
    /// Whether there are more of the first kind since [`Self::make_ready`] looked.
    more: (Mutex<bool>, Condvar),
    cards: [Card; QUEUES],
    signals: Signals,
    /// Where nothing else says that the card gave something up.
    pub(super) marks: Option<Marks>,
    /// Where work must not see memory that was made after it was sent.
    fresh: Option<fresh::Behind>,
    shows: OnceLock<Box<dyn Fn(&fresh::Behind) + Send + Sync>>,
    /// See [`has_one_beside`].
    beside: Option<Beside>,
    pub(crate) counts: Counts,
    /// How far each queue was at the last look, when one of them last came further, and when the card was first seen to be gone ([`Self::now`]; 0: it is there). For the report on
    /// a lost one, whose fences say that all is done.
    seen: [AtomicU64; QUEUES],
    came: AtomicU64,
    /// The last look itself, whether one came further or not.
    looked: AtomicU64,
    lost: AtomicU64,
    since: Instant,
}

impl Submission {
    /// `graphics`: the card's queue that runs the engine's graphics queue. Those for its compute queues are made here.
    pub(crate) fn new(device: &ID3D12Device, graphics: Queue, mapper: Arc<Mapper>) -> Result<Submission, String> {
        Self::made(device, graphics, mapper, crate::panels::on_mac())
    }

    /// `marked`: the card writes down that it came to the end of each call.
    pub(super) fn made(device: &ID3D12Device, graphics: Queue, mapper: Arc<Mapper>, marked: bool) -> Result<Submission, String> {
        let card = |queue: Queue, kind| -> Result<Card, String> {
            // SAFETY: a plain creation.
            let done = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.map_err(err("a fence for our lists"))?;
            Ok(Card { queue, kind, done, held: Mutex::default(), going: Mutex::default(), landing: Mutex::default() })
        };
        let compute = || card(Queue::of_kind(device, D3D12_COMMAND_LIST_TYPE_COMPUTE).map_err(err("a queue for dispatches"))?, 1);
        let cards = [card(graphics, 0)?, compute()?, compute()?, compute()?, compute()?];
        let beside = || -> Result<Beside, String> {
            let queue = Queue::of_kind(device, D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err("a queue beside"))?;
            // SAFETY: a plain creation.
            let fence = || unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.map_err(err("a fence for the queue beside"));
            Ok(Beside { queue, before: fence()?, behind: fence()?, calls: AtomicU64::new(0) })
        };
        let beside = has_one_beside(marked, std::env::var("LEONIDA_NATIVE_QUEUE_BESIDE").ok().as_deref()).then(beside).transpose()?;
        Ok(Submission {
            shows: OnceLock::new(),
            fresh: marked.then(|| fresh::Behind::new(device, cards.iter().map(|c| &c.queue).chain(beside.as_ref().map(|b| &b.queue)))).transpose()?,
            beside,
            cards,
            device: device.cast().map_err(err("a device that waits for several fences"))?,
            mapper,
            pairs: Mutex::default(),
            free: Default::default(),
            ready: Default::default(),
            more: Default::default(),
            signals: Signals::new(device)?,
            marks: marked.then(|| Marks::new(device)),
            counts: Counts::default(),
            seen: Default::default(),
            came: AtomicU64::new(0),
            looked: AtomicU64::new(0),
            lost: AtomicU64::new(0),
            since: Instant::now(),
        })
    }

    /// The card is through with so many calls that sent lists ([`fresh::now`]). Only where that is followed: on a Mac.
    pub(super) fn is_through(&self, calls: u64) -> bool {
        self.fresh.as_ref().is_some_and(|behind| behind.look(calls))
    }

    /// `shows` is called before lists are sent, where views of memory made anew have to wait for those sent before ([`fresh`]). Whether that is here.
    pub(super) fn on_sending(&self, shows: Box<dyn Fn(&fresh::Behind) + Send + Sync>) -> bool {
        self.fresh.is_some() && self.shows.set(shows).is_ok()
    }

    /// The card's queue for one of the engine's.
    pub(crate) fn queue(&self, which: usize) -> &Queue {
        &self.cards[which].queue
    }

    /// The engine's queue `which` is given a list with this in it. (It may stay here until [`Self::sent`].)
    pub(crate) fn go(&self, which: usize, orders: Vec<Order>) {
        let card = &self.cards[which];
        // (Before anybody has to wait for this one.)
        let open = orders.iter().filter_map(|order| if let Order::Run(open) = order { Some(open.number) } else { None });
        let broken: Vec<usize> = open.filter(|&number| !self.is_closed(number)).collect();
        let mut g = lock(&card.going);
        for order in orders {
            match order {
                Order::Run(open) => {
                    if broken.contains(&open.number) {
                        self.lost(open, &self.counts.broken);
                        continue;
                    }
                    let (kind, list) = {
                        let pair = &mut lock(&self.pairs)[open.number];
                        pair.sent = true;
                        (pair.kind, pair.list.clone())
                    };
                    match list.cast::<ID3D12CommandList>() {
                        Ok(list) if kind == card.kind => {
                            super::listing::ran(open.name, which);
                            labels::went("run", which, open.name, 0);
                            if open.aside {
                                g.aside = Some(g.group.len());
                            }
                            g.jobs.push(open.job);
                            g.group.push(Some(list));
                            g.names.push(open.name);
                            g.ran.push(Ran { pair: open.number, marks: open.marks, heap: open.heap });
                            self.counts.ran[which].fetch_add(1, Relaxed);
                        }
                        _ => self.lost(open, &self.counts.wrong),
                    }
                }
                Order::Wait { address, value } => {
                    // (What is over needs no end of a call, and the lists behind it go out with those in front.)
                    if self.signals.is_there(address, value) {
                        unbuilt::waits(which, address, value, true);
                        labels::went("waits", which, address, value);
                        continue;
                    }
                    self.flush(which, &mut g);
                    unbuilt::waits(which, address, value, false);
                    labels::went("waits", which, address, value);
                    if let Some(fence) = self.signals.wait(&card.queue, which, address, value) {
                        let mut held = lock(&card.held);
                        while held.front().is_some_and(Held::is_there) {
                            held.pop_front();
                        }
                        held.push_back(Held { behind: g.signalled, address, value, fence });
                    }
                }
                Order::Write { address, value } => {
                    self.flush(which, &mut g);
                    unbuilt::writes(which, address, value, |value| self.signals.says(address, value));
                    labels::went("writes", which, address, value);
                    self.signals.write(&card.queue, which, g.signalled, address, value, &self.mapper);
                }
                Order::Note { address, value } => g.notes.push((address, value)),
            }
        }
    }

    /// Runs `f` in a moment when none of the queues is given anything, with the fences that say when the card is through with all they were given before. What `f` has
    /// another queue do behind those comes between two lists on every queue, if the lists that come later wait for it, as they do for [`Mapper`]'s. `false`: it was not such a
    /// moment. That is so while a list has no signal behind it, and while a queue may stand for a word that nobody has the card say yet: whoever is to say it may do
    /// that behind what `f` asks for.
    pub(crate) fn between(&self, f: &mut dyn FnMut(&[(ID3D12Fence, u64)])) -> bool {
        let mut all = Vec::with_capacity(QUEUES);
        for card in &self.cards {
            // (Nobody is waited for: whoever has one of these may want another thread's.)
            let Ok(going) = card.going.try_lock() else { return false };
            if !going.ran.is_empty() || !lock(&card.held).iter().all(|h| h.is_there() || self.signals.comes_from_a_queue(h.address, h.value)) {
                return false;
            }
            all.push(going);
        }
        let behind: Vec<_> = self.cards.iter().zip(&all).filter(|(_, g)| g.signalled != 0).map(|(card, g)| (card.done.clone(), g.signalled)).collect();
        f(&behind);
        true
    }

    /// That was all of a call of the engine's: it goes out.
    pub(crate) fn sent(&self, which: usize) {
        self.flush(which, &mut lock(&self.cards[which].going));
    }

    fn flush(&self, which: usize, g: &mut Going) {
        if g.group.is_empty() {
            return;
        }
        let queue = &self.cards[which].queue;
        let began = Instant::now();
        // (If that fails the device is gone, and the next call says it.)
        let _ = self.mapper.before(queue);
        if which == 0 {
            super::lead::sent(g.signalled + 1);
        }
        if let (Some(behind), Some(shows)) = (&self.fresh, self.shows.get()) {
            shows(behind);
        }
        fresh::sending();
        // (Those that went since the last signal are the last of `ran`.)
        let numbers = g.ran[g.ran.len().saturating_sub(g.group.len())..].iter().map(|ran| ran.pair);
        suns().went(which, numbers.clone());
        unbuilt::went(which, numbers, || self.done(), |address, value| self.signals.says(address, value));
        let along = self.along(which, g);
        let mut group = std::mem::take(&mut g.group);
        g.jobs.clear();
        let sent = group.len();
        let mut goes = |queue: &ID3D12CommandQueue, mut lists: Vec<Option<ID3D12CommandList>>| {
            if lists.is_empty() {
                return;
            }
            if let Some((behind, list)) = self.marks.as_ref().and_then(|m| m.behind(self.cards[which].kind)) {
                lists.push(Some(list));
                g.marks.push(behind);
            }
            // SAFETY: closed lists of the queue's kind, which nobody records into before the card is through with them.
            unsafe { queue.ExecuteCommandLists(&lists) };
        };
        if let Some((b, [first, at, end])) = along {
            let after = group.split_off(end);
            let mut these = group.split_off(first);
            let it = these.remove(at - first);
            goes(queue, group);
            let n = b.calls.fetch_add(1, Relaxed) + 1;
            // SAFETY (all): queues and fences of ours. (If a signal or a wait fails the device is gone, and the next call says it.)
            let _ = unsafe { queue.Signal(&b.before, n).and_then(|()| b.queue.Wait(&b.before, n)) };
            let _ = self.mapper.before(&b.queue);
            goes(&b.queue, vec![it]);
            let _ = unsafe { b.queue.Signal(&b.behind, n) };
            goes(queue, these);
            let _ = unsafe { queue.Wait(&b.behind, n) };
            group = after;
        }
        goes(queue, group);
        g.names.drain(..).for_each(super::generate::ran);
        fresh::sent();
        if let Some(behind) = &self.fresh {
            behind.follow();
        }
        labels::went("called", which, began.elapsed().as_micros() as u64, sent as u64);
        self.counts.calls[which].fetch_add(1, Relaxed);
        self.counts.microseconds.fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        slow::spent(On::Lists, began);
    }

    /// Which list of what goes out runs on the queue beside, and while which: the first of those, its own place, and behind the last of them.
    ///
    /// The engine has one job a frame that builds the structures for rays and works out what goes with them: some 3 ms on an M4 Max, in which nothing is drawn. With its async
    /// compute it gives them to a queue for dispatches while the g-buffer is drawn. That is off with more recording threads than its own five (`engine/threads.rs`), and then
    /// they stand among the g-buffer's lists. A Mac's card draws and computes at once if they come by two queues.
    ///
    /// Nothing says which list reads what another writes. In what was written down of frames by day, at night and in the rain ([`super::listing`]) it had nothing to do with those of
    /// `ALONG`; the g-buffer's hair writes what it reads (the skinned corners), and the lighting reads what it writes. So everything else waits, as it does for everything else.
    fn along(&self, which: usize, g: &mut Going) -> Option<(&Beside, [usize; 3])> {
        /// The g-buffer's jobs that only draw, by their kinds: from the depth before it to the grass and the decals.
        const ALONG: [usize; 12] = [65, 66, 67, 68, 69, 70, 71, 73, 74, 75, 76, 77];
        let at = g.aside.take().filter(|_| which == 0)?;
        let beside = self.beside.as_ref()?;
        let only_draws = |job: &Option<usize>| job.is_some_and(|job| ALONG.contains(&job));
        let first = at - g.jobs[..at].iter().rev().take_while(|job| only_draws(job)).count();
        let end = at + 1 + g.jobs[at + 1..].iter().take_while(|job| only_draws(job)).count();
        (end - first > 1).then_some((beside, [first, at, end]))
    }

    /// The engine wants `word` to say `value` when its queue has come so far: the end of a batch.
    pub(crate) fn signal(&self, which: usize, word: &Arc<Word>, value: u64) {
        let card = &self.cards[which];
        let mut g = lock(&card.going);
        self.flush(which, &mut g);
        g.signalled += 1;
        let n = g.signalled;
        unbuilt::ends(which, n);
        labels::went("ends", which, word.address(), value);
        let (ran, notes, marks) = (std::mem::take(&mut g.ran), std::mem::take(&mut g.notes), std::mem::take(&mut g.marks));
        lock(&card.landing).push_back(Landing { n, ran, notes, marks, word: word.clone(), value });
        self.counts.signals.fetch_add(1, Relaxed);
        // SAFETY: the queue's own fence. (If it fails the device is gone, and the next call says it.)
        let _ = unsafe { card.queue.Signal(&card.done, n) };
    }

    /// To which of its signals each queue has come.
    fn done(&self) -> [u64; QUEUES] {
        // SAFETY: a plain query.
        std::array::from_fn(|i| unsafe { self.cards[i].done.GetCompletedValue() })
    }

    /// The engine's processor wrote a word that a queue may wait for.
    pub(crate) fn told(&self, address: u64, value: u64) {
        labels::went("told", 0, address, value);
        unbuilt::told(address, value, || self.done(), |value| self.signals.says(address, value));
        self.signals.told(address, value, &self.mapper);
    }

    /// How far each queue is, and of how many signals (`None`: a thread is just handing it work). Nobody is waited for.
    pub(super) fn far(&self) -> [super::standing::Far; QUEUES] {
        // SAFETY: plain queries.
        std::array::from_fn(|which| (unsafe { self.cards[which].done.GetCompletedValue() }, soon(&self.cards[which].going).map(|g| g.signalled)))
    }

    /// Whether one of the queues that have work, by `far`, waits for no word the game has yet to write: then it is the card's turn, the driver's or Windows'. (A word the
    /// processor has written, and that is on its way, is not the game's any more. One that another queue has in its line says nothing: that queue speaks for itself.) If all
    /// of them do wait for one, the game stands and the card is well. `None`: another thread has the books. (Nobody is waited for.)
    pub(super) fn waits_for_no_word(&self, far: &[super::standing::Far; QUEUES]) -> Option<bool> {
        let mut any = false;
        for (card, &(done, _)) in self.cards.iter().zip(far).filter(|(_, (done, all))| all.is_none_or(|all| *done < all)) {
            let mut for_the_game = false;
            for h in soon(&card.held)?.iter().filter(|h| h.behind == done && !h.is_there()) {
                for_the_game |= !self.signals.is_on_its_way(h.address, h.value)?;
            }
            any |= !for_the_game;
        }
        Some(any)
    }

    /// For a game that stands still: to how many of its signals each queue has come, what it waits for, and whether the card is there. (Nobody is waited for:
    /// whoever stands still may have a lock of ours.)
    pub(crate) fn how_far(&self) -> String {
        let queue = |card: &Card| {
            // SAFETY: a plain query.
            let done = unsafe { card.done.GetCompletedValue() };
            match card.going.try_lock().map(|g| g.signalled) {
                Ok(all) => format!("{done} of {all}{}", self.stands(card, done, all)),
                Err(_) => format!("{done}, and somebody is just handing it work"),
            }
        };
        let far: Vec<String> = self.cards.iter().map(queue).collect();
        // SAFETY: a plain query.
        let there = unsafe { self.device.GetDeviceRemovedReason() }.map_or_else(|why| format!("is gone: {why}"), |()| "is there".into());
        let at = |(which, card): (usize, &Card)| super::crash::where_it_is(&self.at_work(card)).map(|at| format!("; queue {which}{at}"));
        let at: String = self.cards.iter().enumerate().filter_map(at).collect();
        let given = soon(&self.pairs).map_or_else(
            || "how many lists are given to no queue yet is not said".to_owned(),
            |pairs| format!("lists begun and not given to a queue yet: {}", pairs.iter().filter(|p| p.begun && !p.sent).count()),
        );
        format!("the card {there}, and its queues have come to signal {}{at}; {given}; {}", far.join("; "), self.mapper.how_far())
    }

    /// The lists up to the next signal of a queue, in their order: what it is at is in one of them. (None as well if somebody is just at them.)
    fn at_work(&self, card: &Card) -> Vec<usize> {
        let (Ok(landing), Ok(pairs)) = (card.landing.try_lock(), self.pairs.try_lock()) else { return Vec::new() };
        // SAFETY: a plain query.
        let done = unsafe { card.done.GetCompletedValue() };
        let next = landing.iter().find(|l| l.n > done);
        next.map_or(Vec::new(), |l| l.ran.iter().map(|ran| pairs[ran.pair].list.as_raw() as usize).collect())
    }

    /// For the report on a lost card, whose fences say that all is done: how far its queues were when they were looked at last.
    pub(crate) fn before_the_loss(&self) -> String {
        let lost = self.lost.load(Relaxed);
        // SAFETY: a plain query.
        if lost == 0 && unsafe { self.device.GetDeviceRemovedReason() }.is_ok() {
            return String::new();
        }
        let [ago, looked] = [&self.came, &self.looked].map(|then| (if lost == 0 { self.now() } else { lost }).saturating_sub(then.load(Relaxed)) / 1000);
        let queue = |(card, seen): (&Card, &AtomicU64)| {
            let seen = seen.load(Relaxed);
            let all = soon(&card.going).map_or_else(|| "?".to_owned(), |g| g.signalled.to_string());
            // (The fences of the words say that all is there as well. The memory knows what the processor wrote, and what the card wrote so far.)
            let word = soon(&card.held).and_then(|held| held.iter().find_map(|h| Some((h.address, h.value, word(h.address).filter(|&m| h.behind == seen && m < h.value)?))));
            let waits = word.map_or_else(String::new, |(at, value, now)| format!(", and that batch has a wait: the word at {at:#x} is to say {value}, memory has {now}"));
            format!("{seen} of {all}{waits}")
        };
        let far: Vec<String> = self.cards.iter().zip(&self.seen).map(queue).collect();
        format!(
            "; for the last {ago} ms before the loss was seen no signal came: its queues had come to signal {} (Windows cuts all of them off at once: a list that is begun and \
             not finished may only have been under way); memory behind addresses, as it was seen {looked} ms before: {}",
            far.join("; "),
            self.mapper.before_the_loss()
        )
    }

    /// Microseconds since this was made, never nought.
    fn now(&self) -> u64 {
        self.since.elapsed().as_micros() as u64 + 1
    }

    /// What holds a queue up that has come to `done` of `all` signals, as far as it is a word.
    fn stands(&self, card: &Card, done: u64, all: u64) -> String {
        let Some(held) = soon(&card.held) else { return ", for what it waits is not said: another thread has the books".into() };
        // (A wait of a later batch does not hold it up yet, and one of an earlier is behind it, though its word may have fallen since. What the window and generated
        // pictures have it wait for is not noted.)
        let Some(h) = held.iter().find(|h| h.behind == done && !h.is_there()) else {
            let no_word = ", waits for no word of the game's: it is in a list, at the window's picture or a generated one, or waits for memory";
            return if done < all { no_word.into() } else { String::new() };
        };
        // SAFETY: a plain query.
        let now = unsafe { h.fence.GetCompletedValue() };
        let memory = word(h.address).map_or_else(|| "memory is gone".to_owned(), |m| format!("memory {m}"));
        let who = self.signals.who(h.address, h.value);
        // (It may be at a list of that batch in front of the wait: the marks of the lists tell.)
        format!(", at a wait or at a list in front of it: the word at {:#x} is to say {}, the card has {now} there, {memory}, and {who}", h.address, h.value)
    }

    /// Sees how far the memory behind addresses is, for the report on a lost card. (Our own thread sleeps while nothing comes, so who watches for a card that stands looks as
    /// well, [`super::standing`].)
    pub(super) fn look_at_mappings(&self) {
        if self.mapper.look() {
            self.looked.fetch_max(self.now(), Relaxed);
        }
    }

    /// Does what waited for the card, as far as it has come. How far that is.
    pub(crate) fn land(&self) -> [u64; QUEUES] {
        // SAFETY: plain queries. (A device that is gone says all ones: nothing of it matters any more.)
        let done: [u64; QUEUES] = std::array::from_fn(|which| unsafe { self.cards[which].done.GetCompletedValue() });
        if done.contains(&u64::MAX) {
            let _ = self.lost.compare_exchange(0, self.now(), Relaxed, Relaxed);
            super::crash::stops();
            // Before any list goes back and is begun anew: what the runtime kept is read as it stood when the card stopped.
            super::crash::told(&self.device);
        } else {
            // (When one came last, not when it was looked for: that can be every millisecond.)
            let came = self.seen.iter().zip(done).fold(false, |came, (seen, done)| seen.swap(done, Relaxed) != done || came);
            if came {
                self.came.store(self.now(), Relaxed);
            }
            self.look_at_mappings();
        }
        // (Behind that: a batch that is through finds the words it wrote in memory before its own is.)
        self.signals.look(&self.mapper);
        for (which, (card, &done)) in self.cards.iter().zip(&done).enumerate() {
            loop {
                let l = {
                    let mut landing = lock(&card.landing);
                    if landing.front().is_none_or(|l| l.n > done) {
                        break;
                    }
                    landing.pop_front().expect("just seen")
                };
                self.arrived(which, &l);
                for Ran { pair, marks, heap } in l.ran {
                    clock::landed(card.kind, pair, &marks);
                    super::work::landed(card.kind, pair);
                    super::rings::landed(pair);
                    // (Before its pair is free: where no list is begun, none has a heap of views.)
                    drop(heap);
                    self.give_back(pair);
                }
                for &(address, value) in &l.notes {
                    if word(address & !7).is_some() {
                        // SAFETY: memory of the title's, which its card's queue was told to write.
                        unsafe { AtomicU32::from_ptr(address as *mut u32) }.store(value, Release);
                    }
                }
                if card.kind == 0 {
                    super::lead::done(l.n);
                }
                labels::went("through", card.kind, l.word.address(), l.value);
                l.word.reached(l.value);
            }
        }
        done
    }

    /// The fence has come past this batch: what of it the card gave up is told, before anything of it is used again.
    fn arrived(&self, which: usize, l: &Landing) {
        let Some(marks) = &self.marks else { return };
        let kind = self.cards[which].kind;
        let lost = l.marks.iter().filter(|&&behind| !marks.came(kind, behind)).count() as u64;
        let lists = || l.ran.iter().map(|ran| lock(&self.pairs)[ran.pair].list.as_raw() as usize).collect::<Vec<_>>();
        if super::crash::steps()
            && let Some(what) = super::crash::left_out(&lists())
            && self.counts.gaps.fetch_add(1, Relaxed) < TOLD
        {
            tracing::error!("PC renderer: the card left something out before signal {} of queue {which}{what}", l.n);
        }
        if lost == 0 {
            if !l.marks.is_empty() {
                self.counts.in_a_row.store(0, Relaxed);
            }
            return;
        }
        let all = self.counts.given_up.fetch_add(lost, Relaxed) + lost;
        let in_a_row = self.counts.in_a_row.fetch_add(lost, Relaxed) + lost;
        if all <= TOLD || all.is_power_of_two() {
            let at = super::crash::where_it_is(&lists()).unwrap_or_else(|| "; LEONIDA_NATIVE_D3D12_DRED=1 says at what".into());
            tracing::error!(
                "PC renderer: the card gave up {lost} of {} calls before signal {} of queue {which}, {all} since the start: what they drew is missing. (It read an address where \
                 nothing is, or stood still: macOS has more in /Library/Logs/DiagnosticReports, gpuEvent-wine.){at}",
                l.marks.len(),
                l.n
            );
        }
        if in_a_row >= IGNORED {
            // (It would go on with nothing drawn, until the Mac's own windows stand still too.)
            crate::system::lost(&format!("macOS runs nothing of the game's any more, after the card gave up {all} pieces of its work"));
        }
    }

    /// Follows the queues until the process ends.
    pub(crate) fn work(&self) {
        // SAFETY: this thread's own. (The engine's threads wait for what it writes.)
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
        let fences: [Option<ID3D12Fence>; QUEUES] = std::array::from_fn(|which| Some(self.cards[which].done.clone()));
        let mut gone = false;
        loop {
            let done = self.land();
            if done.contains(&u64::MAX) {
                if !std::mem::replace(&mut gone, true) {
                    tracing::error!("PC renderer: nothing that was sent to the card comes back{}{}", super::crash::told(&self.device), super::hooks::not_there());
                }
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let next = done.map(|d| d + 1);
            // SAFETY: fences and an event that live as long as `self`; as many values as fences. (It is set at once if one is there by now.)
            let asked = unsafe {
                self.device.SetEventOnMultipleFenceCompletion(
                    fences.as_ptr(),
                    next.as_ptr(),
                    QUEUES as u32,
                    D3D12_MULTIPLE_FENCE_WAIT_FLAG_ANY,
                    self.signals.wake.0,
                )
            };
            let limit = match () {
                () if asked.is_err() || self.signals.looks() => LOOK,
                () if self.signals.any_late() => ASLEEP,
                () => INFINITE,
            };
            // SAFETY: as above.
            unsafe { WaitForSingleObject(self.signals.wake.0, limit) };
        }
    }

    /// Whether the card is through with every list that was begun before `when`, and none of those is still being written.
    pub(crate) fn through(&self, when: Instant) -> bool {
        lock(&self.pairs).iter().all(|p| !p.begun || p.since > when)
    }

    fn give_back(&self, pair: usize) {
        let kind = {
            let pair = &mut lock(&self.pairs)[pair];
            (pair.begun, pair.sent) = (false, false);
            self.counts.longest.fetch_max(pair.since.elapsed().as_micros() as u64, Relaxed);
            pair.kind
        };
        lock(&self.free[kind]).push(pair);
        *lock(&self.more.0) = true;
        self.more.1.notify_one();
    }

    /// Begins a pair anew that nobody uses.
    fn anew(&self, number: usize) -> Result<(), String> {
        let (allocator, list) = {
            let p = &lock(&self.pairs)[number];
            (p.allocator.clone(), p.list.clone())
        };
        // SAFETY: the card is through with them, and nobody else has them.
        unsafe {
            allocator.Reset().map_err(err("a list's memory again"))?;
            list.Reset(&allocator, None).map_err(err("a list again"))
        }
    }

    /// Begins those anew that are not, so far. `false`: the device is gone.
    pub(crate) fn all_ready(&self) -> bool {
        for (free, ready) in self.free.iter().zip(&self.ready) {
            loop {
                let Some(number) = lock(free).pop() else { break };
                if self.anew(number).is_err() {
                    // (Whoever wants one says what is wrong.)
                    lock(free).push(number);
                    return false;
                }
                lock(ready).push(number);
            }
        }
        true
    }

    /// Begins lists anew as soon as the card is through with them, until the process ends.
    pub(crate) fn make_ready(&self) {
        // SAFETY: this thread's own.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
        while self.all_ready() {
            let mut more = lock(&self.more.0);
            while !std::mem::take(&mut *more) {
                more = self.more.1.wait(more).unwrap_or_else(|e| e.into_inner());
            }
        }
    }

    /// Waits until a list that was noted is closed in truth. `false`: it did not close.
    fn is_closed(&self, number: usize) -> bool {
        let noting = {
            let pair = &lock(&self.pairs)[number];
            pair.stands.as_ref().filter(|_| pair.noted).map(|(noting, _)| *noting)
        };
        noting.is_none_or(|noting| noting.done().is_ok())
    }

    /// The list `number`, which was just begun, as its recorder gets it: itself, or what notes for it.
    fn lent(&self, number: usize, compute: bool) -> Open {
        unbuilt::begins(number);
        suns().begins(number);
        let mut pairs = lock(&self.pairs);
        let pair = &mut pairs[number];
        pair.noted = false;
        let mut list = pair.list.clone();
        if !compute && noted::begins() {
            let (noting, stands) = pair.stands.get_or_insert_with(|| Noting::of(&pair.list));
            if noting.begin() {
                (pair.noted, list) = (true, stands.clone());
            }
        }
        Open { list, number, name: 0, heap: None, marks: Vec::new(), crumbs: Vec::new(), aside: false, job: None, stood: Default::default() }
    }

    /// A list of ours that will not run.
    fn lost(&self, mut open: Open, how: &AtomicU64) {
        open.heap = None;
        self.is_closed(open.number);
        how.fetch_add(1, Relaxed);
        self.give_back(open.number);
    }

    /// What the engine's list had in it when it began anew.
    pub(crate) fn forgotten(&self, orders: Vec<Order>) {
        for order in orders {
            if let Order::Run(open) = order {
                self.lost(open, &self.counts.stale);
            }
        }
    }

    pub(crate) fn line(&self) -> String {
        let c = &self.counts;
        let n = |v: &AtomicU64| v.load(Relaxed);
        let all = |v: &[AtomicU64]| v.iter().map(|v| n(v).to_string()).collect::<Vec<_>>().join("+");
        let (open, oldest) = lock(&self.pairs).iter().filter(|p| p.begun).fold((0, Duration::ZERO), |(n, o), p| (n + 1, o.max(p.since.elapsed())));
        format!(
            "lists: {} run in {} calls ({} given up by the card), on the graphics queue and the four compute queues; {} calls had one beside; {:.1} ms in those calls; {} signals; {} lists made, {} begun anew only \
             when wanted, {:.1} ms; the card was \
             through with one {} ms after its beginning at the latest since the last line, {open} are begun now, the oldest {} ms ago; {} \
             never ran because the engine's list began anew, {} had none to run in, {} of the wrong kind, {} did not close; {}; the engine's threads waited for a queue {} times \
             (over at once + soon + woken + not woken), {:.0} ms asleep in all",
            all(&c.ran),
            all(&c.calls),
            n(&c.given_up),
            self.beside.as_ref().map_or(0, |b| n(&b.calls)),
            n(&c.microseconds) as f64 / 1000.0,
            n(&c.signals),
            lock(&self.pairs).len(),
            n(&c.unready),
            n(&c.waited) as f64 / 1000.0,
            c.longest.swap(0, Relaxed) / 1000,
            oldest.as_millis(),
            n(&c.stale),
            n(&c.nowhere),
            n(&c.wrong),
            n(&c.broken),
            self.signals.line(),
            all(&WAITS),
            n(&SLEPT) as f64 / 1000.0,
        ) + &self.fresh.as_ref().map_or(String::new(), |f| format!("; {}", f.line()))
    }
}

impl Lists for Submission {
    fn through(&self, when: Instant) -> bool {
        Submission::through(self, when)
    }

    fn between(&self, f: &mut dyn FnMut(&[(ID3D12Fence, u64)])) -> bool {
        Submission::between(self, f)
    }

    fn open(&self, compute: bool) -> Result<Open, String> {
        let kind = usize::from(compute);
        let ready = lock(&self.ready[kind]).pop();
        let number = match ready {
            Some(number) => Some(number),
            None => {
                let number = lock(&self.free[kind]).pop();
                if let Some(number) = number {
                    let began = Instant::now();
                    self.anew(number)?;
                    self.counts.unready.fetch_add(1, Relaxed);
                    self.counts.waited.fetch_add(began.elapsed().as_micros() as u64, Relaxed);
                }
                number
            }
        };
        if let Some(number) = number {
            {
                let p = &mut lock(&self.pairs)[number];
                (p.begun, p.since) = (true, Instant::now());
            }
            return Ok(self.lent(number, compute));
        }
        let kind_of = [D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_TYPE_COMPUTE][kind];
        // SAFETY: plain creations.
        let (allocator, list) = unsafe {
            let allocator: ID3D12CommandAllocator = self.device.CreateCommandAllocator(kind_of).map_err(err("memory for a list"))?;
            let list: ID3D12GraphicsCommandList = self.device.CreateCommandList(0, kind_of, &allocator, None).map_err(err("a list"))?;
            super::ours::recording(&allocator, &list);
            (allocator, list.cast::<ID3D12GraphicsCommandList7>().map_err(err("a list that knows barriers"))?)
        };
        let number = {
            let mut pairs = lock(&self.pairs);
            pairs.push(Pair { allocator, list, kind, begun: true, sent: false, since: Instant::now(), stands: None, noted: false });
            pairs.len() - 1
        };
        Ok(self.lent(number, compute))
    }

    fn send(&self, open: Open, token: usize) {
        // SAFETY: the list a context of the engine's has open.
        match unsafe { objects::List::at(token) } {
            Some(list) => list.put(Order::Run(open)),
            None => self.lost(open, &self.counts.nowhere),
        }
    }

    fn waste(&self, mut open: Open) {
        open.heap = None;
        super::rings::wasted(open.number);
        self.is_closed(open.number);
        self.give_back(open.number);
    }

    fn plain(&self, open: &mut Open) {
        let noting = {
            let pair = &mut lock(&self.pairs)[open.number];
            let noted = std::mem::take(&mut pair.noted);
            pair.stands.as_ref().filter(|_| noted).map(|(noting, _)| *noting)
        };
        if let Some(noting) = noting {
            open.list = noting.plain();
        }
    }

    fn still(&self, f: &mut dyn FnMut()) -> Result<(), [usize; 2]> {
        let began = Instant::now();
        loop {
            {
                // (Whoever begins a list needs these.)
                let pairs = lock(&self.pairs);
                let sent = pairs.iter().filter(|p| p.begun && p.sent).count();
                let unsent = pairs.iter().filter(|p| p.begun).count() - sent;
                if unsent + sent == 0 {
                    f();
                    return Ok(());
                }
                if began.elapsed() >= if unsent != 0 { UNSENT } else { THROUGH } {
                    return Err([unsent, sent]);
                }
            }
            // (The thread that follows the queues gives them back.)
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// An event, given back in the end.
struct Event(HANDLE);

// SAFETY: a handle of the process, for any of its threads.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: ours.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// A word of the engine's, as the card has it.
struct Signal {
    fence: ID3D12Fence,
    /// Whether somebody signals the fence as the word is written: a queue, or [`Signals::told`].
    followed: bool,
    last: u64,
    /// It was told to say less than before, once at least: that may still be on its way to the card, whatever the fence says now.
    fell: bool,
    /// Who wrote it last.
    by: Option<By>,
    /// The first value it got comes behind so many copies ([`Mapper::copies_sent`]): a queue that writes waits for them, or the word would fall. 0: none are on their way.
    behind: u64,
}

/// A word and its fence that do not say the same yet.
struct Late {
    address: u64,
    value: u64,
    fence: ID3D12Fence,
    /// The card writes it: the memory follows the fence. Else a queue waits for one that nobody was seen to write: the fence follows the memory.
    by_card: bool,
    /// The queue that waits; or that writes, where the card does.
    which: usize,
    /// The memory has come to it: what was written before goes to the card first ([`Mapper::copies_sent`]), and then the fence gets what the memory
    /// said before that. (By then it may say more, of what was written later.)
    behind: Option<(u64, u64)>,
}

/// The words the engine's queues wait for each other with, by address.
struct Signals {
    device: ID3D12Device,
    all: Mutex<HashMap<u64, Signal>>,
    late: Mutex<Vec<Late>>,
    any: AtomicBool,
    /// There is one among them that nothing wakes us for: a word in memory that others write, or copies on their way.
    looks: AtomicBool,
    /// The card's own writes do not wake us either (`LEONIDA_NATIVE_RENDER_WORDS_WAKE=0`, or Windows would not have it).
    deaf: AtomicBool,
    wake: Event,
    /// `LEONIDA_NATIVE_RENDER_WAITS_THERE=0`: a queue is told to wait for what is there already as well.
    skips: bool,
    waits: AtomicU64,
    /// Those of them that were over before the queue had come to them.
    there: AtomicU64,
    writes: AtomicU64,
    told: AtomicU64,
    /// Waits for words nobody was seen to write; writes of less than was there; words whose memory was gone.
    strange: AtomicU64,
    /// Of the first: those that went on by what memory said; those that still stood as the word was first written, though it said enough; and of these the ones on the very queue
    /// that writes it, which would have stood until somebody else wrote it, for good if nobody did ([`Self::fence`]). And those on the queue that writes it for which memory said
    /// less until then: they stand as before until somebody else is seen to write it. The others go on as the word is written.
    remembered: AtomicU64,
    already: AtomicU64,
    own: AtomicU64,
    left: AtomicU64,
    fell: AtomicU64,
    gone: AtomicU64,
}

impl Signals {
    fn new(device: &ID3D12Device) -> Result<Signals, String> {
        // SAFETY: a plain creation.
        let wake = Event(unsafe { CreateEventW(None, false, false, None) }.map_err(err("an event for our lists"))?);
        Ok(Signals {
            device: device.clone(),
            all: Mutex::default(),
            late: Mutex::default(),
            any: AtomicBool::new(false),
            looks: AtomicBool::new(false),
            deaf: AtomicBool::new(!super::stays_on("LEONIDA_NATIVE_RENDER_WORDS_WAKE")),
            wake,
            skips: super::stays_on("LEONIDA_NATIVE_RENDER_WAITS_THERE"),
            waits: AtomicU64::new(0),
            there: AtomicU64::new(0),
            writes: AtomicU64::new(0),
            told: AtomicU64::new(0),
            strange: AtomicU64::new(0),
            remembered: AtomicU64::new(0),
            already: AtomicU64::new(0),
            own: AtomicU64::new(0),
            left: AtomicU64::new(0),
            fell: AtomicU64::new(0),
            gone: AtomicU64::new(0),
        })
    }

    /// The word's fence, for one who writes `value` or waits (`None`); and whether anybody was seen to write it (now, or before). And whether a
    /// queue that writes has to wait for copies on their way ([`Signal::behind`]).
    fn fence(&self, address: u64, value: Option<(u64, By, &Mapper)>) -> Option<(ID3D12Fence, bool, bool)> {
        let mut all = lock(&self.all);
        let s = match all.entry(address) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                // SAFETY: a plain creation. (If it fails the device is gone, and the next call says it.)
                let fence = unsafe { self.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.ok()?;
                e.insert(Signal { fence, followed: false, last: 0, fell: false, by: None, behind: 0 })
            }
        };
        let mut waits = false;
        if let Some((value, by, mapper)) = value {
            if value < s.last {
                self.fell.fetch_add(1, Relaxed);
                s.fell = true;
            }
            (s.last, s.by) = (value, Some(by));
            if !std::mem::replace(&mut s.followed, true) {
                // From now on it is signalled as it is written: nothing may set it to what the memory said some time ago.
                let mut late = lock(&self.late);
                // (But a queue that waits for what is there by now has to go on, and perhaps in front of this very write: nobody looks for it any more.)
                // SAFETY: a plain query, and a fence nobody else signals yet: whoever writes the word comes by here first.
                let has = unsafe { s.fence.GetCompletedValue() };
                let mut there = None;
                for l in late.iter().filter(|l| !l.by_card && l.address == address) {
                    let said = l.behind.map(|(_, said)| said).or_else(|| word(address).filter(|&now| now >= l.value));
                    there = there.max(said);
                    let own = matches!(by, By::Queue(writes, _) if writes == l.which);
                    if has >= l.value {
                        // (Over, by the look for another wait, and looked for still: the copies in front of this one are not through.)
                        self.remembered.fetch_add(1, Relaxed);
                    } else if said.is_some() {
                        self.already.fetch_add(1, Relaxed);
                        self.own.fetch_add(u64::from(own), Relaxed);
                    } else if own {
                        // (Nobody looks for it from now on, and this write comes behind it: somebody else has to write the word.)
                        self.left.fetch_add(1, Relaxed);
                    }
                }
                late.retain(|l| l.by_card || l.address != address);
                if has.max(there.unwrap_or(0)) > value {
                    // (It falls as this is written. A wait behind that is handed to the card and not left out, see [`Self::is_there`].)
                    self.fell.fetch_add(1, Relaxed);
                    s.fell = true;
                }
                if let Some(there) = there.filter(|&there| has < there) {
                    if mapper.says(&s.fence, there) {
                        s.behind = mapper.copies_sent();
                    } else {
                        // SAFETY: as above.
                        let _ = unsafe { s.fence.Signal(there) };
                    }
                }
                // (Until here: [`Self::look`] signals under this lock.)
                drop(late);
            }
            waits = s.behind != 0 && !mapper.is_there(s.behind);
            if !waits {
                s.behind = 0;
            }
        }
        Some((s.fence.clone(), s.followed, waits))
    }

    /// Whether one of the queues was told to write this, or more, as the last who did. (Whoever asks has seen to it that none is being told something.)
    fn comes_from_a_queue(&self, address: u64, value: u64) -> bool {
        lock(&self.all).get(&address).is_some_and(|s| s.last >= value && matches!(s.by, Some(By::Queue(..))))
    }

    /// Whether the processor was seen to have the word say `value`: the card is still to hear of it. `None`: another thread has the books.
    fn is_on_its_way(&self, address: u64, value: u64) -> Option<bool> {
        Some(soon(&self.all)?.get(&address).is_some_and(|s| matches!(s.by, Some(By::Processor)) && s.last >= value))
    }

    /// Who has the word say `value`, for a queue that stands at it.
    fn who(&self, address: u64, value: u64) -> String {
        let Some(all) = soon(&self.all) else { return "who writes it is not said".into() };
        match all.get(&address).and_then(|s| Some((s.last, s.by?))) {
            None => "nobody was seen to write it".into(),
            Some((last, by)) if last >= value => Comes(last, by).to_string(),
            Some((last, By::Queue(0, _))) => format!("nobody has written that yet, the last was {last} by the graphics queue"),
            Some((last, By::Queue(which, _))) => format!("nobody has written that yet, the last was {last} by compute queue {which}"),
            Some((last, By::Processor)) => format!("nobody has written that yet, the last was {last} by the processor"),
        }
    }

    /// The engine's queue `which`, the card's `queue`, writes it behind so many of its signals (`behind`).
    fn write(&self, queue: &ID3D12CommandQueue, which: usize, behind: u64, address: u64, value: u64, mapper: &Mapper) {
        self.writes.fetch_add(1, Relaxed);
        let Some((fence, _, waits)) = self.fence(address, Some((value, By::Queue(which, behind), mapper))) else { return };
        if waits {
            // (If that fails the device is gone, and the next call says it.)
            let _ = mapper.before(queue);
        }
        // SAFETY: a fence that lives as long as `self`.
        let _ = unsafe { queue.Signal(&fence, value) };
        self.is_late(Late { address, value, fence: fence.clone(), by_card: true, which, behind: None });
        // (Behind that: it may be there by now, and whoever is woken has to find it.)
        // SAFETY: an event that lives as long as `self`, which nobody closes before the process ends.
        if !self.deaf.load(Relaxed) && unsafe { fence.SetEventOnCompletion(value, self.wake.0) }.is_err() {
            self.deaf.store(true, Relaxed);
            self.look_from_now_on();
        }
    }

    /// Whether the card has the word say `value` by now, and says no less later: a wait for it is over before it begins. (A wait for a word that fell is the card's. That holds the
    /// queue only if the fall is done by then: Direct3D answers a wait for good once the fence has said as much since it was handed in. Not mended.)
    fn is_there(&self, address: u64, value: u64) -> bool {
        // SAFETY: a plain query. (All ones: the device is gone.)
        let skips = if super::ab::runs() { super::ab::ab_on!("LEONIDA_NATIVE_RENDER_WAITS_THERE") } else { self.skips };
        let there = skips
            && lock(&self.all).get(&address).is_some_and(|s| s.followed && !s.fell && (value..u64::MAX).contains(&unsafe { s.fence.GetCompletedValue() }));
        if there {
            self.waits.fetch_add(1, Relaxed);
            self.there.fetch_add(1, Relaxed);
        }
        there
    }

    /// Whether the card has the word say so much now, whatever becomes of it.
    fn says(&self, address: u64, value: u64) -> bool {
        // SAFETY: a plain query.
        lock(&self.all).get(&address).is_some_and(|s| unsafe { s.fence.GetCompletedValue() } >= value)
    }

    /// The fence the queue waits for now: the card's `queue`, which is the engine's `which`.
    fn wait(&self, queue: &ID3D12CommandQueue, which: usize, address: u64, value: u64) -> Option<ID3D12Fence> {
        self.waits.fetch_add(1, Relaxed);
        let (fence, followed, _) = self.fence(address, None)?;
        // SAFETY: as above, and a plain query.
        let there = unsafe {
            let _ = queue.Wait(&fence, value);
            fence.GetCompletedValue() >= value
        };
        // (One that was set once and for all is waited for again and again.)
        if !followed && !there {
            self.strange.fetch_add(1, Relaxed);
            self.is_late(Late { address, value, fence: fence.clone(), by_card: false, which, behind: None });
        }
        Some(fence)
    }

    /// (What the processor wrote before it says the word may still be on its way to the card: `mapper` has the word follow it.)
    fn told(&self, address: u64, value: u64, mapper: &Mapper) {
        self.told.fetch_add(1, Relaxed);
        let Some((fence, ..)) = self.fence(address, Some((value, By::Processor, mapper))) else { return };
        if mapper.says(&fence, value) {
            return;
        }
        // SAFETY: as above.
        let _ = unsafe { fence.Signal(value) };
    }

    fn is_late(&self, l: Late) {
        let wakes = l.by_card && !self.deaf.load(Relaxed);
        lock(&self.late).push(l);
        self.any.store(true, Release);
        if !wakes {
            self.look_from_now_on();
        }
    }

    fn look_from_now_on(&self) {
        if !self.looks.swap(true, Release) {
            // SAFETY: ours.
            let _ = unsafe { SetEvent(self.wake.0) };
        }
    }

    /// Whether words have to be looked at again and again.
    fn looks(&self) -> bool {
        self.looks.load(Acquire)
    }

    fn any_late(&self) -> bool {
        self.any.load(Acquire)
    }

    /// Lets memory and fences say the same.
    fn look(&self, mapper: &Mapper) {
        if !self.any_late() {
            return;
        }
        let mut late = lock(&self.late);
        late.retain_mut(|l| {
            // SAFETY: a plain query.
            if l.by_card && unsafe { l.fence.GetCompletedValue() } < l.value {
                return true;
            }
            let Some(now) = word(l.address) else {
                self.gone.fetch_add(1, Relaxed);
                return false;
            };
            if l.by_card {
                // SAFETY: memory of the title's with a word its queues use, which is there.
                unsafe { AtomicU64::from_ptr(l.address as *mut u64) }.store(l.value, Release);
                labels::went("in memory", 0, l.address, l.value);
                return false;
            }
            // (Once it was seen to be there, the queue goes on, though the word may fall while the copies are on their way.)
            if now < l.value && l.behind.is_none() {
                return true;
            }
            let (n, said) = *l.behind.get_or_insert_with(|| (mapper.copies_sent(), now));
            if !mapper.is_there(n) {
                return true;
            }
            // (Before the queue goes on: whoever sees that it did finds it counted.)
            self.remembered.fetch_add(1, Relaxed);
            // SAFETY: nobody else signals it (see [`Self::fence`], which takes this lock).
            unsafe {
                // (Another wait for the same word may have brought it further.)
                if l.fence.GetCompletedValue() < said {
                    let _ = l.fence.Signal(said);
                }
            }
            false
        });
        self.any.store(!late.is_empty(), Release);
        self.looks.store(!late.is_empty() && self.deaf.load(Relaxed) || late.iter().any(|l| !l.by_card), Release);
    }

    fn line(&self) -> String {
        let n = |v: &AtomicU64| v.load(Relaxed);
        format!(
            "{} words between the queues: {} waits ({} for what was there), {} writes of the card's, {} of the processor's; {} waits for one nobody was seen to write ({} went \
             on by what memory said, {} by what it said as the word was first written, {} of those on the queue that writes it, {} waited on the queue that writes it for more than memory \
             said), {} writes of less than was there, {} words whose memory was gone",
            lock(&self.all).len(),
            n(&self.waits),
            n(&self.there),
            n(&self.writes),
            n(&self.told),
            n(&self.strange),
            n(&self.remembered),
            n(&self.already),
            n(&self.own),
            n(&self.left),
            n(&self.fell),
            n(&self.gone),
        )
    }
}

#[cfg(test)]
#[path = "submit_tests.rs"]
mod tests;
