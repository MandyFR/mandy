//! Tests of the heap pass's asks of the list that takes it ([`super::ask_copies`]):
//! one `Shadow::refresh` per copy, and with `LEONIDA_HEAP_ASKS_ONCE` all of
//! them under one lock of the list (`crate::host::HeapAsks`). Either way the
//! list must bring the same ranges up to date, hold the same copies until its
//! reset, note the same buffer objects used under an open write lock, and
//! name the same copies to the submission's plan; and what the pass leaves
//! out (an unwatched copy not due this frame, unless the pass is taken again)
//! is the same.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use crate::bufobj::{Heap, Object};
use crate::host::HostList;
use crate::askwhy::{Ask, Who};
use crate::host::pix_test_support::{asks_kept, mock_host_list, refresh_steps, reset_kept, touch_names};
use crate::phaseorder::Pass;
use crate::shadow::{AsksKind, Shadow};

/// What a test copy is, and whether the pass is to find it due.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Watched,
    Unwatched,
    Owned,
    Fed,
    Object { open: bool },
}

impl Kind {
    fn watched(self) -> bool {
        self == Kind::Watched
    }

    fn owned(self) -> bool {
        !matches!(self, Kind::Watched | Kind::Unwatched)
    }
}

/// Copies over their own ranges of a made-up title space, with the buffer
/// objects that open locks are taken on.
struct World {
    kinds: Vec<Kind>,
    /// Not due at the pass's frame (stamped already).
    not_due: Vec<bool>,
    copies: Vec<Arc<Shadow>>,
    objects: Vec<Option<Arc<Object>>>,
    /// The span each copy is asked over: `[from, to)`.
    spans: Vec<(u64, u64)>,
}

const BASE: u64 = 0x40_0000_0000;
const STRIDE: u64 = 1 << 20;

impl World {
    fn new(kinds: &[Kind], not_due: &[bool], spans: &[(u64, u64)], len: u64) -> World {
        let mut world =
            World { kinds: kinds.to_vec(), not_due: not_due.to_vec(), copies: Vec::new(), objects: Vec::new(), spans: Vec::new() };
        for (i, &kind) in kinds.iter().enumerate() {
            let start = BASE + i as u64 * STRIDE;
            let object = match kind {
                Kind::Object { open } => {
                    let object = Object::new(start as usize, len as usize, 0, 0, Heap::WcHeap, false, false);
                    if open {
                        crate::bufobj::lock_opened(&object);
                    }
                    Some(object)
                }
                _ => None,
            };
            let as_kind = match kind {
                Kind::Watched => AsksKind::Watched,
                Kind::Unwatched => AsksKind::Unwatched,
                Kind::Owned => AsksKind::Owned,
                Kind::Fed => AsksKind::Fed,
                Kind::Object { .. } => AsksKind::Object(object.clone().unwrap()),
            };
            world.copies.push(Arc::new(Shadow::for_asks(as_kind, start, len)));
            world.objects.push(object);
            world.spans.push((start + spans[i].0, start + spans[i].1));
        }
        world
    }

    /// The spans as the pass has them.
    fn asked_spans(&self) -> Vec<(Arc<Shadow>, u64, u64)> {
        self.copies.iter().zip(&self.spans).map(|(c, &(from, to))| (c.clone(), from, to)).collect()
    }

    /// Stamps the copies not due at `frame` as refreshed whole in it.
    fn stamp(&self, frame: u64) {
        for (copy, &not_due) in self.copies.iter().zip(&self.not_due) {
            if not_due {
                assert!(copy.whole_due(frame));
            }
        }
    }

    /// Whether a pass (`again`: taken again) leaves copy `i` out.
    fn left_out(&self, i: usize, again: bool) -> bool {
        !self.kinds[i].watched() && self.not_due[i] && !again
    }

    fn address(&self, i: usize) -> usize {
        Arc::as_ptr(&self.copies[i]) as usize
    }

