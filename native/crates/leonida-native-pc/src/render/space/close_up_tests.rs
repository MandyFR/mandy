use super::super::super::submit::Submission;
use super::super::super::testgpu::Gpu;
use super::*;

/// Granules of a heap.
const TILES: usize = (HEAP / GRANULE) as usize;
/// A seam between two windows.
const SEAM: u64 = 40 << 30;

#[test]
fn a_small_card_closes_up_by_itself_and_others_when_told() {
    assert_eq!([None, Some("?"), Some("0"), Some(" off "), Some("1"), Some("on")].map(|said| wanted(said, true)), [true, true, false, false, true, true]);
    assert_eq!([None, Some("0"), Some("1")].map(|said| wanted(said, false)), [false, false, true]);
}

/// A space whose heaps are full of buffers of a granule each, in their order; then most of them go.
struct Bench {
    gpu: Gpu,
    space: Arc<Space>,
    lists: Submission,
    /// Where the granule of each tile lies, in the order they were dealt out.
    at: Vec<u64>,
}

/// The heaps something stays in: two that are all but full, six with six granules each, and behind them enough that is empty.
const FULL: usize = 2;
const FEW: usize = 6;
const EACH: usize = 6;
/// (So that three heaps may go, and the reserve stays.)
const ALL: usize = STAYS / TILES + 5;

/// What lies in the granule of tile `i`.
fn bytes(i: usize) -> Vec<u8> {
    (0..GRANULE as usize / 4).flat_map(|n| ((i * 100_003 + n) as u32).to_le_bytes()).collect()
}

impl Bench {
    fn new(copies: bool) -> Option<Bench> {
        let gpu = Gpu::get()?;
        let space = Arc::new(if copies { Space::by_copies(&gpu.device) } else { Space::new(&gpu.device) }.expect("the space"));
        let lists = Submission::new(&gpu.device, gpu.queue.clone(), space.mapper().clone()).expect("the queues");
        // (Two of the heap behind the full ones lie over a seam, as one buffer.)
        let seam = FULL * TILES;
        let at = |i: usize| if i == seam || i == seam + 1 { SEAM - GRANULE + (i - seam) as u64 * GRANULE } else { (3 << 30) + i as u64 * GRANULE };
        let b = Bench { at: (0..ALL * TILES).map(at).collect(), gpu, space, lists };
        for i in 0..b.at.len() {
            if i != seam + 1 {
                b.space.hold(b.at[i], if i == seam { 2 * GRANULE } else { GRANULE }).expect("held");
            }
            if b.stays(i) {
                b.put(i, &bytes(i));
            }
        }
        assert_eq!(b.space.lock().heaps.iter().filter(|t| t.used as usize == TILES).count(), ALL);
        for i in (0..b.at.len()).filter(|&i| !b.stays(i)) {
            b.space.let_go(b.at[i], GRANULE);
        }
        b.frames(FRAMES);
        {
            // (The empty ones stay, however long this takes.)
            let mut books = b.space.lock();
            books.empty.clear();
            books.heaps.iter_mut().for_each(|t| t.queued = 0);
        }
        Some(b)
    }

    /// Of the full heaps all but the last twenty of each; of the next ones the first two and every tenth behind them.
    fn stays(&self, i: usize) -> bool {
        let (heap, tile) = (i / TILES, i % TILES);
        heap < FULL && tile < TILES - 20 || (FULL..FULL + FEW).contains(&heap) && (tile < 2 || tile % 10 == 9 && tile < 40)
    }

    fn put(&self, i: usize, bytes: &[u8]) {
        // SAFETY: our own bytes.
        unsafe { self.space.write(self.at[i], bytes.as_ptr(), bytes.len() as u64) }.expect("written");
    }

    /// The card's bytes at an address.
    fn seen(&self, address: u64, len: u64) -> Vec<u8> {
        self.space.mapper().before(&self.gpu.queue).expect("a wait");
        let (window, at) = self.space.place(address).expect("a window");
        self.gpu.read_buffer(window, at, len)
    }

    fn frames(&self, n: u64) {
        (0..n).for_each(|_| self.space.frame());
    }

    /// The moment between two lists.
    fn change(&self, turn: &mut Turn) {
        let mut done = Ok(false);
        assert!(self.lists.between(&mut |behind| done = self.space.changes(turn, behind)), "no queue is given anything");
        assert_eq!(done, Ok(true));
    }

    fn is_there(&self, heap: usize) -> bool {
        self.space.lock().heaps[heap].heap.is_some()
    }

    /// Everything that stays has its bytes, for the card and for the processor.
    fn all_is_as_it_was(&self, but: &[usize]) {
        for i in (0..self.at.len()).filter(|i| self.stays(*i) && !but.contains(i)) {
            let was = bytes(i);
            assert!(self.seen(self.at[i], GRANULE) == was, "the card's bytes of granule {i}");
            if let Some(p) = self.space.pointer(self.at[i]) {
                // SAFETY: a granule of ours that has memory.
                assert!(unsafe { std::slice::from_raw_parts(p, GRANULE as usize) } == was, "the processor's bytes of granule {i}");
            }
        }
    }

