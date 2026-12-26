use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::time::Duration;

use super::super::{Here, carriers, tape};
use super::*;
use crate::object::{self, Object, RESOURCE, Table};

const LIST: Here = Here { list: 1, phase: 1, row: 1 };
const ROUNDS: usize = 300;
const THREADS: usize = 4;
const EACH: usize = 8;
const MANY: usize = ROUNDS * THREADS * EACH;
/// The numbers of the objects the other tests let go of.
const ALONE: usize = MANY;
const HERE: usize = MANY + 1;
const BESIDE: usize = MANY + 2;
const TARGET: usize = MANY + 3;
const OWN: usize = MANY + 4;

/// How often each object ended.
static ENDED: [AtomicU32; MANY + 5] = [const { AtomicU32::new(0) }; MANY + 5];

#[repr(C)]
struct Thing {
    header: Object,
    number: usize,
    place: Option<Place>,
}

static TABLE: Table<3> = Table([std::ptr::null(), object::add_ref as *const (), let_go as *const ()]);

extern "system" fn let_go(this: This) -> u32 {
    object::release_boxed_later(this, RESOURCE, |thing: &Thing| thing.place)
}

impl Drop for Thing {
    fn drop(&mut self) {
        ENDED[self.number].fetch_add(1, SeqCst);
    }
}

fn thing(number: usize, place: Option<Place>) -> This {
    let thing: This = Box::into_raw(Box::new(Thing { header: Object::new(&TABLE), number, place })).cast();
    object::add_ref(thing);
    thing
}

fn ended_times(number: usize) -> u32 {
    ENDED[number].load(SeqCst)
}

fn until(is: impl Fn() -> bool) -> bool {
    let began = Instant::now();
    while !is() {
        if began.elapsed() > Duration::from_secs(10) {
            return false;
        }
        std::thread::yield_now();
    }
    true
}

unsafe fn last(_: This, _: *const u8) -> usize {
    unsafe { &*CARRIED.get() }.over();
    0
}

/// A list with a call that holds the carrier up until `go` says so.
fn held_up(go: &'static AtomicBool) -> Arc<Notes> {
    unsafe fn holds_up(_: This, at: *const u8) -> usize {
        let go: &'static AtomicBool = unsafe { tape::read(at) };
        assert!(until(|| go.load(SeqCst)), "the title's thread waited for the calls");
        tape::one::<&'static AtomicBool>()
    }
    assert_eq!(carriers::start(1), 1);
    let notes = Arc::new(Notes::new());
    notes.begin(LIST);
    notes.tape.write(holds_up, go);
    notes
}

/// Lets the carrier go on, whatever comes of the test.
struct Go(&'static AtomicBool);

impl Drop for Go {
    fn drop(&mut self) {
        self.0.store(true, SeqCst);
    }
}

fn over(notes: &Arc<Notes>) {
    notes.tape.write(last, ());
    notes.closed();
}

/// An object let go of while calls noted before are owed: nobody waits, and it ends once, behind them.
#[test]
fn an_object_let_go_of_ends_behind_the_calls_noted_before_and_nobody_waits() {
    static GO: AtomicBool = AtomicBool::new(false);
    let notes = held_up(&GO);
    let go = Go(&GO);
    assert_eq!(let_go(thing(ALONE, Some(Place::default()))), 0);
    assert!(any() && ended_times(ALONE) == 0, "it ended before the calls noted before it");
    drop(go);
    over(&notes);
    assert!(until(|| ended_times(ALONE) != 0), "nobody ended it");
    notes.finish_by(false);
    look();
    assert_eq!(ended_times(ALONE), 1);
}

/// What the title makes in an object's place, or a target where one is to go, waits for the end; what it makes beside does
/// not, and one that cannot be kept is waited for.
#[test]
fn something_new_in_its_place_waits_for_its_end() {
    static GO: AtomicBool = AtomicBool::new(false);
    static MADE: AtomicBool = AtomicBool::new(false);
    static LEFT: AtomicBool = AtomicBool::new(false);
    let at = |from, to, target| Place { from, to, target };
    let notes = held_up(&GO);
    let go = Go(&GO);
    let_go(thing(HERE, Some(at(100, 200, false))));
    let_go(thing(BESIDE, Some(at(300, 400, false))));
    let_go(thing(TARGET, Some(at(0, 0, true))));
    for beside in [at(200, 300, false), at(0, 100, false), at(0, 0, false)] {
        make_room(|| beside);
    }
    assert_eq!([HERE, BESIDE, TARGET].map(ended_times), [0; 3]);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            make_room(|| at(199, 201, false));
            MADE.store(true, SeqCst);
            assert_eq!(ended_times(HERE), 1);
            make_room(|| at(0, 0, true));
            assert_eq!(ended_times(TARGET), 1);
        });
        scope.spawn(|| {
            let_go(thing(OWN, None));
            LEFT.store(true, SeqCst);
        });
        std::thread::sleep(Duration::from_millis(60));
        assert!(!MADE.load(SeqCst), "made where an object still was");
        assert!(!LEFT.load(SeqCst) && ended_times(OWN) == 0, "one that cannot be kept ended before the calls");
        drop(go);
    });
    over(&notes);
    assert!(until(|| [HERE, BESIDE, TARGET, OWN].iter().all(|&number| ended_times(number) == 1)));
}

/// Threads that each note lists, name objects in their calls and let go of them at once, with what is made in their places
/// between: no call finds an object that ended, and each ends once.
#[test]
fn what_a_noted_call_names_is_whole_until_it_is_carried_out_and_ends_once() {
    static EARLY: AtomicU32 = AtomicU32::new(0);
    unsafe fn names(_: This, at: *const u8) -> usize {
        let number: usize = unsafe { tape::read(at) };
        EARLY.fetch_add(ended_times(number), SeqCst);
        tape::one::<usize>()
    }
    assert_eq!(carriers::start(1), 1);
    let recorded = |thread: usize| {
        let mut dice = (thread as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut below = move |n: u64| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            dice % n
        };
        let notes = Arc::new(Notes::new());
        for round in 0..ROUNDS {
            notes.finish_by(false);
            notes.begin(LIST);
            for k in 0..EACH {
                let number = (round * THREADS + thread) * EACH + k;
                let from = 1000 + number as u64 * 10;
                let object = thing(number, Some(Place { from, to: from + 10, target: below(16) == 0 }));
                (0..1 + below(4)).for_each(|_| notes.tape.write(names, number));
                if below(5) < 2 {
                    notes.ask();
                }
                let_go(object);
                match below(24) {
                    0 => {
                        make_room(|| Place { from: from + 5, to: from + 6, target: false });
                        assert_eq!(ended_times(number), 1, "made where an object still was");
                    }
                    1 => look(),
                    _ => {}
                }
            }
            over(&notes);
        }
        notes.finish_by(false);
    };
    std::thread::scope(|scope| (0..THREADS).for_each(|thread| drop(scope.spawn(move || recorded(thread)))));
    let ended = || (0..MANY).all(|number| ended_times(number) > 0);
    assert!(until(|| {
        look();
        ended()
    }), "an object never ended");
    assert_eq!(EARLY.load(SeqCst), 0, "an object ended before a call that names it was carried out");
    assert!((0..MANY).all(|number| ended_times(number) == 1), "an object ended twice");
}
