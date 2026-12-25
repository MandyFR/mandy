use super::*;

fn q(number: u32, ready: bool, us: u32) -> Queued {
    Queued { number, ready, us, asks: false, builds: false }
}

fn asks(q: Queued) -> Queued {
    Queued { asks: true, ..q }
}

fn at(queue: &[Queued]) -> usize {
    pick(queue, Now::default()).at
}

const ASKED: Noted = Noted { asked: true, built: false };
const NOTHING: Noted = Noted { asked: false, built: false };

#[test]
fn the_switch_is_on_unless_turned_off() {
    assert_eq!([few(None), few(Some("")), few(Some(" ")), few(Some("1")), few(Some(" on ")), few(Some("4"))], [FEW; 6]);
    assert_eq!([few(Some("0")), few(Some(" 0 ")), few(Some("off")), few(Some("FALSE")), few(Some("no"))], [0; 5]);
    assert_eq!([few(Some("2")), few(Some("6"))], [2, 6]);
    assert_eq!([few(Some("7")), few(Some("lots"))], [FEW; 2], "not understood: as unset");
}

#[test]
fn by_default_the_card_decides_once_it_is_known() {
    assert!(by_card(None) && by_card(Some(" ")));
    assert!(!by_card(Some("1")) && !by_card(Some("0")) && !by_card(Some("4")));
    // 8, 12, 16 GB; 24 and 32.
    assert!([8_188, 12_282, 16_303].into_iter().all(stands_on));
    assert!(![24_564, 32_607].into_iter().any(stands_on));
    let now = |live: &Live| live.now.load(Ordering::Relaxed);
    for (mb, most) in [(8_188, 4), (16_303, 4), (32_607, 0)] {
        let live = Live::new(&QUEUE, 0x1_4000_0000, FEW, 8, false).left_to_the_card();
        live.ask_card(|| None);
        assert_eq!(now(&live), 0, "the title's order until the card is known");
        live.ask_card(|| Some(mb));
        assert_eq!(now(&live), most, "{mb}");
        live.ask_card(|| panic!("asked once it is known"));
        // The steady pacer, turned on and off in F1: only a larger card follows it.
        for (steady, with) in [(true, 4), (false, most), (true, 4)] {
            live.follow_the_pacer(|| steady);
            assert_eq!(now(&live), with, "{mb} {steady}");
        }
    }
    // A switch that says so does not ask.
    let said = Live::new(&QUEUE, 0x1_4000_0000, FEW, 8, false);
    said.ask_card(|| panic!("asked"));
    said.follow_the_pacer(|| panic!("asked"));
    assert_eq!(now(&said), 4);
}

#[test]
fn two_threads_always_take_the_oldest() {
    assert_eq!(most_ahead(4, 8), 4);
    assert_eq!(most_ahead(6, 7), 5);
    assert_eq!(most_ahead(4, 5), 3);
    assert_eq!(most_ahead(4, 2), 0);
    assert_eq!(most_ahead(0, 8), 0);
    // And so it is put in place. (Addresses of an image that is not there.)
    let most = |few: usize, threads: usize| Live::new(&QUEUE, 0x1_4000_0000, few, threads, false).most;
    assert_eq!([most(6, 6), most(6, 8), most(4, 5), most(4, 8), most(0, 8)], [4, 6, 3, 4, 0]);
}

/// The build's calls and places, for what is worked out from them.
const QUEUE: PhaseQueue = PhaseQueue {
    lock_to_take: leonida_game::mips::CallSite { rva: 0x1000, target: 0x2000 },
    exec: leonida_game::mips::CallSite { rva: 0x1100, target: 0x1000 },
    ring: 0x2000,
    read: 0x2400,
    count: 0x2404,
    tasks: 0x2410,
    task_size: 0x30,
    phase_at: 0,
    number_at: 0x2C,
    waits_at: 0,
    function_at: 8,
    id_at: 0x1C,
    reserve: 0,
    pages: 4,
    wakes: leonida_game::subrender::BatchWakes {
        wake: leonida_game::mips::CallSite { rva: 0, target: 0 },
        lock: leonida_game::mips::CallSite { rva: 0, target: 0 },
        wait: leonida_game::mips::CallSite { rva: 0, target: 0 },
        write: 0,
        woken: 0,
        around: [const { leonida_game::subrender::Site { rva: 0, old: leonida_core::title_code::Code::of(&[]) } }; 5],
    },
};

#[test]
fn the_calls_replaced_still_reach_what_they_named() {
    let live = Live::new(&QUEUE, 0x1_4000_0000, 4, 8, false);
    assert_eq!((live.lock, live.exec), (0x1_4000_2000, 0x1_4000_1000));
}

#[test]
fn none_is_moved_with_few_transient_pages_left() {
    // The pool's fifth for all, a third of it, 8 at most.
    assert_eq!([floor(0), floor(4), floor(32), floor(64), floor(128), floor(512)], [8, 0, 1, 4, 8, 8]);
    // Reserve and pool, where `QUEUE` has them.
    let words = [AtomicU32::new(8), AtomicU32::new(128)];
    let live = Live::new(&QUEUE, words.as_ptr() as usize, 4, 8, false);
    assert!(!live.few_pages());
    words[0].store(7, Ordering::Relaxed);
    assert!(live.few_pages());
    live.see_pages();
    words[0].store(20, Ordering::Relaxed);
    live.see_pages();
    assert_eq!(live.fewest_pages.load(Ordering::Relaxed), 7);
    // The choice: the head stays, and it is counted; nothing is asked when
    // none would be moved.
    let mut title = Title::new();
    let order = order_of(&mut title);
    let made = [Made { id: 5, us: 100, after: None }, Made { id: 1, us: 13_000, after: None }];
    for m in &made {
        order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, NOTHING, 0);
    }
    title.queue(&made, 0, 2);
    let ring = title.ring.clone();
    // SAFETY: the test's own memory.
    unsafe {
        assert_eq!(order.choose(4, || false, || true), Taken::default());
        assert_eq!(title.ring, ring);
        assert_eq!(order.counts[3].load(Ordering::Relaxed), 1);
        assert_eq!(order.choose(0, || false, || panic!("none is to be moved")), Taken::default());
        assert!(order.choose(4, || false, || false).ahead);
    }
}