    fn quiet(&self) {
        println!("{}", self.space.line());
        let said = self.gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }
}

fn what_is_left_closes_up(copies: bool) {
    let Some(b) = Bench::new(copies) else { return };
    let space = &b.space;
    let of = |heap: usize| (heap * TILES..(heap + 1) * TILES).filter(|&i| b.stays(i)).collect::<Vec<_>>();
    assert!((FULL..FULL + FEW).all(|heap| of(heap).len() == EACH));
    // Something has a second address, something is seen by a window that begins earlier, and two lie over a seam.
    let (short_of, twelve_of, seam) = (of(FULL + 1)[0], of(FULL + 1)[1], of(FULL)[0]);
    let short = space.short(b.at[short_of], 64).expect("a second address");
    let (twelve, at, _) = (0..3).filter_map(|n| space.on_twelve(b.at[twelve_of] + 4 * n, 24)).find(|(w, ..)| w.as_raw() != space.place(b.at[twelve_of]).unwrap().0.as_raw()).expect("another window");
    let (twelve, of_twelve) = (twelve.clone(), b.gpu.read_buffer(twelve, at, 24));
    // The card writes one granule of the third of those heaps.
    let written = of(FULL + 2)[3];
    space.card_writes(b.at[written] + 100, 4);
    let heaps = space.counts.heaps.load(Relaxed);
    let free = space.free_on_card();

    let mut turn = space.picks().expect("something to move");
    assert_eq!(turn.heaps, [FULL, FULL + 1, FULL + 3].map(|n| n as u32), "the emptiest, as many as leave the reserve, and not the one the card writes in");
    assert!(turn.all.iter().all(|one| (one.to.0 as usize) < FULL), "into the holes of the fullest");
    assert!(space.picks().is_none(), "no more until those are through");
    assert_eq!(space.lock().heaps[FULL + 2].left_alone, space.frames() + LEFT_ALONE);
    space.copies_of(&turn).expect("copied");
    b.all_is_as_it_was(&[]);
    b.change(&mut turn);
    b.all_is_as_it_was(&[]);
    assert!(b.seen(short, 64) == bytes(short_of)[..64], "by the second address");
    assert!(b.gpu.read_buffer(&twelve, at, 24) == of_twelve, "by the window that begins earlier");
    assert!(b.seen(b.at[seam], 2 * GRANULE) == [bytes(seam), bytes(seam + 1)].concat(), "over the seam, in one window");
    assert!(b.seen(SEAM, GRANULE) == bytes(seam + 1));
    // What the processor writes goes to the new place, and it is no news that something has another one.
    let stamp = space.stamp(b.at[short_of], 64);
    b.put(short_of, &bytes(7_000));
    assert!(space.stamp(b.at[short_of], 64) != stamp && b.seen(b.at[short_of], GRANULE) == bytes(7_000) && b.seen(short, 64) == bytes(7_000)[..64]);

    // The heaps stay until no list and no frame can read there.
    assert!(!space.is_over(&turn) && b.is_there(FULL));
    b.frames(FRAMES + 1);
    b.gpu.run(|_| {});
    space.mapper().settle();
    assert!(space.is_over(&turn));
    space.ends(turn);
    assert_eq!([0, 1, 2, 3, 4, 5].map(|n| b.is_there(FULL + n)), [false, false, true, false, true, true]);
    space.mapper().settle();
    b.frames(1);
    assert_eq!((heaps - space.counts.heaps.load(Relaxed), free - space.free_on_card()), (3 * HEAP, 3 * HEAP));
    b.all_is_as_it_was(&[short_of]);
    assert_eq!((space.closes.heaps.load(Relaxed), space.closes.moved.load(Relaxed), space.closes.stayed.load(Relaxed)), (3, 3 * EACH as u64, 0));
    // What went goes, and what comes finds room.
    b.space.let_go(b.at[short_of], GRANULE);
    b.frames(FRAMES);
    assert!(!space.backed(b.at[short_of], 4));
    b.put(short_of, &bytes(short_of));
    b.all_is_as_it_was(&[]);
    b.quiet();
}

#[test]
fn what_is_left_in_a_few_heaps_moves_into_the_holes_of_others() {
    what_is_left_closes_up(false);
}

#[test]
fn without_resizable_bar_it_moves_as_well() {
    what_is_left_closes_up(true);
}

