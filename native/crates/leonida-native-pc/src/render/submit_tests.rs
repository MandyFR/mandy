use super::super::mapper::tests::stands;
use super::super::rays::own_buffer;
use super::super::testgpu::{Gpu, take_away};
use super::*;

/// Numbers in a buffer that lists copy from place to place: what is in the last says in which order they ran.
struct Bench {
    gpu: Gpu,
    s: Arc<Submission>,
    places: ID3D12Resource,
}

impl Bench {
    fn new() -> Option<Bench> {
        Self::on(crate::panels::on_mac())
    }

    /// On a Mac, or not.
    fn on(mac: bool) -> Option<Bench> {
        let gpu = Gpu::alone()?;
        let s = Arc::new(Submission::made(&gpu.device, gpu.queue.clone(), Mapper::new(&gpu.device).unwrap(), mac).unwrap());
        let places = own_buffer(&gpu.device, 1024).unwrap();
        Some(Bench { gpu, s, places })
    }

    fn put(&self, numbers: &[u32]) {
        self.gpu.write_buffer(&self.places, 0, &numbers.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>());
    }

    fn has(&self, n: usize) -> Vec<u32> {
        self.gpu.read_buffer(&self.places, 0, 4 * n as u64).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    }

    /// A closed list that copies the number at `from` to `to`.
    fn copy(&self, compute: bool, from: u64, to: u64) -> Order {
        self.copy_of(compute, &self.places, 4 * from, to)
    }