#[test]
fn a_phase_is_ready_only_when_what_it_waits_for_was_released() {
    let mut title = Title::new();
    let order = order_of(&mut title);
    let made = [Made { id: 5, us: 100, after: None }, Made { id: 1, us: 13_000, after: Some(0) }];
    for m in &made {
        order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, NOTHING, 0);
    }
    title.queue(&made, 0, 2);
    // Nothing released and nobody waiting; a thread waiting; released.
    for (count, ahead) in [(0, false), (1, false), (-1, true)] {
        title.waits[1].store(count, Ordering::Release);
        // SAFETY: the test's own memory.
        assert_eq!(unsafe { order.choose(4, || false, || false) }.ahead, ahead, "count {count}");
    }
}

#[test]
fn a_phase_that_built_once_is_a_builder_for_good() {
    let t = Times::new();
    let now_and_then = key(0x100, 67);
    assert!(!t.add(now_and_then, 6_000, NOTHING, 1));
    assert!(t.add(now_and_then, 6_000, Noted { asked: true, built: true }, 2), "said once");
    for frame in 3..40 {
        assert!(!t.add(now_and_then, 6_000, NOTHING, frame));
        assert_eq!(t.get(now_and_then), Some((6_000, Noted { asked: false, built: true })));
    }
    assert!(!t.add(now_and_then, 6_000, Noted { asked: true, built: true }, 40));
}

#[test]
fn with_no_history_the_head_stays() {
    assert_eq!(at(&[]), 0);
    assert_eq!(at(&[q(0, true, 0), q(1, true, 0), q(2, true, 0)]), 0);
    // A new phase weighs nothing until measured; the long ones are known.
    let times = Times::new();
    assert_eq!(times.get(key(0x15B_4AA0, 1)), None);
    assert!(guess(1) > guess(78) && guess(78) > LONG_US && guess(67) == 0 && guess(200) == 0);
}

#[test]
fn the_longest_ready_phase_goes_first() {
    assert_eq!(at(&[q(0, true, 100), q(1, true, 5_000), q(2, true, 13_000), q(3, true, 9_000)]), 2);
    // Not one that waits, whatever its length.
    assert_eq!(at(&[q(0, true, 100), q(1, true, 5_000), q(2, false, 13_000)]), 1);
    // Not a short one, even past a head that waits.
    assert_eq!(at(&[q(0, true, 0), q(1, true, LONG_US - 1)]), 0);
    assert_eq!(at(&[q(0, false, 9_000), q(1, true, LONG_US - 1)]), 0);
    // Past a head that waits a long one goes, shorter than the head or not.
    assert_eq!(at(&[q(0, false, 9_000), q(1, true, LONG_US)]), 1);
}

#[test]
fn near_equals_keep_their_order() {
    assert_eq!(at(&[q(0, true, 8_000), q(1, true, 8_000)]), 0);
    assert_eq!(at(&[q(0, true, 8_000), q(1, true, 9_000)]), 0, "an eighth more is not enough");
    assert_eq!(at(&[q(0, true, 8_000), q(1, true, 9_001)]), 1);
    // The same choice whichever of two near equals is a little longer.
    for (a, b) in [(9_000, 9_400), (9_400, 9_000), (9_200, 9_200)] {
        assert_eq!(at(&[q(0, true, 50), q(1, true, a), q(2, true, b)]), 1);
    }
}

#[test]
fn none_is_moved_far_ahead_of_the_oldest() {
    let far = |n: u32| at(&[q(10, true, 10), q(11, true, 10), q(n, true, 13_000)]);
    assert_eq!(far(10 + REACH - 1), 2);
    assert_eq!(far(10 + REACH), 0);
}

#[test]
fn a_phase_that_needs_the_buffer_pass_waits_for_an_earlier_one_to_take_it() {
    let queue = [q(0, true, 10), asks(q(1, true, 500)), asks(q(2, true, 13_000)), q(3, true, 6_000)];
    let due = Now { pass_due: true, ..Now::default() };
    // Due, and task 1 will take it: the next longest that does not need it.
    assert_eq!(pick(&queue, due), Pick { at: 3, left: true });
    // Taken: the longest.
    assert_eq!(pick(&queue, Now::default()), Pick { at: 2, left: false });
    // Due, with task 1 being recorded and not there yet: the same.
    let without = [queue[0], queue[2], queue[3]];
    assert_eq!(pick(&without, Now { asking: true, ..due }), Pick { at: 2, left: true });
    // Due, and the long one is the first that needs it: it would take it in
    // its turn too.
    assert_eq!(pick(&without, due), Pick { at: 1, left: false });
    // Due, and a lower task being recorded is about to take it: the long one
    // goes, to wait for it there; not where only a later one comes.
    let coming = |lower| Now { asking: true, coming: Some(lower), ..due };
    assert_eq!(pick(&without, coming(1)), Pick { at: 1, left: false });
    assert_eq!(pick(&without, coming(2)), Pick { at: 2, left: true });
    // The one in the ring before it does not hold it either: it is behind the
    // one that comes too.
    assert_eq!(pick(&queue, coming(0)), Pick { at: 2, left: false });
}

#[test]
fn a_long_phase_starts_while_the_lower_one_comes_to_the_pass() {
    // Tasks 3 (asks for the pass), 4 (does not) and 5, the long one (asks).
    let made = [5, 9, 1].map(|id| Made { id, us: if id == 1 { 13_000 } else { 100 }, after: None });
    for (coming, second, left) in [(none_coming as fn() -> Option<u32>, 1, 1), (|| Some(3), 2, 0), (|| Some(6), 1, 1)] {
        let mut title = Title::new();
        let mut order = order_of(&mut title);
        for m in &made {
            order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, if m.id == 9 { NOTHING } else { ASKED }, 0);
        }
        order.coming = coming;
        title.queue(&made, 3, 2);
        // Task 3 is taken at its turn, and the pass is still due ...
        let (first, head) = title.take(Some(&order), 0, true).unwrap();
        assert_eq!((first, head), (0, Taken { asks: true, ..Taken::default() }));
        // SAFETY: the test's own memory.
        assert_eq!(unsafe { order.head_number() }, Some(4));
        // ... so the long one starts only where a lower one comes to it.
        let (task, taken) = title.take(Some(&order), 4, true).unwrap();
        assert_eq!((task, taken.ahead), (second, second == 2));
        assert_eq!(order.counts[2].load(Ordering::Relaxed), left);
    }
}

