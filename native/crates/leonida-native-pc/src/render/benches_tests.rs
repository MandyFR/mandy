use super::super::testgpu::Gpu;
use super::*;

const MIB: u64 = 1 << 20;

impl Benches {
    /// How many nobody has, how many there are, and their MiB.
    pub(in crate::render) fn counted(&self) -> [u64; 3] {
        let b = self.books();
        [b.free.len() as u64, b.there, b.bytes / MIB]
    }

    /// How often one was shared, and how often two lists of a context were at two queues.
    pub(in crate::render) fn told(&self) -> [u64; 2] {
        [&self.shared, &self.met].map(|n| n.load(Relaxed))
    }
}

struct Desk {
    gpu: Gpu,
    all: Arc<Benches>,
}

impl Desk {
    fn new() -> Option<Desk> {
        Some(Desk { gpu: Gpu::get()?, all: Arc::default() })
    }

    fn lend(&self, bytes: u64, usual: u64) -> Arc<Lent> {
        self.all.lend(&self.gpu.device, bytes, usual, &Weak::new()).expect("a piece")
    }

    /// A list of a context that works in this.
    fn list(&self, context: usize, lent: &Arc<Lent>) -> Held {
        let mut list = Held::new(&self.all, context);
        list.keeps(lent);
        list
    }
}

/// Whoever records lets go of it when its batch is recorded. Two lists have it where a batch went on in a second one.
#[test]
fn a_piece_is_free_when_the_last_list_that_has_it_is_through() {
    let Some(d) = Desk::new() else { return };
    let lent = d.lend(100, MIB);
    let first = lent.piece().va;
    let (mut one, other) = (d.list(1, &lent), d.list(1, &lent));
    one.keeps(&lent);
    assert_eq!(one.pieces.len(), 1, "once is enough");
    assert_eq!((one.again(MIB).map(|l| l.piece().va), one.again(MIB + 1).is_none()), (Some(first), true), "the next batch of the list, if it fits");
    drop(lent);
    let second = d.lend(100, MIB);
    assert_ne!(second.piece().va, first, "two lists have it");
    drop(one);
    assert_ne!(d.lend(100, MIB).piece().va, first, "one list has it still");
    assert_eq!(d.all.counted(), [1, 3, 3]);
    drop(other);
    assert_eq!(d.all.counted(), [2, 3, 3]);
    let again = [d.lend(100, MIB), d.lend(100, MIB)];
    assert!(again.iter().any(|l| l.piece().va == first) && again.iter().all(|l| l.piece().va != second.piece().va));
    assert_eq!(d.all.counted(), [0, 3, 3], "none was made for them");
}

#[test]
fn beyond_those_that_stay_one_is_small_or_what_its_build_needs() {
    let Some(d) = Desk::new() else { return };
    let usual = 32 * MIB;
    let sizes = |bytes: &[u64]| bytes.iter().map(|&b| d.lend(b, usual)).collect::<Vec<_>>();
    let large = |all: &[Arc<Lent>]| all.iter().map(|l| l.piece().bytes / MIB).collect::<Vec<_>>();
    let stay = sizes(&[1, 1, 40 * MIB, 1, 1]);
    assert_eq!(large(&stay), [32, 32, 64, 32, 32]);
    let more = sizes(&[1, 8 * MIB, 8 * MIB + 1, 20 * MIB]);
    assert_eq!(large(&more), [8, 8, 16, 32]);
    // (Where the usual one is smaller than that, as `LEONIDA_NATIVE_BUILDS_ROOM_MB` may have it.)
    assert_eq!(d.lend(1, 2 * MIB).piece().bytes, 2 * MIB);
    assert_eq!(d.all.books().out, 10);
}

/// What a frame needs comes again in the next: six at once are not made anew in each. When the load is over the small ones go, one a frame, and five stay.
#[test]
fn what_nobody_takes_for_long_goes_and_five_stay() {
    let Some(d) = Desk::new() else { return };
    let usual = 16 * MIB;
    let load: Vec<_> = (0..7).map(|_| d.lend(1, usual)).collect();
    assert_eq!(d.all.counted(), [0, 7, 5 * 16 + 2 * 8]);
    drop(load);
    for _ in 0..2 * RESTS {
        let six: Vec<_> = (0..6).map(|_| d.lend(1, usual)).collect();
        drop(six);
        assert!(d.all.frame().is_none() || d.all.counted()[1] == 6, "only the seventh goes");
    }
    assert_eq!(d.all.counted(), [6, 6, 5 * 16 + 8], "six are needed in every frame");
    // (Four are enough from here on: the large ones are taken, and the small one rests.)
    let went: Vec<u64> = (0..2 * RESTS)
        .filter(|_| {
            drop((0..4).map(|_| d.lend(1, usual)).collect::<Vec<_>>());
            d.all.frame().is_some()
        })
        .collect();
    // (It was taken last two frames before the first of these.)
    assert_eq!(went, [RESTS - 2], "once, and not before it rested for so long");
    assert_eq!(d.all.counted(), [5, 5, 5 * 16]);
    assert!((0..2 * RESTS).all(|_| d.all.frame().is_none()), "five stay, whoever needs them");
}

