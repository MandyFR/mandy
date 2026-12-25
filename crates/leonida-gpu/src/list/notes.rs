//! The title's calls on the lists of its longest phase, noted by the thread that makes them and carried out by another
//! (`LEONIDA_LISTS_NOTED`, by default where the processor has room for it: [`rule`]).
//!
//! The frame waits for the lighting: one task, one thread, some 25 ms in driving, of which the title's own code is 5. The
//! rest is this layer's, inside the calls: finding views, building tables' lists, binding, recording. With the switch on,
//! a call on such a list writes its function and its arguments behind the ones before ([`tape`]) and returns; a thread of
//! ours ([`carriers`]) makes the same calls on the same list, in the same order, while the title goes on. The title's
//! thread is free for the next phase after its own 5 ms and what the writing takes.
//!
//! **What is recorded is the same.** The function carried out is the one the title's call would have run ([`calls`]), with
//! the arguments it was given. What the title handed over by an address is copied at the call: it may be on its stack.
//! What a call reads of the calling thread goes with it: which task records ([`Around`]), the layout of the table it just
//! filled, the size the engine stored for a root view, the processor's floating-point mode. What the title's memory holds
//! behind an address the card would read (tables of views, constants, arguments) is read when the call is carried out, a
//! few milliseconds later than before and still long before the card would: the console reads it later than both.
//!
//! **The order.** The lists of one recording of a phase are a row: they are carried out one after the other as the title
//! recorded them, so that whatever a list leaves for the next one stands as it did. Rows are carried out side by side, by
//! a carrier for each phase that is noted, as the title records those phases side by side. With more carriers than phases
//! (`LEONIDA_LISTS_NOTED_THREADS`) the lists of a row are carried out side by side too; the one thing known to go by their
//! order, the pass over the view heap's buffers, then goes by their numbers (`crate::phaseorder::Task::list`).
//!
//! **Which phases.** The lighting; with `LEONIDA_LISTS_NOTED_MORE` (off by default) the two longest after it as well, which
//! the frame waits for once the lighting's thread is free.
//!
//! **What waits.**
//! - A submission waits until the calls on its lists are carried out ([`done_all`]).
//! - An object the title lets go of may be named by a call that is still to be carried out: it ends when the calls noted by
//!   then are ([`ends`]); the few kinds that cannot be kept wait for them ([`before_an_end`]).
//!   Memory the title gives back is not waited for: it keeps what a list names until the card has run the list, on the
//!   console as here, and that is long after the call was carried out.
//! - A call made on a noted list in another way (a hook of the layer's that records into it) finds everything before it
//!   carried out ([`settle`]).
//!
//! Nothing is noted with `LEONIDA_DEFERRED_RECORD` or `LEONIDA_PHASE_SPLIT`. A line with the frame report says what was
//! noted and what was waited for. It can go by turns (`crate::turns`).
//!
//! Adapted from a GPL-3.0-or-later port (`docs/credits.md` names the ports): the idea, the pages and the turn a list is
//! carried out by. One carrier in the title's order, the wait at an object's end and the counts are ours.

mod calls;
mod carriers;
mod ends;
pub mod rule;
mod tape;

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::List;
use crate::object::This;
use tape::Tape;

pub(super) use calls::{LIST_FUNCTIONS, NEWER_LIST_FUNCTIONS};
pub(crate) use ends::{Place, make_room, puts_off};

static NOTED: crate::turns::Switch = crate::turns::Switch::on_where("LEONIDA_LISTS_NOTED", &rule::ROOM);
/// The [`NEXT`] too.
static MORE: crate::turns::Switch = crate::turns::Switch::off_by_default("LEONIDA_LISTS_NOTED_MORE");
/// The lists of a submission that owe nothing go to the card while the others are waited for.
static READY_FIRST: crate::turns::Switch = crate::turns::Switch::off_by_default("LEONIDA_LISTS_NOTED_READY_FIRST");

/// The title's lighting.
const LIGHTING: u32 = 1;
/// The longest phases after it, some 15 ms each where the lighting takes 28 (driving, RTX 4070 Laptop).
const NEXT: [u32; 2] = [11, 69];

/// Whether lists are noted in this run, or can be at another turn.
pub fn on() -> bool {
    NOTED.ever_on()
}