    /// What the list must have been asked, worked out from the copies'
    /// kinds alone: ranges brought up to date and copies held, as
    /// `HostList::asked` gives them; the objects noted used under an open
    /// lock; the copies by kind (brought up to date, only held, objects).
    fn truth(&self, again: bool, len: u64) -> (crate::viewahead::Asks, Vec<usize>, [u64; 3]) {
        let (mut ranges, mut held, mut open, mut kinds) = (Vec::new(), Vec::new(), Vec::new(), [0u64; 3]);
        for (i, &kind) in self.kinds.iter().enumerate() {
            if self.left_out(i, again) {
                continue;
            }
            let (from, to) = self.spans[i];
            let start = BASE + i as u64 * STRIDE;
            if !kind.owned() {
                ranges.push((self.address(i), from as usize, (to - from).min(start + len - from) as usize));
                kinds[0] += 1;
            } else {
                held.push(self.address(i));
                if let Kind::Object { open: is_open } = kind {
                    kinds[2] += 1;
                    if is_open {
                        open.push(Arc::as_ptr(self.objects[i].as_ref().unwrap()) as usize);
                    }
                } else {
                    kinds[1] += 1;
                }
            }
        }
        ranges.sort_unstable();
        held.sort_unstable();
        open.sort_unstable();
        ((ranges, held), open, kinds)
    }
}

/// The objects a list noted used under an open lock, by address, in order.
fn open_uses(list: &HostList) -> Vec<usize> {
    let mut open: Vec<usize> = list.take_open_uses().iter().map(|o| Arc::as_ptr(o) as usize).collect();
    open.sort_unstable();
    open
}

/// A pseudo-random source of the tests' own.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
}

/// For many mixes of copies of every kind, due and not, buffer objects
/// with their lock open and closed, spans that reach past a copy's end, and
/// passes taken at their turn and again: the list asked one by one and the
/// list asked under one lock have the same asks both ways, as the truth
/// has them; name the same copies to the plan; note the same open locks;
/// and hold every copy they were asked until their reset, not after.
#[test]
fn asked_under_one_lock_the_list_has_what_it_has_asked_one_by_one() {
    const LEN: u64 = 0x3000;
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut frame = 1_000;
    for round in 0..400 {
        let n = random.below(40) as usize + usize::from(round % 7 == 0) * 60;
        let kinds: Vec<Kind> = (0..n)
            .map(|_| match random.below(6) {
                0 => Kind::Watched,
                1 => Kind::Unwatched,
                2 => Kind::Owned,
                3 => Kind::Fed,
                4 => Kind::Object { open: true },
                _ => Kind::Object { open: false },
            })
            .collect();
        let not_due: Vec<bool> = kinds.iter().map(|k| !k.watched() && random.below(3) == 0).collect();
        let spans: Vec<(u64, u64)> = (0..n)
            .map(|_| {
                let from = random.below(LEN);
                // Now and then past the copy's end: the ask covers what the copy has.
                let past = random.below(5) == 0;
                let to = from + 1 + random.below(if past { 2 * LEN } else { LEN - from });
                (from, to)
            })
            .collect();
        let world = World::new(&kinds, &not_due, &spans, LEN);
        let again = random.below(4) == 0;
        let (truth, truth_open, truth_kinds) = world.truth(again, LEN);
        let asked = world.asked_spans();

        // One by one, at a frame of its own: the stamps of the copies not
        // due are this frame's.
        let (one, _a) = mock_host_list();
        frame += 2;
        world.stamp(frame);
        let kinds_one = super::ask_copies(&one, &asked, &mut Pass::for_tests(again), frame, false);
        // Under one lock, at the next frame, the same copies stamped there.
        let (once, _b) = mock_host_list();
        world.stamp(frame + 1);
        let kinds_once = super::ask_copies(&once, &asked, &mut Pass::for_tests(again), frame + 1, true);

        let (has_one, has_once) = (one.asked(), once.asked());
        assert_eq!(crate::viewahead::lacking(&has_one, &has_once), 0, "round {round}: lacking under one lock");
        assert_eq!(crate::viewahead::lacking(&has_once, &has_one), 0, "round {round}: lacking one by one");
        assert_eq!(has_one, truth, "round {round}: one by one against the truth ({kinds:?}, again {again})");
        assert_eq!(has_once, truth, "round {round}: under one lock against the truth ({kinds:?}, again {again})");
        assert_eq!(kinds_one, truth_kinds, "round {round}: the kinds counted one by one");
        assert_eq!(kinds_once, truth_kinds, "round {round}: the kinds counted under one lock");
        for i in 0..n {
            let names = (touch_names(&one, world.address(i)), touch_names(&once, world.address(i)));
            assert_eq!(names.0, names.1, "round {round}: copy {i} ({:?}) named to the plan", kinds[i]);
            assert_eq!(names.0, !world.left_out(i, again), "round {round}: copy {i} ({:?}) named", kinds[i]);
        }
        assert_eq!(open_uses(&one), truth_open, "round {round}: open locks noted one by one");
        assert_eq!(open_uses(&once), truth_open, "round {round}: open locks noted under one lock");

        // Held until the reset: with the test's own handles gone, each copy
        // a list was asked lives while that list keeps what it was asked.
        let by_address: BTreeMap<usize, Weak<Shadow>> =
            world.copies.iter().map(|c| (Arc::as_ptr(c) as usize, Arc::downgrade(c))).collect();
        let asked_by = |has: &crate::viewahead::Asks| -> Vec<usize> {
            let mut all: Vec<usize> = has.0.iter().map(|r| r.0).chain(has.1.iter().copied()).collect();
            all.sort_unstable();
            all.dedup();
            all
        };
        let (of_one, of_once) = (asked_by(&has_one), asked_by(&has_once));
        drop(asked);
        drop(world);
        for (name, of) in [("one by one", &of_one), ("under one lock", &of_once)] {
            for copy in of {
                assert!(by_address[copy].upgrade().is_some(), "round {round}: a copy asked {name} was let go");
            }
        }
        reset_kept(&one);
        for copy in &of_once {
            assert!(by_address[copy].upgrade().is_some(), "round {round}: a copy asked under one lock was let go");
        }
        reset_kept(&once);
        for (address, weak) in &by_address {
            assert!(weak.upgrade().is_none(), "round {round}: copy {address:#x} held past the lists' reset");
        }
    }
}