#[test]
fn the_longest_phase_is_the_one_recorded_lately_that_took_longest() {
    let t = Times::new();
    assert_eq!(t.longest(1), 0, "no history: none");
    let [a, b, c] = [1, 78, 65].map(|id| key(0x100 * id as usize, id));
    t.add(a, LONG_US - 1, NOTHING, 1);
    assert_eq!(t.longest(1), 0, "none is long");
    t.add(b, 9_000, ASKED, 1);
    t.add(c, 12_000, NOTHING, 1);
    assert_eq!(t.longest(2), c);
    t.add(b, 9_000, NOTHING, 2 + GONE);
    assert_eq!(t.longest(2 + GONE), b, "one not recorded any more is not it");
}

#[test]
fn what_the_longest_phase_stands_behind_adds_up_to_its_start() {
    let w = Watch::new();
    assert_eq!(w.text([0; 3], 1.0), None);
    let us = |i: usize| w.behind[i].load(Ordering::Relaxed);
    for _ in 0..2 {
        w.begin(77, 1_000);
        w.look(Some(Stands::Waits), 3_000);
        w.look(Some(Stands::Waits), 3_500);
        w.look(Some(Stands::Pass), 4_000);
        w.look(Some(Stands::Full), 6_000);
        w.look(None, 6_500);
        assert_eq!(w.key.load(Ordering::Relaxed), 0, "no more looked for in this frame");
    }
    assert_eq!([0, 1, 2, 3, 4].map(us), [2_000, 4_000, 1_000, 0, 0]);
    let [frames, seen, start] = w.sums.each_ref().map(|s| s.load(Ordering::Relaxed));
    assert_eq!((frames, seen, start), (2, 4_000, 11_000));
    assert_eq!(seen + (0..5).map(us).sum::<u64>(), start);
    // Taken the first time it is seen.
    w.begin(77, 10_000);
    w.look(None, 10_400);
    let text = w.text([6, 9_000, 3], 3.0).unwrap();
    assert!(text.starts_with("the longest phase was in the ring 1.47 ms into the phases and started 3.80 ms into them"), "{text}");
    assert!(text.ends_with("waited 2.00 times for the pass, 3.00 ms, and gave up 1.00 times"), "{text}");
    assert_eq!(w.text([0; 3], 1.0), None, "taken back to nothing");
}

#[test]
fn the_choice_says_how_the_longest_phase_stands() {
    let mut title = Title::new();
    let order = order_of(&mut title);
    let made = [
        Made { id: 5, us: 100, after: None },
        Made { id: 6, us: 100, after: None },
        Made { id: 1, us: 13_000, after: Some(0) },
        Made { id: 7, us: 100, after: None },
    ];
    for m in &made {
        order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, if m.id == 7 { NOTHING } else { ASKED }, 1);
    }
    title.queue(&made, 0, 2);
    order.watch.begin(order.times.longest(1), 0);
    assert_eq!(order.watch.key.load(Ordering::Relaxed), key(0x1010, 1));
    let stands = || order.watch.stood.load(Ordering::Relaxed);
    let ring = title.ring.clone();
    // SAFETY: the test's own memory.
    let look = |most, due, short| unsafe { order.choose(most, || due, || short) };
    look(4, true, false);
    assert_eq!(stands(), Stands::Waits as u32);
    title.waits[2].store(-1, Ordering::Release);
    look(4, true, false);
    assert_eq!(stands(), Stands::Pass as u32);
    look(0, true, false);
    assert_eq!(stands(), Stands::Full as u32);
    look(4, false, true);
    assert_eq!((stands(), &title.ring), (Stands::Pages as u32, &ring));
    assert!(look(4, false, false).ahead);
    assert_eq!(order.watch.key.load(Ordering::Relaxed), 0);
    assert_eq!(order.watch.sums[0].load(Ordering::Relaxed), 1);
}

#[test]
fn a_phase_that_builds_structures_stays_behind_the_builders_before_it() {
    let builds = |q: Queued| Queued { builds: true, ..q };
    let queue = [q(0, true, 10), builds(q(1, true, 500)), builds(q(2, true, 9_700)), q(3, true, 6_000)];
    assert_eq!(at(&queue), 3, "the next longest goes");
    // The one before it being recorded: the same. Done: it goes.
    let without = [queue[0], queue[2], queue[3]];
    assert_eq!(pick(&without, Now { building: true, ..Now::default() }).at, 2);
    assert_eq!(at(&without), 1);
    // A phase that builds nothing passes a builder.
    assert_eq!(at(&[builds(q(0, true, 500)), q(1, true, 13_000)]), 1);
}

#[test]
fn phases_not_measured_are_taken_to_do_all_that_holds_one_back() {
    let mut title = Title::new();
    let order = order_of(&mut title);
    // Lighting last, none measured: it is known to be long, but may be
    // waiting for what any phase before it does.
    let made = [Made { id: 5, us: 100, after: None }, Made { id: 1, us: 13_000, after: None }];
    title.queue(&made, 0, 2);
    // SAFETY: the test's own memory.
    assert_eq!(unsafe { order.choose(4, || false, || false) }, Taken { ahead: false, asks: true, builds: true });
    // The first one measured and found to do nothing of the kind: it goes.
    order.times.add(key(0x1000 + 5 * 16, 5), 100, NOTHING, 0);
    drop(order.until_done(Taken { ahead: false, asks: true, builds: true }));
    // SAFETY: as above.
    assert_eq!(unsafe { order.choose(4, || true, || false) }, Taken { ahead: true, asks: true, builds: true });
}

#[test]
fn times_are_averaged_by_phase_and_function() {
    let t = Times::new();
    let (lighting, other) = (key(0x15B_4AA0, 1), key(0x15B_4AA0, 2));
    t.add(lighting, 16_000, ASKED, 1);
    assert_eq!(t.get(lighting), Some((16_000, ASKED)));
    assert_eq!(t.get(other), None, "another number is another phase");
    t.add(lighting, 8_000, NOTHING, 2);
    assert_eq!(t.get(lighting), Some((15_000, NOTHING)), "an eighth of the new time");
    // A stall counts as at most 50 ms; nothing measured as 0 is forgotten.
    t.add(other, 900_000, NOTHING, 2);
    assert_eq!(t.get(other), Some((MOST_US, NOTHING)));
    let quick = key(0x10, 3);
    t.add(quick, 0, NOTHING, 2);
    assert_eq!(t.get(quick), Some((1, NOTHING)));
    // A phase missing for a while keeps its time.
    assert_eq!(t.get(lighting), Some((15_000, NOTHING)));
}

