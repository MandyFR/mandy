//! What a piece of a stage of the title's work was waited for by, when it is done.
//!
//! The title's work is a graph of stages, and a stage is many pieces. Who waits for a piece is a
//! ring of nodes from a pool that all threads take from and give back to: when the piece is done
//! ([`done`], [`release`]), every node says of which other piece one less is missing, one that
//! misses nothing is made ready to run, and the node goes back to the pool.
//!
//! The title gives each node back by itself: a division to find its number, a locked step for how
//! many are out, and another, tried until no other thread was quicker, for the pool's first. Here
//! the nodes of a ring are linked while it is walked and go back together, by one step of each
//! kind. (Adapted from a GPL-3.0-or-later port.)

use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering::*};

/// A node's number, and above it how often it was given back.
const NUMBER: u32 = 0x1_FFFF;
const ROUND: u32 = !NUMBER;
/// No ring.
const NONE: u32 = 0xFFFF;
/// What the pool's first is counted by: the title compares all of it.
const CHANGE: u64 = 1 << 32;
/// Bytes of a stage in the graph's table, and of a piece.
const STAGE: usize = 0x48;
const PIECE: usize = 0x20;

/// Where the title's own are.
const POOL: usize = 0x764_9C50;
const READY: usize = 0x4E6_A510;
const LAUNCH: usize = 0x5_60B0;
const EMPTIED: usize = 0x18_9080;
const FREE: usize = 0x4D9_C130;

#[repr(C)]
struct Pool {
    nodes: *mut u8,
    size: u32,
    _room: u32,
    /// How many are out.
    out: AtomicU32,
    _more: u32,
    /// Set if the pages of nodes that are back are given away.
    pages: *const u8,
    first: AtomicU64,
    /// Of each node that is back which is the next, and its rounds.
    links: *mut u32,
    /// Bits a node's rounds must have for it to be out. (The title takes one without them for
    /// nought, and reads there: a node of a ring has them.)
    _out_with: u32,
}

const _: () = {
    assert!(std::mem::offset_of!(Pool, out) == 0x10);
    assert!(std::mem::offset_of!(Pool, pages) == 0x18);
    assert!(std::mem::offset_of!(Pool, first) == 0x20);
    assert!(std::mem::offset_of!(Pool, links) == 0x28);
};

/// Which piece of which stage waits, and the next in the ring.
#[repr(C)]
struct Node {
    stage: i16,
    piece: i16,
    next: u32,
}

/// `stage`, which of its pieces, and the lists for what is ready. Whether a list has any now.
type Ready = unsafe extern "win64" fn(*const u8, i32, *mut u8) -> u8;
type Launch = unsafe extern "win64" fn(*mut u8, u32, u32, u32);
type Emptied = unsafe extern "win64" fn(*const Pool, *mut Node);
type Free = unsafe extern "win64" fn(*mut u8);

/// One of the title's functions.
///
/// # Safety
/// `F` is what the function at `rva` is.
unsafe fn title<F: Copy>(rva: usize) -> F {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    let at = crate::title() + rva;
    // SAFETY: by contract.
    unsafe { std::mem::transmute_copy(&at) }
}

unsafe fn read<T: Copy>(from: *const u8, at: usize) -> T {
    // SAFETY: the caller's.
    unsafe { from.add(at).cast::<T>().read_unaligned() }
}

/// Nodes on their way back to the pool, linked from the last to the first.
struct Back<'a> {
    pool: &'a Pool,
    many: u32,
    last: u32,
    /// The first and its rounds, whose link is known only when they go.
    first: u32,
    round: u32,
}

impl<'a> Back<'a> {
    /// # Safety
    /// The title's pool is there.
    unsafe fn new() -> Self {
        // SAFETY: by contract.
        let pool = unsafe { &**((crate::title() + POOL) as *const *const Pool) };
        Self {
            pool,
            many: 0,
            last: 0,
            first: 0,
            round: 0,
        }
    }