/// The switch: off, today's asks, one `Shadow::refresh` per copy (the copies
/// held one by one, each range noted as asked, nothing held together); on,
/// the asks under one lock (the copies only held are held together, no
/// range is noted: no `Shadow::refresh` of them was made). A buffer
/// object's copy is asked as it is either way: its open lock is looked at
/// when the ask is made.
#[test]
fn off_the_copies_are_asked_one_by_one_and_on_under_one_lock() {
    let kinds = [Kind::Watched, Kind::Unwatched, Kind::Owned, Kind::Fed, Kind::Object { open: true }, Kind::Object { open: false }];
    let world = World::new(&kinds, &[false; 6], &[(0, 0x100); 6], 0x1000);
    let asked = world.asked_spans();
    for (once, frame) in [(false, 10), (true, 11)] {
        let (list, _log) = mock_host_list();
        let counted = super::ask_copies(&list, &asked, &mut Pass::for_tests(false), frame, once);
        assert_eq!(counted, [2, 2, 2], "once {once}: by kind");
        let kept = asks_kept(&list);
        if once {
            assert_eq!(kept, (2, 2, 0), "on: the objects held one by one, the others together, no range noted");
        } else {
            assert_eq!(kept, (4, 0, 2), "off: every copy held one by one, each range noted, none held together");
        }
    }
}

/// The pass's count of snapshot rebuilds: the snapshot of the spans is
/// rebuilt where one came, went or moved at an outer end since the last,
/// and at every pass with `LEONIDA_OPT_HEAP_SPANS=0`.
#[test]
fn a_snapshot_rebuild_is_seen_before_it_is_made() {
    use super::{Picked, Picks};
    let mut picks = Picks::<u32>::default();
    let a = Arc::new(1u32);
    let picked = |from: u64, to: u64, entry: u32| Picked { copy: Some((a.clone(), from, to)), watch: (from, to), entry: Some(entry) };
    assert!(picks.published_stale(true), "none made yet");
    picks.update(0, Some(picked(100, 500, 1)));
    assert!(picks.published_stale(true));
    let _ = picks.published_spans();
    assert!(!picks.published_stale(true), "made, nothing moved since");
    assert!(picks.published_stale(false), "the cache off: made at every pass");
    picks.update(1, Some(picked(200, 300, 2)));
    assert!(!picks.published_stale(true), "a view inside the span: nothing moved");
    picks.update(2, Some(picked(50, 300, 3)));
    assert!(picks.published_stale(true), "the span's start moved");
}

