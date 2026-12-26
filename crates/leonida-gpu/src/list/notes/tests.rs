use std::sync::atomic::Ordering::SeqCst;

use super::*;

/// A list of a phase's, for tests that have one row.
const LIST: Here = Here { list: 1, phase: LIGHTING, row: 1 };

/// Until `is`, for ten seconds at most.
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

#[test]
fn the_phases_noted_are_the_lighting_unless_others_are_asked_for() {
    assert!([None, Some(" "), Some("1,x")].into_iter().all(|asked| phases_of(asked) == [LIGHTING]));
    assert_eq!(phases_of(Some(" 1, 11 ,69")), [1, 11, 69]);
    // (Off: no list has notes, and no thread was started.)
    assert!(phases().count() == 0 && made().is_none() && phase(LIGHTING).is_none());
}

/// Lists begun one after the other, each noted while the carrier is at it or not, with waits of a submission's kind and of
/// an object's end between: every call is made once, in the order the title made them, over all the lists.
#[test]
fn one_carrier_makes_every_call_once_and_in_the_order_of_the_title() {
    const LISTS: u64 = 4_000;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    unsafe fn call(_: This, at: *const u8) -> usize {
        let number: u64 = unsafe { tape::read(at) };
        assert!(NEXT.compare_exchange(number, number + 1, SeqCst, SeqCst).is_ok(), "call {number} out of its turn");
        tape::one::<u64>()
    }
    unsafe fn last(this: This, at: *const u8) -> usize {
        let bytes = unsafe { call(this, at) };
        unsafe { &*CARRIED.get() }.over();
        bytes
    }
    assert_eq!(carriers::start(1), 1);
    let lists: [Arc<Notes>; 3] = std::array::from_fn(|_| Arc::new(Notes::new()));
    let mut number = 0;
    for list in 0..LISTS {
        let notes = &lists[(list % 3) as usize];
        // (The title resets a list again once it was submitted.)
        notes.finish_by(false);
        notes.begin(LIST);
        for k in 0..list * 7 % 60 {
            notes.tape.write(call, number);
            number += 1;
            if k % 3 == 0 {
                notes.works();
            }
            if list % 11 == 0 && k == 20 {
                before_an_end();
                assert_eq!(NEXT.load(SeqCst), number, "an object ended before calls that may name it");
            }
        }
        notes.tape.write(last, number);
        number += 1;
        notes.closed();
        if list % 5 == 0 {
            notes.finish_by(false);
            assert_eq!(NEXT.load(SeqCst), number);
        }
    }
    lists.iter().for_each(|notes| notes.finish_by(false));
    assert_eq!(NEXT.load(SeqCst), number);
    assert!(lists.iter().all(|notes| !notes.tape.owes()) && until(|| lists.iter().all(|n| n.turn.load(SeqCst) == FREE)));
}

/// Two threads that both want to carry a list out, and the title that notes it: each call once and in order, and who waits
/// for the list finds it done.
#[test]
fn a_list_is_carried_out_by_one_thread_at_a_time() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    unsafe fn call(_: This, at: *const u8) -> usize {
        let number: u64 = unsafe { tape::read(at) };
        assert!(NEXT.compare_exchange(number, number + 1, SeqCst, SeqCst).is_ok(), "call {number} out of its turn");
        tape::one::<u64>()
    }
    let (notes, over) = (Arc::new(Notes::new()), AtomicBool::new(false));
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                while !over.load(SeqCst) {
                    if notes.tape.owes() && notes.take(FREE) {
                        notes.carry_out();
                    }
                }
            });
        }
        let mut number = 0;
        for list in 0..20_000u64 {
            notes.hold();
            notes.tape.begin();
            notes.let_go();
            for _ in 0..=list % 5 {
                notes.tape.write(call, number);
                number += 1;
            }
            notes.finish_by(true);
            assert_eq!(NEXT.load(SeqCst), number);
        }
        over.store(true, SeqCst);
    });
}