/// The phases whose lists are noted.
#[derive(Debug, Default, PartialEq, Eq)]
struct Phases {
    /// `LEONIDA_LISTS_NOTED_PHASES`, numbers between commas: the lighting unless it says so.
    first: Vec<u32>,
    /// The [`NEXT`] that are not among them, with [`MORE`].
    more: Vec<u32>,
}

impl Phases {
    fn count(&self) -> usize {
        self.first.len() + self.more.len()
    }
}

/// Those of this run; none: no list is noted.
fn phases() -> &'static Phases {
    static PHASES: OnceLock<Phases> = OnceLock::new();
    PHASES.get_or_init(|| {
        if !on() {
            return Phases::default();
        }
        if crate::deferrec::on() || std::env::var("LEONIDA_PHASE_SPLIT").is_ok_and(|v| !matches!(v.trim(), "" | "0")) {
            tracing::warn!("LEONIDA_LISTS_NOTED: not with LEONIDA_DEFERRED_RECORD or LEONIDA_PHASE_SPLIT; no list is noted");
            return Phases::default();
        }
        let first = phases_of(std::env::var("LEONIDA_LISTS_NOTED_PHASES").ok().as_deref());
        let more = NEXT.iter().filter(|id| MORE.ever_on() && !first.contains(id)).copied().collect();
        let phases = Phases { first, more };
        let threads = carriers::start(phases.count());
        if threads == 0 {
            tracing::warn!("LEONIDA_LISTS_NOTED: no thread to carry the calls out; no list is noted");
            return Phases::default();
        }
        tracing::info!(
            threads,
            "command lists: the title's calls on the lists of phases {:?} are noted and carried out by threads of ours{} \
             (LEONIDA_LISTS_NOTED; of phases {:?} too: LEONIDA_LISTS_NOTED_MORE)",
            phases.first,
            if carriers::side_by_side() { ", several lists at once" } else { ", each phase's one after the other in the title's order" },
            phases.more,
        );
        phases
    })
}

fn phases_of(value: Option<&str>) -> Vec<u32> {
    let asked = value.map(str::trim).filter(|v| !v.is_empty());
    let read = asked.map(|v| v.split(',').map(|n| n.trim().parse::<u32>()).collect::<Result<Vec<_>, _>>());
    match read {
        Some(Ok(phases)) => phases,
        Some(Err(_)) => {
            tracing::warn!(value = asked, "LEONIDA_LISTS_NOTED_PHASES: not numbers between commas; the lighting's lists are noted");
            vec![LIGHTING]
        }
        None => vec![LIGHTING],
    }
}

/// What a thread that records a noted phase resets lists for.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Here {
    /// The number of the next list in the phase, from 1. 0: the lists this thread resets are not noted.
    list: u32,
    phase: u32,
    /// Tells this recording of the phase from every other ([`Row`]).
    row: u32,
}

/// The lists that are carried out one after the other, as they were noted: those of one recording of a phase, by the number
/// of the recording; or one list, where they are carried out side by side. 0: no list's.
type Row = u32;

/// The next row's number.
fn a_row() -> Row {
    static ROWS: AtomicU32 = AtomicU32::new(0);
    ROWS.fetch_add(1, Ordering::Relaxed) % (u32::MAX - 1) + 1
}

thread_local! {
    static HERE: Cell<Here> = const { Cell::new(Here { list: 0, phase: 0, row: 0 }) };
    /// The notes this thread carries out now.
    static CARRIED: Cell<*const Notes> = const { Cell::new(std::ptr::null()) };
}

/// The title's thread records a phase, until this is dropped.
pub struct Phase {
    before: Here,
    phase: u32,
    began: Instant,
}

/// This thread begins to record phase `id`: whether the lists it resets are noted goes with it. `None`: they are not.
pub fn phase(id: u32) -> Option<Phase> {
    let phases = phases();
    let noted = NOTED.on() && (phases.first.contains(&id) || phases.more.contains(&id) && MORE.on());
    noted.then(|| Phase { before: HERE.replace(Here { list: 1, phase: id, row: a_row() }), phase: id, began: Instant::now() })
}

impl Phase {
    /// Whether the phase's lists asked for the pass over the view heap's buffers, the last time any was carried out: the
    /// thread that notes them cannot tell (`crate::phaseorder::Recording::noted`).
    pub fn asks(&self) -> bool {
        asks_of(self.phase).load(Ordering::Relaxed)
    }