/// There is a most. Then nobody waits, and no build is left out: the list works in what the context's last one has, as all did before.
#[test]
fn where_there_is_no_more_a_list_gets_what_the_last_one_has() {
    let Some(d) = Desk::new() else { return };
    let lend = |bytes: u64, last: &Arc<Lent>| d.all.lend(&d.gpu.device, bytes, 64 * MIB, &Arc::downgrade(last));
    let stay: Vec<_> = (0..5).map(|_| d.lend(1, 64 * MIB)).collect();
    // 192 MiB more are allowed.
    let more: Vec<_> = (0..3).map(|_| d.lend(64 * MIB, 64 * MIB)).collect();
    assert_eq!((d.all.counted(), d.all.told()[0]), ([0, 8, 512], 0));
    let shared = lend(1, &more[1]).expect("a piece");
    assert!(Arc::ptr_eq(&shared, &more[1]));
    assert_eq!((d.all.counted(), d.all.told()[0], d.all.refused.load(Relaxed)), ([0, 8, 512], 1, 0));
    // One that fits into none gets its own.
    assert_eq!(lend(65 * MIB, &more[1]).expect("a piece").piece().bytes, 128 * MIB);
    assert_eq!(d.all.told()[0], 1);
    // It is free again when both are through with it, and only once.
    let free = d.all.counted()[0];
    drop(more);
    assert_eq!(d.all.counted()[0], free + 2);
    drop(shared);
    assert_eq!(d.all.counted()[0], free + 3);
    assert_eq!((stay.len() as u64, d.all.counted()[1]), (5, 9));
}

/// Recording threads ask at the same time: together they do not pass the most either.
#[test]
fn many_that_ask_at_once_do_not_pass_the_most_together() {
    const MANY: u64 = 12;
    let Some(d) = Desk::new() else { return };
    let had: Vec<_> = (0..5).map(|_| d.lend(1, 64 * MIB)).collect();
    let (last, ready) = (Arc::downgrade(&had[0]), std::sync::Barrier::new(MANY as usize));
    let ask = || {
        ready.wait();
        d.all.lend(&d.gpu.device, 64 * MIB, 64 * MIB, &last).expect("a piece")
    };
    let all: Vec<_> = std::thread::scope(|s| (0..MANY).map(|_| s.spawn(ask)).collect::<Vec<_>>().into_iter().map(|t| t.join().expect("one of them")).collect());
    assert_eq!((d.all.counted(), d.all.told()[0]), ([0, 8, 512], MANY - 3), "three more fit");
    drop((all, had));
    assert_eq!(d.all.counted(), [8, 8, 512]);
}

#[test]
fn where_the_card_gives_none_a_list_gets_what_the_last_one_has_or_hears_why() {
    let Some(d) = Desk::new() else { return };
    let last = d.lend(1, MIB);
    d.all.none.store(true, Relaxed);
    let lend = |bytes: u64, last: &Weak<Lent>| d.all.lend(&d.gpu.device, bytes, MIB, last);
    assert!(Arc::ptr_eq(&lend(100, &Arc::downgrade(&last)).expect("a piece"), &last));
    assert_eq!((d.all.told()[0], d.all.refused.load(Relaxed), d.all.counted()), (1, 1, [0, 1, 1]), "what was not made is not there");
    for (bytes, had) in [(2 * MIB, Arc::downgrade(&last)), (100, Weak::new())] {
        assert_eq!(lend(bytes, &had).err().as_deref(), Some("the card gives none"));
    }
    assert_eq!((d.all.told()[0], d.all.counted()), (1, [0, 1, 1]));
    // (One that is free needs no making.)
    let va = last.piece().va;
    drop(last);
    assert_eq!(lend(100, &Weak::new()).expect("a piece").piece().va, va);
}

/// Two lists of one context at two queues at once are what could have met in one memory before. On one queue they run one behind the other, and another context had another memory.
#[test]
fn lists_of_a_context_that_are_at_two_queues_at_once_are_counted() {
    let Some(d) = Desk::new() else { return };
    assert_eq!(d.all.line(), "", "nothing where nobody builds for a compute queue");
    let lent = d.lend(1, MIB);
    let at = |context: usize, queue: usize| {
        let mut list = d.list(context, &lent);
        list.goes(queue);
        list
    };
    let first = at(1, 2);
    let same = at(1, 2);
    let another = at(7, 3);
    assert_eq!(d.all.told()[1], 0, "the same queue, and another context");
    let other = at(1, 3);
    assert_eq!(d.all.told()[1], 1);
    drop((first, same));
    let _later = at(1, 3);
    assert_eq!(d.all.told()[1], 1, "the one at the other queue is through");
    drop((other, another));
    drop(d.list(1, &lent));
    let _third = at(1, 4);
    assert_eq!(d.all.told()[1], 2, "one is at queue 3 still");
    for (ms, in_the_world) in [(90, false), (3, true), (2, true)] {
        d.all.took(Duration::from_millis(ms), in_the_world);
    }
    let line = d.all.line();
    assert!(line.contains(", 2 made since the world was drawn and the longest in 3.0 ms; "), "{line}");
    assert!(line.contains("theirs from 1 of 1 MiB, at most 1 at once") && line.ends_with("; 2 times one went to a queue while the same context's was at another"), "{line}");
}
