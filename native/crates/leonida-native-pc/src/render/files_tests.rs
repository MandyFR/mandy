//! What the engine, the storage queue and the slots see of the files' textures, with the card's own bytes read back.

use std::sync::atomic::AtomicBool;

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use super::super::files_card::small::{KEEPS, LARGEST};
use super::super::files_tiles::tests::{described, painted};
use super::super::testgpu::Gpu;
use super::*;

/// A name the books give a texture.
pub(in super::super) const NAME: u64 = HANDLE | 5;

/// What slots were told: which, in which turn, the first level and number of levels it shows (`None`: nothing), and whether more is coming.
type Said = (u32, u32, Option<(u32, u32)>, bool);

#[derive(Default)]
struct Slots {
    turns: Mutex<HashMap<u32, u32>>,
    said: Mutex<Vec<Said>>,
    left: Mutex<Vec<(u32, u32)>>,
    awaited: Mutex<Vec<(u32, u32)>>,
}

impl Shows for Slots {
    fn there(&self, slot: u32, turn: u32) -> bool {
        lock(&self.turns).get(&slot).is_none_or(|t| *t == turn)
    }
    fn arrived(&self, slot: u32, turn: u32, now: &dyn Fn() -> Seen) {
        let (what, coming) = match now() {
            Seen::Here { what, coming } => (what, coming),
            Seen::Coming => (None, true),
            Seen::Nothing => (None, false),
        };
        lock(&self.said).push((slot, turn, what.map(|t| (t.words[4], t.words[5])), coming));
    }
    fn left(&self, slot: u32, turn: u32) {
        lock(&self.left).push((slot, turn));
    }
    fn awaited(&self, slot: u32, turn: u32, now: &dyn Fn() -> bool) {
        if now() {
            lock(&self.awaited).push((slot, turn));
        }
    }
}

/// A texture of the files as the engine knows it, and what is really in it.
struct File {
    key: Key,
    layout: Layout,
    tiled: Vec<u8>,
    pieces: BTreeMap<(u32, u32), Vec<u8>>,
}

impl File {
    fn new(key: Key, seed: u32) -> File {
        let layout = tiles::layout(&key).expect("a layout");
        let (tiled, pieces) = painted(&layout, seed);
        File { key, layout, tiled, pieces }
    }
    fn range(&self, kind: Kind, first: u32, content: Option<u32>) -> Range {
        Range {
            kind,
            desc: self.key,
            first,
            cpu_read: false,
            shifted: false,
            content: content.map(|index| Content { path: 7, index }),
        }
    }
    /// The bytes of the levels from `first` up to `end` of a slice: from, to.
    fn levels(&self, first: u32, end: u32, slice: u32) -> (u64, u64) {
        (tiles::place(&self.layout, end - 1, slice).0, tiles::place(&self.layout, first, slice).1)
    }
}

struct Bench {
    gpu: Gpu,
    port: Arc<Files>,
    slots: Arc<Slots>,
}

impl Bench {
    fn new() -> Option<Bench> {
        Gpu::get().map(Bench::on)
    }

    fn on(gpu: Gpu) -> Bench {
        let port = Files::new(&gpu.device).expect("the books");
        let slots = Arc::new(Slots::default());
        let weak: Weak<Slots> = Arc::downgrade(&slots);
        port.shown_by(weak);
        Bench { gpu, port, slots }
    }

    /// The storage queue's part of a read: the bytes from `offset` on come in pieces, the last ones first, and one of them twice.
    fn read(&self, handle: u64, offset: u64, bytes: &[u8], ok: bool) {
        let at = self.port.read_into(handle, offset, bytes.len() as u64) as usize;
        self.land(at, bytes, ok);
    }

    fn land(&self, at: usize, bytes: &[u8], ok: bool) {
        let step = (bytes.len() / 5).max(1);
        let mut cuts: Vec<(usize, usize)> = (0..bytes.len()).step_by(step).map(|a| (a, (a + step).min(bytes.len()))).collect();
        cuts.reverse();
        let (from, to) = cuts[0];
        cuts.insert(1, (from.saturating_sub(step / 2), to));
        for (n, (from, to)) in cuts.into_iter().enumerate() {
            let Landing::Texture(memory, begins) = self.port.landing(at + from, to - from) else { panic!("the bytes at {from} have no place") };
            assert_eq!(begins, from);
            // SAFETY: memory of the read, whose request this is.
            unsafe { std::ptr::copy_nonoverlapping(bytes[from..].as_ptr(), (at + from) as *mut u8, to - from) };
            self.port.bytes_landed(&memory, begins, to - from, ok || n != 2);
        }
    }

    fn texture(&self, handle: u64) -> Option<Arc<Tex>> {
        self.port.books().get(handle)?.shown.clone()
    }

    /// The handle shows the file's levels from `first` on, every byte of them.
    fn holds(&self, handle: u64, file: &File, first: u32) {
        let tex = self.texture(handle).expect("a texture");
        assert_eq!(tex.held, first);
        for level in first..file.layout.desc.mips {
            let want: Vec<u8> = (0..tiles::slices(&file.layout)).flat_map(|s| file.pieces[&(level, s)].clone()).collect();
            assert!(self.port.card.read(&tex, &file.layout, level).expect("read back") == want, "level {level}");
        }
    }

    /// What slots were told since the last time, by slot.
    fn said(&self) -> Vec<Said> {
        let mut said = std::mem::take(&mut *lock(&self.slots.said));
        said.sort_unstable();
        said
    }

    fn quiet(&self) {
        assert_eq!(self.gpu.complaints(), Vec::<String>::new());
    }
}

/// The words of a view of all levels from `first` on.
fn view_from(first: u32) -> [u32; 10] {
    [0, 4, 0x1688, 0, first, u32::MAX, 0, 0, 0, 0]
}

#[test]
fn released_slots_share_a_batch_until_their_frame_is_due() {
    let mut leaving = Leaving::default();
    leaving.add(2, std::iter::empty());
    assert!(leaving.batches.is_empty());

    leaving.add(2, [(7, 1)].into_iter());
    leaving.add(2, [(9, 1), (7, 2)].into_iter());
    leaving.add(3, [(7, 3)].into_iter());
    assert_eq!(leaving.batches.len(), 2);
    let first = leaving.batches[0].1.as_ptr();
    assert!(leaving.due(1 + FRAMES).is_none());
    let mut due = leaving.due(2 + FRAMES).expect("released slots");
    let gone = due.next().expect("the first frame");
    assert!(due.next().is_none());
    assert_eq!(gone.as_ptr(), first);
    assert_eq!(gone, [(7, 1), (9, 1), (7, 2)]);

    // A release can arrive late. It must stay behind the earlier calls.
    leaving.add(5, [(8, 1)].into_iter());
    leaving.add(3, [(7, 4)].into_iter());
    assert!(leaving.due(4 + FRAMES).unwrap().flatten().eq([(7, 3)]));
    assert!(leaving.due(5 + FRAMES).unwrap().flatten().eq([(8, 1), (7, 4)]));
    assert!(leaving.due(6 + FRAMES).is_none());
}

#[test]
fn a_large_release_keeps_all_its_slots() {
    let mut leaving = Leaving::default();
    let limit = Leaving::BATCH as u32;
    leaving.add(0, (0..limit - 1).map(|slot| (slot, 1)));
    leaving.add(0, [(limit - 1, 1)].into_iter());
    leaving.add(0, [(limit, 1)].into_iter());
    leaving.add(0, (0..limit + 1).map(|slot| (slot, 2)));
    let sizes = leaving.batches.iter().map(|(_, batch)| batch.len());
    assert!(sizes.eq([Leaving::BATCH, 1, Leaving::BATCH + 1]));
    let gone = leaving.due(FRAMES).unwrap().flatten();
    assert!(gone.eq((1..=2).flat_map(|turn| (0..=limit).map(move |slot| (slot, turn)))));
}

#[test]
fn a_texture_is_shown_when_its_last_byte_is_there() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 512, 256, 1, 10, 98), 1);
    let (p, f) = (&b.port, &b.port);
    let handle = p.hand_out(&file.range(Kind::Whole, 2, None));
    assert!(is_handle(handle) && p.wants_reads(handle) && !p.reads_pending(handle));
    // Its view is written before anything is there.
    assert!(matches!(f.view(handle, 40, 3, Some(&view_from(2))), Seen::Nothing));
    let bytes = &file.tiled[..file.layout.bytes_from(2) as usize];
    let at = p.read_into(handle, 0, bytes.len() as u64) as usize;
    p.issued(handle);
    assert!(p.reads_pending(handle));
    // Requests elsewhere are none of ours, and one past the end goes nowhere.
    assert!(matches!(p.landing(at - 4096, 16), Landing::There) && matches!(p.landing(at + bytes.len() - 8, 16), Landing::Across));
    b.land(at, bytes, true);
    assert!(!p.reads_pending(handle) && matches!(p.landing(at, 16), Landing::There));
    assert!(matches!(f.view(handle, 41, 1, None), Seen::Coming));
    f.settle();
    // (The texture's first level is the file's third.)
    assert_eq!(b.said(), [(40, 3, Some((0, u32::MAX)), false), (41, 1, Some((0, u32::MAX)), false)]);
    b.holds(handle, &file, 2);
    let Seen::Here { what: Some(now), coming: false } = f.view(handle, 42, 1, Some(&[0, 4, 0x1688, 0, 3, 2, 0, 0, 0, 0])) else { panic!("it is there") };
    assert_eq!([0, 4, 5].map(|n| now.words[n]), [98, 1, 2]);
    println!("{}", f.line());
    b.quiet();
}

/// The engine asks for finer levels of a texture that lies in one place, and for fewer. What the card has already is not read again.
#[test]
fn a_texture_gets_finer_and_coarser_in_its_place() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 1024, 1024, 1, 11, 98), 2);
    let (p, f) = (&b.port, &b.port);
    let handle = p.hand_out(&file.range(Kind::InPlace, 4, Some(1)));
    b.read(handle, 0, &file.tiled[..file.layout.bytes_from(4) as usize], true);
    p.issued(handle);
    f.settle();
    b.holds(handle, &file, 4);
    // A view that asks for the finest has the finest there is.
    assert!(matches!(f.view(handle, 9, 1, Some(&view_from(1))), Seen::Here { what: Some(_), coming: false }));

    let (from, to) = file.levels(1, 4, 0);
    p.set_levels(handle, 1);
    assert!(p.wants_reads(handle));
    b.read(handle, from, &file.tiled[from as usize..to as usize], true);
    b.holds(handle, &file, 4);
    p.issued(handle);
    assert!(matches!(f.view(handle, 9, 1, Some(&view_from(1))), Seen::Here { what: Some(_), coming: true }));
    f.settle();
    b.holds(handle, &file, 1);
    let fine = b.texture(handle).expect("a texture");
    assert_eq!(b.said(), [(9, 1, Some((0, u32::MAX)), false)]);

    p.set_levels(handle, 5);
    p.issued(handle);
    f.settle();
    b.holds(handle, &file, 5);
    // The same levels again are on the card still, even for another handle.
    p.set_levels(handle, 1);
    assert!(!p.wants_reads(handle));
    p.not_read(to - from);
    p.issued(handle);
    f.settle();
    assert!(Arc::ptr_eq(&fine, &b.texture(handle).expect("a texture")));
    let other = p.hand_out(&file.range(Kind::Whole, 1, Some(1)));
    assert!(!p.wants_reads(other));
    p.issued(other);
    f.settle();
    assert!(Arc::ptr_eq(&fine, &b.texture(other).expect("a texture")));
    b.holds(other, &file, 1);

    // Both handles leave in the same frame. Neither slot is told early.
    assert!(matches!(f.view(other, 10, 2, None), Seen::Here { .. }));
    p.release(handle);
    p.release(other);
    assert!(matches!(f.view(handle, 9, 2, None), Seen::Nothing));
    (1..FRAMES).for_each(|_| f.frame());
    assert!(lock(&b.slots.left).is_empty());
    f.frame();
    assert_eq!(*lock(&b.slots.left), [(9, 1), (10, 2)]);
    drop(fine);
    let kept = f.books().store.kept_bytes;
    assert!(kept > 0);
    assert!(!f.books().store.trim(0).is_empty());
    f.settle();
    let (all, free) = f.card.memory();
    assert_eq!(all, free);
    println!("{}", f.line());
    b.quiet();
}