/// A list that asked a span's exact range before the pass, and one that asks
/// the pass's range after it: under one lock the pass's ask is one step more
/// (its ranges are not noted as asked), never one less. A copy the list held
/// before the pass is held by it as well. Either way the list has the same
/// asks, names the same copies to the plan and notes the same open locks.
#[test]
fn a_range_asked_before_or_after_the_pass_is_a_step_more_under_one_lock_never_one_less() {
    let kinds = [Kind::Watched, Kind::Unwatched, Kind::Owned, Kind::Fed, Kind::Object { open: true }];
    let world = World::new(&kinds, &[false; 5], &[(0x40, 0x400); 5], 0x1000);
    let spans = world.asked_spans();
    // A bind's refresh of copy `i` over the exact range the pass asks of it.
    let ask = |list: &HostList, i: usize| {
        let (from, to) = world.spans[i];
        let (address, len) = world.copies[i].refreshed_range(from, to - from);
        list.defer_refresh(&world.copies[i], address, len, Ask::sized(Who::Vertex, len as u64));
    };
    let mut seen = Vec::new();
    for (once, frame) in [(false, 20), (true, 21)] {
        let (list, _log) = mock_host_list();
        // Before the pass: the watched copy's range asked, the owned copy held.
        ask(&list, 0);
        list.hold_copy(&world.copies[2]);
        let before = refresh_steps(&list);
        super::ask_copies(&list, &spans, &mut Pass::for_tests(false), frame, once);
        let at_pass = refresh_steps(&list) - before;
        // After it: the unwatched copy's range asked.
        ask(&list, 1);
        let after = refresh_steps(&list) - before - at_pass;
        let names: Vec<bool> = (0..kinds.len()).map(|i| touch_names(&list, world.address(i))).collect();
        seen.push((list.asked(), at_pass, after, names, open_uses(&list)));
    }
    let (one, once) = (&seen[0], &seen[1]);
    assert_eq!(one.0, once.0, "the same asks");
    assert_eq!(crate::viewahead::lacking(&one.0, &once.0), 0);
    assert_eq!(one.3, once.3, "the same copies named to the plan");
    assert!(one.3.iter().all(|&named| named), "every copy named");
    assert_eq!(one.4, once.4, "the same open locks noted");
    assert_eq!((one.1, one.2), (1, 0), "one by one: the range asked before is not asked again, nor the pass's after it");
    assert_eq!((once.1, once.2), (2, 1), "under one lock: one step more at the pass, and one more after it");
}

/// The pass takes its asks under one lock only without the looks ahead and
/// with the switch on (the switch is not even read with the looks ahead),
/// and hands that answer, and only it, to its asks.
///
/// The wiring half matches the source text of `draw.rs`: a rename of
/// `heap_buffers` or a reformat of the call breaks it, loudly (an `expect` or
/// a count), never silently. Mend the strings here with such a change.
#[test]
fn the_pass_asks_under_one_lock_only_with_the_switch_and_without_the_looks_ahead() {
    assert!(super::asks_once(false, || true), "no looks ahead, the switch on");
    assert!(!super::asks_once(false, || false), "no looks ahead, the switch off");
    assert!(!super::asks_once(true, || panic!("the switch is not read with the looks ahead")));
    let source = include_str!("../draw.rs").replace("\r\n", "\n");
    let pass = &source[source.find("fn heap_buffers(&mut self, list: &HostList)").expect("the pass")..];
    let pass = &pass[..pass.find("\n    }\n").expect("its end")];
    assert_eq!(pass.matches("let once = asks_once(ahead, crate::perf_flags::heap_asks_once);").count(), 1, "the answer");
    assert_eq!(pass.matches("ask_copies(list, &spans, &mut pass, frame, once)").count(), 1, "handed to the asks");
    assert_eq!(pass.matches("let once =").count(), 1, "one answer");
    assert!(!pass.contains("heap_asks_once()"), "the switch read only through `asks_once`");
}

/// Under one lock, the room of the steps is kept in the pass's own state from
/// pass to pass: a pass no larger than the last makes no new one.
#[test]
fn the_room_of_the_steps_is_kept_from_pass_to_pass() {
    let kinds = vec![Kind::Watched; 64];
    let world = World::new(&kinds, &[false; 64], &[(0, 0x100); 64], 0x1000);
    let spans = world.asked_spans();
    let mut pass = Pass::for_tests(false);
    let (first, _a) = mock_host_list();
    super::ask_copies(&first, &spans, &mut pass, 30, true);
    let room = pass.room().buffer();
    assert!(room.1 >= 64, "the room the last pass's steps took: {room:?}");
    let (second, _b) = mock_host_list();
    super::ask_copies(&second, &spans, &mut pass, 31, true);
    assert_eq!(pass.room().buffer(), room, "the same room");
    assert_eq!(first.asked(), second.asked());
    assert_eq!((refresh_steps(&first), refresh_steps(&second)), (64, 64));
}