    /// What the phase counts as where the longest go first (`LEONIDA_PHASES_LONG_FIRST`), its thread `us` in it: the thread
    /// is through it in a few milliseconds, and the frame still waits for it.
    pub fn counts_as(&self, us: u32) -> u32 {
        us.max(if self.phase == LIGHTING { 25_000 } else { 12_000 })
    }
}

impl Drop for Phase {
    fn drop(&mut self) {
        HERE.set(self.before);
        add(N::PhaseNs, self.began.elapsed().as_nanos() as u64);
    }
}

/// [`Phase::asks`], by the phase's number (those past the last share one).
fn asks_of(phase: u32) -> &'static AtomicBool {
    static ASKS: [AtomicBool; 128] = [const { AtomicBool::new(false) }; 128];
    &ASKS[phase.min(127) as usize]
}

// ---- what a call reads of the thread that makes it ----

/// What the title's thread stands for while it records a list, to be so on the thread that carries its calls out.
#[derive(Clone, Copy, Default)]
struct Around {
    /// The task whose list this is, in the order of submission.
    task: Option<crate::phaseorder::Task>,
    /// What the title records, for the card's times.
    what: Option<&'static str>,
    /// The processor's floating-point mode, without its sticky flags.
    float: u32,
    /// The phase, by its number.
    phase: u32,
}

impl Around {
    /// This thread's, for the phase's next list.
    fn here(here: Here) -> Self {
        let what = crate::cardzones::title_records(None);
        crate::cardzones::title_records(what);
        let task = crate::phaseorder::here().map(|task| if carriers::side_by_side() { task.list(here.list) } else { task.elsewhere() });
        Around { task, what, float: float_mode(), phase: here.phase }
    }
}

fn float_mode() -> u32 {
    let mut mode = 0u32;
    // SAFETY: stores the calling thread's MXCSR into a local.
    unsafe { std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut mode, options(nostack, preserves_flags)) };
    mode & !0x3F
}

fn set_float_mode(mode: u32) {
    // SAFETY: a value `float_mode` read, so a valid one.
    unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const mode, options(nostack, readonly, preserves_flags)) };
}

/// This thread carries `notes` out, in the name of the title's: until it is dropped, when what the thread stood for is back.
struct Carrying {
    notes: *const Notes,
    before: *const Notes,
    around: Around,
    fill: (u64, u64),
}

impl Carrying {
    fn begin(notes: &Notes) -> Self {
        let its = notes.around.get();
        let around = Around {
            task: crate::phaseorder::records(its.task),
            what: crate::cardzones::title_records(its.what),
            float: float_mode(),
            phase: its.phase,
        };
        if its.float != 0 && its.float != around.float {
            set_float_mode(its.float);
        }
        Carrying { notes, before: CARRIED.replace(notes), around, fill: crate::tablefill::recall((0, 0)) }
    }
}

impl Drop for Carrying {
    fn drop(&mut self) {
        crate::tablefill::recall(self.fill);
        CARRIED.set(self.before);
        if float_mode() != self.around.float {
            set_float_mode(self.around.float);
        }
        crate::cardzones::title_records(self.around.what);
        let task = crate::phaseorder::records(self.around.task);
        // SAFETY: the notes this thread has its turn at.
        let notes = unsafe { &*self.notes };
        // (With what the calls noted of it, for the list's next turn.)
        notes.around.set(Around { task, ..notes.around.get() });
    }
}

// ---- a list's notes ----

/// Nobody carries the calls out.
const FREE: u32 = 0;
/// A thread carries them out.
const TAKEN: u32 = 1;
/// The thread that carried them out looks whether any was noted since, before the turn is free. Nobody asks for the list
/// meanwhile: it would stand behind lists noted after it.
const LEAVING: u32 = 2;
/// From here on: the list is in the carriers' queue, with this number. Each time it is asked for it has another, and the
/// queue names it: what is left there of a time before (whoever took the turn meanwhile) is not taken for the list's place
/// now, ahead of lists that were noted before it.
const ASKED: u32 = 3;

/// Looks at a turn before a thread that waits for it sleeps: some 20 microseconds.
const LOOKS: u32 = 1000;
/// A thread that waits looks again by itself after this long: an object's end is waited for between two calls, where
/// nobody rings.
const LOOK_AGAIN: Duration = Duration::from_millis(1);