/// A smaller size of a picture that is on the card in a larger one is copied out of it, and is not kept beside it. Of what is kept, the one that was wanted
/// least goes first.
#[test]
fn a_smaller_one_comes_out_of_the_larger_one() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    let file = File::new(described(3, 1024, 1024, 1, 11, 98), 2);
    let ask = |first: u32, index: u32, reads: bool| {
        let handle = f.hand_out(&file.range(Kind::Whole, first, Some(index)));
        assert_eq!(f.wants_reads(handle), reads, "{index} from {first} on");
        if reads {
            b.read(handle, 0, &file.tiled[..file.layout.bytes_from(first) as usize], true);
        }
        f.issued(handle);
        f.settle();
        b.holds(handle, &file, first);
        handle
    };
    // (The books are locked while somebody looks: once in a line.)
    let kept = || {
        let books = f.books();
        (books.store.kept.len(), books.store.kept_bytes, books.store.within[0])
    };
    let large = ask(1, 1, true);
    let small = ask(3, 1, false);
    assert!(!Arc::ptr_eq(&b.texture(large).expect("a texture"), &b.texture(small).expect("a texture")), "it is a texture of its own");
    f.release(small);
    assert_eq!(kept(), (0, 0, 1), "the larger one is there");
    f.release(large);
    let (n, one, _) = kept();
    assert!(n == 1 && one > 0);
    // Out of one that is only kept, too; and what is larger than what there is has to be read.
    let small = ask(4, 1, false);
    f.release(ask(0, 1, true));
    assert_eq!((kept().0, kept().2), (1, 2), "the one from level 1 on is in it");
    f.release(small);
    assert_eq!((kept().0, kept().2, f.counts.out_of.load(Relaxed)), (1, 3, 2));

    // Another picture that was wanted three times outlives one that was wanted once and let go later.
    for n in 0..3 {
        f.release(ask(1, 2, n == 0));
    }
    assert_eq!(f.books().store.again, [2, 2 * one]);
    f.release(ask(1, 3, true));
    let names = || f.books().store.kept.values().map(|n| n.index).collect::<Vec<_>>();
    assert_eq!(names(), [1, 3, 2]);
    assert_eq!(f.books().store.trim(one).len(), 2);
    assert_eq!(names(), [2]);
    // One that comes later begins where the last one had to go.
    f.release(ask(1, 4, true));
    {
        let mut books = f.books();
        let store = &mut books.store;
        assert!(store.bar >= 1 && store.kept.keys().all(|k| k.0 > store.bar), "{}: {:?}", store.bar, store.kept);
        store.trim(0);
        assert!(store.kept.is_empty() && store.named.is_empty() && store.kept_bytes == 0);
    }
    b.quiet();
}

/// No card needed: which of those nobody has goes first.
#[test]
fn what_is_wanted_often_and_what_is_small_stays_longer() {
    const KIB: u64 = 1 << 10;
    let mut s = Store { learns: true, ..Store::default() };
    let name = |index| Name { path: 1, index, first: 0 };
    for (index, times) in [(1, 1), (2, 3)] {
        (0..times).for_each(|_| s.want(name(index)));
    }
    let large = 4096 * KIB;
    assert!(s.rank(name(1), large) < s.rank(name(2), large));
    assert!(s.rank(name(2), large) < s.rank(name(1), 16 * KIB), "a small one takes the room of nobody");
    s.bar = 10 * s.rank(name(2), large);
    assert!(s.rank(name(1), large) > s.bar, "one that is let go now comes behind those that went");
    // The counts do not grow without end.
    (10..COUNTED as u32 + 8).for_each(|n| s.want(name(n)));
    assert_eq!(s.wanted.len(), COUNTED);
    s.want(name(5));
    assert_eq!((s.wanted.len(), s.wanted[&name(2)], s.wanted[&name(5)]), (2, 1, 1));
    s.learns = false;
    assert_eq!([s.rank(name(1), KIB), s.rank(name(2), large)], [0, 0], "the first that came goes first");
}

#[test]
fn reads_that_fail_leave_what_was_there() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 512, 512, 1, 10, 71), 3);
    let (p, f) = (&b.port, &b.port);
    let handle = p.hand_out(&file.range(Kind::InPlace, 3, None));
    b.read(handle, 0, &file.tiled[..file.layout.bytes_from(3) as usize], false);
    p.issued(handle);
    f.settle();
    assert!(b.texture(handle).is_none() && !p.reads_pending(handle));
    // The levels in front of those that never came are worth nothing by themselves ...
    let (from, to) = file.levels(2, 3, 0);
    p.set_levels(handle, 2);
    b.read(handle, from, &file.tiled[from as usize..to as usize], true);
    p.issued(handle);
    f.settle();
    assert!(b.texture(handle).is_none());
    // ... but a read of everything brings those too.
    p.set_levels(handle, 0);
    b.read(handle, 0, &file.tiled, true);
    p.issued(handle);
    f.settle();
    b.holds(handle, &file, 0);
    // And if one fails now, the picture stays.
    p.set_levels(handle, 2);
    p.issued(handle);
    p.set_levels(handle, 1);
    let (from, to) = file.levels(1, 2, 0);
    b.read(handle, from, &file.tiled[from as usize..to as usize], false);
    p.issued(handle);
    f.settle();
    b.holds(handle, &file, 2);
    b.quiet();
}

/// Slices are read one by one; some cubes are described as smaller ones when they have fewer levels; a volume's slices share their tiles.
#[test]
fn arrays_cubes_and_volumes_come_as_the_engine_reads_them() {
    let Some(b) = Bench::new() else { return };
    let (p, f) = (&b.port, &b.port);
    let array = File::new(described(3, 512, 512, 3, 10, 98), 4);
    let handle = p.hand_out(&array.range(Kind::InPlace, 3, None));
    let all = |first: u32, end: u32| {
        for slice in [2, 0, 1] {
            let (from, to) = array.levels(first, end, slice);
            b.read(handle, from, &array.tiled[from as usize..to as usize], true);
        }
    };
    all(3, 10);
    p.issued(handle);
    p.set_levels(handle, 1);
    all(1, 3);
    p.issued(handle);
    f.settle();
    b.holds(handle, &array, 1);

    let cube = File::new(described(3, 256, 256, 6, 9, 95), 5);
    let smaller = {
        let mut k = cube.key;
        (k[4], k[6], k[7]) = (64, 64, 6 | 7 << 16);
        File::new(k, 6)
    };
    let range = Range { shifted: true, ..cube.range(Kind::Whole, 2, None) };
    let handle = p.hand_out(&range);
    b.read(handle, 0, &smaller.tiled, true);
    p.issued(handle);
    f.settle();
    let tex = b.texture(handle).expect("a cube");
    for level in 0..7 {
        let want: Vec<u8> = (0..6).flat_map(|s| smaller.pieces[&(level, s)].clone()).collect();
        assert!(f.card.read(&tex, &cube.layout, level + 2).expect("read back") == want, "level {level} of the cube");
    }
    let Seen::Here { what: Some(t), .. } = f.view(handle, 5, 1, Some(&[0, 9, 0x1688, 0, 2, 7, 0, 0, 0, 0])) else { panic!("a cube's view") };
    assert_eq!([1, 4, 5].map(|n| t.words[n]), [9, 0, 7]);

    let volume = File::new(described(4, 64, 64, 32, 7, 28), 7);
    let handle = p.hand_out(&volume.range(Kind::Whole, 0, None));
    b.read(handle, 0, &volume.tiled, true);
    p.issued(handle);
    f.settle();
    b.holds(handle, &volume, 0);
    println!("{}", f.line());
    b.quiet();
}

/// Textures that come whole with their resource: the title's memory is free at once, its functions that look into the bytes are answered, and the
/// texture lives as long as something of the title's names it.
#[test]
fn a_loaded_texture_lives_as_long_as_something_names_it() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 256, 256, 1, 9, 99), 8);
    let (p, f) = (&b.port, &b.port);
    let load = || {
        let bytes = file.tiled.clone();
        let handle = p.hand_out_loaded(&Loaded { desc: file.key, memory: bytes.as_ptr() as usize, size: bytes.len() as u64, row_prefix_len: 4096 });
        drop(bytes);
        handle
    };
    let handle = load();
    assert!(p.is_loaded(handle) && matches!(f.view(handle, 70, 1, None), Seen::Coming));
    assert_eq!(p.memory_start(handle, 4096).as_deref(), Ok(&file.tiled[..4096]));
    f.settle();
    b.holds(handle, &file, 0);
    assert_eq!(b.said().len(), 1);
    let image = p.level_image(handle, 2).expect("an image");
    assert_eq!((image.width, image.height, image.row_bytes, image.rows), (64, 64, 256, 16));
    assert!(image.bytes[..] == file.pieces[&(2, 0)][..]);

    p.field_names(handle, true);
    let mut asked = file.key;
    asked[11] = 0;
    assert!(matches!(f.object_asked(handle, &asked), Asked::Given), "how it lies in memory may be left out");
    asked[8] = 98;
    assert!(matches!(f.object_asked(handle, &asked), Asked::Refused));
    assert!(p.level_image(handle, 2).is_none(), "the title may have written into its object");
    p.field_names(handle, false);
    assert!(p.is_loaded(handle));
    f.object_gone(handle);
    assert!(!p.is_loaded(handle) && f.now(handle, None, Duration::ZERO).is_none());
    // One that ends before the card has it comes to nothing, and nobody is told of it.
    let handle = load();
    assert!(matches!(f.view(handle, 71, 1, None), Seen::Coming));
    p.field_names(handle, false);
    f.settle();
    assert!(b.said().is_empty());
    assert_eq!(f.counts.stale.load(Relaxed), 0);
    println!("{}", f.line());
    b.quiet();
}

/// Work that reads a texture on its way waits for it, and nobody waits for one that is not.
/// A texture in the title's own memory: it is what lies there when somebody asks for it, and again whenever the title says that it wrote it.
#[test]
fn a_texture_in_the_titles_memory_follows_what_the_title_writes() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    let files: Vec<File> = (0..4).map(|n| File::new(described(3, 300, 200, 1, 9, 28), 70 + n)).collect();
    let mut memory = files[0].tiled.clone();
    let at = memory.as_ptr() as u64;
    let key = files[0].key;
    assert_eq!((f.known(at, &key), f.plain(0, &key)), (None, None));
    let handle = f.plain(at, &key).expect("a handle");
    assert_eq!((f.plain(at, &key), f.known(at, &key)), (Some(handle), Some(handle)), "one for all who ask");
    assert!(matches!(f.view(handle, 5, 1, Some(&view_from(0))), Seen::Coming));
    f.settle();
    b.holds(handle, &files[0], 0);
    assert_eq!(b.said(), [(5, 1, Some((0, u32::MAX)), false)]);
    // Written anew: whoever shows it is told to wait first, and the older one stays whole as long as somebody has it.
    let first = b.texture(handle).expect("the first");
    memory.copy_from_slice(&files[1].tiled);
    b.port.memory_written(at);
    assert_eq!(lock(&b.slots.awaited).drain(..).collect::<Vec<_>>(), [(5, 1)]);
    assert!(matches!(f.view(handle, 6, 1, None), Seen::Here { coming: true, .. }));
    // (And once more before that one is there.)
    memory.copy_from_slice(&files[2].tiled);
    b.port.memory_written(at);
    f.settle();
    b.holds(handle, &files[2], 0);
    let said = b.said();
    assert!(said.contains(&(5, 1, Some((0, u32::MAX)), false)) && said.iter().any(|s| s.0 == 6 && !s.3), "{said:?}");
    assert!(!Arc::ptr_eq(&first, &b.texture(handle).expect("another")));
    assert_eq!(f.counts.plain.load(Relaxed), 2, "nobody had begun to read the first of the two");
    // And once more while it is read already: that one comes behind it.
    memory.copy_from_slice(&files[1].tiled);
    b.port.memory_written(at);
    let load = lock(&f.loads.0).pop_front().expect("one on its way");
    f.lay(&load);
    memory.copy_from_slice(&files[2].tiled);
    b.port.memory_written(at);
    f.settle();
    b.holds(handle, &files[2], 0);
    assert_eq!(f.counts.plain.load(Relaxed), 4);
    b.said();
    // The same bytes again are no new texture, but whoever waits is told.
    let made = b.texture(handle).expect("the last");
    b.port.memory_written(at);
    f.settle();
    assert!(Arc::ptr_eq(&made, &b.texture(handle).expect("the same")) && b.said().iter().all(|s| !s.3 && s.0 >= 5));
    // A write nobody tells of is seen when it was there twice.
    memory.copy_from_slice(&files[3].tiled);
    f.look_over();
    f.settle();
    b.holds(handle, &files[2], 0);
    f.look_over();
    f.settle();
    b.holds(handle, &files[3], 0);
    assert_eq!(f.counts.unsaid.load(Relaxed), 1);
    // Its object goes: what is in the memory then is of no interest until somebody asks again.
    f.memory_left(at);
    memory.copy_from_slice(&files[0].tiled);
    for _ in 0..3 {
        f.look_over();
    }
    f.settle();
    b.holds(handle, &files[3], 0);
    assert_eq!(f.plain(at, &key), Some(handle));
    f.settle();
    b.holds(handle, &files[0], 0);
    // No slot shows it any more: it is forgotten after a while. Memory that cannot be read shows nothing, and nobody waits for it for ever.
    lock(&b.slots.turns).extend([(5, 2), (6, 2)]);
    f.look_over();
    f.frame.fetch_add(ALONE - 1, Relaxed);
    f.look_over();
    assert_eq!(f.known(at, &key), Some(handle));
    f.frame.fetch_add(1, Relaxed);
    f.look_over();
    assert_eq!(f.known(at, &key), None);
    b.said();
    let nowhere = f.plain(0x10000, &key).expect("a handle");
    assert!(matches!(f.view(nowhere, 9, 1, None), Seen::Coming));
    f.settle();
    assert_eq!(b.said(), [(9, 1, None, false)]);
    assert!(f.now(nowhere, None, Duration::from_millis(1)).is_none());
    assert!(b.gpu.complaints().is_empty());
}