#[test]
fn a_full_table_drops_the_new_and_keeps_the_known() {
    let t = Times::new();
    for n in 0..SLOTS as u32 + 40 {
        t.add(key(0x1000 + n as usize * 16, n % 90), n + 1, NOTHING, 1);
    }
    for n in 0..SLOTS as u32 + 40 {
        let expected = (n < SLOTS as u32).then_some((n + 1, NOTHING));
        assert_eq!(t.get(key(0x1000 + n as usize * 16, n % 90)), expected);
    }
}

#[test]
fn the_two_longest_change_only_for_a_clearly_longer_one() {
    let t = Times::new();
    let [a, b, c] = [1, 78, 65].map(|id| key(0x100 * id as usize, id));
    t.add(a, 13_000, NOTHING, 1);
    t.add(b, 9_000, NOTHING, 1);
    t.add(c, 8_800, NOTHING, 1);
    let mut two = t.two_longest([0; 2], 1);
    two.sort_unstable();
    let mut expected = [a, b];
    expected.sort_unstable();
    assert_eq!(two, expected);
    // c a little longer than b: b stays; clearly longer: c.
    for _ in 0..40 {
        t.add(c, 9_900, NOTHING, 2);
    }
    assert!(t.two_longest(two, 2).contains(&b));
    for _ in 0..40 {
        t.add(c, 11_000, NOTHING, 3);
    }
    let now = t.two_longest(two, 3);
    assert!(now.contains(&a) && now.contains(&c), "{now:?}");
    // A phase not recorded any more makes room.
    t.add(b, 9_000, NOTHING, 3 + GONE + 1);
    t.add(c, 11_000, NOTHING, 3 + GONE + 1);
    let now = t.two_longest(now, 3 + GONE + 1);
    assert!(now.contains(&b) && now.contains(&c), "{now:?}");
    assert_eq!(Times::new().two_longest([0; 2], 1), [0; 2], "no history: none");
}

#[test]
fn only_measured_phases_that_are_not_the_longest_go_wide() {
    assert!(!goes_wide(Some(7), [0; 2]), "nothing measured");
    assert!(!goes_wide(None, [3, 5]), "a phase not known");
    assert!(!goes_wide(Some(3), [3, 5]) && !goes_wide(Some(5), [3, 5]));
    assert!(goes_wide(Some(7), [3, 5]) && goes_wide(Some(7), [3, 0]));
}

#[test]
fn the_priority_comes_back_even_by_a_panic() {
    use windows_sys::Win32::System::Threading as t;
    let priority = || unsafe { t::GetThreadPriority(t::GetCurrentThread()) };
    std::thread::spawn(move || {
        let before = priority();
        assert!(before < t::THREAD_PRIORITY_ABOVE_NORMAL);
        {
            let raised = Raised::now();
            assert!(raised.is_some());
            assert_eq!(priority(), t::THREAD_PRIORITY_ABOVE_NORMAL);
            assert!(Raised::now().is_none(), "raised once");
            assert_eq!(priority(), t::THREAD_PRIORITY_ABOVE_NORMAL);
        }
        assert_eq!(priority(), before);
        let unwound = std::panic::catch_unwind(|| {
            let _raised = Raised::now();
            assert_eq!(priority(), t::THREAD_PRIORITY_ABOVE_NORMAL);
            panic!("a phase that unwinds");
        });
        assert!(unwound.is_err());
        assert_eq!(priority(), before);
    })
    .join()
    .unwrap();
}

// The title's side, as its code has it (title+0x43c38a0, +0x43c4140): the
// ring of 128 with an index of the last one written and of the last one
// taken, 48-byte task records filled in the order of the phase list, one
// null per thread at the end, and the render thread's wait and submission
// of the records one by one.

const TASK_WORDS: usize = 6;

/// A phase of a test's frame.
#[derive(Clone, Copy, Debug)]
struct Made {
    id: u32,
    us: u32,
    /// It waits for the task at this place in the list.
    after: Option<usize>,
}

/// The title's memory for one batch, at addresses that stay.
struct Title {
    ring: Box<[usize; PLACES]>,
    /// Read index, write index, count.
    read: Box<u32>,
    write: u32,
    count: Box<u32>,
    tasks: Vec<[u64; TASK_WORDS]>,
    phases: Vec<[u64; 4]>,
    waits: Vec<Box<AtomicI32>>,
}

impl Title {
    fn new() -> Self {
        Self {
            ring: Box::new([0; PLACES]),
            read: Box::new(0),
            write: 0,
            count: Box::new(0),
            tasks: vec![[0; TASK_WORDS]; PLACES],
            phases: Vec::new(),
            waits: Vec::new(),
        }
    }

    fn places(&mut self) -> Places {
        Places {
            ring: self.ring.as_mut_ptr(),
            read: &raw const *self.read,
            count: &raw const *self.count,
            tasks: self.tasks.as_ptr() as usize,
            task_size: 8 * TASK_WORDS,
            phase_at: 0,
            number_at: 0x2C,
            waits_at: 0,
            function_at: 8,
            id_at: 0x1C,
        }
    }

    fn push(&mut self, task: usize) {
        self.write = (self.write + 1) % PLACES as u32;
        self.ring[self.write as usize] = task;
        *self.count += 1;
    }