/// What the title's thread keeps of the list it notes.
#[repr(align(64))]
struct Title {
    /// Its calls are noted: from a reset in a phase whose lists are to the close.
    open: Cell<bool>,
    /// Draws and dispatches since the reset.
    works: Cell<u32>,
}

/// A title list's notes, made with it.
pub(super) struct Notes {
    tape: Tape,
    title: Title,
    /// Whose turn it is ([`FREE`], [`TAKEN`], [`LEAVING`], or from [`ASKED`] on). Who takes it reads the tape and changes `around`.
    turn: AtomicU32,
    /// The least a thread that waits for a point of the tape waits for; past every point: none does.
    until: AtomicU64,
    waiting: AtomicU32,
    lock: Mutex<()>,
    rung: Condvar,
    around: Cell<Around>,
    /// The [`Row`] the list is in now.
    row: AtomicU32,
    /// The title's list.
    list: AtomicUsize,
    carriers: &'static carriers::Carriers,
}

// SAFETY: the cells of `title` and the tape's writer are the title thread's that records the list, one at a time by the
// title's own rule; those of the tape's reader and `around` are the thread's whose turn it is, and the title's thread's
// between two recordings, when it has taken the turn itself (`begin`, `end`).
unsafe impl Send for Notes {}
// SAFETY: as above.
unsafe impl Sync for Notes {}

/// The notes of title list `this`, where its calls can be noted.
fn of<'a>(this: This) -> Option<&'a Arc<Notes>> {
    if this.is_null() {
        return None;
    }
    // SAFETY: the title passes one of our lists; the field is set when it is made and not again.
    unsafe { (*(&raw const (*this.cast::<List>()).notes)).as_ref() }
}

/// For a new list: its notes, where lists can be noted in this run.
pub(super) fn made() -> Option<Arc<Notes>> {
    (phases().count() != 0).then(|| Arc::new(Notes::new()))
}

/// The list these notes are for is made, at the address it stays at.
pub(super) fn belong_to(list: &List) {
    if let Some(notes) = &list.notes {
        notes.list.store(std::ptr::from_ref(list) as usize, Ordering::Relaxed);
    }
}

/// The title's list `list` is freed, with nothing owed: its release waited ([`before_an_end`]).
pub(super) fn gone(list: &List) {
    if let Some(notes) = &list.notes {
        live::end(notes);
    }
}

/// Before anything is done with list `this` that is not a noted call: what was noted before is carried out. Nothing on the
/// thread that carries it out.
#[inline]
pub(super) fn settle(this: This) {
    if let Some(notes) = of(this)
        && notes.tape.owes()
        && !std::ptr::eq(CARRIED.get(), &raw const **notes)
    {
        let began = Instant::now();
        notes.finish();
        waited(N::Settled, began);
    }
}

/// How many of `lists`, given to a submission, may go to the card before the others are waited for: those ahead of the first
/// that owes calls. 0: none, or all of them.
///
/// The title makes that cut itself where it records the lists: it submits what is recorded as it goes, and the lists behind
/// the lighting's stand until the lighting is there. Noted, the lighting looks recorded to it 20 ms sooner, and what is ahead
/// of it comes in one submission with it.
pub(crate) fn ready_first(lists: &[This]) -> usize {
    if live::none() || !READY_FIRST.on() {
        return 0;
    }
    let ready = lists.iter().position(|&this| of(this).is_some_and(|notes| notes.tape.owes())).unwrap_or(0);
    add(N::First, u64::from(ready != 0));
    ready
}

/// A submission is given `lists`: the calls noted on them are carried out first.
pub(crate) fn done_all(lists: &[This]) {
    if live::none() {
        ends::look();
        return;
    }
    let began = Instant::now();
    let mut owed = false;
    for notes in lists.iter().filter_map(|&this| of(this)).filter(|notes| notes.tape.owes()) {
        owed = true;
        notes.finish();
    }
    if owed {
        waited(N::Submitted, began);
    }
    ends::look();
}

/// The title lets go of an object for the last time: the calls noted by now, which may name it, are carried out first. Not
/// on a thread that carries calls out: what it lets go of is this layer's.
#[inline]
pub(crate) fn before_an_end() {
    if !live::none() && CARRIED.get().is_null() {
        end_waits();
    }
}