/// What each slot heard last: the texture it shows, and whether it waits for another.
#[derive(Default)]
struct Last(Mutex<[(Option<ID3D12Resource>, bool); 6]>, AtomicU64);

impl Last {
    /// Somebody else has the slot for a while, as a thread that writes a view into it does.
    fn held_up(&self) {
        let n = self.1.fetch_add(1, Relaxed).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 52;
        if n < 512 {
            (0..n * 32).for_each(|_| std::hint::spin_loop());
        }
    }
}

impl Shows for Last {
    fn there(&self, _: u32, _: u32) -> bool {
        true
    }
    fn arrived(&self, slot: u32, _: u32, now: &dyn Fn() -> Seen) {
        self.held_up();
        let its = &mut lock(&self.0)[slot as usize];
        match now() {
            Seen::Here { what, coming } => *its = (what.map(|t| t.resource().clone()), coming),
            Seen::Coming => its.1 = true,
            Seen::Nothing => *its = (None, false),
        }
    }
    fn left(&self, _: u32, _: u32) {}
    fn awaited(&self, slot: u32, _: u32, now: &dyn Fn() -> bool) {
        self.held_up();
        let its = &mut lock(&self.0)[slot as usize];
        if now() {
            its.1 = true;
        }
    }
}

/// The title writes a texture again and again while threads bring it. Whenever it pauses, every slot shows what was written last and waits for nothing.
#[test]
fn the_last_word_is_the_last_write() {
    const SLOTS: u32 = 6;
    let Some(gpu) = Gpu::get() else { return };
    let files = Files::new(&gpu.device).expect("the books");
    let last = Arc::new(Last::default());
    let weak: Weak<Last> = Arc::downgrade(&last);
    files.shown_by(weak);
    let port = files.clone();
    let pictures: Vec<File> = (0..2).map(|n| File::new(described(3, 16, 16, 1, 1, 28), 90 + n)).collect();
    let memory = pictures[0].tiled.clone();
    let at = memory.as_ptr() as u64;
    let handle = files.plain(at, &pictures[0].key).expect("a handle");
    for slot in 0..SLOTS {
        files.view(handle, slot, 1, None);
    }
    let stop = AtomicBool::new(false);
    let mut wrong = Vec::new();
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                while !stop.load(Relaxed) {
                    let next = lock(&files.loads.0).pop_front();
                    match next {
                        Some(l) => files.lay(&l),
                        None => std::thread::yield_now(),
                    }
                }
            });
        }
        s.spawn(|| {
            let mut worker = Worker::default();
            while !stop.load(Relaxed) {
                worker.turn(&files.card, &mut |d| files.done(d));
                std::thread::yield_now();
            }
        });
        for n in 0..1500usize {
            for k in 0..1 + n % 4 {
                let new = &pictures[(n + k) % 2].tiled;
                // SAFETY: the test's own memory, which the threads only read through Windows.
                unsafe { std::ptr::copy_nonoverlapping(new.as_ptr(), at as *mut u8, new.len()) };
                port.memory_written(at);
                (0..(n * 7 + k * 13) % 40).for_each(|_| std::hint::spin_loop());
            }
            let right = || {
                let shown = files.books().get(handle).filter(|r| r.flying == 0).and_then(|r| r.shown.clone()).and_then(|t| t.there()).map(|t| t.resource.clone());
                shown.is_some() && lock(&last.0).iter().all(|(what, coming)| !coming && *what == shown)
            };
            let began = Instant::now();
            while !right() && began.elapsed() < Duration::from_millis(500) {
                std::thread::yield_now();
            }
            if !right() {
                wrong.push((n, lock(&last.0).iter().map(|l| l.1).collect::<Vec<_>>()));
                if wrong.len() == 8 {
                    break;
                }
            }
        }
        stop.store(true, Relaxed);
    });
    assert!(wrong.is_empty(), "rounds after which a slot still waited (true) or showed an older one: {wrong:?}");
    assert_eq!(gpu.complaints(), Vec::<String>::new());
}

#[test]
fn whoever_needs_a_texture_on_its_way_waits_for_it() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 1024, 512, 1, 11, 98), 9);
    let (p, f) = (&b.port, &b.port);
    let handle = p.hand_out(&file.range(Kind::Whole, 0, None));
    let began = Instant::now();
    assert!(f.now(handle, None, Duration::from_secs(5)).is_none() && began.elapsed() < Duration::from_secs(1));
    b.read(handle, 0, &file.tiled, true);
    p.issued(handle);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            f.settle();
        });
        assert!(f.now(handle, None, Duration::from_secs(5)).is_some());
    });
    assert!(f.now(handle, None, Duration::ZERO).is_some());
    b.quiet();
}

/// Many are to go to the card, and one of the last is what a slot stands still for: it is the first to come. The others come as well.
#[test]
fn what_is_waited_for_comes_before_the_rest() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 256, 256, 1, 9, 98), 3);
    let handles: Vec<u64> = (0..40).map(|_| b.port.hand_out(&file.range(Kind::Whole, 0, None))).collect();
    for (&handle, slot) in handles.iter().zip(0u32..) {
        b.read(handle, 0, &file.tiled, true);
        b.port.issued(handle);
        assert!(matches!(b.port.view(handle, slot, 1, None), Seen::Coming));
    }
    let shown = |slot: u32| lock(&b.slots.said).iter().any(|said| said.0 == slot);
    std::thread::scope(|s| {
        let one = s.spawn(|| b.port.wait(Duration::from_secs(20), &For::Slot(33, None), || shown(33)));
        let other = s.spawn(|| b.port.now(handles[37], None, Duration::from_secs(20)).is_some());
        // (On a full PC a thread may begin late, and who waits may have to try several times: nothing is brought before both are put forward.)
        let began = Instant::now();
        while b.port.card.put_first() < 2 && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(1));
        }
        b.port.settle();
        assert!(one.join().expect("he goes on") && other.join().expect("and he"));
    });
    let mut said: Vec<u32> = lock(&b.slots.said).iter().map(|s| s.0).collect();
    said[..2].sort_unstable();
    assert_eq!(said, [33, 37].into_iter().chain((0..40).filter(|n| ![33, 37].contains(n))).collect::<Vec<_>>());
    b.holds(handles[33], &file, 0);
    b.quiet();
}