/// Between the copy and the moment something is written, and something goes: both stay out of it, and so does a heap something stays in.
fn what_changes_meanwhile_stays(copies: bool) {
    let Some(b) = Bench::new(copies) else { return };
    let space = &b.space;
    let of = |heap: usize| (heap * TILES..(heap + 1) * TILES).filter(|&i| b.stays(i)).collect::<Vec<_>>();
    let (news, goes, shaders) = (of(FULL)[3], of(FULL + 1)[3], of(FULL + 2)[3]);
    let mut turn = space.picks().expect("something to move");
    assert_eq!(turn.heaps, [FULL, FULL + 1, FULL + 2].map(|n| n as u32));
    let free = space.free_on_card();
    space.copies_of(&turn).expect("copied");
    b.put(news, &bytes(8_000));
    space.let_go(b.at[goes], GRANULE);
    b.frames(FRAMES);
    assert_eq!(space.free_on_card(), free, "its place is in a heap that is to go");
    space.card_writes(b.at[shaders], GRANULE);
    b.change(&mut turn);
    assert!(b.seen(b.at[news], GRANULE) == bytes(8_000), "what was written last");
    b.frames(FRAMES + 1);
    b.gpu.run(|_| {});
    space.mapper().settle();
    assert!(space.is_over(&turn));
    space.ends(turn);
    assert_eq!([0, 1, 2].map(|n| b.is_there(FULL + n)), [true, false, true]);
    let left = 3 * EACH as u64 - 3;
    assert_eq!((space.closes.heaps.load(Relaxed), space.closes.moved.load(Relaxed), space.closes.stayed.load(Relaxed)), (1, left, 3));
    {
        let b = space.lock();
        for n in [FULL, FULL + 2] {
            let holes = b.free.range((n as u32, 0)..(n as u32 + 1, 0)).count();
            assert_eq!((b.heaps[n].used, holes, b.heaps[n].closing), (1, TILES - 1, false), "heap {n}");
        }
        let used: u32 = b.heaps.iter().map(|t| t.used).sum();
        assert_eq!(used as usize, b.places.len(), "every place is counted once");
    }
    assert!(b.seen(b.at[news], GRANULE) == bytes(8_000));
    b.all_is_as_it_was(&[news, goes]);
    b.quiet();
}

#[test]
fn what_is_written_or_goes_while_it_is_copied_stays_out_of_it() {
    what_changes_meanwhile_stays(false);
}

#[test]
fn without_resizable_bar_what_is_written_meanwhile_stays_out_of_it_too() {
    what_changes_meanwhile_stays(true);
}

/// The mapping waits for what the card was given before, and what the card is given later waits for the mapping.
#[test]
fn a_list_on_its_way_is_over_before_a_place_changes() {
    let Some(b) = Bench::new(false) else { return };
    let space = &b.space;
    let mut turn = space.picks().expect("something to move");
    space.copies_of(&turn).expect("copied");
    // SAFETY: a plain creation.
    let gate: ID3D12Fence = unsafe { b.gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
    // (It stands for a list the card is not through with.)
    assert_eq!(space.changes(&mut turn, &[(gate.clone(), 1)]), Ok(true));
    b.frames(FRAMES + 1);
    std::thread::sleep(Duration::from_millis(30));
    assert!(space.mapper().done() < turn.changed.unwrap().1 && !space.is_over(&turn), "it did not wait for that list");
    // SAFETY: a fence of ours.
    unsafe { gate.Signal(1) }.expect("a signal");
    space.mapper().settle();
    assert!(space.is_over(&turn));
    space.ends(turn);
    b.all_is_as_it_was(&[]);
    b.quiet();
}

/// Nothing changes while somebody writes, or has the books: the next moment will do.
#[test]
fn nobody_is_waited_for_with_the_queues_held() {
    let Some(b) = Bench::new(false) else { return };
    let space = &b.space;
    let mut turn = space.picks().expect("something to move");
    space.copies_of(&turn).expect("copied");
    let mut change = || space.changes(&mut turn, &[]);
    {
        let _writes = space.writing.read().expect("a lock");
        assert_eq!(change(), Ok(false));
    }
    {
        let _has_the_books = space.lock();
        std::thread::scope(|s| assert_eq!(s.spawn(&mut change).join().unwrap(), Ok(false)));
    }
    assert!(turn.changed.is_none());
    // Given up: everything lies where it did, and every hole is one again.
    space.ends(turn);
    let used: u32 = space.lock().heaps.iter().map(|t| t.used).sum();
    assert_eq!(used as usize, space.lock().places.len());
    assert_eq!(space.lock().free.len() + used as usize, ALL * TILES);
    b.all_is_as_it_was(&[]);
    b.quiet();
}

/// Who wrote there is forgotten with the last buffer, but for what was said since it went: the views of the next come before it is made.
#[test]
fn a_granule_may_move_again_once_what_the_card_wrote_is_gone() {
    let Some(b) = Bench::new(false) else { return };
    let (space, at) = (&b.space, b.at[0]);
    let still = || space.is_still(&space.lock(), at / GRANULE);
    assert!(still());
    space.card_writes(at, 1);
    assert!(!still());
    b.frames(3);
    space.let_go(at, GRANULE);
    b.frames(FRAMES);
    assert!(still());
    space.hold(at, GRANULE).expect("held");
    b.frames(2);
    space.let_go(at, GRANULE);
    b.frames(1);
    space.card_writes(at, 1);
    b.frames(FRAMES);
    assert!(!still(), "said since: it is the next one's");
    b.quiet();
}