    /// The same for the number at byte `at` of another buffer.
    fn copy_of(&self, compute: bool, of: &ID3D12Resource, at: u64, to: u64) -> Order {
        let o = self.s.open(compute).unwrap();
        let all = [D3D12_GLOBAL_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC_ALL,
            SyncAfter: D3D12_BARRIER_SYNC_ALL,
            AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
            AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
        }];
        let group = [D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_GLOBAL,
            NumBarriers: 1,
            Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: all.as_ptr() },
        }];
        // SAFETY: a fresh list of ours; a buffer that lives as long as the test. (By way of a third place: a buffer is not copied onto itself.)
        unsafe {
            let between = own_buffer(&self.gpu.device, 256).unwrap();
            o.list.Barrier(&group);
            o.list.CopyBufferRegion(&between, 0, of, at, 4);
            o.list.Barrier(&group);
            o.list.CopyBufferRegion(&self.places, 4 * to, &between, 0, 4);
            o.list.Barrier(&group);
            o.list.Close().unwrap();
            // (It goes when the process does.)
            std::mem::forget(between);
        }
        Order::Run(o)
    }

    /// Until `f` says so, with what the thread that follows the queues does.
    fn until(&self, what: &str, f: impl Fn() -> bool) {
        let began = Instant::now();
        while !f() {
            assert!(began.elapsed() < Duration::from_secs(5), "{what}");
            self.s.land();
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    fn quiet(&self) {
        let said = self.gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
}

#[test]
fn lists_the_card_is_through_with_are_begun_anew_ahead() {
    let Some(b) = Bench::new() else { return };
    b.put(&[5, 0, 0]);
    let done = Arc::new(Word::default());
    let pairs = |what: &[Mutex<Vec<usize>>; 2]| what.each_ref().map(|p| lock(p).len());
    // Two for graphics and one for dispatches, one after the other.
    let round = |value: u64| {
        b.s.go(0, vec![b.copy(false, 0, 1), b.copy(false, 1, 2)]);
        b.s.signal(0, &done, value);
        b.until("the batch", || done.now() == value);
        b.s.go(1, vec![b.copy(true, 2, 0)]);
        b.s.signal(1, &done, value + 1);
        b.until("the dispatches' batch", || done.now() == value + 1);
    };
    round(1);
    assert_eq!((pairs(&b.s.free), pairs(&b.s.ready)), ([2, 1], [0, 0]));
    // Nobody made them ready: whoever wants one begins it.
    round(3);
    assert_eq!((lock(&b.s.pairs).len(), b.s.counts.unready.load(Relaxed)), (3, 3));
    // The thread that does it, from now on (it ends with the process).
    let s = b.s.clone();
    std::thread::spawn(move || s.make_ready());
    b.until("they are ready", || pairs(&b.s.ready) == [2, 1]);
    round(5);
    b.until("they are ready again", || pairs(&b.s.ready) == [2, 1] && pairs(&b.s.free) == [0, 0]);
    round(7);
    assert_eq!((lock(&b.s.pairs).len(), b.s.counts.unready.load(Relaxed)), (3, 3), "none was made, none begun by who wanted it");
    assert_eq!(b.has(3), [5; 3]);
    b.quiet();
}

/// On a Mac the fence comes to its value also behind work the card gave up: only what the card itself wrote last says that it came so far.
#[test]
fn work_the_card_gave_up_is_known_and_all_else_is_not_taken_for_it() {
    let Some(gpu) = Gpu::get() else { return };
    let s = Arc::new(Submission::made(&gpu.device, gpu.queue.clone(), Mapper::new(&gpu.device).unwrap(), true).unwrap());
    let places = own_buffer(&gpu.device, 1024).unwrap();
    let b = Bench { gpu, s, places };
    let done = Arc::new(Word::default());
    let given_up = || [&b.s.counts.given_up, &b.s.counts.in_a_row].map(|c| c.load(Relaxed));
    let mut value = 0;
    // A batch of two calls (a word is written between them) and one for dispatches.
    let mut round = || {
        value += 2;
        let word = AtomicU64::new(0);
        b.s.go(0, vec![b.copy(false, 0, 1), Order::Write { address: word.as_ptr() as u64, value: 1 }, b.copy(false, 1, 2)]);
        b.s.signal(0, &done, value - 1);
        b.until("the batch", || done.now() == value - 1);
        b.s.go(1, vec![b.copy(true, 2, 0)]);
        b.s.signal(1, &done, value);
        b.until("the dispatches' batch", || done.now() == value);
        b.until("the word", || word.load(Relaxed) == 1);
    };
    (0..5).for_each(|_| round());
    assert_eq!(given_up(), [0, 0]);
    // What the card writes down behind the next call is not its number: as if it had not come there.
    b.s.marks.as_ref().unwrap().lose_the_next();
    round();
    // (The calls behind it ran: none in a row is left.)
    assert_eq!(given_up(), [1, 0]);
    // A batch with no work in it has nothing to come to.
    b.s.signal(0, &done, 100);
    b.until("the empty batch", || done.now() == 100);
    assert_eq!(given_up(), [1, 0]);
    // Their lists are used again, not made for each call.
    assert!(b.s.marks.as_ref().unwrap().made() <= 3, "{}", b.s.marks.as_ref().unwrap().made());
    b.quiet();
}

#[test]
fn a_mac_has_a_queue_beside_and_other_cards_if_somebody_wants_it() {
    let has = |mac| [None, Some("0"), Some("off"), Some("1"), Some("")].map(|said| has_one_beside(mac, said));
    assert_eq!(has(true), [true, false, false, true, true]);
    assert_eq!(has(false), [false, false, false, true, false]);
}

/// The list that builds the structures for rays goes on a queue beside, while the card draws those of its call it has nothing to do with. All before those are done when it begins,
/// and it is when the rest of the call does.
#[test]
fn a_list_goes_beside_those_that_only_draw() {
    let of = |order: Order, job: Option<usize>, aside: bool| if let Order::Run(open) = order { Order::Run(Open { aside, job, ..open }) } else { order };
    let (draws, else_, builds) = (Some(77), Some(79), Some(78));
    for (mac, once) in [(true, Some(1)), (false, None)] {
        let Some(b) = Bench::on(mac) else { return };
        let done = Arc::new(Word::default());
        let beside = || b.s.beside.as_ref().map(|b| b.calls.load(Relaxed));
        b.put(&[5, 0, 0, 0, 0, 0, 0, 0]);
        let copy = |from, to| b.copy(false, from, to);
        // It reads what the first writes, and the last two what it writes.
        b.s.go(0, vec![of(copy(0, 1), else_, false), of(copy(0, 2), draws, false), of(copy(1, 3), builds, true), of(copy(0, 4), draws, false), of(copy(3, 5), else_, false), of(copy(5, 6), draws, false)]);
        b.s.signal(0, &done, 1);
        b.s.go(0, vec![copy(6, 7)]);
        b.s.signal(0, &done, 2);
        b.until("both batches", || done.now() == 2);
        assert_eq!((b.has(8), beside()), (vec![5; 8], once));
        // With nobody it may go beside it goes in its place.
        b.put(&[6, 0, 0, 0]);
        b.s.go(0, vec![of(copy(0, 1), else_, false), of(copy(1, 2), builds, true), of(copy(2, 3), None, false)]);
        b.s.signal(0, &done, 3);
        b.s.go(0, vec![of(copy(0, 1), builds, true)]);
        b.s.signal(0, &done, 4);
        b.until("those alone", || done.now() == 4);
        assert_eq!((b.has(4), beside(), b.s.counts.given_up.load(Relaxed)), (vec![6; 4], once, 0));
        b.quiet();
    }
}

/// The book of what the sun's rays trace ([`super::super::suns_rays`]) hears which lists went with one another, and which never went.
#[test]
fn the_book_of_the_suns_rays_hears_which_lists_go_and_which_do_not() {
    let Some(b) = Bench::new() else { return };
    let suns = super::super::suns_rays::suns();
    let list = |compute| {
        let Order::Run(open) = b.copy(compute, 0, 1) else { unreachable!() };
        (open.number, Order::Run(open))
    };
    const AT: u64 = 0x1_0000;
    let build = |number| suns.built(AT, [256, 256], 1, number, Some(1));
    let rays = |number| _ = suns.given(0, 1, (number, 0), 0, &[(1, 3, AT)]);
    let says = |what: &str| assert!(suns.told(1, &[]).contains(&format!("BEHIND IT, {what}, untouched since")), "{what}: {}", suns.told(1, &[]));
    // One behind the other in one call.
    let ((first, one), (then, other)) = (list(false), list(false));
    build(first);
    rays(then);
    b.s.go(0, vec![one, other]);
    says("neither had gone to the card");
    b.s.sent(0);
    says("in the same submission");
    // The wrong way round: in one call, and the dispatch in the call before.
    let ((first, one), (then, other)) = (list(false), list(false));
    build(first);
    rays(then);
    b.s.go(0, vec![other, one]);
    b.s.sent(0);
    says("in the same submission, its build BEHIND the dispatch");
    let ((first, one), (then, other)) = (list(false), list(false));
    build(first);
    rays(then);
    b.s.go(0, vec![other]);
    b.s.sent(0);
    b.s.go(0, vec![one]);
    b.s.sent(0);
    says("in a LATER submission");
    // The dispatch on another queue.
    let ((first, one), (then, other)) = (list(false), list(true));
    build(first);
    rays(then);
    b.s.go(0, vec![one]);
    b.s.sent(0);
    b.s.go(1, vec![other]);
    b.s.sent(1);
    says("in an earlier submission on another queue");
    // The build's list is thrown away, and the next of its number goes with the dispatch.
    let (lost, one) = list(false);
    build(lost);
    b.s.forgotten(vec![one]);
    let mut others = Vec::new();
    let again = loop {
        match list(false) {
            (number, one) if number == lost => break one,
            (_, other) => others.push(other),
        }
        assert!(others.len() < 100, "nobody gets its number");
    };
    let (then, other) = list(false);
    rays(then);
    b.s.go(0, vec![again, other]);
    b.s.sent(0);
    says("its BUILD HAD NOT GONE to the card");
    b.s.forgotten(others);
    let done = Arc::new(Word::default());
    b.s.signal(0, &done, 1);
    b.s.signal(1, &done, 2);
    b.until("all of it", || b.s.through(Instant::now()));
    b.quiet();
}

/// Whoever shows a frame reads its depth and movements on another queue, behind this one: not before the list that copies them is with the card.
#[test]
fn a_frames_inputs_are_there_once_their_list_is_with_the_card() {
    use super::super::generate::{self, Copies, Inputs};
    let Some(b) = Bench::new() else { return };
    const NAME: u64 = u64::MAX - 77;
    let texture = || own_buffer(&b.gpu.device, 256).unwrap();
    let copies = Arc::new(Copies::for_tests(texture(), texture()));
    generate::recorded(NAME, Inputs { copies, said: generate::tests::SAID_LARGE, view: None, consumed: Default::default() });
    let mut list = b.copy(false, 0, 1);
    if let Order::Run(open) = &mut list {
        open.name = NAME;
    }
    b.s.go(0, vec![list]);
    assert!(generate::awaits(NAME), "its list is not with the card yet");
    b.s.sent(0);
    assert!(!generate::awaits(NAME));
    let done = Arc::new(Word::default());
    b.s.signal(0, &done, 1);
    b.until("the batch", || done.now() == 1);
    b.quiet();
}

/// For a game that stands still: also while somebody has a queue, and nobody is waited for.
#[test]
fn how_far_the_card_has_come_can_be_said() {
    let Some(b) = Bench::new() else { return };
    let done = Arc::new(Word::default());
    b.s.go(0, vec![b.copy(false, 0, 1)]);
    b.s.signal(0, &done, 1);
    b.until("the batch", || done.now() == 1);
    let rest = "; lists begun and not given to a queue yet: 0; memory behind addresses: all it was asked for is there";
    assert_eq!(b.s.how_far(), format!("the card is there, and its queues have come to signal 1 of 1; 0 of 0; 0 of 0; 0 of 0; 0 of 0{rest}"));
    // The second of them waits for a word that nobody writes.
    let never = AtomicU64::new(0);
    let stuck = b.copy(true, 0, 1);
    let Order::Run(open) = &stuck else { unreachable!() };
    let list = open.list.as_raw() as usize;
    b.s.go(1, vec![Order::Wait { address: never.as_ptr() as u64, value: 1 }, stuck]);
    b.s.signal(1, &done, 2);
    // What it is at is in the lists up to its next signal.
    assert_eq!([0, 1].map(|which| b.s.at_work(&b.s.cards[which])), [vec![], vec![list]]);
    let held = lock(&b.s.cards[2].going);
    let waits = format!("at a wait or at a list in front of it: the word at {:#x} is to say 1, the card has 0 there, memory 0, and nobody was seen to write it", never.as_ptr() as u64);
    let far = format!("the card is there, and its queues have come to signal 1 of 1; 0 of 1, {waits}; 0, and somebody is just handing it work; 0 of 0; 0 of 0{rest}");
    let said = b.s.how_far();
    drop(held);
    b.s.told(never.as_ptr() as u64, 1);
    b.until("the dispatches' batch", || done.now() == 2);
    assert_eq!(said, far);
    b.quiet();
}

/// What the log's watch on a standing card asks ([`super::super::standing`]): also of a queue that somebody has.
#[test]
fn how_far_each_queue_is_and_of_how_many_signals() {
    let Some(b) = Bench::new() else { return };
    let done: [Arc<Word>; 2] = Default::default();
    b.s.go(0, vec![b.copy(false, 0, 1)]);
    b.s.signal(0, &done[0], 1);
    b.until("the batch", || done[0].now() == 1);
    let never = AtomicU64::new(0);
    b.s.go(1, vec![Order::Wait { address: never.as_ptr() as u64, value: 1 }, b.copy(true, 0, 1)]);
    b.s.signal(1, &done[1], 1);
    let stands = b.s.far();
    let held = lock(&b.s.cards[1].going);
    let handed = std::thread::scope(|s| s.spawn(|| b.s.far()).join().unwrap());
    drop(held);
    b.s.told(never.as_ptr() as u64, 1);
    b.until("the dispatches' batch", || done[1].now() == 1);
    let rest = (0, Some(0));
    assert_eq!(stands, [(1, Some(1)), (0, Some(1)), rest, rest, rest]);
    assert_eq!(handed, [(1, Some(1)), (0, None), rest, rest, rest]);
    assert_eq!(b.s.far(), [(1, Some(1)), (1, Some(1)), rest, rest, rest]);
    b.quiet();
}

/// The end of a game that stands still is put off ([`super::super::put_off`]) on a card of Intel's, for a queue with work that waits for no word of the game's and
/// while no list is begun, and for nothing else.
#[test]
fn the_end_is_put_off_for_a_queue_that_waits_for_no_word() {
    use super::super::card::Intel;
    let Some(b) = Bench::new() else { return };
    // Forty looks, a second each: how often the engine was told that it gets on.
    let told = |intel: Option<Intel>, begun: Option<usize>| {
        let (beats, mut put_off) = (AtomicU64::new(7), super::super::put_off::PutOff::default());
        (0..40).for_each(|_| _ = put_off.turn(intel, &beats, Duration::from_secs(1), &b.s, || begun));
        beats.into_inner() - 7
    };
    let first = Some(Intel::First);
    let done: [Arc<Word>; 5] = Default::default();
    let idle = told(first, Some(0));
    // Two queues wait for each other, each for a word the other has in its line: waiting does not help them.
    let words = [const { AtomicU64::new(0) }; 3];
    let at = words.each_ref().map(|w| w.as_ptr() as u64);
    for which in [1, 2] {
        b.s.go(which, vec![Order::Wait { address: at[2 - which], value: 1 }, Order::Write { address: at[which - 1], value: 1 }]);
        b.s.signal(which, &done[1 + which], 1);
    }
    let crossed = told(first, Some(0));
    // A word the processor has written is on its way until the card has it; one in a queue's line is not, nor is what comes later.
    let by_a_queue = b.s.signals.is_on_its_way(at[0], 1);
    b.s.told(at[0], 1);
    let on_its_way = [by_a_queue, b.s.signals.is_on_its_way(at[0], 1), b.s.signals.is_on_its_way(at[0], 2)];
    b.until("the two are through", || done[2].now() == 1 && done[3].now() == 1);
    let never = AtomicU64::new(0);
    b.s.go(1, vec![Order::Wait { address: never.as_ptr() as u64, value: 1 }, b.copy(true, 0, 1), Order::Write { address: at[2], value: 1 }]);
    b.s.signal(1, &done[0], 1);
    let for_a_word = told(first, Some(0));
    // A queue behind that one waits for a word it has in its line: it is still the game that stands.
    b.s.go(2, vec![Order::Wait { address: at[2], value: 1 }, b.copy(true, 0, 1)]);
    b.s.signal(2, &done[4], 1);
    let in_a_chain = told(first, Some(0));
    // Another queue stands as well, at what is no word.
    // SAFETY: a plain creation.
    let gate: ID3D12Fence = unsafe { b.gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    // SAFETY: a queue and a fence of the same device.
    unsafe { b.s.cards[3].queue.Wait(&gate, 1) }.unwrap();
    b.s.go(3, vec![b.copy(true, 0, 1)]);
    b.s.signal(3, &done[1], 1);
    let stands = [first, Some(Intel::Second), Some(Intel::Other), None].map(|intel| told(intel, Some(0)));
    let begun = [Some(1), Some(9), None].map(|begun| told(first, begun));
    // (Another thread has the books: each look waits a moment for them, so there are few.)
    let books = lock(&b.s.cards[3].held);
    let not_known = std::thread::scope(|s| s.spawn(|| (b.s.waits_for_no_word(&b.s.far()), told(first, Some(0)))).join().unwrap());
    drop(books);
    // (Before anything is judged: a queue that stands would hold the test's end up.)
    b.s.told(never.as_ptr() as u64, 1);
    // SAFETY: ours.
    unsafe { gate.Signal(1) }.unwrap();
    b.until("they are through", || [0, 1, 4].iter().all(|&n: &usize| done[n].now() == 1));
    assert_eq!((idle, for_a_word, in_a_chain, crossed), (0, 0, 0, 0), "nothing to do; the game has to write a word; the same for two queues; they wait for each other");
    assert_eq!(on_its_way, [Some(false), Some(true), Some(false)]);
    assert!(stands[..3].iter().all(|n| (24..=26).contains(n)), "{stands:?}");
    assert_eq!(stands[3], 0, "another maker's card");
    assert_eq!((begun, not_known), ([0; 3], (None, 0)), "a list is begun, or that is not known");
    b.quiet();
}

/// Windows ends most cards that stand inside a list after a moment. One that is there after half a minute may wait for a word: which, and who has it to write.
#[test]
fn a_queue_that_stands_says_for_what() {
    let Some(b) = Bench::new() else { return };
    let words = [const { AtomicU64::new(0) }; 3];
    let at = words.each_ref().map(|w| w.as_ptr() as u64);
    let done: [Arc<Word>; 5] = Default::default();
    let gives = |which: usize, orders: Vec<Order>, n: u64| {
        b.s.go(which, orders);
        b.s.signal(which, &done[which], n);
    };
    // The first compute queue waits for a word nobody writes, the second for one that the first has in its line; the third is held up by what is no word; the
    // last waits for more than was written so far, by the processor.
    gives(1, vec![Order::Wait { address: at[0], value: 1 }, b.copy(true, 0, 1)], 1);
    gives(1, vec![Order::Write { address: at[1], value: 3 }], 2);
    gives(2, vec![Order::Wait { address: at[1], value: 3 }, b.copy(true, 0, 1)], 1);
    // SAFETY: a plain creation.
    let gate: ID3D12Fence = unsafe { b.gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    // SAFETY: a queue and a fence of the same device.
    unsafe { b.s.cards[3].queue.Wait(&gate, 1) }.unwrap();
    gives(3, vec![b.copy(true, 0, 1)], 1);
    // (It does not stand at a wait of the batch behind.)
    gives(3, vec![Order::Wait { address: at[0], value: 1 }, b.copy(true, 0, 1)], 2);
    b.s.told(at[2], 4);
    gives(4, vec![Order::Wait { address: at[2], value: 4 }, Order::Wait { address: at[2], value: 5 }, b.copy(true, 0, 1)], 1);
    // (Not given to anybody.)
    let open = b.s.open(false).unwrap();
    // (What the processor said is with the card a moment later.)
    for _ in 0..200 {
        if b.s.how_far().contains(" the card has 4 there") {
            break;
        }
        b.s.land();
        std::thread::sleep(Duration::from_millis(1));
    }
    let far = b.s.how_far();
    // A thread that stands with a lock in its hands holds nobody up.
    let locks = (lock(&b.s.cards[1].held), lock(&b.s.pairs), lock(&b.s.signals.all));
    let not_said = std::thread::scope(|s| s.spawn(|| b.s.how_far()).join().unwrap());
    drop(locks);
    // All of them go on, and nothing is left of it. (Before anything is judged: a queue that stands would hold the test's end up.)
    b.s.waste(open);
    b.s.told(at[0], 1);
    b.s.told(at[2], 5);
    // SAFETY: ours.
    unsafe { gate.Signal(1) }.unwrap();
    b.until("they are through", || [1, 2, 3, 4].map(|n: usize| done[n].now()) == [2, 1, 2, 1]);
    let after = b.s.how_far();

    let queues: Vec<&str> = far.split("; ").collect();
    let is = |n: usize, what: String| assert_eq!(queues.get(n).copied(), Some(&*what), "{far}");
    is(0, "the card is there, and its queues have come to signal 0 of 0".into());
    is(1, format!("0 of 2, at a wait or at a list in front of it: the word at {:#x} is to say 1, the card has 0 there, memory 0, and nobody was seen to write it", at[0]));
    is(2, format!("0 of 1, at a wait or at a list in front of it: the word at {:#x} is to say 3, the card has 0 there, memory 0, and compute queue 1 writes 3 there behind its signal 1", at[1]));
    is(3, "0 of 2, waits for no word of the game's: it is in a list, at the window's picture or a generated one, or waits for memory".into());
    is(4, format!("0 of 1, at a wait or at a list in front of it: the word at {:#x} is to say 5, the card has 4 there, memory 0, and nobody has written that yet, the last was 4 by the processor", at[2]));
    is(5, "lists begun and not given to a queue yet: 1".into());
    for said in ["0 of 2, for what it waits is not said: another thread has the books", "how many lists are given to no queue yet is not said", "memory 0, and who writes it is not said"] {
        assert!(not_said.contains(said), "{said}: {not_said}");
    }
    assert!(after.starts_with("the card is there, and its queues have come to signal 0 of 0; 2 of 2; 1 of 1; 2 of 2; 1 of 1; lists begun"), "{after}");
    b.quiet();
}

/// Once a card is lost every fence of it says that all is done. How far its queues were before is what our own thread saw last, and the report says how old that is.
/// (In a process of its own, for the device is taken away.)
#[test]
fn how_far_a_lost_card_was_is_known_from_the_last_look() {
    const CHILD: &str = "LEONIDA_NATIVE_TEST_LAST_LOOK";
    if std::env::var_os(CHILD).is_none() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", "render::submit::tests::how_far_a_lost_card_was_is_known_from_the_last_look", "--nocapture", "--test-threads=1"]);
        let ended = child.env(CHILD, "1").output().unwrap();
        let said = String::from_utf8_lossy(&ended.stdout);
        assert!(ended.status.success() && said.contains("said it all"), "{said} {}", String::from_utf8_lossy(&ended.stderr));
        return;
    }
    let Some(gpu) = Gpu::to_lose() else {
        println!("said it all");
        return;
    };
    let s = Arc::new(Submission::new(&gpu.device, gpu.queue.clone(), Mapper::new(&gpu.device).unwrap()).unwrap());
    let places = own_buffer(&gpu.device, 1024).unwrap();
    let b = Bench { gpu, s, places };
    let done = Arc::new(Word::default());
    let began = Instant::now();
    let first = stands(&b.s.mapper, &b.gpu.device, 3);
    // SAFETY: ours.
    unsafe { first.Signal(1) }.unwrap();
    b.s.mapper.settle();
    b.s.go(0, vec![b.copy(false, 0, 1)]);
    b.s.signal(0, &done, 1);
    b.until("the batch", || done.now() == 1);
    assert_eq!(b.s.before_the_loss(), "", "the card is there");
    let never = AtomicU64::new(0);
    // (Its lists wait for memory behind addresses as well, which the card does not get to.)
    let _gate = stands(&b.s.mapper, &b.gpu.device, 5);
    b.s.go(0, vec![Order::Wait { address: never.as_ptr() as u64, value: 4 }, b.copy(false, 0, 1)]);
    b.s.signal(0, &done, 2);
    // (That it is looked at again and again says nothing: while a word is waited for that nobody was seen to write that is every millisecond.)
    let quiet = Instant::now();
    while quiet.elapsed() < Duration::from_millis(60) {
        b.s.land();
        std::thread::sleep(Duration::from_millis(5));
    }
    take_away(&b.gpu.device);
    b.s.land();
    b.s.look_at_mappings();
    let seen = began.elapsed().as_millis();
    std::thread::sleep(Duration::from_millis(60));
    let said = b.s.before_the_loss();
    let ms: u128 = said.strip_prefix("; for the last ").and_then(|s| s.split(' ').next()?.parse().ok()).unwrap_or_else(|| panic!("{said}"));
    assert!((60..=seen).contains(&ms), "since the last signal came, and to when the loss was seen: {said}");
    let word = never.as_ptr() as u64;
    let rest = format!(
        " ms before the loss was seen no signal came: its queues had come to signal 1 of 2, and that batch has a wait: the word at {word:#x} is to say 4, memory has 0; 0 of 0; 0 \
         of 0; 0 of 0; 0 of 0 (Windows cuts all of them off at once: a list that is begun and not finished may only have been under way); memory behind addresses, as it was seen "
    );
    // (The last look was five milliseconds before the loss at the least, and the last signal long before that.)
    let (_, mapped) = said.split_once(&rest).unwrap_or_else(|| panic!("{said}"));
    let (looked, mapped) = mapped.split_once(" ms before: ").unwrap_or_else(|| panic!("{said}"));
    assert!((5..ms).contains(&looked.parse::<u128>().unwrap()), "{said}");
    assert_eq!(mapped, "there after 3 times, and a queue was told to wait until it is after 5 (that may have come since)");
    println!("said it all");
    // (Nothing of a device that is gone is given back in order.)
    std::process::exit(0);
}

/// Our own thread sleeps while the card stands, and that is when it counts: who watches for that looks how far the memory behind addresses is.
#[test]
fn how_far_memory_is_is_looked_at_while_nothing_comes() {
    let Some(b) = Bench::new() else { return };
    let gate = stands(&b.s.mapper, &b.gpu.device, 3);
    // SAFETY: ours.
    unsafe { gate.Signal(1) }.unwrap();
    b.s.mapper.settle();
    let before = b.s.mapper.before_the_loss();
    let s = b.s.clone();
    // (It ends with the process.)
    std::thread::spawn(move || super::super::standing::work(&s));
    let began = Instant::now();
    while b.s.mapper.before_the_loss() == before || b.s.looked.load(Relaxed) == 0 {
        assert!(began.elapsed() < Duration::from_secs(5), "nobody looked");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!([before, b.s.mapper.before_the_loss()], ["there after 0 times, and no queue waited for more", "there after 3 times, and no queue waited for more"]);
}

#[test]
fn queues_wait_for_each_others_words_whichever_comes_first() {
    let Some(b) = Bench::new() else { return };
    let words = [AtomicU64::new(0), AtomicU64::new(0)];
    let at = [words[0].as_ptr() as u64, words[1].as_ptr() as u64];
    b.put(&[7, 0, 0, 0]);
    // The one that waits is given to its queue first; and the third for a word of the second's.
    b.s.go(2, vec![Order::Wait { address: at[1], value: 3 }, b.copy(true, 2, 3)]);
    b.s.sent(2);
    b.s.go(1, vec![Order::Wait { address: at[0], value: 3 }, b.copy(true, 1, 2), Order::Write { address: at[1], value: 3 }]);
    b.s.sent(1);
    // (Their batches end before what they wait for is given to anybody.)
    let done: [Arc<Word>; 3] = Default::default();
    b.s.signal(1, &done[1], 12);
    b.s.signal(2, &done[2], 13);
    std::thread::sleep(Duration::from_millis(20));
    b.s.land();
    assert_eq!(words[1].load(Relaxed), 0, "it ran before what it waits for");
    assert!(done.iter().all(|d| d.now() == 0), "a batch is through that has not begun");
    b.s.go(0, vec![b.copy(false, 0, 1), Order::Write { address: at[0], value: 3 }, Order::Note { address: at[0] + 4, value: 9 }]);
    b.s.signal(0, &done[0], 11);
    b.until("the queues are not through", || done.iter().map(|d| d.now()).eq([11, 12, 13]));
    assert_eq!(b.has(4), [7; 4]);
    assert_eq!(words.each_ref().map(|w| w.load(Relaxed)), [3 | 9 << 32, 3], "what the processor finds in memory");
    // (Two were waited for before anybody was seen to write them; nothing is left of that.)
    let s = &b.s.signals;
    assert_eq!([&s.waits, &s.writes, &s.strange, &s.fell, &s.gone].map(|c| c.load(Relaxed)), [2, 2, 2, 0, 0]);
    b.until("words are late for ever", || !s.any_late());
    // Everything of a batch goes out in as few calls as its waits and writes allow.
    let before = b.s.counts.calls[0].load(Relaxed);
    b.s.go(0, vec![b.copy(false, 0, 1), b.copy(false, 1, 2)]);
    b.s.go(0, vec![b.copy(false, 2, 3), Order::Write { address: at[0], value: 4 }, b.copy(false, 0, 1)]);
    b.s.sent(0);
    assert_eq!(b.s.counts.calls[0].load(Relaxed), before + 2);
    b.s.signal(0, &done[0], 12);
    b.until("the second batch", || done[0].now() == 12);
    assert_eq!(words[0].load(Relaxed), 4 , "the whole word is written");
    b.quiet();
}

/// A word the card writes is in memory as soon as the card has come to it: nobody looks for it again and again until then, and no batch has to end.
#[test]
fn a_word_the_card_writes_wakes_who_follows_it() {
    let Some(b) = Bench::new() else { return };
    let s = b.s.clone();
    // (It ends with the process.)
    std::thread::spawn(move || s.work());
    let words = [const { AtomicU64::new(0) }; 2];
    let at = words.each_ref().map(|w| w.as_ptr() as u64);
    let signals = &b.s.signals;
    let comes = |what: &str, f: &dyn Fn() -> bool| {
        let began = Instant::now();
        while !f() {
            assert!(began.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_micros(200));
        }
    };
    // SAFETY: a plain creation.
    let gate: ID3D12Fence = unsafe { b.gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    // SAFETY: a queue and a fence of the same device.
    unsafe { b.s.cards[1].queue.Wait(&gate, 1) }.unwrap();
    b.s.go(1, vec![Order::Write { address: at[0], value: 3 }, Order::Write { address: at[0], value: 4 }]);
    std::thread::sleep(Duration::from_millis(20));
    assert!(signals.any_late() && !signals.looks() && words[0].load(Relaxed) == 0);
    // SAFETY: a plain call.
    unsafe { gate.Signal(1) }.unwrap();
    comes("the word is not in memory", &|| words[0].load(Acquire) == 4 && !signals.any_late());
    // One nobody is seen to write is looked at, also beside one the card writes.
    b.s.go(2, vec![Order::Wait { address: at[1], value: 1 }]);
    assert!(signals.looks());
    words[1].store(1, Release);
    comes("the other word was not looked at", &|| !signals.any_late() && !signals.looks());
    // Where Windows would not wake us all are looked at.
    signals.deaf.store(true, Relaxed);
    b.s.go(1, vec![Order::Write { address: at[0], value: 5 }]);
    comes("the word was not looked at", &|| words[0].load(Acquire) == 5 && !signals.any_late());
    b.quiet();
}

/// A word can say enough already though nobody was seen to write it: then our thread has the wait go on. So it has to where the queue that waits writes the same word
/// behind that, before our thread has looked.
#[test]
fn a_queue_that_writes_what_it_waited_for_goes_on() {
    let Some(b) = Bench::new() else { return };
    let word = AtomicU64::new(5);
    let at = word.as_ptr() as u64;
    let done = Arc::new(Word::default());
    b.s.go(0, vec![Order::Wait { address: at, value: 5 }, b.copy(false, 0, 1), Order::Write { address: at, value: 6 }]);
    b.s.signal(0, &done, 1);
    let began = Instant::now();
    while done.now() != 1 && began.elapsed() < Duration::from_secs(2) {
        b.s.land();
        std::thread::sleep(Duration::from_millis(1));
    }
    let (came, far) = (done.now() == 1, b.s.how_far());
    // (Before anything is judged: a queue that stands would hold the test's end up.)
    let fence = lock(&b.s.signals.all)[&at].fence.clone();
    if !came {
        // SAFETY: a fence of ours.
        unsafe { fence.Signal(5) }.unwrap();
    }
    b.until("the batch", || done.now() == 1);
    b.until("the word in memory", || word.load(Acquire) == 6);
    assert!(came, "{far}");
    b.quiet();
}

/// A wait that is over does not end a call: what is behind it goes out with what is in front.
#[test]
fn a_wait_for_what_is_there_is_none() {
    let Some(b) = Bench::new() else { return };
    b.put(&[5, 0, 0]);
    let (word, done) = (AtomicU64::new(0), Arc::new(Word::default()));
    let address = word.as_ptr() as u64;
    let calls = || b.s.counts.calls[0].load(Relaxed);
    let round = |value: u64, n: u64| {
        let before = calls();
        b.s.go(0, vec![b.copy(false, 0, 1), Order::Wait { address, value }, b.copy(false, 1, 2)]);
        b.s.signal(0, &done, n);
        b.until("the batch", || done.now() == n);
        calls() - before
    };
    let card_has = |value: u64| {
        // SAFETY: a plain query.
        b.until("the card has the word", || unsafe { lock(&b.s.signals.all)[&address].fence.GetCompletedValue() } == value);
    };
    b.s.told(address, 7);
    card_has(7);
    assert_eq!((round(7, 1), round(3, 2), b.has(3)), (1, 1, vec![5; 3]));
    assert_eq!(b.s.signals.there.load(Relaxed), 2);
    // One that is not there yet is waited for, and so is one that fell once: what is on its way to the card may be less.
    let before = calls();
    b.s.go(0, vec![b.copy(false, 0, 1), Order::Wait { address, value: 8 }, b.copy(false, 1, 2)]);
    b.s.signal(0, &done, 3);
    assert_eq!((calls() - before, done.now()), (2, 2));
    b.s.told(address, 8);
    b.until("the word was told", || done.now() == 3);
    b.s.told(address, 1);
    card_has(1);
    assert_eq!(round(1, 4), 2);
    assert_eq!(b.s.signals.there.load(Relaxed), 2);
    b.quiet();
}

#[test]
fn a_queue_waits_for_what_the_processor_writes() {
    for which in [0, 3] {
        for_the_processor(which);
    }
}

fn for_the_processor(which: usize) {
    let Some(b) = Bench::new() else { return };
    let words = [AtomicU64::new(0), AtomicU64::new(0)];
    let at = words.each_ref().map(|w| w.as_ptr() as u64);
    b.put(&[5, 0]);
    let done: Arc<Word> = Arc::default();
    let waits = |address: u64, value| {
        b.s.go(which, vec![Order::Wait { address, value }, b.copy(which != 0, 0, 1)]);
        b.s.signal(which, &done, value);
        std::thread::sleep(Duration::from_millis(20));
        b.s.land();
        assert_ne!(done.now(), value, "it did not wait");
    };
    // We are told of the first word.
    waits(at[0], 1);
    words[0].store(1, Release);
    b.s.told(at[0], 1);
    b.until("the word was told", || done.now() == 1);
    waits(at[0], 2);
    b.s.told(at[0], 2);
    b.until("the word was told again", || done.now() == 2);
    // Of the second nobody says anything: it is looked at.
    waits(at[1], 3);
    assert!(b.s.signals.any_late());
    words[1].store(4, Release);
    b.until("the word was looked at", || done.now() == 3);
    assert_eq!(b.has(2), [5, 5]);
    // One that was reached long ago holds nobody up.
    b.s.go(which, vec![Order::Wait { address: at[1], value: 4 }, b.copy(which != 0, 0, 1)]);
    b.s.signal(which, &done, 4);
    b.until("a word that was there", || done.now() == 4);
    b.quiet();
}

/// Without Resizable BAR the frames' data may be on their way to the card when such a word is seen: the queue goes on behind them.
#[test]
fn a_word_nobody_says_comes_behind_the_frames_data() {
    const FRAMES: u64 = 3 << 34;
    const LEN: u64 = 64 << 16;
    let Some(gpu) = Gpu::alone() else { return };
    let mut space = super::super::space::Space::by_copies(&gpu.device).expect("the space");
    space.frames_on_card = true;
    let own = space.arena(FRAMES, LEN, 1 << 16, 1 << 16).expect("the arena");
    let s = Arc::new(Submission::new(&gpu.device, gpu.queue.clone(), space.mapper().clone()).unwrap());
    let places = own_buffer(&gpu.device, 1024).unwrap();
    let b = Bench { gpu, s, places };
    let word = AtomicU64::new(0);
    let done: Arc<Word> = Arc::default();
    for turn in 1..20u32 {
        let at = (1 << 16) + 4096 * u64::from(turn);
        let (window, place) = space.place(FRAMES + at).expect("a window");
        b.s.go(0, vec![Order::Wait { address: word.as_ptr() as u64, value: turn.into() }, b.copy_of(false, window, place, 1)]);
        b.s.signal(0, &done, turn.into());
        // SAFETY: inside the block, which is mapped for good.
        unsafe {
            ((own as u64 + at) as *mut u32).write_volatile(turn);
            assert!(space.written_back((own as u64 + at) as usize, 4));
        }
        word.store(turn.into(), Release);
        b.until("the word was looked at", || done.now() == u64::from(turn));
        assert_eq!(b.has(2)[1], turn);
    }
    b.quiet();
}

/// The word goes on while the data of what it said before are still on their way: the queue hears of each value behind its own data only.
#[test]
fn a_word_nobody_says_that_goes_on_is_not_heard_ahead_of_its_data() {
    const FRAMES: u64 = 3 << 34;
    let Some(gpu) = Gpu::alone() else { return };
    let mut space = super::super::space::Space::by_copies(&gpu.device).expect("the space");
    space.frames_on_card = true;
    let own = space.arena(FRAMES, 64 << 16, 1 << 16, 1 << 16).expect("the arena") as u64;
    let s = Arc::new(Submission::new(&gpu.device, gpu.queue.clone(), space.mapper().clone()).unwrap());
    let places = own_buffer(&gpu.device, 1024).unwrap();
    let b = Bench { gpu, s, places };
    let copies = space.mapper().copies_queue().expect("copies").clone();
    // SAFETY: a plain creation.
    let gate: ID3D12Fence = unsafe { b.gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    let (word, done) = (AtomicU64::new(0), Arc::<Word>::default());
    let at = |n: u64| (1 << 16) + 4096 * n;
    for n in [1, 2] {
        let (window, place) = space.place(FRAMES + at(n)).expect("a window");
        b.s.go(0, vec![Order::Wait { address: word.as_ptr() as u64, value: n }, b.copy_of(false, window, place, n)]);
        b.s.signal(0, &done, n);
    }
    let say = |n: u64| {
        // SAFETY: inside the block, which is mapped for good.
        unsafe {
            ((own + at(n)) as *mut u32).write_volatile(70 + n as u32);
            assert!(space.written_back((own + at(n)) as usize, 4));
        }
        word.store(n, Release);
    };
    let still = |n: u64| {
        for _ in 0..100 {
            b.s.land();
            std::thread::sleep(Duration::from_micros(200));
        }
        assert_eq!(done.now(), n, "a queue went on ahead of what was written for it");
    };
    // SAFETY: a queue and a fence of the same device, here and below.
    unsafe { copies.Wait(&gate, 1) }.unwrap();
    say(1);
    still(0);
    unsafe { copies.Wait(&gate, 2) }.unwrap();
    say(2);
    unsafe { gate.Signal(1) }.unwrap();
    b.until("the first", || done.now() == 1);
    still(1);
    // It was seen to be there, and falls while the copies are on their way: the queue goes on all the same.
    word.store(0, Release);
    still(1);
    unsafe { gate.Signal(2) }.unwrap();
    b.until("the second", || done.now() == 2);
    assert_eq!(b.has(3)[1..], [71, 72]);
    b.quiet();
}

/// What became of waits for words nobody was seen to write stands in the log: without it no player's log tells whether a queue ever waits for a word it writes itself, or what
/// lets the others go on. (No two of these numbers are the same here, or one could be counted for another.)
#[test]
fn the_log_says_what_became_of_waits_for_words_nobody_was_seen_to_write() {
    let Some(b) = Bench::new() else { return };
    let words = [0, 0, 5, 5, 5, 0, 4, 4, 4, 4].map(AtomicU64::new);
    let at = words.each_ref().map(|w| w.as_ptr() as u64);
    let done: [Arc<Word>; 5] = Default::default();
    let gives = |which: usize, orders: Vec<Order>| {
        b.s.go(which, orders);
        b.s.signal(which, &done[which], 1);
    };
    let waits = |n: usize, value| Order::Wait { address: at[n], value };
    let writes = |n: usize, value| Order::Write { address: at[n], value };
    // Two are there later, and nobody says so.
    gives(0, vec![waits(0, 1), waits(1, 1)]);
    // One the queue writes that waits, two another queue, and all three say enough by then. One more another queue writes as it does not.
    gives(1, vec![waits(2, 5), writes(2, 6)]);
    gives(2, vec![waits(3, 5), waits(4, 5), waits(5, 3)]);
    gives(4, vec![writes(3, 6), writes(4, 6), writes(5, 3)]);
    // Four the queue writes that waits, and they say less: it stands, as it did before.
    gives(3, (6..10).flat_map(|n| [waits(n, 5), writes(n, 6)]).collect());
    words[..2].iter().for_each(|w| w.store(1, Release));
    let began = Instant::now();
    while [0, 1, 2, 4].iter().any(|&n| done[n].now() != 1) && began.elapsed() < Duration::from_secs(2) {
        b.s.land();
        std::thread::sleep(Duration::from_millis(1));
    }
    let came = done.each_ref().map(|d| d.now());
    // (Before anything is judged, as above. Only where a queue stands: behind its write the word would fall by this.)
    for (_, n) in [(1, 2), (3, 6), (3, 7), (3, 8), (3, 9)].into_iter().filter(|&(queue, _)| came[queue] == 0) {
        // SAFETY: a fence of ours.
        unsafe { lock(&b.s.signals.all)[&at[n]].fence.Signal(5) }.unwrap();
    }
    b.until("all queues", || done.iter().all(|d| d.now() == 1));
    let line = b.s.signals.line();
    let told = "; 10 waits for one nobody was seen to write (2 went on by what memory said, 3 by what it said as the word was first written, 1 of those on the queue that writes it, 4 waited on \
                the queue that writes it for more than memory said), 0 writes";
    assert!(came == [1, 1, 1, 0, 1] && line.contains(told), "{came:?}: {line}");
    b.quiet();
}

/// A wait may be over and still be looked for, where the copies in front of it are not through: another wait for the same word had fewer in front, and brought the card's word so
/// far. As the word is written then, no queue stands for that, also not the one that writes, and the log does not say so.
#[test]
fn a_wait_that_is_over_is_not_told_of_as_one_that_stood() {
    const FRAMES: u64 = 3 << 34;
    let Some(gpu) = Gpu::alone() else { return };
    let mut space = super::super::space::Space::by_copies(&gpu.device).expect("the space");
    space.frames_on_card = true;
    let own = space.arena(FRAMES, 64 << 16, 1 << 16, 1 << 16).expect("the arena") as u64;
    let s = Arc::new(Submission::new(&gpu.device, gpu.queue.clone(), space.mapper().clone()).unwrap());
    let places = own_buffer(&gpu.device, 1024).unwrap();
    let b = Bench { gpu, s, places };
    let copies = space.mapper().copies_queue().expect("copies").clone();
    // SAFETY: a plain creation.
    let gate: ID3D12Fence = unsafe { b.gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    let (word, done) = (AtomicU64::new(7), <[Arc<Word>; 2]>::default());
    let address = word.as_ptr() as u64;
    // Each wait is looked at with one copy more on its way than the one before, and the copies go one at a time.
    for (queue, n) in [(0, 1u64), (1, 2)] {
        // SAFETY: a queue and a fence of the same device; inside the block, which is mapped for good.
        unsafe {
            copies.Wait(&gate, n).unwrap();
            let at = own + (1 << 16) + 4096 * n;
            (at as *mut u32).write_volatile(70 + n as u32);
            assert!(space.written_back(at as usize, 4));
        }
        b.s.go(queue, vec![Order::Wait { address, value: 4 + n }]);
        b.s.signal(queue, &done[queue], 1);
        b.s.land();
    }
    assert!(done.iter().all(|d| d.now() == 0), "the copies are not through");
    // SAFETY: a fence of ours, here and below.
    unsafe { gate.Signal(1) }.unwrap();
    b.until("both queues, by the first wait's copies", || done.iter().all(|d| d.now() == 1));
    let still = lock(&b.s.signals.late).iter().filter(|l| !l.by_card).count();
    b.s.go(1, vec![Order::Write { address, value: 8 }]);
    b.s.signal(1, &done[1], 2);
    unsafe { gate.Signal(2) }.unwrap();
    b.until("the write", || done[1].now() == 2);
    let line = b.s.signals.line();
    let told = "; 2 waits for one nobody was seen to write (2 went on by what memory said, 0 by what it said as the word was first written, 0 of those on the queue that writes it, 0 waited on \
                the queue that writes it for more than memory said), 0 writes";
    assert!(still == 1 && line.contains(told), "{still}: {line}");
    b.quiet();
}

/// What was there is told before a queue writes, and not what it writes: who waits for that stands until it is written.
#[test]
fn what_a_queue_is_to_write_is_not_said_ahead() {
    let Some(b) = Bench::new() else { return };
    let word = AtomicU64::new(5);
    let address = word.as_ptr() as u64;
    let done: [Arc<Word>; 3] = Default::default();
    // SAFETY: a plain creation.
    let gate: ID3D12Fence = unsafe { b.gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    for (queue, value) in [(1, 5), (2, 6)] {
        b.s.go(queue, vec![Order::Wait { address, value }]);
        b.s.signal(queue, &done[queue], 1);
    }
    // SAFETY: a queue and a fence of the same device, here and below.
    unsafe { b.s.cards[0].queue.Wait(&gate, 1) }.unwrap();
    b.s.go(0, vec![Order::Write { address, value: 6 }]);
    b.s.signal(0, &done[0], 1);
    for _ in 0..100 {
        b.s.land();
        std::thread::sleep(Duration::from_micros(200));
    }
    let (early, said) = (done.each_ref().map(|d| d.now()), word.load(Acquire));
    unsafe { gate.Signal(1) }.unwrap();
    b.until("all three queues", || done.iter().all(|d| d.now() == 1));
    assert_eq!((early, said), ([0, 1, 0], 5));
    b.quiet();
}

/// Where memory says more than a queue is to write, the word falls by that write: a wait behind it is handed to the card and not left out. (Whether the card holds the queue for it is
/// not asked here. While the fence still says more it does not.)
#[test]
fn a_word_that_falls_by_a_queues_first_write_is_waited_for() {
    let Some(b) = Bench::new() else { return };
    let (word, done) = (AtomicU64::new(9), Arc::new(Word::default()));
    let address = word.as_ptr() as u64;
    // SAFETY: a plain creation.
    let gate: ID3D12Fence = unsafe { b.gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    // SAFETY: a queue and a fence of the same device, here and below.
    unsafe { b.s.cards[0].queue.Wait(&gate, 1) }.unwrap();
    b.s.go(0, vec![Order::Wait { address, value: 5 }, Order::Write { address, value: 6 }, Order::Wait { address, value: 7 }]);
    b.s.signal(0, &done, 1);
    let signals = &b.s.signals;
    let skipped = signals.there.load(Relaxed);
    let fence = lock(&signals.all)[&address].fence.clone();
    unsafe { gate.Signal(1) }.unwrap();
    // (Nothing is judged before the batch is through: a queue that stands would hold the test's end up.)
    let comes = |f: &dyn Fn() -> bool| {
        let began = Instant::now();
        while !f() && began.elapsed() < Duration::from_secs(2) {
            b.s.land();
            std::thread::sleep(Duration::from_millis(1));
        }
        f()
    };
    // SAFETY: a plain query.
    comes(&|| unsafe { fence.GetCompletedValue() } == 6);
    word.store(7, Release);
    b.s.told(address, 7);
    let came = comes(&|| done.now() == 1);
    b.until("the batch", || {
        if done.now() != 1 {
            // SAFETY: a fence of ours.
            unsafe { fence.Signal(7) }.unwrap();
        }
        done.now() == 1
    });
    assert_eq!((came, skipped, signals.fell.load(Relaxed)), (true, 0, 1));
    b.quiet();
}

/// Our thread has looked, so the fence has what memory said, and nobody waits any more. The first write says less: the word fell all the same, and a wait behind that is not left out.
#[test]
fn a_word_that_falls_after_our_thread_has_looked_counts_as_one_that_fell() {
    let Some(b) = Bench::new() else { return };
    let (word, done) = (AtomicU64::new(9), Arc::new(Word::default()));
    let address = word.as_ptr() as u64;
    // SAFETY: a plain creation.
    let gate: ID3D12Fence = unsafe { b.gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    b.s.go(0, vec![Order::Wait { address, value: 5 }]);
    b.s.signal(0, &done, 1);
    b.until("the wait, by the look", || done.now() == 1);
    // SAFETY: a queue and a fence of the same device.
    unsafe { b.s.cards[0].queue.Wait(&gate, 1) }.unwrap();
    b.s.go(0, vec![Order::Write { address, value: 6 }, Order::Wait { address, value: 7 }]);
    b.s.signal(0, &done, 2);
    let seen = (b.s.signals.there.load(Relaxed), b.s.signals.fell.load(Relaxed));
    let fence = lock(&b.s.signals.all)[&address].fence.clone();
    // SAFETY: a fence of ours.
    unsafe { gate.Signal(1) }.unwrap();
    // (The fence and not memory: that may have the 6 ahead of the queue.)
    // SAFETY: a plain query.
    b.until("the write", || unsafe { fence.GetCompletedValue() } == 6);
    // (Nothing is judged before the batch is through, whether the card held the queue or not.)
    b.s.told(address, 7);
    b.until("the batch", || done.now() == 2);
    assert_eq!(seen, (0, 1), "(waits left out, falls counted)");
    b.quiet();
}

/// Each of two queues waits for what the other writes behind its own wait, and memory says enough of both words already. (The number of the queue that writes does not tell of it.)
#[test]
fn two_queues_that_wait_for_each_others_words_go_on() {
    let Some(b) = Bench::new() else { return };
    let words = [5, 5].map(AtomicU64::new);
    let at = words.each_ref().map(|w| w.as_ptr() as u64);
    let done: [Arc<Word>; 2] = Default::default();
    for (which, other) in [(0, 1), (1, 0)] {
        b.s.go(which, vec![Order::Wait { address: at[which], value: 5 }, Order::Write { address: at[other], value: 6 }]);
        b.s.signal(which, &done[which], 1);
    }
    let began = Instant::now();
    while done.iter().any(|d| d.now() != 1) && began.elapsed() < Duration::from_secs(2) {
        b.s.land();
        std::thread::sleep(Duration::from_millis(1));
    }
    let (came, far) = (done.iter().all(|d| d.now() == 1), b.s.how_far());
    let told = [&b.s.signals.strange, &b.s.signals.already, &b.s.signals.own].map(|n| n.load(Relaxed));
    // (Before anything is judged, as above.)
    for address in at.iter().filter(|_| !came) {
        // SAFETY: a fence of ours.
        unsafe { lock(&b.s.signals.all)[address].fence.Signal(5) }.unwrap();
    }
    b.until("both queues", || done.iter().all(|d| d.now() == 1));
    b.until("both words in memory", || words.iter().all(|w| w.load(Acquire) == 6));
    assert!(came, "{far}");
    assert_eq!(told, [1, 1, 0]);
    b.quiet();
}

/// The engine's processor may be the first that is seen to write such a word. So it is in our logs with the engine's compute queue off.
#[test]
fn a_queue_goes_on_as_the_processor_says_what_was_there() {
    let Some(b) = Bench::new() else { return };
    let (word, done) = (AtomicU64::new(5), Arc::new(Word::default()));
    let address = word.as_ptr() as u64;
    b.s.go(0, vec![Order::Wait { address, value: 5 }, b.copy(false, 0, 1)]);
    b.s.signal(0, &done, 1);
    b.s.told(address, 5);
    b.until("the batch", || done.now() == 1);
    let signals = &b.s.signals;
    // SAFETY: a plain query.
    assert_eq!((unsafe { lock(&signals.all)[&address].fence.GetCompletedValue() }, signals.fell.load(Relaxed)), (5, 0));
    b.quiet();
}

/// The same where the data are on their way still as other queues write the word: those wait for them too, or the word would fall behind what they wrote. Whether the
/// word was looked at before that, and has fallen since, makes no difference.
#[test]
fn a_word_that_was_there_comes_behind_its_data_and_before_what_a_queue_writes() {
    const FRAMES: u64 = 3 << 34;
    let Some(gpu) = Gpu::alone() else { return };
    let mut space = super::super::space::Space::by_copies(&gpu.device).expect("the space");
    space.frames_on_card = true;
    let own = space.arena(FRAMES, 64 << 16, 1 << 16, 1 << 16).expect("the arena") as u64;
    let s = Arc::new(Submission::new(&gpu.device, gpu.queue.clone(), space.mapper().clone()).unwrap());
    let places = own_buffer(&gpu.device, 1024).unwrap();
    let b = Bench { gpu, s, places };
    let copies = space.mapper().copies_queue().expect("copies").clone();
    // SAFETY: a plain creation.
    let gate: ID3D12Fence = unsafe { b.gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    let words = [const { AtomicU64::new(0) }; 2];
    let done: [Arc<Word>; 3] = Default::default();
    for (n, word) in (1u64..).zip(&words) {
        let (at, address) = ((1 << 16) + 4096 * n, word.as_ptr() as u64);
        let (window, place) = space.place(FRAMES + at).expect("a window");
        // (Before the data are written: lists that are given later wait for those by themselves.)
        b.s.go(0, vec![Order::Wait { address, value: 5 }, b.copy_of(false, window, place, n)]);
        b.s.signal(0, &done[0], n);
        // SAFETY: a queue and a fence of the same device; inside the block, which is mapped for good.
        unsafe {
            copies.Wait(&gate, n).unwrap();
            ((own + at) as *mut u32).write_volatile(70 + n as u32);
            assert!(space.written_back((own + at) as usize, 4));
        }
        word.store(5, Release);
        if n == 2 {
            b.s.land();
            word.store(0, Release);
        }
        for queue in [1, 2] {
            b.s.go(queue, vec![Order::Write { address, value: 6 }]);
            b.s.signal(queue, &done[queue], n);
        }
        for _ in 0..100 {
            b.s.land();
            std::thread::sleep(Duration::from_micros(200));
        }
        let early = done.each_ref().map(|d| d.now());
        // SAFETY: as above.
        unsafe { gate.Signal(n) }.unwrap();
        let mapper = &b.s.mapper;
        b.until("the copies and all three queues", || mapper.is_there(mapper.copies_sent()) && done.iter().all(|d| d.now() == n));
        // SAFETY: a plain query.
        let stays = unsafe { lock(&b.s.signals.all)[&address].fence.GetCompletedValue() };
        assert_eq!((early, stays), ([n - 1; 3], 6), "word {n}: no queue goes on ahead of what was written for it, and the word does not fall");
        b.until("the word in memory", || word.load(Acquire) == 6);
    }
    assert_eq!(b.has(3)[1..], [71, 72]);
    b.quiet();
}

/// The engine's words lie in a heap of more than a gigabyte. (Asked what is at such an address, Windows walks to the heap's end: a frame took
/// 110 ms instead of 20, two for every word.)
#[test]
fn a_word_in_a_large_heap_is_looked_at_in_no_time() {
    use windows::Win32::System::Memory::*;
    const BYTES: usize = 256 << 20;
    let Some(b) = Bench::new() else { return };
    // SAFETY: memory of our own, given back below; a word in it.
    let word = unsafe {
        let heap = VirtualAlloc(None, BYTES, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        assert!(!heap.is_null());
        for page in (0..BYTES).step_by(4096) {
            heap.cast::<u8>().add(page).write(1);
        }
        heap.cast::<u64>().write(0);
        AtomicU64::from_ptr(heap.cast())
    };
    let done: Arc<Word> = Arc::default();
    b.put(&[4, 0]);
    // For one that waits, and for one that the card wrote.
    b.s.go(0, vec![Order::Wait { address: word.as_ptr() as u64, value: 1 }, b.copy(false, 0, 1)]);
    b.s.signal(0, &done, 1);
    let best = |f: &dyn Fn()| {
        let took = |_| {
            let began = Instant::now();
            f();
            began.elapsed()
        };
        (0..20).map(took).min().unwrap()
    };
    let looks = best(&|| _ = b.s.land());
    assert!(looks < Duration::from_micros(150), "{looks:?} for a look at a word");
    word.store(1, Release);
    b.until("the word was looked at", || done.now() == 1);
    b.s.go(0, vec![Order::Write { address: word.as_ptr() as u64, value: 2 }]);
    b.s.signal(0, &done, 2);
    b.until("a batch that writes", || done.now() == 2);
    assert_eq!(word.load(Relaxed), 2);
    b.quiet();
    // SAFETY: nobody looks there any more.
    unsafe { VirtualFree(word.as_ptr().cast(), 0, MEM_RELEASE).unwrap() };
}

#[test]
fn lists_are_used_again_when_their_batch_is_through() {
    let Some(b) = Bench::new() else { return };
    let done: Arc<Word> = Arc::default();
    b.put(&[1, 2, 3]);
    for round in 1..=4 {
        b.s.go(0, (0..3).map(|_| b.copy(false, 0, 1)).collect());
        b.s.signal(0, &done, round);
        b.until("a round", || done.now() == round);
    }
    assert_eq!(lock(&b.s.pairs).len(), 3, "the lists of the first round do for all");
    // A list for dispatches does not go to the queue for graphics; one that is not to run is free again at once.
    b.s.go(0, vec![b.copy(true, 0, 1)]);
    b.s.forgotten(vec![b.copy(false, 0, 1), Order::Write { address: 0, value: 1 }]);
    b.s.waste(match b.copy(false, 0, 1) {
        Order::Run(o) => o,
        _ => unreachable!(),
    });
    // And one for a list of the engine's that is none of ours.
    let nobody = 5usize;
    match b.copy(false, 0, 1) {
        Order::Run(o) => b.s.send(o, std::ptr::from_ref(&nobody) as usize),
        _ => unreachable!(),
    }
    let c = &b.s.counts;
    assert_eq!([&c.wrong, &c.stale, &c.nowhere].map(|c| c.load(Relaxed)), [1, 1, 1]);
    assert_eq!(b.s.free.each_ref().map(|f| lock(f).len()), [3, 1]);
    assert!(b.s.line().contains("12+0+0+0+0 run in 4+0+0+0+0 calls"), "{}", b.s.line());
    b.quiet();
}

#[test]
fn who_sleeps_on_a_word_is_woken() {
    let waits = || super::WAITS.iter().map(|n| n.load(Relaxed)).collect::<Vec<_>>();
    // (On a busy PC a thread may come to its word only when that is reached already, and does not sleep, or look by itself before it hears our call: another
    // one, then. One of them is woken by the call.)
    let slept = (0..30).find_map(|_| {
        let word: Arc<Word> = Arc::default();
        // (It counts in 56 bits: this is one before the count begins anew.)
        word.reached((1 << 56) - 1);
        let before = waits();
        word.wait((1 << 56) - 3);
        let (says, hears) = std::sync::mpsc::channel();
        let sleeper = {
            let word = word.clone();
            std::thread::spawn(move || {
                says.send(()).unwrap();
                word.wait(1);
                Instant::now()
            })
        };
        // (Its sleep is counted from when it is there, and by who wakes it: a thread may begin some milliseconds late, too.)
        hears.recv().unwrap();
        let began = Instant::now();
        // (Not so long that it looks by itself.)
        std::thread::sleep(Duration::from_millis(10));
        word.reached(1 << 56);
        std::thread::sleep(Duration::from_millis(5));
        let last = Instant::now();
        word.reached(1 << 56 | 1);
        let woke = sleeper.join().unwrap();
        let new: Vec<_> = waits().iter().zip(before).map(|(a, b)| a - b).collect();
        assert!(new[0] >= 1 && new.iter().sum::<u64>() == 2, "{new:?}");
        assert!(new[2] + new[3] == 0 || woke >= last, "it slept until {:?} only, and its word was reached after {:?}", woke - began, last - began);
        (new[2] == 1).then(|| woke - began)
    });
    let slept = slept.expect("one that is woken");
    // (How long it takes until a thread that was woken runs is Windows' affair: a second was not enough where 56 of them waited for a processor.)
    assert!(slept < Duration::from_secs(20), "{slept:?}");
}

/// What lists use may go when none is begun that the card is not through with, and none is begun meanwhile.
#[test]
fn nothing_is_recorded_or_runs_while_something_goes() {
    let Some(b) = Bench::new() else { return };
    let still = |f: &mut dyn FnMut()| {
        let (began, mut ran) = (Instant::now(), 0);
        let how = b.s.still(&mut || {
            ran += 1;
            f();
        });
        assert_eq!(ran, usize::from(how.is_ok()));
        (how, began.elapsed())
    };
    b.put(&[7, 0]);
    assert_eq!(still(&mut || {}).0, Ok(()));
    // Not sent yet: another thread may be about to, but nobody waits for that for long.
    let list = b.copy(false, 0, 1);
    let (how, took) = still(&mut || {});
    assert!(how == Err([1, 0]) && (UNSENT..THROUGH / 2).contains(&took), "{how:?} {took:?}");
    // Sent, and behind a word that somebody writes in a while.
    let word = Box::leak(Box::new(AtomicU64::new(0)));
    let done: Arc<Word> = Arc::default();
    b.s.go(0, vec![Order::Wait { address: word.as_ptr() as u64, value: 1 }, list]);
    b.s.signal(0, &done, 1);
    let s = b.s.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        word.store(1, Relaxed);
        s.told(word.as_ptr() as u64, 1);
        // (What the thread that follows the queues does.)
        while done.now() == 0 {
            s.land();
        }
    });
    // Who wants to begin one meanwhile has to wait.
    let (s, asks, has) = (b.s.clone(), Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let theirs = (asks.clone(), has.clone());
    let mut other = None;
    let (how, took) = still(&mut || {
        let (s, (asks, has)) = (s.clone(), theirs.clone());
        other = Some(std::thread::spawn(move || {
            asks.store(1, Release);
            let open = s.open(false).unwrap();
            has.store(1, Release);
            open
        }));
        while theirs.0.load(Acquire) == 0 {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(theirs.1.load(Acquire), 0, "a list was begun");
    });
    assert!(how == Ok(()) && took >= Duration::from_millis(40), "it was not through: {how:?} {took:?}");
    writer.join().unwrap();
    assert_eq!(b.has(2), [7, 7]);
    let open = other.expect("it ran").join().unwrap();
    assert_eq!((asks.load(Acquire), has.load(Acquire)), (1, 1));
    // That one counts from now on, until it is clear that it will not run.
    assert_eq!(still(&mut || {}).0, Err([1, 0]));
    b.s.waste(open);
    assert_eq!(still(&mut || {}).0, Ok(()));
    b.quiet();
}

/// Something a list may have in it goes when the card is through with all that were begun before that was taken away.
#[test]
fn it_is_known_when_all_lists_of_a_time_are_through() {
    let Some(b) = Bench::new() else { return };
    b.put(&[7, 0]);
    let early = Instant::now();
    let list = b.copy(false, 0, 1);
    let then = Instant::now();
    assert!(b.s.through(early) && !b.s.through(then));
    let done: Arc<Word> = Arc::default();
    b.s.go(0, vec![list]);
    b.s.signal(0, &done, 1);
    while done.now() == 0 {
        b.s.land();
    }
    assert!(b.s.through(then) && b.has(2) == [7, 7]);
    // Another in the same memory is another.
    let open = b.s.open(false).unwrap();
    assert!(open.number == 0 && b.s.through(then) && !b.s.through(Instant::now()));
    b.s.waste(open);
    assert!(b.s.through(Instant::now()));
    b.quiet();
}

/// With the thread that follows them.
#[test]
fn a_thread_follows_the_queues() {
    let Some(b) = Bench::new() else { return };
    let s = b.s.clone();
    // (It goes on until the test's process ends.)
    std::thread::spawn(move || s.work());
    let word = Box::leak(Box::new(AtomicU64::new(0)));
    let done: Arc<Word> = Arc::default();
    b.put(&[8, 0]);
    let began = Instant::now();
    for n in 1..=200u64 {
        b.s.go(1, vec![b.copy(true, 0, 1), Order::Write { address: word.as_ptr() as u64, value: n }]);
        b.s.signal(1, &done, n);
        while done.now() < n {
            assert!(began.elapsed() < Duration::from_secs(10), "batch {n}");
            std::hint::spin_loop();
        }
        assert_eq!(word.load(Relaxed), n, "a batch is through before a word it wrote is in memory");
    }
    println!("{:.0} us for a batch there and back", began.elapsed().as_micros() as f64 / 200.0);
    b.quiet();
}

/// A list has its heap of views until its own queue is through with it, whatever the other queue did meanwhile.
#[test]
fn a_heap_of_views_waits_for_both_queues() {
    use super::super::views::heaps::tests::{comes, views};
    let Some(b) = Bench::new() else { return };
    let v = views(&b.gpu.device);
    let held = v.present();
    let record = |compute: bool| {
        let mut open = b.s.open(compute).unwrap();
        let mut heap = v.bind(&open.list);
        // SAFETY: a fresh list of ours.
        unsafe { open.list.Close().unwrap() };
        heap.is_recorded();
        open.heap = Some(heap);
        Order::Run(open)
    };
    let (graphics, dispatches, unsent, wasted) = (record(false), record(true), record(false), record(true));
    let done = Arc::new(Word::default());
    // Whether the heap gets its turn among the next ones.
    let comes_back = || (0..6).any(|_| {
        comes(&v, 70);
        Arc::ptr_eq(&v.present(), &held)
    });
    comes(&v, 70);
    b.s.go(0, vec![graphics]);
    b.s.signal(0, &done, 1);
    b.until("the batch", || done.now() == 1);
    b.s.forgotten(vec![unsent]);
    if let Order::Run(open) = wasted {
        b.s.waste(open);
    }
    assert!(!comes_back(), "the dispatches are still to be sent");
    b.s.go(1, vec![dispatches]);
    b.s.sent(1);
    assert!(!comes_back(), "nobody knows yet that the card is through with them");
    b.s.signal(1, &done, 2);
    b.until("the dispatches' batch", || done.now() == 2);
    assert!(comes_back());
    assert_eq!(lock(&b.s.pairs).iter().filter(|p| p.begun).count(), 0);
    b.quiet();
}

/// Between two lists: no list without a signal behind it, and no queue that stands for a word nobody has the card say yet.
#[test]
fn a_moment_between_two_lists_is_one_on_every_queue() {
    let Some(b) = Bench::new() else { return };
    b.put(&[9, 0, 0]);
    let done: [Arc<Word>; 2] = Default::default();
    let between = || {
        let mut all = None;
        let was = b.s.between(&mut |behind| all = Some(behind.iter().map(|(_, value)| *value).collect::<Vec<_>>()));
        assert_eq!(was, all.is_some());
        all
    };
    assert_eq!(between(), Some(vec![]), "nothing was given yet");
    b.s.go(0, vec![b.copy(false, 0, 1)]);
    assert_eq!(between(), None, "a list without a signal");
    b.s.signal(0, &done[0], 1);
    assert_eq!(between(), Some(vec![1]));
    // The queue for dispatches waits for a word. Only when the other is told to write it, it is sure to come.
    let word = AtomicU64::new(0);
    let at = word.as_ptr() as u64;
    b.s.go(1, vec![Order::Wait { address: at, value: 3 }, b.copy(true, 1, 2)]);
    b.s.signal(1, &done[1], 1);
    assert_eq!(between(), None, "nobody has it said");
    b.s.go(0, vec![Order::Write { address: at, value: 2 }]);
    b.s.signal(0, &done[0], 2);
    assert_eq!(between(), None, "less than it waits for");
    b.s.go(0, vec![Order::Write { address: at, value: 3 }]);
    b.s.signal(0, &done[0], 3);
    assert_eq!(between(), Some(vec![3, 1]));
    b.until("both", || done[0].now() == 3 && done[1].now() == 1);
    assert_eq!((between(), b.has(3)), (Some(vec![3, 1]), vec![9; 3]));
    b.quiet();
}