    /// # Safety
    /// `node` is the number of a node nobody has any more.
    unsafe fn add(&mut self, node: u32) {
        // SAFETY: by contract; until the node is back its link is this thread's.
        unsafe {
            let link = self.pool.links.add(node as usize);
            // (The rounds go from the last to the second, not to none.)
            let round = match link.read() & ROUND {
                ROUND => CHANGED_ONCE,
                round => round + CHANGED_ONCE,
            };
            if self.many == 0 {
                (self.first, self.round) = (node, round);
            } else {
                link.write(self.last | round);
            }
        }
        self.last = node;
        self.many += 1;
    }

    /// # Safety
    /// As [`Back::add`].
    unsafe fn give(&mut self) {
        if self.many == 0 {
            return;
        }
        let pool = self.pool;
        pool.out.fetch_sub(self.many, SeqCst);
        let mut first = pool.first.load(Acquire);
        loop {
            let next = first as u32 & NUMBER;
            // SAFETY: as in `add`.
            unsafe {
                let link = pool.links.add(self.first as usize);
                AtomicU32::from_ptr(link).store(next | self.round, Release);
            }
            let ours = (first & !(CHANGE - 1)).wrapping_add(CHANGE) | u64::from(self.last);
            match pool.first.compare_exchange(first, ours, SeqCst, Acquire) {
                Ok(_) => break,
                Err(now) => first = now,
            }
        }
        self.many = 0;
    }
}

const CHANGED_ONCE: u32 = NUMBER + 1;

/// Walks the ring at `slot`, which is none then.
///
/// # Safety
/// As [`release`].
unsafe fn walk(graph: *const u8, slot: *mut u32, lists: *mut u8, any: *mut u8, back: &mut Back) {
    let pool = back.pool;
    // SAFETY: by contract; the title's own places.
    unsafe {
        let node = |number: u32| {
            let at = (number & NUMBER).wrapping_mul(pool.size);
            pool.nodes.add(at as usize).cast::<Node>()
        };
        let stages: *const u8 = read(graph, 0x28);
        let first = (*node(slot.read())).next;
        slot.write(NONE);
        let mut number = first;
        loop {
            let at = node(number);
            let piece = i32::from((*at).piece);
            let stage = i32::from((*at).stage) as u32 as usize;
            let stage: *const u8 = read(stages, stage * STAGE);
            // A stage's pieces are in two tables, the first as long as it says.
            let split = i32::from(read::<u16>(stage, 0x20));
            let (pieces, before) = if split > piece {
                (0x18, 0)
            } else {
                (0x30, split)
            };
            let pieces: *mut u8 = read(stage, pieces);
            let missing = pieces.add((piece - before) as u32 as usize * PIECE + 0x18);
            if AtomicU16::from_ptr(missing.cast()).fetch_sub(1, SeqCst) == 1
                && title::<Ready>(READY)(stage, piece, lists) != 0
            {
                any.write(1);
            }
            let next = (*at).next;
            back.add(number & NUMBER);
            if !pool.pages.is_null() {
                back.give();
                title::<Emptied>(EMPTIED)(pool, at);
            }
            if next == first {
                return;
            }
            number = next;
        }
    }
}

/// Lets go all that waits in the ring at `slot` (`title+0x4e7f170`): what is ready goes in
/// `lists`, and `any` says that there is some.
///
/// # Safety
/// As the title calls its own.
pub(crate) unsafe extern "win64" fn release(
    graph: *const u8,
    slot: *mut u32,
    lists: *mut u8,
    any: *mut u8,
) {
    // SAFETY: by contract.
    unsafe {
        let mut back = Back::new();
        walk(graph, slot, lists, any, &mut back);
        back.give();
    }
}

/// The title's lists for what is ready, each with room of its own: where it is, for how many, and
/// that room.
const LISTS: [(usize, u64, usize); 5] = [
    (0x000, 0x78, 0x010),
    (0x3D0, 0x78, 0x3E0),
    (0x458, 0x40, 0x468),
    (0x668, 0x40, 0x678),
    (0x878, 0x40, 0x888),
];