/// What whoever waits looks at, and how another thread has it for as long as it is at something: the books, and what is to be laid out and to be sent.
type Holds = (&'static str, fn(&Files, &dyn Fn()));
const HOLDS: [Holds; 3] = [
    ("the books", |f, at_it| {
        let _books = f.books();
        at_it();
    }),
    ("what is to be laid out", |f, at_it| {
        let _loads = lock(&f.loads.0);
        at_it();
    }),
    ("what is to be sent", |f, at_it| {
        let _jobs = f.card.jobs_held();
        at_it();
    }),
];

/// A texture whose bytes are on their way, and nobody brings it.
fn on_its_way(b: &Bench) -> u64 {
    let file = File::new(described(3, 256, 256, 1, 9, 98), 3);
    let handle = b.port.hand_out(&file.range(Kind::Whole, 0, None));
    b.read(handle, 0, &file.tiled, true);
    b.port.issued(handle);
    handle
}

/// Whoever waits goes on when his time is over, though another thread is still at something long with what he looks at.
#[test]
fn a_wait_ends_in_its_time_whoever_has_what_it_looks_at() {
    // (So long that a full PC does not make twice as much of it.)
    const TIME: Duration = Duration::from_millis(400);
    const LONG: Duration = Duration::from_secs(2);
    let Some(b) = Bench::new() else { return };
    let handle = on_its_way(&b);
    let waits: [(&str, &dyn Fn() -> bool); 2] = [
        ("for a slot, and says so", &|| b.port.wait(TIME, &For::Slot(7, None), || false) || b.port.said_of(7).is_empty()),
        ("for what a handle shows", &|| b.port.now(handle, None, TIME).is_some()),
    ];
    let mut wrong = Vec::new();
    // (What a handle shows only the books say: whoever asks that waits for them.)
    let all = HOLDS.into_iter().flat_map(|h| waits.map(|w| (h, w))).filter(|(h, w)| (h.0, w.0) != (HOLDS[0].0, waits[1].0));
    for ((what, hold), (who, wait)) in all {
        let ((has, held), (goes, over)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        std::thread::scope(|s| {
            let port = &b.port;
            s.spawn(move || {
                hold(port, &|| {
                    has.send(()).expect("he is there");
                    let _ = over.recv_timeout(LONG);
                });
            });
            held.recv().expect("he has it");
            let began = Instant::now();
            let came = wait();
            let took = began.elapsed();
            drop(goes);
            if came || !(TIME..2 * TIME).contains(&took) {
                wrong.push(format!("{who}, while another has {what}: {came} after {took:?}"));
            }
        });
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    b.port.settle();
    b.quiet();
}

/// The books and the jobs say who had them when somebody waited long for them: here it is this test.
#[test]
fn whoever_has_the_books_or_the_jobs_for_long_is_known() {
    /// Has it while the other is at something, and says at which line it took it.
    type Has = fn(&Files, &dyn Fn()) -> u32;
    // (The notes are everybody's: another test's wait may be the longer one.)
    let Some(b) = Gpu::alone().map(Bench::on) else { return };
    let all: [(&str, Has, fn(&Bench), &str); 2] = [
        (
            "the textures' books",
            |f, at_it| {
                let (at, _books) = (line!(), f.books());
                at_it();
                at
            },
            |b| drop(b.port.view(NAME, 7, 1, None)),
            "files.rs",
        ),
        (
            "the textures' jobs",
            |f, at_it| {
                let (at, _jobs) = (line!(), f.card.jobs_held());
                at_it();
                at
            },
            |b| {
                on_its_way(b);
            },
            "files_card.rs",
        ),
    ];
    for (name, has_it, wants, wanted_in) in all {
        // (What an earlier test left.)
        drop(slow::waited_for(name));
        let (has, held) = std::sync::mpsc::channel();
        let at = std::thread::scope(|s| {
            let port = &b.port;
            let one = s.spawn(move || {
                has_it(port, &|| {
                    has.send(()).expect("he is there");
                    std::thread::sleep(Duration::from_millis(120));
                })
            });
            held.recv().expect("he has it");
            wants(&b);
            one.join().expect("he goes on")
        });
        let waited = slow::waited_for(name).unwrap_or_else(|| panic!("nobody says who had {name}"));
        assert_eq!(waited.by.map(|by| (by.file(), by.line())), Some((file!(), at)), "{name}");
        assert_eq!(waited.here.file().rsplit(['/', '\\']).next(), Some(wanted_in), "{name}");
    }
    b.port.settle();
    b.quiet();
}

/// Two wait, and a third has the books: whoever looks into them in the middle of his wait only tries, or he would keep the other from going on in time.
#[test]
fn nobody_who_waits_keeps_another_from_going_on_in_time() {
    const TIME: Duration = Duration::from_millis(300);
    let Some(b) = Bench::new() else { return };
    let handle = on_its_way(&b);
    let looks: [(&str, &(dyn Fn() -> bool + Sync)); 2] = [
        ("what a handle shows", &|| b.port.now(handle, None, 4 * TIME).is_some()),
        ("a picture for the processor", &|| b.port.level_image(handle, 0).is_some()),
    ];
    let mut wrong = Vec::new();
    for (what, look) in looks {
        let ((begins, begun), (has, held)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
        std::thread::scope(|s| {
            let port = &b.port;
            s.spawn(move || {
                port.ranks.join();
                begins.send(()).expect("the other is there");
                // (Lent a rank: so the first one waits.)
                let above = crate::engine::order::above_the_rest().0;
                let began = Instant::now();
                // SAFETY: the calling thread's own.
                while unsafe { windows::Win32::System::Threading::GetThreadPriority(windows::Win32::System::Threading::GetCurrentThread()) } != above {
                    assert!(began.elapsed() < Duration::from_secs(10), "nobody waits");
                    std::thread::sleep(Duration::from_millis(1));
                }
                let _books = port.books();
                // (He looks again meanwhile.)
                std::thread::sleep(Duration::from_millis(50));
                has.send(()).expect("the other is there");
                std::thread::sleep(3 * TIME);
            });
            begun.recv().expect("he is one of them");
            s.spawn(move || assert!(!look(), "nobody brings it"));
            held.recv().expect("he has them");
            let began = Instant::now();
            port.wait(TIME, &For::Slot(7, None), || false);
            let took = began.elapsed();
            if !(TIME..2 * TIME).contains(&took) {
                wrong.push(format!("beside one who looks at {what}: {took:?}"));
            }
        });
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    b.port.settle();
    b.quiet();
}

/// "Nothing" is no answer to what a handle shows, though its time is over and another thread still has the books: the engine may keep what it made of that.
#[test]
fn what_a_handle_shows_is_said_however_long_another_has_the_books() {
    let Some(b) = Bench::new() else { return };
    let handle = on_its_way(&b);
    b.port.settle();
    let (has, held) = std::sync::mpsc::channel();
    std::thread::scope(|s| {
        let port = &b.port;
        s.spawn(move || {
            let _books = port.books();
            has.send(()).expect("he is there");
            std::thread::sleep(Duration::from_millis(100));
        });
        held.recv().expect("he has them");
        assert!(b.port.now(handle, None, Duration::from_millis(10)).is_some());
    });
    b.quiet();
}

/// The time another thread has the books is not his who waits for a texture on its way, whether that one has them from the start or takes them in the
/// middle of the wait: it is brought as soon as they are free, and he gets it. (Whoever is told "nothing" goes on without what is in it, and that is lost.)
#[test]
fn a_texture_on_its_way_is_not_missed_while_another_has_the_books() {
    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
    const TIME: Duration = Duration::from_millis(500);
    let Some(b) = Bench::new() else { return };
    let above = crate::engine::order::above_the_rest().0;
    let file = File::new(described(3, 256, 256, 1, 9, 99), 8);
    let looks: [(&str, Duration, &dyn Fn(u64) -> bool); 2] = [
        ("what a handle shows", TIME, &|handle| b.port.now(handle, None, TIME).is_some()),
        ("a picture for the processor", LOOK, &|handle| b.port.level_image(handle, 0).is_some()),
    ];
    let mut missed = Vec::new();
    for ((what, limit, look), begins) in looks.into_iter().flat_map(|l| ["from the start", "in the middle"].map(|begins| (l, begins))) {
        let loaded = Loaded { desc: file.key, memory: file.tiled.as_ptr() as usize, size: file.tiled.len() as u64, row_prefix_len: 0 };
        let handle = b.port.hand_out_loaded(&loaded);
        let ((has, held), (goes, gone)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
        std::thread::scope(|s| {
            let port = &b.port;
            s.spawn(move || {
                port.ranks.join();
                if begins == "in the middle" {
                    has.send(()).expect("the other is there");
                    // (He is lent a rank: so somebody waits, and has seen the books.)
                    let began = Instant::now();
                    // SAFETY: the calling thread's own.
                    while unsafe { GetThreadPriority(GetCurrentThread()) } != above {
                        assert!(began.elapsed() < Duration::from_secs(10), "nobody waits");
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                let books = port.books();
                let _ = has.send(());
                std::thread::sleep(limit + Duration::from_millis(200));
                drop(books);
                goes.send(()).expect("the other is there");
            });
            s.spawn(move || {
                port.ranks.join();
                gone.recv().expect("he had them");
                port.settle();
            });
            held.recv().expect("he is there");
            if !look(handle) {
                missed.push(format!("{what}, the books gone {begins}"));
            }
        });
    }
    assert!(missed.is_empty(), "{missed:#?}");
    b.quiet();
}

/// Another takes the books whenever somebody has looked into them, and keeps them past the end of his time: what he lost is given back once, and then he goes
/// on without it.
#[test]
fn the_time_that_was_lost_is_given_back_once() {
    const TIME: Duration = Duration::from_millis(400);
    let Some(b) = Bench::new() else { return };
    let (looks, looked) = std::sync::mpsc::channel();
    let took = std::thread::scope(|s| {
        let port = &b.port;
        s.spawn(move || {
            // (Not without end: neither is the test, whatever becomes of the one who waits.)
            for _ in 0..6 {
                if looked.recv().is_err() {
                    break;
                }
                let books = port.books();
                std::thread::sleep(TIME + Duration::from_millis(20));
                while looked.try_recv().is_ok() {}
                drop(books);
            }
        });
        let began = Instant::now();
        port.look_for(NAME, TIME, move |_| {
            let _ = looks.send(());
            false
        });
        began.elapsed()
    });
    assert!((2 * TIME..3 * TIME).contains(&took), "{took:?}");
    b.quiet();
}

/// What is before a texture somebody waits for, at each step of its way: asked by its handle, or by a slot that is to show it.
#[test]
fn what_is_before_a_texture_is_known_at_each_step_of_its_way() {
    let Some(b) = Bench::new() else { return };
    let way = |handle: u64| b.port.stands(&For::Handle(handle), brought::LONG, 0, AT_A_TIME).way;
    let [first, second] = [0; 2].map(|_| on_its_way(&b));
    assert_eq!(way(first), Way::ToSend(0, 0));
    assert!(matches!(way(second), Way::ToSend(1, bytes) if bytes >= 256 * 256 / 2), "{:?}", way(second));
    // (What somebody waits for goes before the rest.)
    b.port.first(&For::Handle(second));
    assert!(way(second) == Way::ToSend(0, 0) && matches!(way(first), Way::ToSend(1, bytes) if bytes > 0), "{:?}", way(first));
    // The title's own have to be laid out first.
    let files = [91, 92].map(|seed| File::new(described(3, 128, 64, 1, 7, 28), seed));
    let own = files.each_ref().map(|f| b.port.plain(f.tiled.as_ptr() as u64, &f.key).expect("a handle"));
    assert_eq!(own.map(way), [Way::ToLayOut(0), Way::ToLayOut(1)]);
    assert!(matches!(b.port.view(own[1], 4, 1, None), Seen::Coming) && matches!(b.port.view(second, 3, 1, None), Seen::Coming));
    std::thread::sleep(Duration::from_millis(3));
    let [of_own, of_file, of_nobody] = [4, 3, 5].map(|slot| b.port.stands(&For::Slot(slot, None), brought::LONG, 0, AT_A_TIME));
    let what = of_own.what.expect("the slot's");
    assert_eq!((what.key, what.own, what.came, of_own.way), (files[1].key, true, 0, Way::ToLayOut(1)));
    assert!(what.asked.is_some_and(|asked| (Duration::from_millis(3)..Duration::from_secs(5)).contains(&asked)), "{what:?}");
    assert!(of_file.what.is_some_and(|what| !what.own) && of_nobody.what.is_none());
    b.port.settle();
    let there = b.port.stands(&For::Slot(4, None), brought::LONG, 0, AT_A_TIME);
    assert!(matches!(there, Stands { what: Some(What { came: 1, asked: None, .. }), way: Way::Over, lists: Some(0), held_back: false, .. }), "{there:?}");
    b.quiet();
}

/// Of several on their way the first one says since when.
#[test]
fn a_texture_is_on_its_way_since_the_first_of_those_that_are() {
    let mut r = Record::new(described(3, 64, 64, 1, 1, 28), None, Kind::Whole);
    assert!(r.asked.is_none());
    r.goes_out();
    let first = r.asked.expect("since now");
    std::thread::sleep(Duration::from_millis(2));
    r.goes_out();
    assert_eq!((r.flying, r.asked), (2, Some(first)));
    r.flying = 0;
    r.goes_out();
    assert!(r.asked > Some(first), "nothing was on its way in between");
}

/// A game has some 46,000 textures. Which of them is waited for is looked for a part at a time, as the wait goes on, and nobody has the books for long.
#[test]
fn whose_texture_a_slot_shows_is_found_among_many_in_the_course_of_the_wait() {
    let Some(b) = Bench::new() else { return };
    let many = 2 * AT_A_TIME + 10;
    let (first, gone) = {
        let mut books = b.port.books();
        let record = || Record::new(described(3, 64, 64, 1, 1, 28), None, Kind::Whole);
        // (A place that another handle had before: its generation is another one.)
        let gone = books.insert(record()).expect("a handle");
        drop(books.remove(gone, 0));
        let all: Vec<u64> = (0..many).map(|_| books.insert(record()).expect("a handle")).collect();
        books.get(all[0]).expect("there").slots.insert(8, (1, None));
        let mut of = |slot, from, part, now| books.of_slot(slot, from, part, &|turn| turn == now);
        assert_eq!([of(8, 0, AT_A_TIME, 1), of(8, AT_A_TIME, AT_A_TIME, 1), of(8, 0, 0, 1), of(9, 0, AT_A_TIME, 1), of(8, 0, AT_A_TIME, 2)], [Some(all[0]), None, None, None, None]);
        (all[0], gone)
    };
    assert_ne!(first, gone);
    let handle = on_its_way(&b);
    assert!(matches!(b.port.view(handle, 3, 1, None), Seen::Coming));
    let who = For::Slot(3, None);
    let mut stands = b.port.stands(&who, brought::LONG, 0, AT_A_TIME);
    let mut looks = 1;
    while stands.what.is_none() && looks < 10 {
        stands = b.port.stands(&who, brought::LONG + Duration::from_millis(looks), stands.asked, AT_A_TIME);
        looks += 1;
    }
    assert_eq!((looks, stands.after, stands.way), (3, brought::LONG + Duration::from_millis(2), Way::ToSend(0, 0)));
    // And so in a wait.
    assert!(!b.port.wait(Duration::from_millis(400), &who, || false));
    let said = lock(&b.port.long).said.pop().expect("a line");
    assert!(said.contains(", in vain: 256x256, format 98, "), "{said}");
    b.port.settle();
    b.quiet();
}

/// A slot that shows something else by now is still among those of the texture it showed before. The line is of the one it shows.
#[test]
fn a_slot_is_known_by_what_it_shows_in_its_present_turn() {
    let Some(b) = Bench::new() else { return };
    let files = [93, 94].map(|seed| File::new(described(3, 128, 64, 1, 7, 28), seed));
    let own = b.port.plain(files[0].tiled.as_ptr() as u64, &files[0].key).expect("a handle");
    let of_file = on_its_way(&b);
    let what = || b.port.stands(&For::Slot(3, None), brought::LONG, 0, AT_A_TIME).what.map(|what| what.own);
    lock(&b.slots.turns).insert(3, 1);
    assert!(matches!(b.port.view(own, 3, 1, None), Seen::Coming));
    assert_eq!(what(), Some(true));
    lock(&b.slots.turns).insert(3, 2);
    assert_eq!(what(), None, "another view is being written");
    assert!(matches!(b.port.view(of_file, 3, 2, None), Seen::Coming));
    assert_eq!(what(), Some(false));
    b.port.settle();
    b.quiet();
}

/// Who waited for a texture that is there goes on, and looks for nothing. Of several who wait one looks at a time, and the others' lines say what is known without that.
#[test]
fn nobody_looks_for_what_has_come_or_while_another_looks() {
    let Some(b) = Bench::new() else { return };
    let handle = on_its_way(&b);
    let file = File::new(described(3, 128, 64, 1, 7, 28), 95);
    let own = b.port.plain(file.tiled.as_ptr() as u64, &file.key).expect("a handle");
    assert!(matches!(b.port.view(handle, 3, 1, None), Seen::Coming) && matches!(b.port.view(own, 4, 1, None), Seen::Coming));
    let looked = || b.port.looked.load(Relaxed);
    let began = Instant::now();
    assert!(b.port.wait(Duration::from_secs(20), &For::Slot(3, None), || began.elapsed() >= brought::LONG));
    assert_eq!(looked(), 0);
    let wait = |slot| {
        assert!(!b.port.wait(Duration::from_millis(30), &For::Slot(slot, None), || false));
        b.port.said().pop().expect("a line")
    };
    b.port.looks.store(true, Relaxed);
    let said = [3, 4].map(wait);
    assert!(said[0].contains(", in vain: nobody could say which; ") && said[1].contains(", in vain: 128x64, format 28, 7 levels, the title writes it itself, "), "{said:?}");
    assert_eq!(looked(), 0);
    b.port.looks.store(false, Relaxed);
    assert!(wait(3).contains(", in vain: 256x256, format 98, "));
    assert_eq!((looked(), b.port.looks.load(Relaxed)), (1, false));
    b.port.settle();
    b.quiet();
}

/// Who waits has lost enough: what another thread has is not waited for as well.
#[test]
fn nobody_is_waited_for_to_learn_what_is_before_a_texture() {
    let Some(b) = Bench::new() else { return };
    let handle = on_its_way(&b);
    let held = |what: &str, has: &dyn Fn() -> Stands| {
        let began = Instant::now();
        let stands = has();
        assert!(began.elapsed() < Duration::from_millis(500), "{what}");
        stands
    };
    let books = b.port.books();
    let stands = std::thread::scope(|s| s.spawn(|| held("the books", &|| b.port.stands(&For::Handle(handle), brought::LONG, 0, AT_A_TIME))).join().expect("he goes on"));
    assert_eq!((stands.what, stands.way), (None, Way::Unknown));
    drop(books);
    let jobs = b.port.card.jobs_held();
    let stands = std::thread::scope(|s| s.spawn(|| held("the jobs", &|| b.port.stands(&For::Handle(handle), brought::LONG, 0, AT_A_TIME))).join().expect("he goes on"));
    assert_eq!((stands.what.is_some(), stands.way), (true, Way::Unknown));
    drop(jobs);
    b.port.settle();
    b.quiet();
}

/// A long wait has a line, with what was before the texture when it had become long, and not what is once it has come.
#[test]
fn a_long_wait_for_a_texture_has_a_line_and_a_short_one_has_none() {
    let Some(b) = Bench::new() else { return };
    let handle = on_its_way(&b);
    let said = || lock(&b.port.long).said.clone();
    // (On a full PC one of two milliseconds may take longer than that: so it is told how long it took.)
    b.port.long_wait(&For::Handle(handle), brought::LONG - Duration::from_micros(1), false, None);
    assert_eq!(said(), Vec::<String>::new());
    assert!(!b.port.wait(Duration::from_millis(30), &For::Handle(handle), || false));
    let vain = said().pop().expect("a line");
    assert!(vain.contains(" ms, in vain: 256x256, format 98, ") && vain.contains(" of the game's files, 0 came before, on its way for ") && vain.contains(" ms it was still to be sent, behind 0 others"), "{vain}");
    // It comes only later.
    let came = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(60));
            b.port.settle();
            came.store(true, Relaxed);
        });
        assert!(b.port.wait(Duration::from_secs(20), &For::Handle(handle), || came.load(Relaxed)));
    });
    let late = said().pop().expect("a line");
    assert!(said().len() == 2 && !late.contains("in vain") && late.contains(" ms it was still to be sent, behind 0 others"), "{late}");
    b.quiet();
}

/// Who reads the texture is known where the view is bound, and the line says it.
#[test]
fn a_long_wait_for_a_slot_names_the_program_that_reads_it() {
    let Some(b) = Bench::new() else { return };
    let handle = on_its_way(&b);
    assert!(matches!(b.port.view(handle, 3, 1, None), Seen::Coming));
    for who in [For::Slot(3, Some(("pixel", 0xabc))), For::Handle(handle)] {
        assert!(!b.port.wait(Duration::from_millis(30), &who, || false));
    }
    let said = lock(&b.port.long).said.clone();
    assert!(said.len() == 2 && said[0].contains("; pixel program 0000000000000abc reads it; ") && said[1].contains("; for a view of one draw alone, a copy of it, or a picture for the processor; "), "{said:?}");
    b.port.settle();
    b.quiet();
}

/// What a frame waits for a texture of a handle is one of the things that hold it up.
#[test]
fn a_wait_for_what_a_handle_shows_counts_for_a_long_frame() {
    let Some(b) = Bench::new() else { return };
    let handle = on_its_way(&b);
    let before = slow::sums()[On::Textures as usize];
    assert!(b.port.now(handle, None, Duration::from_millis(100)).is_none(), "nobody brings it");
    // (Others may add to it as well.)
    assert!(slow::sums()[On::Textures as usize] - before >= 100_000_000);
    b.port.settle();
    b.quiet();
}

/// A picture of 128x72 as the title writes one again and again in memory of its own, and the numbers in each write of it.
struct Written {
    key: Key,
    memory: Vec<u8>,
}

impl Written {
    fn new() -> Written {
        let key = described(3, 128, 72, 1, 7, 42);
        let size = tiles::layout(&key).expect("a layout").size as usize;
        Written { key, memory: vec![0; size] }
    }
    fn address(&self) -> u64 {
        self.memory.as_ptr() as u64
    }
    /// The title writes it for the `n`th time, and says so.
    fn write(&mut self, files: &Files, n: u32) {
        self.memory.copy_from_slice(&painted(&tiles::layout(&self.key).unwrap(), n).0);
        files.memory_written(self.address());
    }
    /// It was written so often already that it is one the title keeps writing.
    fn is_kept_written(&self, files: &Files) {
        (0..KEEPS).for_each(|_| files.memory_written(self.address()));
    }
    /// The rows of each part of that write.
    fn rows(&self, n: u32) -> Vec<Vec<u8>> {
        painted(&tiles::layout(&self.key).unwrap(), n).1.into_values().collect()
    }
}

/// What a list that took this along reads: the rows of every part, without gaps.
fn taken_rows(gpu: &Gpu, t: &super::super::files_card::small::Taken) -> Vec<Vec<u8>> {
    use windows::Win32::Graphics::Direct3D12::*;
    gpu.run(|l| t.copy(l));
    (0..7u32)
        .map(|level| {
            let (width, height) = ((128 >> level).max(1), (72 >> level).max(1));
            let pitch = (4 * width as usize).next_multiple_of(256);
            let to = super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (pitch * height as usize) as u64, D3D12_RESOURCE_FLAG_NONE);
            let (from, rows) = (std::mem::ManuallyDrop::new(Some(t.resource().clone())), std::mem::ManuallyDrop::new(Some(to.clone())));
            let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(42), Width: width, Height: height, Depth: 1, RowPitch: pitch as u32 };
            let from = D3D12_TEXTURE_COPY_LOCATION { pResource: from, Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: level } };
            let to_rows = D3D12_TEXTURE_COPY_LOCATION {
                pResource: rows,
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: footprint } },
            };
            // SAFETY: both live until the list has run.
            gpu.run(|l| unsafe { l.CopyTextureRegion(&to_rows, 0, 0, 0, &from, None) });
            drop((std::mem::ManuallyDrop::into_inner(from.pResource), std::mem::ManuallyDrop::into_inner(to_rows.pResource)));
            let all = gpu.read_buffer(&to, 0, (pitch * height as usize) as u64);
            all.chunks(pitch).flat_map(|row| row[..4 * width as usize].to_vec()).collect()
        })
        .collect()
}