#[cold]
fn end_waits() {
    let owing = live::owing();
    if owing.is_empty() {
        return;
    }
    let began = Instant::now();
    owing.iter().for_each(|(notes, _)| notes.ask());
    owing.iter().for_each(|(notes, upto)| notes.reach(*upto));
    waited(N::Ended, began);
}

impl Notes {
    fn new() -> Self {
        Notes::carried_by(&carriers::OURS)
    }

    fn carried_by(carriers: &'static carriers::Carriers) -> Self {
        Notes {
            tape: Tape::new(),
            title: Title { open: Cell::new(false), works: Cell::new(0) },
            turn: AtomicU32::new(FREE),
            until: AtomicU64::new(u64::MAX),
            waiting: AtomicU32::new(0),
            lock: Mutex::new(()),
            rung: Condvar::new(),
            around: Cell::new(Around::default()),
            row: AtomicU32::new(0),
            list: AtomicUsize::new(0),
            carriers,
        }
    }

    /// The title resets the list in a phase whose lists are noted: from here on its calls are. Everything noted before was
    /// carried out.
    fn begin(self: &Arc<Self>, here: Here) {
        self.hold();
        self.tape.begin();
        self.around.set(Around::here(here));
        self.row.store(if self.carriers.side_by_side() { a_row() } else { here.row }, Ordering::Relaxed);
        self.let_go();
        self.title.works.set(0);
        self.title.open.set(true);
        live::begin(self);
        add(N::Lists, 1);
    }

    /// The title resets the list elsewhere: its calls are carried out as they come.
    fn leave(&self) {
        self.title.open.set(false);
        self.hold();
        self.tape.end();
        self.let_go();
    }

    /// Takes the turn, whoever has it: for what no two threads may do at once.
    fn hold(&self) {
        loop {
            match self.turn.load(Ordering::Acquire) {
                TAKEN | LEAVING => self.wait_while(|| self.is_carried()),
                now if self.take(now) => return,
                _ => {}
            }
        }
    }

    /// Whether a thread has the turn.
    fn is_carried(&self) -> bool {
        matches!(self.turn.load(Ordering::SeqCst), TAKEN | LEAVING)
    }