#[repr(C, align(16))]
struct Lists {
    // (The title's begin 8 bytes past a multiple of 16.)
    _before: u64,
    lists: MaybeUninit<[u8; 0xAA0]>,
}

/// Says of the `count` pieces `which` of `stage` that they are done (`title+0x4e7eea0`): what
/// waited for one that nothing else holds is let go, and what is ready then is launched.
///
/// # Safety
/// As the title calls its own.
pub(crate) unsafe extern "win64" fn done(
    graph: *const u8,
    stage: u32,
    which: *const u16,
    count: i32,
) {
    let mut own = Lists {
        _before: 0,
        lists: MaybeUninit::uninit(),
    };
    let lists: *mut u8 = own.lists.as_mut_ptr().cast();
    // SAFETY: by contract; the title's own places.
    unsafe {
        for (list, room, own) in LISTS {
            lists.add(list).cast::<u64>().write(room);
            lists.add(list + 8).cast::<*mut u8>().write(lists.add(own));
        }
        let stage = read::<*const u8>(graph, 0x28).add(stage as usize * STAGE);
        let owner: *const u8 = read(read(read(stage, 0), 0xF0), 0x80);
        lists.add(0xA88).cast::<u64>().write(0);
        lists.add(0xA90).cast::<u64>().write(read(owner, 0xB8));
        lists.add(0xA98).write(0);
        let mut any = 0;
        if count > 0 {
            let slots: *mut u8 = read(stage, 0x10);
            let mut back = Back::new();
            for i in 0..count as usize {
                let slot = slots.add(usize::from(which.add(i).read()) * 8);
                if AtomicU8::from_ptr(slot.add(4)).fetch_sub(1, SeqCst) != 1 {
                    continue;
                }
                slot.add(5).write_volatile(0);
                let slot = slot.cast::<u32>();
                if slot.read_volatile() != NONE {
                    walk(graph, slot, lists, &mut any, &mut back);
                }
            }
            back.give();
        }
        if any & 1 != 0 {
            title::<Launch>(LAUNCH)(lists, 0, 7, 4);
        }
        // What outgrew its own room.
        for (list, _, own) in LISTS.into_iter().rev() {
            let room: *mut u8 = read(lists, list + 8);
            if room != lists.add(own) && !room.is_null() {
                title::<Free>(FREE)(room);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Random, alone, jump_to, ns_of, title as title_at};
    use std::sync::Mutex;

    type Release = unsafe extern "win64" fn(*const u8, *mut u32, *mut u8, *mut u8);
    type Done = unsafe extern "win64" fn(*const u8, u32, *const u16, i32);

    /// What the title's other functions were called with, in order.
    static SAID: Mutex<Vec<[usize; 4]>> = Mutex::new(Vec::new());

    fn say(said: [usize; 4]) {
        SAID.lock().unwrap().push(said);
    }

    unsafe extern "win64" fn ready(stage: *const u8, piece: i32, lists: *mut u8) -> u8 {
        // SAFETY: stages of ours, by number at their end, and the title's lists.
        unsafe {
            say([1, read(stage, 0x38), piece as usize, 0]);
            // Every fourth one makes its list outgrow its room.
            if piece % 4 == 3 {
                let (list, ..) = LISTS[piece as usize % 5];
                let other = 0x1000 + piece as usize * 16;
                lists.add(list + 8).cast::<usize>().write(other);
            }
        }
        u8::from(piece % 3 != 0)
    }

    unsafe extern "win64" fn launch(lists: *mut u8, a: u32, b: u32, c: u32) {
        // SAFETY: the title's lists.
        unsafe {
            let of = |at: usize| read::<u64>(lists, at) as usize;
            say([2, a as usize, b as usize, c as usize]);
            say([3, of(0), of(0x3D0), of(0x458)]);
            say([4, of(0x668), of(0x878), of(0xA88)]);
            say([5, of(0xA90), usize::from(read::<u8>(lists, 0xA98)), 0]);
            for (list, _, own) in LISTS {
                say([
                    6,
                    usize::from(of(list + 8) == lists.add(own) as usize),
                    0,
                    0,
                ]);
            }
        }
    }

    unsafe extern "win64" fn emptied(pool: *const Pool, node: *mut Node) {
        // SAFETY: the pool of ours.
        let first = unsafe { (*pool).nodes };
        say([7, node as usize - first as usize, 0, 0]);
    }

    unsafe extern "win64" fn free(room: *mut u8) {
        say([8, room as usize, 0, 0]);
    }

    const NODES: usize = 4096;
    const STAGES: usize = 24;
    const PIECES: usize = 96;
    const SLOTS: usize = 64;

    /// A graph and a pool of ours. Everything that changes is in vectors, to be compared.
    struct World {
        pool: Box<Pool>,
        nodes: Vec<[u32; 4]>,
        links: Vec<u32>,
        pieces: Vec<[u32; 8]>,
        stages: Vec<[usize; 9]>,
        _bodies: Vec<Box<[usize; 32]>>,
        graph: [usize; 6],
        slots: Vec<[u32; 2]>,
    }

    impl World {
        /// `slots` rings of up to `long`; pieces that miss up to `misses` besides.
        fn new(seed: u64, long: usize, misses: usize, pages: bool) -> Box<Self> {
            let mut random = Random(seed);
            let mut world = Box::new(World {
                pool: Box::new(Pool {
                    nodes: std::ptr::null_mut(),
                    size: 16,
                    _room: NODES as u32,
                    out: AtomicU32::new(3000),
                    _more: 0,
                    pages: if pages { 1 as _ } else { std::ptr::null() },
                    first: AtomicU64::new(7 << 32 | 0x1_FFFE),
                    links: std::ptr::null_mut(),
                    _out_with: 0,
                }),
                nodes: vec![[0; 4]; NODES],
                links: vec![0; NODES + 1],
                pieces: vec![[0; 8]; STAGES * PIECES],
                stages: vec![[0; 9]; STAGES],
                _bodies: Vec::new(),
                graph: [0; 6],
                slots: vec![[NONE, 0]; SLOTS],
            });
            let w = &mut *world;
            for link in &mut w.links {
                let round = match random.below(4) {
                    0 => ROUND,
                    _ => (random.next() as u32 | CHANGED_ONCE) & ROUND,
                };
                *link = round | (random.next() as u32 & NUMBER);
            }
            w.pool.nodes = w.nodes.as_mut_ptr().cast();
            w.pool.links = w.links.as_mut_ptr();
            for stage in 0..STAGES {
                let split = random.below(PIECES + 1);
                let first = &raw mut w.pieces[stage * PIECES];
                let mut body = Box::new([0usize; 32]);
                body[0x18 / 8] = first as usize;
                body[0x20 / 8] = split;
                body[0x30 / 8] = first as usize + split * PIECE;
                body[0x38 / 8] = stage;
                // Through 0xF0 and 0x80 to what is at 0xB8, all in itself.
                let own = body.as_ptr() as usize;
                body[0xF0 / 8] = own;
                body[0x80 / 8] = own;
                body[0xB8 / 8] = 0xABCD;
                w.stages[stage][0] = own;
                w.stages[stage][2] = w.slots.as_mut_ptr() as usize;
                w._bodies.push(body);
            }
            w.graph[5] = w.stages.as_ptr() as usize;
            // Nodes in no order, so that those of a ring do not lie side by side.
            let mut free: Vec<u32> = (0..NODES as u32).collect();
            for n in (1..NODES).rev() {
                free.swap(n, random.below(n + 1));
            }
            for slot in 0..SLOTS {
                let many = random.below(long + 1);
                let ring: Vec<u32> = free.drain(..many).collect();
                for (n, &node) in ring.iter().enumerate() {
                    let (stage, piece) = (random.below(STAGES), random.below(PIECES));
                    // (Numbers of nodes have their rounds above them, which nobody reads.)
                    let next = ring[(n + 1) % many] | 0x5_0000 * 4;
                    w.nodes[node as usize] = [(piece << 16 | stage) as u32, next, 0, 0];
                    w.pieces[stage * PIECES + piece][6] += 1;
                }
                w.slots[slot][0] = ring.last().map_or(NONE, |&n| n | 0xA_0000);
                w.slots[slot][1] = 1 + random.below(2) as u32 | 0x100;
            }
            for piece in &mut w.pieces {
                piece[6] += random.below(misses + 1) as u32;
            }
            world
        }

        /// What it is afterwards. The first's count of changes is not the title's: it goes up by
        /// one for all that go back together, and only has to go up.
        fn after(&self) -> (u32, u32, &[u32], &[[u32; 8]], &[[u32; 2]]) {
            let first = self.pool.first.load(SeqCst);
            assert!(first >> 32 >= 7);
            (
                self.pool.out.load(SeqCst),
                first as u32,
                &self.links,
                &self.pieces,
                &self.slots,
            )
        }
    }

    /// The title's two functions, with ours in the place of what they call.
    fn titles() -> Option<(Release, Done)> {
        let base = title_at()?;
        crate::TITLE.store(base, Relaxed);
        // SAFETY: nobody runs those but these tests, one at a time.
        unsafe {
            jump_to(base + READY, ready as *const () as usize);
            jump_to(base + LAUNCH, launch as *const () as usize);
            jump_to(base + EMPTIED, emptied as *const () as usize);
            jump_to(base + FREE, free as *const () as usize);
            Some((
                std::mem::transmute::<usize, Release>(base + 0x4E7_F170),
                std::mem::transmute::<usize, Done>(base + 0x4E7_EEA0),
            ))
        }
    }

    fn enter(world: &World) {
        // SAFETY: the title's place for its pool, which only these tests use.
        unsafe { ((crate::title() + POOL) as *mut *const Pool).write(&*world.pool) };
    }

    #[test]
    fn who_waited_is_let_go_as_by_the_title() {
        let _one = alone();
        let Some((title_release, title_done)) = titles() else {
            return;
        };
        for round in 0..600u64 {
            let long = [1, 3, 12, 40][round as usize % 4];
            let misses = [0, 1, 5][round as usize % 3];
            let run = |release: Release, done: Done| {
                let world = World::new(round, long, misses, round % 5 == 0);
                enter(&world);
                SAID.lock().unwrap().clear();
                let graph = world.graph.as_ptr().cast();
                let mut lists = Box::new([0u64; 0x160]);
                let mut any = 0u8;
                let slots = world.slots.as_ptr().cast_mut();
                // SAFETY: all of it is ours.
                unsafe {
                    for slot in (0..8).filter(|&n| world.slots[n][0] != NONE) {
                        let slot = slots.add(slot).cast();
                        release(graph, slot, lists.as_mut_ptr().cast(), &mut any);
                    }
                    let which: Vec<u16> = (8..SLOTS as u16).chain(20..40).collect();
                    done(graph, 3, which.as_ptr(), 0);
                    for some in which.chunks(1 + round as usize % 11) {
                        done(graph, 3, some.as_ptr(), some.len() as i32);
                    }
                }
                let said = std::mem::take(&mut *SAID.lock().unwrap());
                (world, said, any)
            };
            // (Where the pieces lie differs, and they are named by number.)
            let (theirs, their_said, their_any) = run(title_release, title_done);
            let (ours, our_said, our_any) = run(super::release, super::done);
            assert_eq!(their_said, our_said, "{round}");
            assert_eq!(their_any, our_any, "{round}");
            assert!(theirs.after() == ours.after(), "{round}");
            assert!(!our_said.is_empty() || long == 1);
        }
    }

    /// The pool's first is taken from while nodes go back: none is lost and none is there twice.
    #[test]
    fn no_node_is_lost_among_threads() {
        let _one = alone();
        if titles().is_none() {
            return;
        }
        let world = World::new(5, 1, 1, false);
        enter(&world);
        let pool = &*world.pool;
        let nodes = NODES as u32;
        for n in 0..nodes {
            let next = if n + 1 == nodes { 0x1_FFFE } else { n + 1 };
            // SAFETY: a link of ours.
            unsafe { pool.links.add(n as usize).write(CHANGED_ONCE | next) };
        }
        pool.first.store(0, SeqCst);
        pool.out.store(0, SeqCst);
        // As the title takes one.
        let take = || {
            let mut first = pool.first.load(SeqCst);
            loop {
                let number = first as u32;
                if number == 0x1_FFFE {
                    return None;
                }
                // SAFETY: a link of ours.
                let link = unsafe { AtomicU32::from_ptr(pool.links.add(number as usize)) };
                let next = u64::from(link.load(SeqCst) & NUMBER) | first & !(CHANGE - 1);
                match pool.first.compare_exchange(first, next, SeqCst, SeqCst) {
                    Ok(_) => {
                        pool.out.fetch_add(1, SeqCst);
                        return Some(number);
                    }
                    Err(now) => first = now,
                }
            }
        };
        struct Shared<T>(T);
        // SAFETY: what is changed in it is changed by locked steps.
        unsafe impl<T> Sync for Shared<T> {}
        let take = Shared(take);
        let held: Vec<AtomicU8> = (0..NODES).map(|_| AtomicU8::new(0)).collect();
        std::thread::scope(|scope| {
            for seed in 0..8 {
                let (take, held) = (&take, &held);
                scope.spawn(move || {
                    let mut random = Random(seed);
                    for _ in 0..20_000 {
                        let mut mine = Vec::new();
                        for _ in 0..random.below(12) {
                            let Shared(take) = take;
                            mine.extend(take());
                        }
                        // SAFETY: nodes taken, given back once.
                        let mut back = unsafe { Back::new() };
                        for &node in &mine {
                            assert_eq!(held[node as usize].fetch_add(1, SeqCst), 0);
                        }
                        for &node in &mine {
                            held[node as usize].fetch_sub(1, SeqCst);
                            // SAFETY: as above.
                            unsafe { back.add(node) };
                        }
                        // SAFETY: as above.
                        unsafe { back.give() };
                    }
                });
            }
        });
        assert_eq!(pool.out.load(SeqCst), 0);
        let Shared(take) = &take;
        let mut there: Vec<u32> = std::iter::from_fn(take).collect();
        there.sort_unstable();
        assert!(there.into_iter().eq(0..nodes));
    }

    #[test]
    #[ignore = "a measurement"]
    fn ns_of_stages() {
        let _one = alone();
        let Some((title_release, _)) = titles() else {
            return;
        };
        for long in [1, 4, 16] {
            // None gets ready: only the walk is measured, over the same rings again and again.
            let mut world = World::new(9, long, 0, false);
            for piece in &mut world.pieces {
                piece[6] = 0x8000;
            }
            enter(&world);
            let slots: Vec<u32> = world.slots.iter().map(|s| s[0]).collect();
            let slots: Vec<u32> = slots.into_iter().filter(|&s| s != NONE).collect();
            let graph = world.graph.as_ptr().cast::<u8>();
            let mut lists = [0u64; 0x160];
            let lists = lists.as_mut_ptr().cast::<u8>();
            let run = |release: Release| {
                for &slot in &slots {
                    let (mut slot, mut any) = (slot, 0u8);
                    // SAFETY: all of it is ours.
                    unsafe { release(graph, &mut slot, lists, &mut any) };
                }
            };
            let what = format!("a ring of up to {long}");
            ns_of(&what, slots.len(), || run(title_release), || run(release));
        }
    }
}