/// A list that reads a small picture the title has just written takes its own copy along, with that write in it, whoever has the books, the loads and the jobs just then. However
/// many lists do, its rows are laid out once.
#[test]
fn a_small_picture_the_title_writes_is_to_be_had_at_once() {
    let Some(b) = Bench::new() else { return };
    let (files, mut picture) = (b.port.clone(), Written::new());
    let handle = files.plain(picture.address(), &picture.key).expect("a handle");
    assert!(files.small_in(5, 0).is_none(), "no slot shows it");
    _ = files.view(handle, 5, 0, None);
    picture.write(&files, 1);
    files.settle();
    let (small, words) = files.small_in(5, 0).expect("one to take along");
    assert_eq!(Some(words), b.texture(handle).expect("a texture").view(None), "the same view as the slot's");
    assert!(files.small_in(5, 1).is_none() && files.small_in(6, 0).is_none(), "another turn of the slot's, another slot");
    // A picture that was written a few times gets no textures.
    picture.write(&files, 2);
    assert!(small.writes() < KEEPS && small.take().is_none());
    files.settle();
    assert_eq!((small.has_textures(), files.small_counts()), ((0, 0), [0, 0, 0, 0]), "none is short, for it is to have none");
    // The first who wants one of those the title keeps writing finds none. They are made on the thread that lays out, which has something to do when the next write comes.
    picture.is_kept_written(&files);
    assert!(small.take().is_none());
    assert_eq!((small.has_textures(), files.small_counts()), ((0, 0), [0, 0, 0, 1]));
    files.settle();
    assert_eq!(small.has_textures(), (32, 32));
    // Somebody has all that leads to a texture of the files, and keeps it.
    picture.write(&files, 3);
    let taken = {
        let (_books, _loads, _jobs) = (files.books(), lock(&files.loads.0), files.card.jobs_held());
        [small.take(), small.take(), small.take()].map(|t| t.expect("one for each list"))
    };
    assert_eq!((small.has_textures(), files.small_counts()), ((32, 29), [3, 0, 1, 1]), "laid out once");
    for t in &taken {
        assert!(t.write() == small.writes() && taken_rows(&b.gpu, t) == picture.rows(3), "another picture");
    }
    // What the first lists took stays as it is when there is another write.
    picture.write(&files, 4);
    let later = small.take().expect("one");
    assert!(later.write() > taken[0].write());
    assert!(taken_rows(&b.gpu, &later) == picture.rows(4) && taken_rows(&b.gpu, &taken[0]) == picture.rows(3));
    // The thread that lays out for all was first this time, and nobody who records has to do it.
    picture.write(&files, 5);
    files.lay_one();
    let laid = files.small_counts()[2];
    let found = small.take().expect("one");
    assert!(files.small_counts()[2] == laid && taken_rows(&b.gpu, &found) == picture.rows(5));
    drop((taken, later, found));
    assert_eq!(small.has_textures(), (32, 32));
    // And it comes to the slot as it always did.
    files.settle();
    assert_eq!(files.card.read(&b.texture(handle).unwrap(), &tiles::layout(&picture.key).unwrap(), 0).unwrap(), picture.rows(5)[0]);
    b.quiet();
}

/// Who finds no texture free waits as before, and there are more for the next: up to a limit. None is taken from a list that may still read it. Nothing is read where the title
/// gave the memory up.
#[test]
fn a_list_keeps_what_it_took_along_to_itself() {
    let Some(b) = Bench::new() else { return };
    let (files, mut picture) = (b.port.clone(), Written::new());
    let handle = files.plain(picture.address(), &picture.key).expect("a handle");
    _ = files.view(handle, 5, 0, None);
    let (small, _) = files.small_in(5, 0).expect("one to take along");
    picture.is_kept_written(&files);
    let (mut lists, mut n) = (Vec::new(), 0);
    for there in [32, 64, 96, 128, 128] {
        // (No more than there are at the most: if two lists got the same one, this would never end.)
        lists.extend(std::iter::from_fn(|| small.take()).take(129 - lists.len()));
        n += 1;
        picture.write(&files, n);
        files.settle();
        assert_eq!(small.has_textures(), (there, if there == lists.len() { 0 } else { 32 }));
    }
    let mut all: Vec<usize> = lists.iter().map(|t| windows::core::Interface::as_raw(t.resource()) as usize).collect();
    all.sort_unstable();
    all.dedup();
    assert_eq!((all.len(), small.take().is_none()), (128, true), "two lists have the same one");
    lists.pop();
    assert!(small.take().is_some());
    drop(lists);
    files.memory_left(picture.address());
    assert!(small.take().is_none(), "anything may lie there by now");
    picture.write(&files, 9);
    assert!(small.take().is_some());
    b.quiet();
}

/// A write that comes while the one before it is on its way to the card is one write, and not another one when that arrives. Nor does that say anything of memory the title gave up
/// meanwhile.
#[test]
fn a_write_counts_once_though_another_is_on_its_way() {
    let Some(b) = Bench::new() else { return };
    let (files, mut picture) = (b.port.clone(), Written::new());
    let handle = files.plain(picture.address(), &picture.key).expect("a handle");
    _ = files.view(handle, 5, 0, None);
    let (small, _) = files.small_in(5, 0).expect("one to take along");
    picture.is_kept_written(&files);
    assert!(small.take().is_none());
    files.settle();
    picture.write(&files, 1);
    files.lay_one();
    picture.write(&files, 2);
    let (writes, taken) = (small.writes(), small.take().expect("one"));
    let laid = files.small_counts()[2];
    files.once();
    let later = small.take().expect("one");
    assert_eq!((small.writes(), later.write(), files.small_counts()[2]), (writes, taken.write(), laid), "the first has arrived");
    assert!(taken_rows(&b.gpu, &later) == picture.rows(2));
    // The second is laid out for the slot while the title writes a third and gives the memory up.
    files.lay_one();
    picture.write(&files, 3);
    files.memory_left(picture.address());
    files.once();
    assert!(small.take().is_none(), "anything may lie there by now");
    b.quiet();
}