    fn take(&self, from: u32) -> bool {
        self.turn.compare_exchange(from, TAKEN, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }

    fn let_go(&self) {
        self.turn.swap(FREE, Ordering::SeqCst);
        fence(Ordering::SeqCst);
        self.ring();
    }

    fn ring(&self) {
        if self.waiting.load(Ordering::SeqCst) != 0 {
            drop(self.lock.lock().unwrap_or_else(|e| e.into_inner()));
            self.rung.notify_all();
        }
    }

    /// The carriers are to look at the list, if none does or will.
    fn ask(self: &Arc<Self>) {
        fence(Ordering::SeqCst);
        // (Two loads long, unless Windows takes the processor from that thread there.)
        while self.turn.load(Ordering::SeqCst) == LEAVING {
            std::thread::yield_now();
        }
        if self.turn.load(Ordering::SeqCst) == FREE {
            self.carriers.ask(self);
        }
    }

    /// The turn is the carriers', if it is free: the number the list is asked for by. Under the lock of their queue, where
    /// the list goes before it is let go: whoever finds the list asked for takes it to stand there, and the title begins the
    /// next one.
    fn asked_for(&self) -> Option<u32> {
        static ASKS: AtomicU32 = AtomicU32::new(0);
        let asked = ASKED + ASKS.fetch_add(1, Ordering::Relaxed) % (u32::MAX - ASKED);
        self.turn.compare_exchange(FREE, asked, Ordering::SeqCst, Ordering::SeqCst).ok().map(|_| asked)
    }

    /// A draw or a dispatch was noted: the carriers are asked now and then, not at each.
    #[inline]
    fn works(self: &Arc<Self>) {
        const EACH: u32 = 16;
        let works = self.title.works.get() + 1;
        self.title.works.set(works);
        if works.is_multiple_of(EACH) && self.turn.load(Ordering::Relaxed) == FREE {
            self.ask();
        }
    }

    /// The title closed the list, and that was noted.
    fn closed(self: &Arc<Self>) {
        self.title.open.set(false);
        add(N::Works, u64::from(self.title.works.get()));
        self.ask();
    }

    /// Carries out what is noted, with the turn taken; the turn is free when it returns, and nothing is owed that was noted
    /// before (what is noted after is asked for by who notes it).
    fn carry_out(&self) {
        let began = Instant::now();
        loop {
            {
                let _carrying = Carrying::begin(self);
                let list = self.list.load(Ordering::Relaxed) as This;
                // SAFETY: the list is the title's own, alive while calls on it are owed (its release waits for them), and
                // this thread has the turn.
                while unsafe { self.tape.play(list, |played| self.passed(played)) } {}
            }
            self.turn.store(LEAVING, Ordering::SeqCst);
            fence(Ordering::SeqCst);
            // (Noted since the last look: the title found the turn taken and did not ask. What it notes from here on it
            // asks for, at the list's close at the latest.)
            if !self.tape.owes() {
                break;
            }
            self.turn.store(TAKEN, Ordering::SeqCst);
        }
        self.let_go();
        let took = began.elapsed();
        add(N::CarriedNs, took.as_nanos() as u64);
        crate::turns::recorded(took.as_micros() as u64);
    }

    /// Behind each call carried out: who waits for a point of the tape is told when it is passed.
    #[inline]
    fn passed(&self, played: u64) {
        if played >= self.until.load(Ordering::Relaxed) {
            self.until.store(u64::MAX, Ordering::SeqCst);
            self.ring();
        }
    }

    /// Until every call noted by now is carried out. By this thread where the lists may be carried out side by side and no
    /// other is at this one; else by the carrier, in its order.
    fn finish(self: &Arc<Self>) {
        self.finish_by(self.carriers.side_by_side());
    }

    /// [`Notes::finish`], `side_by_side` or not.
    fn finish_by(self: &Arc<Self>, side_by_side: bool) {
        let upto = self.tape.written();
        if side_by_side {
            while self.tape.played() < upto {
                match self.turn.load(Ordering::Acquire) {
                    TAKEN | LEAVING => self.wait_while(|| self.is_carried() && self.tape.played() < upto),
                    now => {
                        if self.take(now) {
                            self.carry_out();
                        }
                    }
                }
            }
            return;
        }
        self.reach(upto);
    }

    /// Until the carriers have passed `upto`.
    fn reach(self: &Arc<Self>, upto: u64) {
        while self.tape.played() < upto {
            if self.turn.load(Ordering::Acquire) == FREE {
                self.ask();
            }
            self.until.fetch_min(upto, Ordering::SeqCst);
            self.wait_while(|| self.turn.load(Ordering::SeqCst) != FREE && self.tape.played() < upto);
        }
    }

    /// Waits as long as `still` says so, or a little: the caller looks again.
    fn wait_while(&self, still: impl Fn() -> bool) {
        for _ in 0..LOOKS {
            if !still() {
                return;
            }
            std::hint::spin_loop();
        }
        self.waiting.fetch_add(1, Ordering::SeqCst);
        {
            let lock = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            if still() {
                drop(self.rung.wait_timeout(lock, LOOK_AGAIN).unwrap_or_else(|e| e.into_inner()));
            }
        }
        self.waiting.fetch_sub(1, Ordering::SeqCst);
    }

    /// The close was carried out: the list's page goes, and an object's end does not look at it any more. On the thread
    /// whose turn it is.
    fn over(&self) {
        if crate::phaseorder::asked(crate::phaseorder::here()) {
            asks_of(self.around.get().phase).store(true, Ordering::Relaxed);
        }
        live::end(self);
    }
}

/// The lists being noted or carried out.
mod live {
    use super::*;

    static LIVE: Mutex<Vec<Arc<Notes>>> = Mutex::new(Vec::new());
    static COUNT: AtomicUsize = AtomicUsize::new(0);

    fn live() -> std::sync::MutexGuard<'static, Vec<Arc<Notes>>> {
        LIVE.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn begin(notes: &Arc<Notes>) {
        let mut live = live();
        if !live.iter().any(|of| Arc::ptr_eq(of, notes)) {
            live.push(Arc::clone(notes));
        }
        COUNT.store(live.len(), Ordering::SeqCst);
    }

    pub(super) fn end(notes: &Notes) {
        let mut live = live();
        let gone = live.iter().position(|of| std::ptr::eq(&raw const **of, notes)).map(|at| live.swap_remove(at));
        COUNT.store(live.len(), Ordering::SeqCst);
        drop(live);
        drop(gone);
    }