    /// The batch queued; its first task is number `first` of the frame.
    fn queue(&mut self, made: &[Made], first: u32, threads: usize) {
        self.waits = made.iter().map(|_| Box::new(AtomicI32::new(0))).collect();
        self.phases = made
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let waits = if m.after.is_some() { &raw const *self.waits[i] as u64 } else { 0 };
                [waits, 0x1000 + u64::from(m.id) * 16, 0, u64::from(m.id) << 32]
            })
            .collect();
        for i in 0..made.len() {
            self.tasks[i] = [&raw const self.phases[i] as u64, 0, 0, 0, 0, u64::from(first + i as u32) << 32];
            self.push(&raw const self.tasks[i] as usize);
        }
        for _ in 0..threads {
            self.push(0);
        }
    }

    /// What a recording thread takes: its place in the list.
    fn take(&mut self, order: Option<&Order>, room: impl Into<Room>, pass_due: bool) -> Option<(usize, Taken)> {
        assert!(*self.count > 0, "a thread takes only what its semaphore counted");
        // SAFETY: this memory, by one thread.
        let taken = order.map_or_else(Taken::default, |o| unsafe { o.choose(room, || pass_due, || false) });
        *self.read = (*self.read + 1) % PLACES as u32;
        *self.count -= 1;
        let task = self.ring[*self.read as usize];
        (task != 0).then(|| ((task - self.tasks.as_ptr() as usize) / (8 * TASK_WORDS), taken))
    }
}

/// One frame: when every task was recorded, the order the tasks began in
/// and the order their lists were submitted in.
#[derive(Debug, PartialEq, Eq)]
struct Frame {
    us: u32,
    began: Vec<usize>,
    submitted: Vec<usize>,
}

/// A batch run by `threads` recording threads, in the title's order
/// (`order` none) or with the choice, its times noted as the hook does.
fn run(title: &mut Title, made: &[Made], threads: usize, order: Option<(&Order, Room)>) -> Frame {
    run_as_they_come(title, made, threads, order, 0)
}

/// [`run`] with the tasks put in the ring one by one, `every` microseconds
/// apart, while the threads take the first (0: all are there at the start).
fn run_as_they_come(title: &mut Title, made: &[Made], threads: usize, order: Option<(&Order, Room)>, every: u32) -> Frame {
    title.queue(made, 0, threads);
    let (all, mut taken) = (*title.count, 0);
    let there = |now: u32| now.checked_div(every).map_or(all, |n| all.min(n + 1));
    let records = title.tasks.clone();
    if let Some((o, _)) = order {
        let frame = o.frame.fetch_add(1, Ordering::Relaxed) + 1;
        o.watch.begin(o.times.longest(frame), 0);
    }
    let n = made.len();
    let mut done: Vec<Option<u32>> = vec![None; n];
    let mut began = Vec::new();
    // Per thread: free from, or gone at its null.
    let mut free: Vec<Option<u32>> = vec![Some(0); threads];
    // Tasks under way: (end once known, task, thread).
    let mut running: Vec<(Option<u32>, usize, usize, Taken)> = Vec::new();
    let mut now = 0;
    while free.iter().any(Option::is_some) || !running.is_empty() {
        // What was waited for is done: the task begins.
        for r in &mut running {
            if r.0.is_none()
                && let Some(at) = done[made[r.1].after.unwrap()].filter(|&at| at <= now)
            {
                r.0 = Some(at.max(now) + made[r.1].us);
            }
        }
        // Ended by now.
        let mut k = 0;
        while k < running.len() {
            if running[k].0.is_some_and(|end| end <= now) {
                let (end, task, thread, taken) = running.remove(k);
                done[task] = end;
                free[thread] = end;
                if let Some((o, _)) = order {
                    drop(o.until_done(taken));
                    o.times.add(key(0x1000 + made[task].id as usize * 16 - o.base, made[task].id), made[task].us, NOTHING, 0);
                }
                for (i, m) in made.iter().enumerate() {
                    if m.after == Some(task) {
                        title.waits[i].store(-1, Ordering::Release);
                    }
                }
            } else {
                k += 1;
            }
        }
        let mut took = false;
        *title.count = there(now) - taken;
        for thread in 0..threads {
            if *title.count > 0 && free[thread].is_some_and(|at| at <= now) {
                took = true;
                taken += 1;
                free[thread] = None;
                if let Some((task, taken)) = title.take(order.map(|o| o.0), order.map_or_else(Room::default, |o| o.1), false) {
                    began.push(task);
                    let end = made[task].after.is_none().then_some(now + made[task].us);
                    running.push((end, task, thread, taken));
                }
            }
        }
        if !took {
            let next = running.iter().filter_map(|r| r.0).filter(|&end| end > now).min();
            // The next task to come, where a thread waits for one.
            let comes = (there(now) < all && free.iter().any(Option::is_some)).then(|| there(now) * every);
            let next = next.into_iter().chain(comes).min();
            let released = running.iter().any(|r| r.0.is_none() && done[made[r.1].after.unwrap()].is_some());
            match next {
                _ if released => {}
                Some(end) => now = end,
                None => assert!(running.is_empty(), "every thread waits: {began:?}"),
            }
        }
    }
    // The render thread's loop: task by task, in the order of the records.
    let submitted: Vec<usize> = (0..n)
        .map(|k| {
            assert!(done[k].is_some(), "task {k} was never recorded");
            let phase = title.tasks[k][0];
            title.phases.iter().position(|p| p as *const _ as u64 == phase).unwrap()
        })
        .collect();
    assert_eq!(title.tasks, records, "the tasks' records are the title's");
    assert_eq!(*title.count, 0);
    Frame { us: done.iter().flatten().copied().max().unwrap_or(0), began, submitted }
}

fn order_of(title: &mut Title) -> Order {
    Order::new(title.places(), 0)
}