/// Where places for rows are short there are more of those, and not more textures.
#[test]
fn what_is_short_is_made() {
    let Some(b) = Bench::new() else { return };
    let (files, mut picture) = (b.port.clone(), Written::new());
    let handle = files.plain(picture.address(), &picture.key).expect("a handle");
    _ = files.view(handle, 5, 0, None);
    let (small, _) = files.small_in(5, 0).expect("one to take along");
    picture.is_kept_written(&files);
    assert!(small.take().is_none());
    files.settle();
    assert_eq!((small.has_textures(), small.has_places()), ((32, 32), 12));
    // Every write is on its way with a list of its own.
    let mut lists = Vec::new();
    for n in 0..13 {
        picture.write(&files, n);
        lists.extend(small.take());
    }
    assert_eq!((lists.len(), small.has_textures()), (12, (32, 20)));
    files.settle();
    assert_eq!((small.has_textures(), small.has_places()), ((32, 20), 24));
    assert!(small.take().is_some());
    b.quiet();
}

/// Only small ones are taken along, however the title lays them out, and none with `LEONIDA_NATIVE_OWN_AT_ONCE=0`.
#[test]
fn what_is_taken_along_is_small() {
    let Some(mut b) = Bench::new() else { return };
    // The picture this is for, in plain rows and in tiles of 4 and of 64 KiB.
    let (small, mut rows, mut pages) = (described(3, 128, 72, 1, 7, 41), described(3, 128, 72, 1, 7, 41), described(3, 128, 72, 1, 7, 41));
    (rows[11], pages[11]) = (1, 0);
    let size = |key: &Key| tiles::layout(key).expect("a layout").size;
    let (larger, largest) = (described(3, 256, 256, 1, 1, 28), described(3, 128, 128, 2, 1, 28));
    assert_eq!((size(&small), size(&largest), size(&larger)), (LARGEST, LARGEST, 2 * LARGEST));
    let memory = vec![0u8; 4 * LARGEST as usize];
    let at = memory.as_ptr() as u64;
    let goes_along = |files: &Files, key: &Key| {
        let handle = files.plain(at, key).expect("a handle");
        _ = files.view(handle, 5, 0, None);
        files.settle();
        files.small_in.write().unwrap().remove(&5).is_some()
    };
    assert_eq!([small, rows, pages, largest, larger].map(|key| goes_along(&b.port, &key)), [true, true, true, true, false]);
    assert!(b.port.small_line().starts_with("; small pictures"));
    b.port = Files::new(&b.gpu.device).expect("the books");
    Arc::get_mut(&mut b.port).expect("nobody else has them").takes_along = false;
    assert_eq!(([small, rows].map(|key| goes_along(&b.port, &key)), b.port.small_line()), ([false; 2], String::new()));
    b.quiet();
}

/// Whoever wants to know what a handle shows, or a picture of it, lends his rank for as long as he waits for the books, and not only until his time is over.
#[test]
fn who_has_the_books_is_lent_a_rank_until_he_gives_them_back() {
    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 16, 16, 1, 1, 28), 90);
    let memory = file.tiled.as_ptr() as u64;
    let asks: [(&str, &dyn Fn()); 4] = [
        ("what a handle shows", &|| drop(b.port.now(NAME, None, Duration::from_millis(10)))),
        ("a picture for the processor", &|| drop(b.port.level_image(NAME, 0))),
        ("a texture in the title's memory", &|| _ = b.port.plain(memory, &file.key)),
        ("one that was asked for before", &|| _ = b.port.known(memory, &file.key)),
    ];
    let mut stood = Vec::new();
    for (what, ask) in asks {
        let (has, held) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            let port = &b.port;
            let brings = s.spawn(move || {
                port.ranks.join();
                let _books = port.books();
                has.send(()).expect("he is there");
                std::thread::sleep(Duration::from_millis(200));
                // SAFETY: the calling thread's own.
                unsafe { GetThreadPriority(GetCurrentThread()) }
            });
            held.recv().expect("he has them");
            ask();
            stood.push((what, brings.join().expect("he goes on")));
        });
    }
    assert_eq!(stood, asks.map(|(what, _)| (what, crate::engine::order::above_the_rest().0)));
    b.port.settle();
    b.quiet();
}

/// Another thread is at the jobs when somebody begins to wait: as soon as it is not, what he waits for goes before the rest all the same.
#[test]
fn what_is_waited_for_goes_first_once_the_jobs_are_free_again() {
    let Some(b) = Bench::new() else { return };
    let handles: Vec<u64> = (0..6).map(|_| on_its_way(&b)).collect();
    for (&handle, slot) in handles.iter().zip(0u32..) {
        assert!(matches!(b.port.view(handle, slot, 1, None), Seen::Coming));
    }
    let (has, held) = std::sync::mpsc::channel();
    std::thread::scope(|s| {
        let port = &b.port;
        s.spawn(move || {
            let _jobs = port.card.jobs_held();
            has.send(()).expect("he is there");
            std::thread::sleep(Duration::from_millis(50));
        });
        held.recv().expect("he has them");
        // (Nobody brings anything until his time is over.)
        assert!(!port.wait(Duration::from_millis(400), &For::Slot(4, None), || false));
    });
    b.port.settle();
    let came: Vec<u32> = lock(&b.slots.said).iter().map(|s| s.0).collect();
    assert_eq!(came, [4, 0, 1, 2, 3, 5]);
    b.quiet();
}

/// The same when another takes the books only in the middle of the wait, and still has them when its time is over: they are needed once more then.
#[test]
fn who_took_the_books_in_the_middle_of_a_wait_is_lent_a_rank_after_it_too() {
    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
    let Some(b) = Bench::new() else { return };
    let handle = on_its_way(&b);
    let above = crate::engine::order::above_the_rest().0;
    // SAFETY: the calling thread's own.
    let rank = || unsafe { GetThreadPriority(GetCurrentThread()) };
    let time = Duration::from_millis(300);
    let waits: [(&str, Duration, &dyn Fn() -> bool); 2] = [
        ("what a handle shows", time, &|| b.port.now(handle, None, time).is_some()),
        ("a picture for the processor", LOOK, &|| b.port.level_image(handle, 0).is_some()),
    ];
    let mut stood = Vec::new();
    for (who, limit, wait) in waits {
        let (has, known) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            let port = &b.port;
            let brings = s.spawn(move || {
                port.ranks.join();
                has.send(()).expect("the other is there");
                // (He is lent one: so somebody waits, and has seen the books.)
                let began = Instant::now();
                while rank() != above {
                    assert!(began.elapsed() < Duration::from_secs(10), "nobody waits");
                    std::thread::sleep(Duration::from_millis(1));
                }
                let _books = port.books();
                std::thread::sleep(limit + Duration::from_millis(200));
                rank()
            });
            known.recv().expect("he is one of them");
            assert!(!wait(), "{who}: nobody brings it");
            stood.push((who, brings.join().expect("he goes on")));
        });
    }
    assert_eq!(stood, waits.map(|(who, ..)| (who, above)));
    b.port.settle();
    b.quiet();
}

/// One of those who bring textures may have what the next one to wait looks at, and no processor to go on with. So he is lent the rank while he has it.
#[test]
fn who_has_what_a_wait_looks_at_is_lent_its_rank() {
    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
    let Some(b) = Bench::new() else { return };
    let above = crate::engine::order::above_the_rest().0;
    // SAFETY: the calling thread's own.
    let rank = || unsafe { GetThreadPriority(GetCurrentThread()) };
    let mut stood = Vec::new();
    for (what, hold) in HOLDS {
        let (has, held) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            let port = &b.port;
            let brings = s.spawn(move || {
                port.ranks.join();
                let lent = std::cell::Cell::new(rank());
                hold(port, &|| {
                    has.send(()).expect("he is there");
                    let began = Instant::now();
                    while lent.get() != above && began.elapsed() < Duration::from_secs(1) {
                        std::thread::sleep(Duration::from_millis(1));
                        lent.set(rank());
                    }
                });
                lent.get()
            });
            held.recv().expect("he has it");
            b.port.wait(Duration::from_millis(500), &For::Slot(7, None), || false);
            stood.push((what, brings.join().expect("he goes on")));
        });
    }
    assert_eq!(stood, HOLDS.map(|(what, _)| (what, above)), "how high he stood while he had it");
    b.quiet();
}