/// A list asked for, whose turn another thread took, and begun again: what is left of it in the queue is not its place, and
/// the list noted before it is carried out first.
#[test]
fn a_list_begun_again_does_not_go_before_the_ones_noted_before_it() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    static GO: AtomicBool = AtomicBool::new(false);
    unsafe fn holds_up(_: This, _: *const u8) -> usize {
        assert!(until(|| GO.load(SeqCst)));
        0
    }
    unsafe fn call(_: This, at: *const u8) -> usize {
        let number: u64 = unsafe { tape::read(at) };
        let _ = NEXT.compare_exchange(number, number + 1, SeqCst, SeqCst);
        tape::one::<u64>()
    }
    assert_eq!(carriers::start(1), 1);
    let [before, again, first]: [Arc<Notes>; 3] = std::array::from_fn(|_| Arc::new(Notes::new()));
    [&before, &again, &first].iter().for_each(|notes| notes.tape.begin());
    first.tape.write(holds_up, ());
    first.ask();
    assert!(until(|| first.turn.load(SeqCst) == TAKEN));
    // (Asked for with nothing left to do, as an object's end may.)
    again.ask();
    again.hold();
    again.let_go();
    before.tape.write(call, 0u64);
    before.ask();
    again.tape.write(call, 1u64);
    again.ask();
    GO.store(true, SeqCst);
    again.finish_by(false);
    assert_eq!(NEXT.load(SeqCst), 2, "carried out before the list noted before it");
}

/// An object let go waits for the calls noted by then and not for those behind them, though the carrier is in the middle
/// of the list.
#[test]
fn an_objects_end_waits_for_the_calls_before_it_and_for_no_more() {
    static ENDED: AtomicBool = AtomicBool::new(false);
    unsafe fn before(_: This, _: *const u8) -> usize {
        std::thread::sleep(Duration::from_millis(30));
        assert!(!ENDED.load(SeqCst), "it did not wait");
        0
    }
    unsafe fn behind(_: This, _: *const u8) -> usize {
        assert!(until(|| ENDED.load(SeqCst)), "it waited for the calls behind it too");
        0
    }
    assert_eq!(carriers::start(1), 1);
    let notes = Arc::new(Notes::new());
    notes.tape.begin();
    notes.tape.write(before, ());
    let upto = notes.tape.written();
    notes.tape.write(behind, ());
    notes.reach(upto);
    ENDED.store(true, SeqCst);
    notes.finish_by(false);
    assert!(!notes.tape.owes());
}

/// What a thread stands for is lent to the one that carries its calls out, for as long as it does.
#[test]
fn the_carrier_stands_for_the_titles_thread_while_it_carries_out() {
    let mode = float_mode();
    crate::phaseorder::run_started();
    let recording = crate::phaseorder::recording(12, true);
    let notes = Arc::new(Notes::new());
    let what = crate::cardzones::title_records(Some("lighting"));
    // Flush denormal numbers to zero, as a title's thread may.
    set_float_mode(mode | 1 << 15);
    notes.around.set(Around::here(Here { list: 3, phase: 11, row: 1 }));
    set_float_mode(mode);
    crate::cardzones::title_records(what);
    drop(recording);
    let now = || {
        let what = crate::cardzones::title_records(None);
        crate::cardzones::title_records(what);
        (crate::phaseorder::here().map(crate::phaseorder::said_for_test), what, float_mode())
    };
    let was = now();
    assert_eq!((was.0.is_none(), was.1, was.2), (true, None, mode));
    crate::tablefill::recall((7, 9));
    {
        let _carrying = Carrying::begin(&notes);
        let (task, what, float) = now();
        assert_eq!((what, float), (Some("lighting"), mode | 1 << 15));
        assert_eq!(task, Some((12, 0, true, false)));
        assert_eq!(crate::tablefill::recall((0, 0)), (0, 0), "a fill of its own is no table of the title's");
        assert!(std::ptr::eq(CARRIED.get(), Arc::as_ptr(&notes)));
    }
    assert_eq!(now(), was);
    assert_eq!(crate::tablefill::recall((0, 0)), (7, 9));
    assert!(CARRIED.get().is_null());
}