/// xorshift: the same cases every run.
fn rng(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn shuffled(mut list: Vec<(u32, u32)>, seed: &mut u64) -> Vec<(u32, u32)> {
    for i in (1..list.len()).rev() {
        list.swap(i, (rng(seed) % (i as u64 + 1)) as usize);
    }
    list
}

/// (phase, microseconds) of two lines of `LEONIDA_PHASE_STATS=1` (12
/// December, RTX 4070 Laptop, Core Ultra 7 155H, 1440p), the phases under
/// 40 microseconds left out. The order in the title's list was not recorded.
const RECORDED: [&[(u32, u32)]; 2] = [
    &[
        (1, 13_040), (78, 9_700), (65, 8_170), (11, 6_890), (67, 6_380), (25, 5_050), (69, 4_430), (36, 4_010), (58, 3_600),
        (85, 3_140), (14, 3_090), (15, 2_980), (13, 2_830), (24, 2_730), (90, 2_610), (23, 2_310), (74, 2_250), (75, 2_140),
        (76, 2_090), (64, 2_070), (70, 1_920), (73, 1_890), (68, 1_800), (83, 1_620), (18, 1_350), (62, 1_330), (30, 1_210),
        (71, 1_180), (42, 1_060), (44, 1_030), (26, 950), (81, 750), (45, 720), (21, 690), (66, 610), (77, 510), (33, 460),
        (82, 440), (79, 360), (40, 170), (88, 140), (27, 110), (84, 90), (19, 50), (3, 50),
    ],
    &[
        (1, 13_620), (78, 9_380), (65, 8_220), (69, 7_930), (67, 7_900), (11, 6_880), (25, 5_640), (90, 4_740), (76, 3_470),
        (85, 3_260), (14, 3_210), (70, 3_160), (15, 2_980), (13, 2_890), (36, 2_840), (24, 2_740), (73, 2_620), (74, 2_610),
        (83, 2_400), (75, 2_340), (64, 2_320), (58, 2_220), (23, 2_200), (68, 1_640), (62, 1_400), (26, 1_390), (30, 1_290),
        (66, 1_090), (71, 920), (42, 880), (77, 850), (44, 850), (18, 840), (81, 480), (82, 440), (79, 330), (45, 280),
        (33, 210), (40, 170), (21, 150), (27, 90), (88, 90), (84, 80), (19, 50), (3, 50),
    ],
];

/// A line of a drive (22 December, the same PC, 1440p, 94 frames), the
/// phases of 1 ms or more, as many tasks as they had; the order was not
/// recorded here either.
const AT_THE_WHEEL: &[(u32, u32)] = &[
    (1, 30_670), (69, 19_780), (65, 16_960), (11, 16_520), (78, 15_160), (76, 7_280), (70, 6_880), (15, 4_990), (14, 4_980),
    (73, 4_510), (74, 4_170), (75, 4_050), (17, 4_030), (83, 3_900), (67, 3_200), (67, 3_200), (67, 3_200), (67, 3_200),
    (13, 3_570), (36, 2_100), (36, 2_100), (77, 1_970), (71, 1_320), (18, 1_250), (19, 1_260), (19, 1_260), (66, 1_210),
    (81, 1_120), (21, 620), (21, 620), (21, 620), (21, 620), (21, 620), (21, 620), (21, 620), (21, 620), (21, 620), (21, 620),
];

fn independent(list: &[(u32, u32)]) -> Vec<Made> {
    list.iter().map(|&(id, us)| Made { id, us, after: None }).collect()
}

/// The places ahead of their turn, with one for the longest phase or not.
fn room(threads: usize, place: bool) -> Room {
    let live = Live::new(&QUEUE, 0x1_4000_0000, FEW, threads, false);
    if place { live.a_place_for_the_longest(threads).room() } else { live.room() }
}

/// The frame after a few that gave the choice its history: in the title's
/// order, and long first, with a place of its own for the longest.
fn both(made: &[Made], threads: usize) -> (Frame, Frame) {
    let mut title = Title::new();
    let [_, long_first] = [false, true].map(|place| {
        let order = order_of(&mut title);
        let room = room(threads, place);
        let mut frame = run(&mut title, made, threads, Some((&order, room)));
        for _ in 0..2 {
            frame = run(&mut title, made, threads, Some((&order, room)));
        }
        assert_eq!(order.ahead.load(Ordering::Relaxed), 0, "every task ahead of its turn was counted as done");
        frame
    });
    (run(&mut title, made, threads, None), long_first)
}

#[test]
fn the_longest_has_a_place_of_its_own_and_two_threads_take_the_oldest() {
    let moves = |threads: usize, place: bool, awaited: bool| -> Vec<Moves> {
        (0..=threads as u32).map(|ahead| room(threads, place).moves(ahead, awaited)).collect()
    };
    use Moves::{Any, Longest, None};
    // Eight threads: four of any, then the longest, up to six.
    assert_eq!(moves(8, true, true), [Any, Any, Any, Any, Longest, Longest, None, None, None]);
    // Once it has started, or with none known, or with the switch off: four.
    let four = [Any, Any, Any, Any, None, None, None, None, None];
    assert_eq!([moves(8, true, false), moves(8, false, true), moves(8, false, false)], [four; 3]);
    // The title's own five: three in all, one of them the longest's until it starts.
    assert_eq!(moves(5, true, true), [Any, Any, Longest, None, None, None]);
    assert_eq!(moves(5, true, false), [Any, Any, Any, None, None, None]);
    // None where nothing is moved, the switch or not.
    assert_eq!([moves(2, true, true), moves(2, false, true)], [[None; 3]; 2]);
    let off = Live::new(&QUEUE, 0x1_4000_0000, 0, 8, false).a_place_for_the_longest(8).room();
    assert_eq!(off, Room::default());
    // The title's order until the card is known, and on a card where that is the default.
    let live = Live::new(&QUEUE, 0x1_4000_0000, FEW, 8, false).a_place_for_the_longest(8).left_to_the_card();
    assert_eq!(live.room(), Room::default());
    live.ask_card(|| Some(8_188));
    assert_eq!(live.room(), Room { most: 4, all: 6 });
}

#[test]
fn the_longest_does_not_stand_behind_four_shorter_ones_that_ran_ahead() {
    // Two short ones, five long ones, then lighting and one more: the ring as it fills.
    let made: Vec<Made> = [(20, 2_000), (21, 2_000), (65, 17_000), (69, 16_000), (78, 15_000), (67, 11_000), (76, 7_000), (1, 30_000), (11, 16_500)]
        .map(|(id, us)| Made { id, us, after: None })
        .to_vec();
    let place = |id: u32| made.iter().position(|m| m.id == id).unwrap();
    for own in [false, true] {
        let mut title = Title::new();
        let order = order_of(&mut title);
        for m in &made {
            order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, NOTHING, 1);
        }
        order.watch.begin(order.times.longest(1), 0);
        title.queue(&made, 0, 8);
        let all = *title.count;
        let room = room(8, own);
        // Lighting is not in the ring yet: four go ahead of the two short ones.
        *title.count = 7;
        let ahead: Vec<_> = (0..4).map(|_| title.take(Some(&order), room, false).unwrap()).collect();
        assert_eq!(ahead.iter().map(|t| t.0).collect::<Vec<_>>(), [65, 69, 78, 67].map(place));
        assert!(ahead.iter().all(|t| t.1.ahead));
        *title.count += all - 7;
        let next = title.take(Some(&order), room, false).unwrap();
        assert_eq!((next.0, next.1.ahead), if own { (place(1), true) } else { (0, false) });
        assert_eq!(order.counts[4].load(Ordering::Relaxed), u64::from(own));
        // The next longest gets no fifth place, and with lighting under way nobody waits for one.
        let then = title.take(Some(&order), room, false).unwrap();
        assert_eq!((then.0, then.1.ahead), (usize::from(!own), false));
        assert_eq!(order.watch.key.load(Ordering::Relaxed) == 0, own, "it has started");
    }
}