/// A thread as high as the engine's workers has the processor of the one that brings textures and does not let go of it. Whoever waits for one gets it
/// all the same, and afterwards that thread stands where it did.
#[test]
fn whoever_waits_lends_his_rank_to_those_who_bring() {
    use std::sync::atomic::AtomicI32;

    use windows::Win32::System::Threading::{
        GetCurrentThread, GetThreadPriority, SetThreadAffinityMask, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_HIGHEST,
        THREAD_PRIORITY_TIME_CRITICAL,
    };
    let Some(b) = Bench::new() else { return };
    let above = crate::engine::order::above_the_rest();
    let engines = if above == THREAD_PRIORITY_TIME_CRITICAL { THREAD_PRIORITY_HIGHEST } else { THREAD_PRIORITY_ABOVE_NORMAL };
    let file = File::new(described(3, 256, 256, 1, 9, 98), 3);
    let handle = b.port.hand_out(&file.range(Kind::Whole, 0, None));
    b.port.view(handle, 7, 1, None);
    let shown = || lock(&b.slots.said).iter().any(|said| said.0 == 7 && said.2.is_some());
    // SAFETY (all of them): the calling thread's own.
    let rank = || unsafe { GetThreadPriority(GetCurrentThread()) };
    let on_one = || unsafe { SetThreadAffinityMask(GetCurrentThread(), 2) };
    let (stop, brought, after) = (AtomicBool::new(false), AtomicI32::new(i32::MIN), AtomicI32::new(i32::MIN));
    // (What is tried is the lending, and not which of the two has the processor first: one that is not known yet is lent nothing.)
    let (known, spins) = (AtomicBool::new(false), AtomicBool::new(false));
    let until = |there: &AtomicBool| {
        while !there.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    std::thread::scope(|s| {
        s.spawn(|| {
            on_one();
            b.port.ranks.join();
            known.store(true, Relaxed);
            let mut worker = Worker::default();
            while !stop.load(Relaxed) {
                worker.turn(&b.port.card, &mut |d| {
                    brought.store(rank(), Relaxed);
                    b.port.done(d);
                });
                worker.wait(&b.port.card);
            }
            after.store(rank(), Relaxed);
        });
        s.spawn(|| {
            on_one();
            until(&known);
            // SAFETY: as above.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), engines) };
            spins.store(true, Relaxed);
            while !stop.load(Relaxed) {
                std::hint::spin_loop();
            }
        });
        until(&spins);
        // (So long that a full PC does not end it before the texture is there. Without a rank lent it comes too, in the end, and `brought` says so.)
        let waits = s.spawn(|| b.port.wait(Duration::from_secs(20), &For::Slot(7, None), shown));
        // (Once he waits he has lent his rank. On a full PC a thread may begin later than any time that is thought of for it.)
        let since = Instant::now();
        while !b.port.somebody_waits() {
            assert!(since.elapsed() < Duration::from_secs(20), "nobody waits");
            std::thread::sleep(Duration::from_millis(1));
        }
        let began = Instant::now();
        b.read(handle, 0, &file.tiled, true);
        b.port.issued(handle);
        let came = waits.join();
        println!("it came after {:.1} ms", began.elapsed().as_secs_f64() * 1000.0);
        stop.store(true, Relaxed);
        b.port.card.wake();
        assert!(came.expect("he goes on"));
    });
    assert_eq!((brought.load(Relaxed), after.load(Relaxed)), (above.0, 0));
    b.holds(handle, &file, 0);
    b.quiet();
}

#[test]
fn landed_pieces_are_counted_once() {
    let mut l = Landed::default();
    for (from, to, all) in [(10, 20, 10), (30, 40, 20), (15, 32, 30), (0, 10, 40), (0, 40, 40), (50, 60, 50), (40, 50, 60)] {
        l.add(from, to);
        assert_eq!(l.bytes, all, "after {from}..{to}");
    }
    assert_eq!(l.pieces, BTreeMap::from([(0, 60)]));
}

#[test]
fn blocks_of_memory_are_used_again() {
    let all = Arc::new(Blocks::default());
    let at = {
        let b = all.take(5000);
        // SAFETY: as many bytes as were asked for.
        unsafe { std::ptr::write_bytes(b.at as *mut u8, 7, 5000) };
        b.at
    };
    assert_eq!((all.take(8192).at, lock(&all.free).1), (at, 0));
    let other = all.take(1);
    assert_ne!(other.at, at);
    drop(other);
    assert_eq!(lock(&all.free).1, 8192 + 4096);
}

/// A block is counted as new where none was free, once, with its bytes and the time that took; one that is used again is not.
#[test]
fn a_block_that_is_used_again_is_no_new_one() {
    static MINE: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
    let all = Arc::new(Blocks { free: Mutex::default(), new: &MINE });
    let counted = || MINE.each_ref().map(|n| n.load(Relaxed));
    let (one, _two) = (all.take(5000), all.take(8192));
    let [new, bytes, took] = counted();
    assert!((new, bytes) == (2, 2 * 8192) && took > 0, "{new} {bytes} {took}");
    drop(one);
    let _again = all.take(8192);
    assert_eq!(counted(), [2, 2 * 8192, took]);
    let _small = all.take(1);
    assert_eq!(counted()[..2], [3, 2 * 8192 + 4096]);
    assert!(std::ptr::eq(Blocks::default().new, &NEW), "the game's are in the log");
}

/// A block that is used again has the bytes of the read before in it. Nobody gets to see one of them: not where a part of the read is missing, not where one failed, and not where the texture
/// was given up in the middle.
#[test]
fn nobody_sees_what_lay_in_a_block_before() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 256, 256, 1, 9, 98), 96);
    let bytes = file.tiled.len();
    // Old bytes in every block there is for such a read.
    let plant = || {
        let all: Vec<Block> = (0..4).map(|_| b.port.blocks.take(bytes)).collect();
        // SAFETY: blocks for so many bytes, which nobody else has.
        all.iter().for_each(|old| unsafe { std::ptr::write_bytes(old.at as *mut u8, 0xab, bytes) });
        all.iter().map(|old| old.at).collect::<Vec<_>>()
    };
    let asks = |planted: &[usize]| {
        let handle = b.port.hand_out(&file.range(Kind::Whole, 0, None));
        let at = b.port.read_into(handle, 0, bytes as u64) as usize;
        assert!(planted.contains(&at), "a block with old bytes in it");
        b.port.issued(handle);
        (handle, at)
    };
    let brings = |at: usize, from: usize, to: usize, ok: bool| {
        let Landing::Texture(memory, begins) = b.port.landing(at + from, to - from) else { panic!("no place") };
        // SAFETY: memory of the read.
        unsafe { std::ptr::copy_nonoverlapping(file.tiled[from..].as_ptr(), (at + from) as *mut u8, to - from) };
        b.port.bytes_landed(&memory, begins, to - from, ok);
    };
    // A part is missing: there is no texture until it comes, and then it is whole.
    let (handle, at) = asks(&plant());
    brings(at, 0, bytes / 2, true);
    b.port.settle();
    assert!(b.texture(handle).is_none() && b.port.reads_pending(handle));
    brings(at, bytes / 2, bytes, true);
    b.port.settle();
    b.holds(handle, &file, 0);
    // One that failed: none.
    let (failed, at) = asks(&plant());
    brings(at, 0, bytes / 2, true);
    brings(at, bytes / 2, bytes, false);
    b.port.settle();
    assert!(b.texture(failed).is_none() && !b.port.reads_pending(failed));
    // Given up in the middle: what still comes for it goes nowhere.
    let (gone, at) = asks(&plant());
    brings(at, 0, bytes / 2, true);
    b.port.release(gone);
    brings(at, bytes / 2, bytes, true);
    b.port.settle();
    assert!(b.texture(gone).is_none());
    b.holds(handle, &file, 0);
    b.quiet();
}

#[test]
fn a_large_card_keeps_more_of_itself_free() {
    const MIB: u64 = 1 << 20;
    // Cards of 8, 12 and 16 GB: a gigabyte, as ever.
    for room in [0, 7100, 11_000, 15_200] {
        assert_eq!(reserve(room * MIB), RESERVE, "{room}");
    }
    assert_eq!(reserve(22_300 * MIB) / MIB, 3337);
    assert_eq!(reserve(30_700 * MIB) / MIB, 6137);
}

/// A texture evicted from the card is copied into GPU-visible system memory by the copy queue and comes back without storage reads.
#[test]
fn a_kept_texture_comes_back_from_gpu_visible_memory_without_a_read() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 256, 256, 1, 9, 98), 11);
    let (p, f) = (&b.port, &b.port);
    let host_allowed = f.books().store.host.allowed();
    if host_allowed < file.layout.size {
        println!("skipped: host cache budget is {host_allowed} bytes");
        return;
    }
    let range = file.range(Kind::Whole, 0, Some(1));
    let first = p.hand_out(&range);
    b.read(first, 0, &file.tiled, true);
    p.issued(first);
    f.settle();
    b.holds(first, &file, 0);
    // While it lies in VRAM there is no snapshot of it in system memory.
    assert!(f.books().store.host.entries.is_empty(), "nothing captured at load time");
    let reads_before = f.counts.reads.load(Relaxed);
    let restores_before = f.counts.host_restores.load(Relaxed);
    // Drop it from the card's kept cache: its rows are copied to a RAM snapshot by the copy queue.
    p.release(first);
    f.frame();
    let evicted = f.books().store.trim(0);
    assert_eq!(evicted.len(), 1);
    let captures = {
        let mut books = f.books();
        let allowed = books.store.host.allowed();
        let mut released = Vec::new();
        let chosen = f.take_evicted(&mut books, evicted, allowed, true, &mut released);
        books.store.host.publish();
        drop(released);
        chosen
    };
    assert_eq!(captures.len(), 1, "captured on eviction");
    for capture in f.captures(captures) {
        f.card.send_capture(capture);
    }
    f.settle();
    assert!(b.texture(first).is_none());
    {
        let books = f.books();
        assert_eq!(books.store.host.entries.len(), 1, "captured once");
        let snap = &books.store.host.entries.values().next().expect("one entry").snap;
        assert_eq!(snap.pieces.len() as u32, file.layout.desc.mips);
        assert_eq!(snap.bytes, file.pieces.values().map(|p| p.len() as u64).sum::<u64>());
    }
    // A smaller size of the picture is a part of the snapshot.
    let small = p.hand_out(&file.range(Kind::Whole, 2, Some(1)));
    assert!(!p.wants_reads(small), "the larger snapshot answers the read");
    p.issued(small);
    f.settle();
    assert_eq!((f.counts.out_of_host.load(Relaxed), f.counts.out_of.load(Relaxed)), (1, 0));
    b.holds(small, &file, 2);
    p.release(small);
    // Ask for the same file texture again: no read, one direct copy-queue restore.
    let second = p.hand_out(&range);
    assert!(!p.wants_reads(second), "the snapshot answers the read");
    p.issued(second);
    f.settle();
    assert_eq!(f.counts.reads.load(Relaxed), reads_before, "no storage reads");
    assert_eq!(f.counts.host_restores.load(Relaxed), restores_before + 2);
    assert_eq!(f.counts.host_errors.load(Relaxed), 0);
    b.holds(second, &file, 0);
    // The entry stays as a duplicate until its TTL, without being renewed by use in VRAM.
    {
        let books = f.books();
        assert_eq!(books.store.host.entries.len(), 1);
        let entry = books.store.host.entries.values().next().expect("one entry");
        assert!(entry.resident);
        assert!(books.store.host.resident_bytes > 0);
    }
    println!("{}", f.line());
    b.quiet();
}

/// Cache admission uses actual pressure: the reserve alone does not make 11 GiB evictions cache-worthy, while 8 GiB churn does.
#[test]
fn cache_pressure_threshold_separates_8_and_11_gib_runs() {
    const MIB: u64 = 1 << 20;
    // 8 GiB: free 568 MiB is under 3/4 of the 1 GiB reserve; free 988 MiB is not.
    assert!(under_pressure(8192 * MIB, 7624 * MIB));
    assert!(!under_pressure(8192 * MIB, 7204 * MIB));
    // 11 GiB budget (12 GB card): observed free 872..1086 MiB was never real pressure.
    assert!(!under_pressure(11006 * MIB, 10085 * MIB));
    assert!(!under_pressure(11006 * MIB, 10134 * MIB));
    // 16 GiB: reserve grows (1365 MiB), threshold is 3/4 of it (~1024 MiB).
    assert!(!under_pressure(16384 * MIB, (16384 - 1500) * MIB));
    assert!(under_pressure(16384 * MIB, (16384 - 900) * MIB));
}

/// The TTL is idle time from eviction; refresh renews it only when the texture leaves VRAM again.
#[test]
fn host_cache_expires_without_a_new_eviction_and_refreshes_on_one() {
    let mut c = HostCache::default();
    c.allowed = 1000;
    let name = Name { path: 1, index: 2, first: 0 };
    let key = [0u32; 14];
    let snap = |bytes| HostSnapshot { pieces: Vec::new(), bytes };
    let mut released = Vec::new();
    c.insert(name, key, snap(100), 10, &mut released);
    // A restore does not renew the TTL, and marks the duplicate resident.
    assert!(c.find(name, &key).is_some());
    c.found(name, &key, 100);
    assert_eq!((c.resident_bytes, c.resident_peak), (100, 100));
    c.expire(39, &mut released);
    assert_eq!(c.entries.len(), 1);
    c.expire(40, &mut released);
    assert!(c.entries.is_empty());
    assert_eq!((c.expired, c.expired_bytes, c.resident_bytes), (1, 100, 0));
    assert_eq!(released.len(), 1);
    c.missed(name, &key);
    assert_eq!(c.expired_asked, 1);
    c.missed(name, &key);
    assert_eq!(c.expired_asked, 1, "counted once");
    // Evicted again within the TTL: the same snapshot stays and its time is renewed.
    released.clear();
    c.insert(name, key, snap(100), 100, &mut released);
    assert!(c.refresh(name, &key, 120, &mut released));
    assert_eq!((c.refresh, c.entries.len(), c.captures), (1, 1, 2));
    c.expire(149, &mut released);
    assert_eq!(c.entries.len(), 1);
    c.expire(150, &mut released);
    assert!(c.entries.is_empty());
    // Evicted again after the TTL: the old snapshot is dropped and a new one is captured.
    released.clear();
    c.insert(name, key, snap(100), 200, &mut released);
    assert!(!c.refresh(name, &key, 230, &mut released));
    assert!(c.entries.is_empty());
    assert_eq!((c.expired, released.len()), (3, 1));
    // Over budget: the least recently evicted snapshot goes first.
    released.clear();
    let other = Name { path: 3, index: 4, first: 0 };
    c.insert(name, key, snap(100), 300, &mut released);
    c.insert(other, key, snap(100), 301, &mut released);
    c.allowed = 100;
    c.trim(&mut released);
    assert_eq!((c.entries.len(), c.capacity_evicted, released.len()), (1, 1, 1));
    assert!(c.entries.contains_key(&(other, key)));
    assert_eq!(c.line().contains("duplicate resident"), true);
}

/// A delayed copy of a texture whose snapshot was refreshed later must not rewind its TTL.
#[test]
fn host_cache_delayed_capture_does_not_rewind_ttl() {
    let mut c = HostCache::default();
    c.allowed = 1000;
    let name = Name { path: 1, index: 2, first: 0 };
    let key = [0u32; 14];
    let mut released = Vec::new();
    c.insert(name, key, HostSnapshot { pieces: Vec::new(), bytes: 100 }, 10, &mut released);
    assert!(c.refresh(name, &key, 20, &mut released));
    // A capture from the eviction at tick 10 finishes late.
    c.insert(name, key, HostSnapshot { pieces: Vec::new(), bytes: 100 }, 10, &mut released);
    c.expire(49, &mut released);
    assert_eq!(c.entries.len(), 1, "the refreshed TTL stays at tick 20");
    c.expire(50, &mut released);
    assert!(c.entries.is_empty());
}