/// Threads that record a phase each, their lists carried out by as many carriers: the lists of a row one after the other as
/// they were noted, the rows side by side. With each list a row of its own, the lists too.
#[test]
fn rows_are_carried_out_side_by_side_and_each_in_its_order() {
    const ROWS: usize = 3;
    static CARRIERS: [carriers::Carriers; 2] = [const { carriers::Carriers::new() }; 2];
    static NEXT: [[AtomicU64; ROWS]; 2] = [const { [const { AtomicU64::new(0) }; ROWS] }; 2];
    /// The calls being carried out, and the most there were at once; the same in one row.
    static AT_ONCE: [[AtomicU64; 2]; 2] = [const { [const { AtomicU64::new(0) }; 2] }; 2];
    static IN_A_ROW: [[AtomicU64; ROWS]; 2] = [const { [const { AtomicU64::new(0) }; ROWS] }; 2];
    static OUT_OF_TURN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    unsafe fn call(_: This, at: *const u8) -> usize {
        let (way, row, number): (usize, usize, u64) = unsafe { tape::read(at) };
        let now = AT_ONCE[way][0].fetch_add(1, SeqCst) + 1;
        AT_ONCE[way][1].fetch_max(now, SeqCst);
        let (beside, before) = (IN_A_ROW[way][row].fetch_add(1, SeqCst), NEXT[way][row].fetch_max(number + 1, SeqCst));
        if beside != 0 || before != number {
            OUT_OF_TURN[way].fetch_add(1, SeqCst);
        }
        if number == 0 {
            // (Another row's carrier comes meanwhile.)
            until(|| AT_ONCE[way][1].load(SeqCst) > 1);
        } else if number % 7 == 0 {
            std::thread::yield_now();
        }
        IN_A_ROW[way][row].fetch_sub(1, SeqCst);
        AT_ONCE[way][0].fetch_sub(1, SeqCst);
        tape::one::<(usize, usize, u64)>()
    }
    unsafe fn last(_: This, _: *const u8) -> usize {
        unsafe { &*CARRIED.get() }.over();
        0
    }
    for (way, side_by_side) in [(0, false), (1, true)] {
        assert_eq!(CARRIERS[way].started(ROWS, side_by_side), ROWS);
        let recorded = |row: usize| {
            let lists: [Arc<Notes>; 3] = std::array::from_fn(|_| Arc::new(Notes::carried_by(&CARRIERS[way])));
            let (mut number, mut here) = (0, Here { list: 1, phase: LIGHTING, row: a_row() });
            for list in 0..1_500usize {
                if list % 19 == 0 {
                    here = Here { list: 1, row: a_row(), ..here };
                    // (The title waits for a phase's lists before it records the next frame's.)
                    lists.iter().for_each(|notes| notes.finish());
                }
                let notes = &lists[list % 3];
                notes.finish();
                notes.begin(here);
                here.list += 1;
                for k in 0..list * 5 % 40 {
                    notes.tape.write(call, (way, row, number));
                    number += 1;
                    if k % 3 == 0 {
                        notes.works();
                    }
                }
                notes.tape.write(last, ());
                notes.closed();
            }
            lists.iter().for_each(|notes| notes.finish());
            assert_eq!(NEXT[way][row].load(SeqCst), number, "a call was not carried out");
        };
        std::thread::scope(|scope| (0..ROWS).for_each(|row| drop(scope.spawn(move || recorded(row)))));
        let [most, out] = [&AT_ONCE[way][1], &OUT_OF_TURN[way]].map(|n| n.load(SeqCst));
        assert!(most > 1, "one after the other all along");
        assert!(side_by_side || out == 0, "{out} calls out of their turn in their row");
    }
}