#[test]
fn the_lists_are_submitted_in_the_titles_order() {
    let mut seed = 0x9E37_79B9_7F4A_7C15;
    let mut moved = 0;
    for list in RECORDED {
        for _ in 0..200 {
            let mut made = independent(&shuffled(list.to_vec(), &mut seed));
            for (i, m) in made.iter_mut().enumerate().skip(1) {
                m.after = rng(&mut seed).is_multiple_of(5).then(|| (rng(&mut seed) % i as u64) as usize);
            }
            // (`run` also holds the records to what the title wrote.)
            let (title, ours) = both(&made, 8);
            let order: Vec<usize> = (0..made.len()).collect();
            assert_eq!(title.submitted, order);
            assert_eq!(ours.submitted, order);
            assert_eq!(title.began, order, "the title's threads take the tasks in order");
            let mut once = ours.began.clone();
            once.sort_unstable();
            assert_eq!(once, order, "each task is recorded once");
            moved += usize::from(ours.began != order);
        }
    }
    assert!(moved > 300, "the order of the starts does change: {moved} of 400");
}

#[test]
fn the_pieces_of_a_phase_go_first_in_their_order_and_none_ahead_of_one_it_waits_for() {
    use super::super::split;
    let _one = split::one_at_a_time();
    let mut title = Title::new();
    let order = order_of(&mut title);
    // A short one; a phase in three pieces; one longer than each of them and shorter than all.
    let made: Vec<Made> = [(5, 100), (1, 4_000), (1, 5_000), (1, 6_000), (6, 9_000)].map(|(id, us)| Made { id, us, after: None }).to_vec();
    order.times.add(key(0x1000 + 5 * 16, 5), 100, NOTHING, 0);
    order.times.add(key(0x1000 + 6 * 16, 6), 9_000, NOTHING, 0);
    // (The first piece's record is the whole phase's, which has another time.)
    order.times.add(key(0x1000 + 16, 1), 50, NOTHING, 0);
    title.queue(&made, 0, 2);
    let source = title.phases[1].as_ptr() as usize;
    let [second, third] = split::pieces_for_a_test(source, [4_000, 5_000, 6_000], false);
    title.phases[2][1] = second as u64;
    title.phases[3][1] = third as u64;
    order.times.add(key(0x1000 + 16, 1 | FIRST_PIECE), 4_000, NOTHING, 0);
    for piece in [second, third] {
        order.times.add(key(piece, 1), 5_000, NOTHING, 0);
    }
    let took = |title: &mut Title| title.take(Some(&order), 6, false).unwrap().0;
    assert_eq!(took(&mut title), 1, "the first piece goes first: 15 ms are left from it on");
    // No thread has begun it: the others are not moved, the 9 ms one is.
    let [..] = split::pieces_for_a_test(source, [4_000, 5_000, 6_000], false);
    assert_eq!(took(&mut title), 4);
    // Begun: the second, with 11 ms from it on; the third waits for that one.
    split::pieces_for_a_test(source, [4_000, 5_000, 6_000], true);
    assert_eq!(took(&mut title), 2);
    assert_eq!(took(&mut title), 0, "the third stays behind the second, which nobody has begun");
    assert_eq!(took(&mut title), 3, "in its turn it is taken");
    split::no_pieces_for_a_test();
}

#[test]
fn a_frame_with_a_phase_in_pieces_has_more_places_on_every_card() {
    let live = Live::new(&QUEUE, 0x1_4000_0000, FEW, 8, false).a_place_for_the_longest(8).left_to_the_card();
    // A card on which the order stays the title's.
    live.ask_card(|| Some(32_607));
    assert_eq!(live.room(), Room::default());
    live.in_pieces.store(true, Ordering::Relaxed);
    assert_eq!(live.room(), Room { most: 6, all: 6 });
    // Turned off, it stays off.
    let off = Live::new(&QUEUE, 0x1_4000_0000, 0, 8, false).a_place_for_the_longest(8);
    off.in_pieces.store(true, Ordering::Relaxed);
    assert_eq!(off.room(), Room::default());
}

#[test]
fn every_task_is_recorded_whatever_waits_for_what() {
    // `run` fails when every thread waits with tasks left.
    let mut seed = 0x2545_F491_4F6C_DD1D;
    for _ in 0..1500 {
        let threads = 5 + (rng(&mut seed) % 4) as usize;
        let n = 2 + rng(&mut seed) % 70;
        let made: Vec<Made> = (0..n)
            .map(|i| Made {
                id: i as u32 + 1,
                us: if rng(&mut seed).is_multiple_of(3) { 3_000 + (rng(&mut seed) % 12_000) as u32 } else { 1 + (rng(&mut seed) % 2_000) as u32 },
                after: (i > 0 && rng(&mut seed).is_multiple_of(2)).then(|| (rng(&mut seed) % i) as usize),
            })
            .collect();
        both(&made, threads);
    }
}