/// A newer snapshot replaces an older one for the same name and key.
#[test]
fn host_cache_newer_capture_replaces_older() {
    let mut c = HostCache::default();
    c.allowed = 1000;
    let name = Name { path: 1, index: 2, first: 0 };
    let key = [0u32; 14];
    let mut released = Vec::new();
    c.insert(name, key, HostSnapshot { pieces: Vec::new(), bytes: 100 }, 10, &mut released);
    c.insert(name, key, HostSnapshot { pieces: Vec::new(), bytes: 100 }, 20, &mut released);
    assert_eq!(released.len(), 1);
    assert_eq!(c.expired, 0);
    c.expire(49, &mut released);
    assert_eq!(c.entries.len(), 1, "replaced snapshot has the newer tick");
    c.expire(50, &mut released);
    assert!(c.entries.is_empty());
    assert_eq!(c.expired, 1);
}

fn p_release_evict(f: &Files, handle: u64) {
    f.release(handle);
    f.frame();
    let evicted = f.books().store.trim(0);
    let captures = {
        let mut books = f.books();
        let allowed = books.store.host.allowed();
        let mut released = Vec::new();
        let chosen = f.take_evicted(&mut books, evicted, allowed, true, &mut released);
        books.store.host.publish();
        drop(released);
        chosen
    };
    assert!(captures.is_empty());
    for capture in f.captures(captures) {
        f.card.send_capture(capture);
    }
}

/// Expiry follows the tick when the texture left VRAM, not the order in which delayed captures completed.
#[test]
fn host_cache_expiry_follows_eviction_tick_not_completion_order() {
    let mut c = HostCache::default();
    c.allowed = 1000;
    let first = Name { path: 1, index: 2, first: 0 };
    let second = Name { path: 3, index: 4, first: 0 };
    let key = [0u32; 14];
    let mut released = Vec::new();
    // The second one left VRAM earlier, but its copy completed later.
    c.insert(first, key, HostSnapshot { pieces: Vec::new(), bytes: 100 }, 100, &mut released);
    c.insert(second, key, HostSnapshot { pieces: Vec::new(), bytes: 100 }, 50, &mut released);
    c.mark_resident(first, &key);
    c.mark_resident(first, &key);
    assert_eq!((c.resident_bytes, c.resident_peak), (100, 100));
    c.expire(115, &mut released);
    assert!(c.entries.contains_key(&(first, key)));
    assert!(!c.entries.contains_key(&(second, key)));
    assert_eq!(c.expired, 1);
    c.clear_resident(first, &key);
    assert_eq!(c.resident_bytes, 0);
}

/// A restored texture released before the worker has made it on the card is not left in the kept books with zero bytes.
#[test]
fn a_restored_texture_released_before_it_is_made_is_not_kept() {
    let Some(b) = Bench::new() else { return };
    let file = File::new(described(3, 256, 256, 1, 9, 98), 13);
    let (p, f) = (&b.port, &b.port);
    let host_allowed = f.books().store.host.allowed();
    if host_allowed < file.layout.size {
        println!("skipped: host cache budget is {host_allowed} bytes");
        return;
    }
    let range = file.range(Kind::Whole, 0, Some(3));
    let first = p.hand_out(&range);
    b.read(first, 0, &file.tiled, true);
    p.issued(first);
    f.settle();
    b.holds(first, &file, 0);
    p.release(first);
    f.frame();
    let evicted = f.books().store.trim(0);
    assert_eq!(evicted.len(), 1);
    let captures = {
        let mut books = f.books();
        let allowed = books.store.host.allowed();
        let mut released = Vec::new();
        let chosen = f.take_evicted(&mut books, evicted, allowed, true, &mut released);
        books.store.host.publish();
        drop(released);
        chosen
    };
    for capture in f.captures(captures) {
        f.card.send_capture(capture);
    }
    f.settle();
    let second = p.hand_out(&range);
    assert!(!p.wants_reads(second));
    p.issued(second);
    // The restore was sent to the worker, but it has not made the texture yet: release the handle now.
    p.release(second);
    f.frame();
    f.settle();
    let books = f.books();
    assert!(books.store.named.is_empty(), "a zero-byte kept entry was left behind");
    assert_eq!(books.store.kept_bytes, 0);
    assert_eq!(books.store.host.resident_bytes, 0);
    drop(books);
    b.quiet();
}

/// With the host cache switched off no snapshot chunk is allocated or filled.
#[test]
fn zero_host_budget_never_allocates_snapshots() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    f.host_limit.store(0, Relaxed);
    f.books().store.host.allowed = 0;
    f.card.snapshot_set_limit(0);
    let file = File::new(described(3, 256, 256, 1, 9, 98), 12);
    let handle = f.hand_out(&file.range(Kind::Whole, 0, Some(2)));
    b.read(handle, 0, &file.tiled, true);
    f.issued(handle);
    f.settle();
    b.holds(handle, &file, 0);
    assert!(f.books().store.host.entries.is_empty());
    assert_eq!(f.card.snapshot_stats(), (0, 0));
    p_release_evict(f, handle);
    f.settle();
    assert!(f.books().store.host.entries.is_empty());
    assert_eq!(f.card.snapshot_stats(), (0, 0));
    b.quiet();
}

/// What a handle had comes out of the books whole, so that nobody lets go of it while they are locked.
#[test]
fn a_texture_nothing_names_is_let_go_of_outside_the_books() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    let file = File::new(described(3, 128, 128, 1, 8, 98), 62);
    let l = Loaded { desc: file.key, memory: file.tiled.as_ptr() as usize, size: file.tiled.len() as u64, row_prefix_len: 64 };
    let handle = f.hand_out_loaded(&l);
    f.settle();
    let mut books = f.books();
    let tex = books.get(handle).and_then(|r| r.shown.clone()).expect("a texture");
    assert!(f.unnamed(&mut books, handle).is_none(), "nobody has said anything of it yet");
    books.get(handle).and_then(|r| r.loaded.as_mut()).expect("a loaded one").told = true;
    let gone = f.unnamed(&mut books, handle).expect("what it had");
    assert!(books.get(handle).is_none());
    drop(books);
    let held = Arc::strong_count(&tex);
    drop(gone);
    assert!(Arc::strong_count(&tex) < held);
    assert!(f.unnamed(&mut f.books(), handle).is_none());
    b.quiet();
}

/// A frame asks for the books only when slots are due to leave.
#[test]
fn a_frame_in_which_nothing_leaves_does_without_the_books() {
    let Some(b) = Bench::new() else { return };
    let f = &b.port;
    std::thread::scope(|s| {
        let books = f.books();
        let frames = s.spawn(|| (0..100).for_each(|_| f.frame()));
        let began = Instant::now();
        while !frames.is_finished() && began.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let free = frames.is_finished();
        drop(books);
        assert!(free, "a frame waited for the books");
    });
    let mut books = f.books();
    let now = f.frame.load(Relaxed);
    books.leaving.add(now, [(1, 1)].into_iter());
    assert_eq!(f.first_left.load(Relaxed), now);
    drop(books);
    (0..FRAMES).for_each(|_| f.frame());
    assert_eq!(f.first_left.load(Relaxed), u64::MAX, "it left in the frame it was due in");
}

/// A view is noted and read with one take of the books, and says what the two takes of before said.
#[test]
fn a_view_is_noted_and_read_in_one_take_of_the_books() {
    let Some(b) = Bench::new() else { return };
    let (p, f) = (&b.port, &b.port);
    let file = File::new(described(3, 256, 256, 1, 9, 98), 3);
    // What a view says, and how often the books were taken for it.
    let view = |handle: u64, slot: u32, once: bool| {
        f.books_once.store(once, Relaxed);
        let before = f.books.takes();
        let seen = match f.view(handle, slot, 1, None) {
            Seen::Here { what, coming } => ("here", what.map(|t| (t.words[4], t.words[5])), coming),
            Seen::Coming => ("coming", None, true),
            Seen::Nothing => ("nothing", None, false),
        };
        (seen, f.books.takes() - before)
    };
    let both = |handle: u64, slot: u32, kind: &str, takes_of_before: usize| {
        let ((one, takes), (two, took)) = (view(handle, slot, true), view(handle, slot + 1, false));
        assert_eq!((one.0, takes, took), (kind, 1, takes_of_before));
        assert_eq!(one, two);
    };
    let handle = p.hand_out(&file.range(Kind::Whole, 0, None));
    both(handle, 1, "nothing", 2);
    b.read(handle, 0, &file.tiled, true);
    p.issued(handle);
    both(handle, 3, "coming", 2);
    f.settle();
    // (All four were noted: each is told.)
    assert_eq!(b.said().iter().map(|said| said.0).collect::<Vec<_>>(), [1, 2, 3, 4]);
    both(handle, 5, "here", 2);
    // A handle that names nothing any more.
    p.release(handle);
    both(handle, 7, "nothing", 1);
    b.quiet();
}

/// The round over the textures in the title's memory lets the books go between two parts of them, and forgets and reads again the same as before.
#[test]
fn a_round_in_parts_forgets_and_reads_again_the_same() {
    const MANY: usize = 100;
    let mut takes = Vec::new();
    for once in [false, true] {
        let Some(b) = Bench::new() else { return };
        let f = &b.port;
        f.books_once.store(once, Relaxed);
        let key = described(3, 64, 64, 1, 1, 98);
        let size = tiles::layout(&key).expect("a layout").size as usize;
        assert!(MANY > PART && (MANY * size) as u64 <= ROUND_BYTES, "all of them in one round");
        let mut memory = vec![1u8; MANY * size];
        let start = memory.as_mut_ptr() as u64;
        let at = |n: usize| start + (n * size) as u64;
        let handles: Vec<u64> = (0..MANY).map(|n| f.plain(at(n), &key).expect("a handle")).collect();
        f.settle();
        for (&handle, slot) in handles.iter().zip(0u32..) {
            f.view(handle, slot, 1, None);
        }
        // No slot shows every third of them any more, and every fifth is written without a word.
        lock(&b.slots.turns).extend((0..MANY as u32).step_by(3).map(|slot| (slot, 2)));
        for n in (0..MANY).step_by(5) {
            memory[n * size..(n + 1) * size].fill(2);
        }
        let before = f.books.takes();
        f.look_over();
        takes.push(f.books.takes() - before);
        f.look_over();
        let again = (0..MANY).filter(|n| n % 5 == 0 && n % 3 != 0).count();
        assert_eq!(f.counts.unsaid.load(Relaxed), again as u64);
        f.settle();
        f.frame.fetch_add(ALONE, Relaxed);
        f.look_over();
        assert_eq!(f.counts.alone.load(Relaxed), MANY.div_ceil(3) as u64);
        for (n, &handle) in handles.iter().enumerate() {
            assert_eq!(f.known(at(n), &key), (n % 3 != 0).then_some(handle), "{n}");
        }
        b.quiet();
    }
    // (One more take for each part after the first.)
    assert_eq!(takes[1], takes[0] + MANY.div_ceil(PART) - 1);
}

/// Whoever is blocked on the books while the round goes has them between two parts of it, not only after it.
#[test]
fn one_who_is_blocked_on_the_books_has_them_before_the_round_is_over() {
    const MANY: usize = PART + 1;
    let Some(b) = Bench::new() else { return };
    let f: &Files = &b.port;
    f.books_once.store(true, Relaxed);
    let key = described(3, 64, 64, 1, 1, 98);
    let size = tiles::layout(&key).expect("a layout").size as usize;
    let mut memory = vec![1u8; MANY * size];
    let start = memory.as_mut_ptr() as u64;
    let handles: Vec<u64> = (0..MANY).map(|n| f.plain(start + (n * size) as u64, &key).expect("a handle")).collect();
    f.settle();
    for (&handle, slot) in handles.iter().zip(0u32..) {
        f.view(handle, slot, 1, None);
    }
    // (However long the other thread takes to wake: this test does not go by time.)
    f.books.be_patient();
    let until = |is: &dyn Fn() -> bool| {
        let began = Instant::now();
        while !is() {
            assert!(began.elapsed() < Duration::from_secs(10), "it never came to that");
            std::thread::yield_now();
        }
    };
    let during = std::thread::scope(|threads| {
        // (The round asks about every slot while it has the books: it stands there until this is let go.)
        let turns = lock(&b.slots.turns);
        let before = f.books.takes();
        threads.spawn(|| f.look_over());
        until(&|| f.books.takes() > before);
        let other = threads.spawn(|| {
            let _books = f.books.lock();
            // (The round's own lock is held as long as the round goes over the handles.)
            f.round.try_lock().is_err()
        });
        until(&|| f.books.waiting() == 1);
        // (So that it sleeps by now and does not merely try again: without `let_in` the round then all but surely takes the books back first.)
        std::thread::sleep(Duration::from_millis(50));
        drop(turns);
        other.join().expect("the other thread")
    });
    assert!(during, "it had the books only when the round was over");
    b.quiet();
}