    #[inline]
    pub(super) fn none() -> bool {
        COUNT.load(Ordering::SeqCst) == 0
    }

    /// Those with calls to be carried out, and up to where.
    pub(super) fn owing() -> Vec<(Arc<Notes>, u64)> {
        live().iter().filter(|notes| notes.tape.owes()).map(|notes| (Arc::clone(notes), notes.tape.written())).collect()
    }
}

// ---- what is counted ----

#[derive(Clone, Copy)]
#[repr(usize)]
#[allow(dead_code)] // (a wait's time and longest are reached from its count: `waited`)
enum N {
    Lists,
    Works,
    /// The title's threads in a phase whose lists are noted.
    PhaseNs,
    CarriedNs,
    Submitted,
    SubmittedNs,
    SubmittedMost,
    Ended,
    EndedNs,
    EndedMost,
    Settled,
    SettledNs,
    SettledMost,
    /// Something was made where an object was still to end.
    Reused,
    ReusedNs,
    ReusedMost,
    /// Submissions whose first lists went to the card while the others were waited for.
    First,
    /// Objects that ended behind the calls, and how long they were kept.
    Later,
    LaterNs,
}
const COUNTS: usize = N::LaterNs as usize + 1;
static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// [`N::Later`] by the object's kind.
static LATER_OF: [AtomicU64; crate::object::KINDS.len()] = [const { AtomicU64::new(0) }; crate::object::KINDS.len()];

fn later_of(kind: usize) {
    LATER_OF[kind].fetch_add(1, Ordering::Relaxed);
}

#[inline]
fn add(n: N, by: u64) {
    COUNTED[n as usize].fetch_add(by, Ordering::Relaxed);
}

/// A wait of kind `n` that `began` then is over: its count, the time and the longest stand one behind the other.
fn waited(n: N, began: Instant) {
    let ns = began.elapsed().as_nanos() as u64;
    let at = n as usize;
    COUNTED[at].fetch_add(1, Ordering::Relaxed);
    COUNTED[at + 1].fetch_add(ns, Ordering::Relaxed);
    COUNTED[at + 2].fetch_max(ns, Ordering::Relaxed);
}

/// The log's line, with the frame report; nothing where no list was noted.
pub(crate) fn line(frames: f64) {
    if !on() {
        return;
    }
    let c: [u64; COUNTS] = std::array::from_fn(|n| COUNTED[n].swap(0, Ordering::Relaxed));
    if c[N::Lists as usize] == 0 || frames <= 0.0 {
        return;
    }
    let each = |n: N| c[n as usize] as f64 / frames;
    let ms = |n: N| c[n as usize] as f64 / 1e6;
    let wait = |n: N| {
        let at = n as usize;
        format!("{:.2} times, {:.3} ms (longest {:.2})", c[at] as f64 / frames, c[at + 1] as f64 / 1e6 / frames, c[at + 2] as f64 / 1e6)
    };
    let kinds: Vec<String> = std::iter::zip(crate::object::KINDS, &LATER_OF)
        .map(|(name, n)| (name, n.swap(0, Ordering::Relaxed)))
        .filter(|&(_, n)| n != 0)
        .map(|(name, n)| format!("{name} {n}"))
        .collect();
    let kinds = if kinds.is_empty() { "none".to_owned() } else { kinds.join(", ") };
    tracing::info!(
        "lists noted (LEONIDA_LISTS_NOTED), per frame over {frames:.0} frames: {:.1} lists with {:.0} draws and dispatches; the \
         title's thread {:.2} ms in their phases, the carriers {:.2} ms at their calls; waited for them: submissions {} \
         ({:.2} with the lists ahead of them sent first), objects let go {}, their place used again {}, other calls on the lists {}; {:.2} objects ended behind the calls, kept \
         {:.2} ms each ({kinds})",
        each(N::Lists),
        each(N::Works),
        ms(N::PhaseNs) / frames,
        ms(N::CarriedNs) / frames,
        wait(N::Submitted),
        each(N::First),
        wait(N::Ended),
        wait(N::Reused),
        wait(N::Settled),
        each(N::Later),
        ms(N::LaterNs) / (c[N::Later as usize] as f64).max(1.0),
    );
}

#[cfg(test)]
mod tests;