#[test]
fn nothing_is_moved_past_the_batchs_end_or_in_a_ring_it_does_not_know() {
    let made = |us: &[u32]| us.iter().enumerate().map(|(i, &us)| Made { id: i as u32 + 1, us, after: None }).collect::<Vec<_>>();
    let mut title = Title::new();
    let order = order_of(&mut title);
    let long = made(&[10, 20, 9_000]);
    for (i, m) in long.iter().enumerate() {
        order.times.add(key(0x1000 + m.id as usize * 16, i as u32 + 1), m.us, NOTHING, 0);
    }
    // The end between the head and the long one.
    title.queue(&long[..2], 0, 1);
    let end = title.ring.clone();
    title.queue(&long, 2, 1);
    title.ring[1..=3].copy_from_slice(&end[1..=3]);
    let ring = title.ring.clone();
    // SAFETY: the test's own memory.
    assert_eq!(unsafe { order.choose(4, || false, || false) }, Taken::default());
    assert_eq!(title.ring, ring);
    // The same tasks with no end between: the long one goes first, the
    // others keep their order; with the most ahead, none does.
    let mut title = Title::new();
    let mut order = order_of(&mut title);
    title.queue(&long, 7, 1);
    for m in &long {
        order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, NOTHING, 0);
    }
    let ring = title.ring.clone();
    // SAFETY: as above.
    unsafe {
        assert_eq!(order.choose(0, || false, || false), Taken::default());
        assert_eq!(title.ring, ring);
        let taken = order.choose(4, || false, || false);
        assert_eq!(taken, Taken { ahead: true, ..Taken::default() });
        assert_eq!(title.ring[1..=4], [ring[3], ring[1], ring[2], 0]);
        assert_eq!(order.ahead.load(Ordering::Relaxed), 1);
        drop(order.until_done(taken));
        assert_eq!(order.ahead.load(Ordering::Relaxed), 0);
        // Numbers that do not go up, or an entry that is no record: as it is.
        title.ring.copy_from_slice(&ring[..]);
        title.tasks[1][5] = 0;
        assert_eq!(order.choose(4, || false, || false), Taken::default());
        title.ring[1] += 8;
        assert_eq!(order.choose(4, || false, || false), Taken::default());
        // Nothing in the ring.
        *title.count = 0;
        order.places = title.places();
        assert_eq!(order.choose(4, || false, || false), Taken::default());
    }
}

#[test]
fn a_task_expected_to_take_the_buffer_pass_is_counted_until_it_is_done() {
    let mut title = Title::new();
    let order = order_of(&mut title);
    let made = [Made { id: 5, us: 100, after: None }, Made { id: 1, us: 13_000, after: None }];
    for m in &made {
        order.times.add(key(0x1000 + m.id as usize * 16, m.id), m.us, ASKED, 0);
    }
    title.queue(&made, 0, 2);
    // Due: the head is taken, and the long one waits for it to ask.
    let (first, head) = title.take(Some(&order), 4, true).unwrap();
    assert_eq!((first, head), (0, Taken { asks: true, ..Taken::default() }));
    assert_eq!(order.asking.load(Ordering::Relaxed), 1);
    assert_eq!(order.counts[2].load(Ordering::Relaxed), 1);
    drop(order.until_done(head));
    assert_eq!(order.asking.load(Ordering::Relaxed), 0);
}

#[test]
fn a_long_phase_late_in_the_list_no_longer_ends_the_frame() {
    // The eight longest behind all others, in any order of both.
    let mut seed = 0x9E37_79B9_7F4A_7C15;
    for list in RECORDED {
        for threads in [6, 7, 8] {
            for _ in 0..200 {
                let mut order = shuffled(list[8..].to_vec(), &mut seed);
                order.extend(shuffled(list[..8].to_vec(), &mut seed));
                let (title, ours) = both(&independent(&order), threads);
                assert!(ours.us < title.us, "{threads} threads: {} for {}: {order:?}", ours.us, title.us);
            }
        }
    }
}

#[test]
fn over_every_kind_of_order_the_frame_is_shorter_and_rarely_a_little_longer() {
    // The title's own order was not recorded, so any. No order of starts is
    // better than another for every list of tasks: where the title's
    // happens to start the long ones first, ours can end a little later.
    let mut seed = 0x2545_F491_4F6C_DD1D;
    for list in RECORDED {
        let (mut title_us, mut ours_us, mut later, mut most_later) = (0, 0, 0, 0);
        for _ in 0..1000 {
            let (title, ours) = both(&independent(&shuffled(list.to_vec(), &mut seed)), 8);
            title_us += u64::from(title.us);
            ours_us += u64::from(ours.us);
            later += usize::from(ours.us > title.us);
            most_later = most_later.max(ours.us.saturating_sub(title.us));
            // (5.3 % in the worst of these orders.)
            assert!(ours.us <= title.us + title.us / 10, "{} for {}", ours.us, title.us);
        }
        println!(
            "8 threads, 1000 orders: {} us in the title's order, {} us long first, {later} longer (by {most_later} us at most)",
            title_us / 1000,
            ours_us / 1000
        );
        assert!(ours_us * 100 < title_us * 85, "{ours_us} for {title_us}");
        assert!(later <= 50, "{later} of 1000 orders end later");
    }
}

#[test]
fn queued_late_the_longest_starts_as_it_comes_and_the_frame_ends_sooner() {
    // Lighting in the later half of the list, the others in any order, a task
    // every 25 or 150 us: it comes 0.5 to 1 ms after the first, or 3 to 6 ms
    // after it, as it did at the wheel.
    let mut seed = 0x9E37_79B9_7F4A_7C15;
    for (threads, every) in [5, 6, 7, 8].into_iter().flat_map(|threads| [(threads, 25), (threads, 150)]) {
        let (mut us, mut later, mut most_later) = ([0u64; 2], 0, 0);
        const ORDERS: u64 = 500;
        for _ in 0..ORDERS {
            let mut list = shuffled(AT_THE_WHEEL[1..].to_vec(), &mut seed);
            let half = list.len() / 2;
            list.insert(half + (rng(&mut seed) % (half as u64)) as usize, AT_THE_WHEEL[0]);
            let made = independent(&list);
            let frames = [false, true].map(|place| {
                let mut title = Title::new();
                let order = order_of(&mut title);
                let room = room(threads, place);
                (0..4).map(|_| run_as_they_come(&mut title, &made, threads, Some((&order, room)), every)).last().unwrap()
            });
            assert_eq!(frames[0].submitted, frames[1].submitted);
            for (sum, frame) in us.iter_mut().zip(&frames) {
                *sum += u64::from(frame.us);
            }
            later += usize::from(frames[1].us > frames[0].us);
            most_later = most_later.max(frames[1].us.saturating_sub(frames[0].us));
        }
        let [common, own] = us.map(|us| us / ORDERS);
        println!(
            "{threads} threads, a task every {every} us, {ORDERS} orders: {common} us with the common places, {own} us with one for the longest, {later} \
             longer (by {most_later} us at most)"
        );
        assert!(own <= common, "{threads} threads, a task every {every} us: {own} for {common}");
    }
}
