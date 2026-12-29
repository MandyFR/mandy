//! `LEONIDA_NATIVE_LAMPS_AT_REST=1` (off): counts how many of the lamps' shadow maps are drawn again just as they were the frame before. It only looks:
//! every map is drawn as the engine has it. Without the switch nothing is hooked.
//!
//! The engine draws the map of a lamp in one of two ways ([`DRAW`]). A lamp with a kept place has its fixed part there: that is copied into the place the
//! lamp has in this frame, and what is not fixed is drawn over it ("copied"). One without has all of it drawn anew ("whole"). For each map this
//! looks at the lamp and at what the engine is about to draw (the same buckets, by the same rules, in the same order), and holds it against what the same
//! lamp had the frame before. A lamp is known by its own number, not by its place: places are dealt out anew in every frame.
//!
//! What keeps a map from being the same is counted by reason ([`Why`]); a map can have several. How to read the line:
//! * `as before`: maps without any reason, the ones that could be left out.
//! * `but for skin`: maps whose only reason is that something in them has bones. Those count as changed always, for bones move without the matrix.
//! * `but for order`: the same things in another order. In a depth map that should make the same picture.
//! * `marks` are the object's other bytes about how it is drawn, and its model. If they alone are in the way, look closer before believing it.
//! * What a vertex program does by itself (wind) and what a texture shows are not seen from here: `as before` is the most there can be, not what there is.
//!
//! A map's second pass (coloured shadows, into another target) is not looked at. A frame counts if a lamp was drawn in it.
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use super::image::read;

const SWITCH: &str = "LEONIDA_NATIVE_LAMPS_AT_REST";
/// The build these addresses are of.
const KNOWN_BLAKE3: &str = super::image::BUILD;

/// Draws a lamp's map: rcx the lamp's phase, dl the pass; push r15, r14, r13, r12, rsi, rdi, rbp, rbx.
const DRAW: usize = 0x32A_E9F0;
const DRAW_ENTRY: [u8; 12] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53];

/// The frame's lamps: their order (four bytes each), and the lamps themselves.
const ORDER: usize = 0x84C_E040;
const LAMPS: usize = 0x84B_E240;
const LAMP: usize = 0x2F0;
const LAMPS_MOST: u32 = 20;
/// The kept places.
const KEPT: usize = 0x84C_57C0;
const KEPT_SIZE: usize = 0x150;
const KEPT_MOST: u32 = 84;
/// Which of two frames is recorded; the lists of what each phase draws; whether the last bucket is drawn.
const FRAME: usize = 0xA21_0D14;
const LISTS: usize = 0x97E_0068;
const LISTS_OF_FRAME: usize = 0x548;
const LAST_BUCKET: usize = 0x765_F66D;

const BUCKET: usize = 0x30;
/// A face has so many buckets, of which the first 20 can be drawn here.
const BUCKETS: usize = 22;
const BUCKETS_DRAWN: usize = 20;
const ELEMENT: usize = 0x20;
/// More in one bucket is no list.
const ELEMENTS_MOST: usize = 1 << 16;
/// How much of an object is looked at.
const OBJECT: usize = 0x140;
/// How much of the phase: from [`PHASE_FROM`] on.
const PHASE_FROM: usize = 0x14E0;
const PHASE: usize = 0x162C + 4 - PHASE_FROM;

/// A line every so many frames.
const EVERY: u32 = 300;
/// Lamps not drawn for so many frames are forgotten.
const FORGOTTEN: u32 = 8;

static ON: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// The number of this frame, and whether a lamp was drawn in it.
static NOW: AtomicU32 = AtomicU32::new(0);
static DRAWN: AtomicBool = AtomicBool::new(false);
/// Nanoseconds all of this took.
static TOOK: AtomicU64 = AtomicU64::new(0);
static BOOK: Mutex<Book> = Mutex::new(Book { known: Vec::new(), sums: Sums::NONE });

/// What keeps a map from being the one of the frame before.
#[derive(Clone, Copy)]
#[repr(u32)]
enum Why {
    /// The lamp had no map the frame before, or one of the other kind.
    New,
    /// The lamp itself: kind, reach, place, direction, faces.
    Lamp,
    /// The lamp's numbers for the programs.
    Views,
    /// Other objects.
    List,
    /// The same ones in another order.
    Order,
    Matrix,
    /// Level of detail, or how far it is faded.
    Fade,
    Marks,
    Skin,
    /// The place it is drawn into.
    Place,
    /// Another kept place, or its fixed part is drawn anew now.
    Kept,
    /// Something could not be read, or the map is drawn in a way not known here.
    Unread,
}
const WHYS: [(&str, Why); 12] = [
    ("new", Why::New),
    ("lamp", Why::Lamp),
    ("its views", Why::Views),
    ("list", Why::List),
    ("order", Why::Order),
    ("matrix", Why::Matrix),
    ("fade", Why::Fade),
    ("marks", Why::Marks),
    ("skin", Why::Skin),
    ("place", Why::Place),
    ("kept part", Why::Kept),
    ("not read", Why::Unread),
];

impl Why {
    const fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// The kinds of objects with bones.
const SKINS: [u8; 4] = [1, 3, 13, 16];

/// Why all of a map is drawn anew.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cause {
    /// The engine takes the lamp for one that moves.
    Moves,
    /// It has shadows of moving things only.
    MovingOnly,
    /// It should have a kept place and has none.
    NoPlace,
}

/// One thing drawn into one face.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Item {
    /// Which object, and into which face from which bucket.
    object: usize,
    at: u32,
    matrix: u64,
    fade: u64,
    marks: u64,
}

impl Item {
    fn key(&self) -> (usize, u32) {
        (self.object, self.at)
    }
}

/// A lamp's map as it is drawn in one frame.
#[derive(Clone, Debug, Default, PartialEq)]
struct Map {
    /// The lamp's own number.
    lamp: u64,
    /// Drawn whole, and why.
    whole: Option<Cause>,
    shape: u64,
    views: u64,
    place: u32,
    kept: u32,
    /// The fixed part is drawn anew into the kept place first.
    anew: bool,
    unread: bool,
    /// Which of [`SKINS`] are in it.
    skins: u8,
    items: Vec<Item>,
}

/// Which things are drawn, by the engine's rules.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rule {
    /// Bits an element must have, and must not have.
    must: u16,
    never: u16,
    /// The number of the engine's further question ([`Rule::takes`]); nought: none.
    asks: u8,
}

/// What an element says of itself: whether it belongs to a building, and is a person's.
const BUILDING: u16 = 0x10;
const PERSON: u16 = 4;

impl Rule {
    /// For the flags of a lamp: `None` if nothing is drawn into its place of the frame. `anew`: see [`Map::anew`].
    fn of(flags: u32, whole: bool, anew: bool) -> Option<Rule> {
        let kinds = flags & 6;
        let (moving, fixed, asks) = if whole {
            (kinds & 4 != 0, kinds & 2 != 0, false)
        } else {
            (kinds & 4 != 0, flags & 0x42 == 0x42, flags & 8 != 0)
        };
        let any = if whole { kinds != 0 } else { kinds == 6 || (kinds != 0 && flags & 0x40 != 0) };
        any.then_some(match (moving, fixed) {
            (false, _) if asks => Rule { must: 0, never: PERSON, asks: 1 },
            (false, _) => Rule { must: BUILDING, never: 0, asks: 0 },
            (true, false) if asks => Rule { must: 0, never: BUILDING, asks: if flags & 1 << 20 != 0 && !anew { 4 } else { 3 } },
            (true, false) => Rule { must: 0, never: BUILDING, asks: 0 },
            (true, true) => Rule { must: 0, never: 0, asks: 0 },
        })
    }

    fn wants(&self, flags: u16) -> bool {
        flags & self.never == 0 && !flags & self.must == 0
    }

    /// The further question, of an object of `kind` with `marks` (its bytes +0x138 and +0x125).
    fn takes(&self, flags: u16, kind: u8, marks: u8) -> bool {
        if self.asks == 0 || flags & BUILDING != 0 {
            return true;
        }
        let still = marks & 1 != 0;
        let one_of = |kinds: u32| 1u32.checked_shl(kind.into()).is_some_and(|k| k & kinds != 0);
        match self.asks {
            1 => still || (marks & 0x80 != 0 && one_of(0x803_8550)),
            2 => still,
            4 => !still || one_of(0x1_2002),
            _ => !still,
        }
    }
}

fn hash(bytes: &[u8]) -> u64 {
    let mut h = 0x9E37_79B9_7F4A_7C15u64;
    for c in bytes.chunks(8) {
        let mut word = [0; 8];
        for (to, from) in word.iter_mut().zip(c) {
            *to = *from;
        }
        h = (h.rotate_left(5) ^ u64::from_le_bytes(word)).wrapping_mul(0x517C_C1B7_2722_0A95);
        h ^= h >> 32;
    }
    h
}

/// `N` bytes at `at` of `from` (noughts behind its end, which nobody asks for).
fn part<const N: usize>(from: &[u8], at: usize) -> [u8; N] {
    from.get(at..at + N).and_then(|b| b.try_into().ok()).unwrap_or([0; N])
}

fn u32_of(from: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(part(from, at))
}

fn u16_of(from: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(part(from, at))
}

fn word_of(from: &[u8], at: usize) -> usize {
    usize::from_le_bytes(part(from, at))
}

/// `N` bytes of our own memory; none if it is not there.
fn bytes<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut to = [0; N];
    read(at, &mut to).then_some(to)
}

/// What is looked at of an object.
#[derive(Clone, Copy)]
struct Object {
    kind: u8,
    marks: u8,
    matrix: u64,
    faded: u64,
    drawn: u64,
}

fn object(at: usize) -> Option<Object> {
    let mut b = bytes::<OBJECT>(at)?;
    let [kind, marks] = [b[0x138], b[0x125]];
    let faded = hash(&[b[0x118], b[0x119], b[0x120], b[0x121], b[0x12B]]);
    // (What is counted as faded is not counted again; the engine sets and clears one bit while it goes over the object.)
    for at in [0x118, 0x119, 0x120, 0x121, 0x12B] {
        b[at] = 0;
    }
    b[0x125] &= !2;
    let drawn = hash(&b[0x118..0x12E]) ^ hash(&b[8..16]).rotate_left(1);
    Some(Object { kind, marks, matrix: hash(&b[0x40..0x80]), faded, drawn })
}

/// Reads the map `phase` is about to draw. `None`: there is none, or nothing is drawn into the frame's place.
fn look(base: usize, phase: usize) -> Option<Map> {
    let p = bytes::<PHASE>(phase.checked_add(PHASE_FROM)?)?;
    let of = |at: usize| u32_of(&p, at - PHASE_FROM);
    let lamp = &p[0x14F0 - PHASE_FROM..];
    let (kept, place, flags, kind) = (of(0x14E0), of(0x14E4), of(0x14E8), of(0x14F0));
    if !(1..=3).contains(&kind) {
        return None;
    }
    let whole = kept == u32::MAX;
    let kinds = flags & 6;
    let [state, changed] = part(&p, 0x1610 - PHASE_FROM);
    let mut map = Map { place, kept, ..Map::default() };
    if whole {
        map.whole = Some(match kinds {
            _ if flags & 0x40 != 0 => Cause::Moves,
            4 => Cause::MovingOnly,
            _ => Cause::NoPlace,
        });
    } else {
        // (As the engine decides whether it draws the fixed part anew.)
        match (kept < KEPT_MOST).then(|| bytes::<1>(base + KEPT + kept as usize * KEPT_SIZE + 0x14B)).flatten() {
            Some([k]) => {
                let moving = kinds & 4 != 0 && (kinds == 6 || flags & 0x40 != 0);
                let near = f32::from_bits(of(0x15D0)) < 1.0;
                let wish = !moving || (k & 0x10 != 0 && (near || k & 0x40 != 0));
                map.anew = state == 3 || (state == 2 && changed & 1 != 0) || (k & 0x20 != 0) != wish;
            }
            None => map.unread = true,
        }
    }
    let rule = Rule::of(flags, whole, map.anew)?;

    // The lamp's number is in the frame's list only; it is this lamp's as long as the places are.
    let order = of(0x162C);
    let known = (order < LAMPS_MOST)
        .then(|| bytes::<4>(base + ORDER + order as usize * 4))
        .flatten()
        .map(u32::from_le_bytes)
        .filter(|&i| i < LAMPS_MOST)
        .and_then(|i| bytes::<16>(base + LAMPS + i as usize * LAMP + 0x238))
        .filter(|l| u32_of(l, 8) == flags && u16_of(l, 12) == kept as u16 && u16_of(l, 14) == place as u16);
    map.lamp = u64::from_le_bytes(part(&known?, 0));

    let frame = bytes::<4>(base + FRAME).map(u32::from_le_bytes).filter(|&f| f < 2)? as usize;
    // Kind and cone, reach, the three axes and the place; the faces.
    map.shape = hash(&lamp[..8]) ^ hash(&lamp[0xC..0x50]).rotate_left(1) ^ hash(&lamp[0x11C..0x11E]).rotate_left(2);
    let of_kind = 0x9B0 + usize::from(kinds & 4 != 0) * 0x200;
    match (bytes::<0x100>(phase + 0x7B0 + frame * 0x100), bytes::<0x100>(phase + of_kind + frame * 0x100)) {
        (Some(a), Some(b)) => map.views = hash(&a) ^ hash(&b).rotate_left(1),
        _ => map.unread = true,
    }

    let more = lamp[0x11D];
    // (A lamp drawn by the engine's other way: what that draws is not known here.)
    if more & 0x10 != 0 {
        map.unread = true;
        return Some(map);
    }
    let number = bytes::<4>(phase + 0xC).map_or(u32::MAX, u32::from_le_bytes) as usize;
    let lists = (number < LISTS_OF_FRAME / 24).then(|| bytes::<8>(base + LISTS + frame * LISTS_OF_FRAME + number * 24)).flatten();
    let last = bytes::<1>(base + LAST_BUCKET).is_some_and(|[b]| b != 0);
    let faces = match kind {
        3 => 1,
        2 => 5,
        _ => 6,
    };
    let Some(lists) = lists.map(usize::from_le_bytes) else {
        map.unread = true;
        return Some(map);
    };
    let mut seen: HashMap<usize, Option<Object>> = HashMap::new();
    let mut elements = Vec::new();
    for face in (0..faces).filter(|f| lamp[0x11C] >> f & 1 != 0) {
        let Some(buckets) = bytes::<{ BUCKETS_DRAWN * BUCKET }>(lists.wrapping_add(face * BUCKETS * BUCKET)) else {
            map.unread = true;
            continue;
        };
        for (n, bucket) in buckets.chunks_exact(BUCKET).enumerate() {
            // What an element's mask must have for the pass this bucket is drawn with.
            let pass = match n {
                0..=0xE => 4,
                0x11 => 0x20,
                0x12 if more & 8 == 0 => 0x20,
                0x13 if last => 1 << 31,
                _ => continue,
            };
            let count = u32_of(bucket, 0x24) as usize;
            if count == 0 {
                continue;
            }
            elements.clear();
            elements.resize(count.min(ELEMENTS_MOST) * ELEMENT, 0);
            if count > ELEMENTS_MOST || !read(word_of(bucket, 0x28), &mut elements) {
                map.unread = true;
                continue;
            }
            for e in elements.chunks_exact(ELEMENT) {
                let (at, flags) = (word_of(e, 8), u16_of(e, 0x12));
                if at == 0 || u32_of(e, 0x14) & pass == 0 || !rule.wants(flags) {
                    continue;
                }
                let Some(o) = *seen.entry(at).or_insert_with(|| object(at)) else {
                    map.unread = true;
                    continue;
                };
                if !rule.takes(flags, o.kind, o.marks) {
                    continue;
                }
                if let Some(skin) = SKINS.iter().position(|&s| s == o.kind) {
                    map.skins |= 1 << skin;
                }
                // (The levels of detail the element is drawn with, and which part of it.)
                let level = hash(&[e[0x10], e[0x11], e[0x1C], e[0x1D], e[0x1E], e[0x1F]]);
                map.items.push(Item { object: at, at: (face << 8 | n) as u32, matrix: o.matrix, fade: o.faded ^ level.rotate_left(1), marks: o.drawn });
            }
        }
    }
    Some(map)
}

/// Whether the two are the same things in the same order, or else what differs. (Of things that are in one of them only no more is said.)
fn differ(before: &[Item], now: &[Item]) -> u32 {
    if before == now {
        return 0;
    }
    let mut why = 0;
    let ordered = before.len() == now.len() && before.iter().zip(now).all(|(a, b)| a.key() == b.key());
    let (mut a, mut b) = (before.to_vec(), now.to_vec());
    a.sort_unstable();
    b.sort_unstable();
    let (mut a, mut b) = (a.iter().peekable(), b.iter().peekable());
    let mut others = false;
    while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
        match x.key().cmp(&y.key()) {
            std::cmp::Ordering::Less => {
                others = true;
                a.next();
            }
            std::cmp::Ordering::Greater => {
                others = true;
                b.next();
            }
            std::cmp::Ordering::Equal => {
                for (differs, reason) in [(x.matrix != y.matrix, Why::Matrix), (x.fade != y.fade, Why::Fade), (x.marks != y.marks, Why::Marks)] {
                    if differs {
                        why |= reason.bit();
                    }
                }
                a.next();
                b.next();
            }
        }
    }
    if others || a.peek().is_some() || b.peek().is_some() {
        why |= Why::List.bit();
    } else if !ordered {
        why |= Why::Order.bit();
    }
    why
}

/// Every reason `now` is not what the lamp had the frame before.
fn reasons(before: Option<&Map>, now: &Map) -> u32 {
    let mut why = 0;
    let mut if_so = |so: bool, reason: Why| why |= if so { reason.bit() } else { 0 };
    if_so(now.skins != 0, Why::Skin);
    if_so(now.unread || before.is_some_and(|b| b.unread), Why::Unread);
    if_so(now.anew, Why::Kept);
    let Some(before) = before.filter(|b| b.whole.is_some() == now.whole.is_some()) else {
        return why | Why::New.bit();
    };
    if_so(before.shape != now.shape, Why::Lamp);
    if_so(before.views != now.views, Why::Views);
    if_so(before.place != now.place, Why::Place);
    if_so(before.kept != now.kept, Why::Kept);
    why | differ(&before.items, &now.items)
}

/// The maps of one of the two ways, over some frames.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Way {
    maps: u64,
    objects: u64,
    /// Without a reason: maps, and the objects in them.
    same: u64,
    same_objects: u64,
    /// With one reason only.
    skin_only: u64,
    /// (Of these, with the first kind of [`SKINS`] only.)
    first_skin_only: u64,
    order_only: u64,
    whys: [u64; WHYS.len()],
    skins: [u64; SKINS.len()],
}

impl Way {
    const NONE: Way =
        Way { maps: 0, objects: 0, same: 0, same_objects: 0, skin_only: 0, first_skin_only: 0, order_only: 0, whys: [0; WHYS.len()], skins: [0; SKINS.len()] };

    fn add(&mut self, map: &Map, why: u32) {
        let objects = map.items.len() as u64;
        self.maps += 1;
        self.objects += objects;
        if why == 0 {
            self.same += 1;
            self.same_objects += objects;
        }
        self.skin_only += u64::from(why == Why::Skin.bit());
        self.first_skin_only += u64::from(why == Why::Skin.bit() && map.skins == 1);
        self.order_only += u64::from(why == Why::Order.bit());
        for (n, (_, reason)) in self.whys.iter_mut().zip(WHYS) {
            *n += u64::from(why & reason.bit() != 0);
        }
        for (i, n) in self.skins.iter_mut().enumerate() {
            *n += u64::from(map.skins >> i & 1);
        }
    }

    fn line(&self, frames: u32) -> String {
        let per = |n: u64| format!("{:.2}", n as f64 / f64::from(frames.max(1)));
        let list = |names: &mut dyn Iterator<Item = (String, u64)>| {
            let said: Vec<String> = names.filter(|(_, n)| *n != 0).map(|(name, n)| format!("{name} {}", per(n))).collect();
            if said.is_empty() { "nothing".to_owned() } else { said.join(", ") }
        };
        format!(
            "{} ({} objects), as before {} ({} objects), but for skin {} (kind 1 alone {}), but for order {}; in the way: {}; skin of kind: {}",
            per(self.maps),
            per(self.objects),
            per(self.same),
            per(self.same_objects),
            per(self.skin_only),
            per(self.first_skin_only),
            per(self.order_only),
            list(&mut WHYS.iter().zip(self.whys).map(|((name, _), n)| ((*name).to_owned(), n))),
            list(&mut SKINS.iter().zip(self.skins).map(|(kind, n)| (kind.to_string(), n))),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sums {
    frames: u32,
    whole: Way,
    copied: Way,
    /// By [`Cause`].
    causes: [u64; 3],
}

impl Sums {
    const NONE: Sums = Sums { frames: 0, whole: Way::NONE, copied: Way::NONE, causes: [0; 3] };

    fn line(&self, took: u64) -> String {
        let per = |n: u64| n as f64 / f64::from(self.frames.max(1));
        let [moves, only, none] = self.causes.map(per);
        format!(
            "lamps: {} frames, maps in each: whole {}; why whole: taken for moving {moves:.2}, moving shadows only {only:.2}, no kept place {none:.2} | copied {} | counting took {:.2} ms of processor a frame",
            self.frames,
            self.whole.line(self.frames),
            self.copied.line(self.frames),
            per(took) / 1e6,
        )
    }
}

struct Book {
    /// Each lamp's last map, and the frame it is of.
    known: Vec<(u32, Map)>,
    sums: Sums,
}

impl Book {
    /// What `lamp` had in the frame before `now`.
    fn before(&mut self, lamp: u64, now: u32) -> Option<Map> {
        let at = self.known.iter().position(|(_, m)| m.lamp == lamp)?;
        let (frame, map) = self.known.swap_remove(at);
        (frame == now.wrapping_sub(1)).then_some(map)
    }

    fn add(&mut self, map: Map, why: u32, now: u32) {
        match map.whole {
            Some(cause) => {
                self.sums.whole.add(&map, why);
                if let Some(n) = self.sums.causes.get_mut(cause as usize) {
                    *n += 1;
                }
            }
            None => self.sums.copied.add(&map, why),
        }
        self.known.push((now, map));
    }

    /// Frame `now` begins: the line, if it is time for one.
    fn frame(&mut self, now: u32, took: &AtomicU64) -> Option<String> {
        self.known.retain(|(frame, _)| now.wrapping_sub(*frame) <= FORGOTTEN);
        self.sums.frames += 1;
        (self.sums.frames >= EVERY).then(|| std::mem::replace(&mut self.sums, Sums::NONE).line(took.swap(0, Relaxed)))
    }
}

/// The render thread is about to queue a frame's first job; those of the frame before are done. (Some frames have more than one such batch of jobs: only
/// one with lamps in it counts.)
pub(super) fn frame_begins() {
    if !ON.load(Relaxed) || !DRAWN.swap(false, AcqRel) {
        return;
    }
    let now = NOW.fetch_add(1, AcqRel).wrapping_add(1);
    let line = BOOK.lock().unwrap_or_else(PoisonError::into_inner).frame(now, &TOOK);
    if let Some(line) = line {
        tracing::info!("{line}");
    }
}

fn count(base: usize, phase: usize) {
    let Some(map) = look(base, phase) else { return };
    let now = NOW.load(Acquire);
    DRAWN.store(true, Release);
    // (Not held while the two are compared: the engine records several lamps at once.)
    let before = BOOK.lock().unwrap_or_else(PoisonError::into_inner).before(map.lamp, now);
    let why = reasons(before.as_ref(), &map);
    BOOK.lock().unwrap_or_else(PoisonError::into_inner).add(map, why, now);
}

/// In place of [`DRAW`].
extern "system" fn draw(phase: usize, pass: u64) {
    if pass as u8 == 0 && ON.load(Relaxed) {
        let began = Instant::now();
        // (Nothing here should panic; if it does, the game goes on without the count.)
        if catch_unwind(AssertUnwindSafe(|| count(BASE.load(Relaxed), phase))).is_err() {
            ON.store(false, Relaxed);
        }
        TOOK.fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    }
    // SAFETY: the function whose place this took, with its arguments.
    unsafe { std::mem::transmute::<usize, extern "system" fn(usize, u64)>(ORIGINAL.load(Acquire))(phase, pass) };
}

/// Nothing rests on it: where it does not fit, nothing is counted.
///
/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(blake3: &str, base: usize) {
    if !leonida_native_core::switch::on(SWITCH) {
        return;
    }
    if blake3 != KNOWN_BLAKE3 {
        tracing::warn!("lamps: the addresses are of another build; nothing is counted");
        return;
    }
    BASE.store(base, Relaxed);
    // SAFETY: by contract; the bytes are compared, and are whole instructions without a branch.
    match unsafe { leonida_native_loader::detour(base + DRAW, &DRAW_ENTRY, &[], draw as *const () as usize, &ORIGINAL) } {
        Ok(()) => {
            ON.store(true, Release);
            tracing::info!("lamps: a line every {EVERY} frames says how many shadow maps are drawn again as they were ({SWITCH}=1)");
        }
        Err(why) => tracing::warn!("lamps: the drawing of their maps at +{DRAW:#x}: {why}; nothing is counted"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's data as far as it is read here, with one lamp of six faces; two things are drawn into its first face.
    struct Fake {
        base: Vec<u8>,
        phase: Vec<u8>,
        buckets: Vec<u8>,
        elements: Vec<u8>,
        objects: Vec<Vec<u8>>,
    }

    fn put(to: &mut [u8], at: usize, bytes: &[u8]) {
        to[at..at + bytes.len()].copy_from_slice(bytes);
    }

    const PHASE_NUMBER: usize = 21;
    const SECOND: usize = ELEMENT;

    impl Fake {
        /// A lamp with `flags` and a kept place (or -1). The first thing is a building, the second none.
        fn new(flags: u32, kept: i32) -> Fake {
            let mut f = Fake {
                base: vec![0; FRAME + 16],
                phase: vec![0; 0x1700],
                buckets: vec![0; 6 * BUCKETS * BUCKET],
                elements: vec![0; 2 * ELEMENT],
                objects: vec![vec![0; OBJECT]; 2],
            };
            for (i, flags) in [BUILDING, 0].into_iter().enumerate() {
                f.objects[i][0x138] = 2;
                let object = f.objects[i].as_ptr() as usize;
                put(&mut f.elements, i * ELEMENT + 8, &object.to_le_bytes());
                put(&mut f.elements, i * ELEMENT + 0x12, &flags.to_le_bytes());
                put(&mut f.elements, i * ELEMENT + 0x14, &4u32.to_le_bytes());
            }
            put(&mut f.buckets, 0x24, &2u32.to_le_bytes());
            let elements = f.elements.as_ptr() as usize;
            put(&mut f.buckets, 0x28, &elements.to_le_bytes());
            let buckets = f.buckets.as_ptr() as usize;
            put(&mut f.base, LISTS + PHASE_NUMBER * 24, &buckets.to_le_bytes());
            put(&mut f.phase, 0xC, &(PHASE_NUMBER as u32).to_le_bytes());
            put(&mut f.phase, 0x14F0, &1u32.to_le_bytes());
            f.phase[0x160C] = 0x3F;
            f.phase[0x1610] = 2;
            put(&mut f.base, LAMPS + 0x238, &77u64.to_le_bytes());
            f.set(flags, kept, 0x54);
            f
        }

        fn set(&mut self, flags: u32, kept: i32, place: i32) {
            for (at, value) in [(0x14E0, kept), (0x14E4, place), (0x14E8, flags as i32)] {
                put(&mut self.phase, at, &value.to_le_bytes());
            }
            put(&mut self.base, LAMPS + 0x240, &flags.to_le_bytes());
            put(&mut self.base, LAMPS + 0x244, &(kept as i16).to_le_bytes());
            put(&mut self.base, LAMPS + 0x246, &(place as i16).to_le_bytes());
        }

        fn look(&self) -> Option<Map> {
            look(self.base.as_ptr() as usize, self.phase.as_ptr() as usize)
        }

        /// The reasons after `change`.
        fn after(mut self, change: impl FnOnce(&mut Fake)) -> u32 {
            let before = self.look().unwrap();
            change(&mut self);
            reasons(Some(&before), &self.look().unwrap())
        }
    }

    const BOTH: u32 = 1 | 6;

    #[test]
    fn a_lamp_at_rest_has_no_reason() {
        for kept in [-1, 5] {
            let f = Fake::new(BOTH, kept);
            assert_eq!(f.after(|_| ()), 0, "{kept}");
        }
    }

    #[test]
    fn whole_has_the_buildings_too_and_copied_has_not() {
        let whole = Fake::new(BOTH, -1).look().unwrap();
        assert_eq!((whole.lamp, whole.items.len(), whole.whole), (77, 2, Some(Cause::NoPlace)));
        let f = Fake::new(BOTH, 5);
        let copied = f.look().unwrap();
        assert_eq!((copied.items.len(), copied.whole, copied.anew), (1, None, false));
        assert_eq!(copied.items[0].object, f.objects[1].as_ptr() as usize);
    }

    #[test]
    fn why_a_map_is_drawn_whole() {
        for (flags, cause) in [(BOTH | 0x40, Cause::Moves), (4 | 0x40, Cause::Moves), (4, Cause::MovingOnly), (2, Cause::NoPlace)] {
            assert_eq!(Fake::new(flags, -1).look().unwrap().whole, Some(cause), "{flags:#x}");
        }
        assert_eq!(Fake::new(1, -1).look(), None);
    }

    #[test]
    fn each_change_has_its_reason() {
        let copied = || Fake::new(BOTH, 5);
        let is = |change: fn(&mut Fake), why: &[Why]| {
            let want = why.iter().fold(0, |all, w| all | w.bit());
            assert_eq!(copied().after(change), want, "{why:?}", why = WHYS.iter().filter(|(_, w)| want & w.bit() != 0).map(|(n, _)| *n).collect::<Vec<_>>());
        };
        is(|f| f.objects[1][0x70] ^= 1, &[Why::Matrix]);
        is(|f| f.objects[1][0x121] ^= 1, &[Why::Fade]);
        is(|f| f.elements[SECOND + 0x1E] ^= 1, &[Why::Fade]);
        is(|f| f.objects[1][0x123] ^= 1, &[Why::Marks]);
        is(|f| f.objects[1][8] ^= 1, &[Why::Marks]);
        is(|f| f.phase[0x14F0 + 0x40] ^= 1, &[Why::Lamp]);
        is(|f| f.phase[0x160C] ^= 2, &[Why::Lamp]);
        is(|f| f.phase[0xBB0] ^= 1, &[Why::Views]);
        is(|f| f.set(BOTH, 5, 0x55), &[Why::Place]);
        is(|f| f.set(BOTH, 6, 0x54), &[Why::Kept]);
        is(|f| f.phase[0x1610] = 3, &[Why::Kept]);
        is(|f| f.phase[0x1611] = 1, &[Why::Kept]);
        is(|f| f.base[KEPT + 5 * KEPT_SIZE + 0x14B] = 0x20, &[Why::Kept]);
        is(|f| f.elements[0x12] = 0, &[Why::List]);
        is(|f| f.phase[0x160D] = 0x10, &[Why::Lamp, Why::List, Why::Unread]);
        is(|f| f.elements[SECOND + 8..SECOND + 16].fill(0x11), &[Why::List, Why::Unread]);
        is(|f| f.set(BOTH, -1, 0x54), &[Why::New]);
        // What the engine draws the building with, its own place in memory and the frame it was last seen in make no difference.
        is(|f| f.objects[0][0x70] ^= 1, &[]);
        is(|f| f.objects[1][0x10] ^= 1, &[]);
        is(|f| f.objects[1][0x125] ^= 2, &[]);
        // Several at once.
        is(
            |f| {
                f.objects[1][0x44] ^= 1;
                f.objects[1][0x120] ^= 1;
                f.set(BOTH, 5, 0x56);
            },
            &[Why::Matrix, Why::Fade, Why::Place],
        );
    }

    #[test]
    fn another_order_is_told_from_another_list() {
        let swap = |f: &mut Fake| {
            let (a, b) = f.elements.split_at_mut(ELEMENT);
            a.swap_with_slice(b);
        };
        assert_eq!(Fake::new(BOTH, -1).after(swap), Why::Order.bit());
        assert_eq!(
            Fake::new(BOTH, -1).after(|f| {
                swap(f);
                f.objects[0][0x40] ^= 1;
            }),
            Why::Order.bit() | Why::Matrix.bit()
        );
    }

    #[test]
    fn what_has_bones_counts_as_changed_always() {
        for (i, kind) in SKINS.into_iter().enumerate() {
            let mut f = Fake::new(BOTH, 5);
            f.objects[1][0x138] = kind;
            assert_eq!(f.look().unwrap().skins, 1 << i);
            assert_eq!(f.after(|_| ()), Why::Skin.bit());
        }
    }

    #[test]
    fn the_engines_further_question() {
        let asks = |asks| Rule { must: 0, never: 0, asks };
        // (number, flags, kind, marks): drawn?
        for (n, flags, kind, marks, drawn) in [
            (0, 0, 2, 1, true),
            (3, BUILDING, 2, 1, true),
            (1, 0, 2, 1, true),
            (1, 0, 2, 0, false),
            (1, 0, 4, 0x80, true),
            (1, 0, 5, 0x80, false),
            (2, 0, 4, 0x80, false),
            (3, 0, 1, 0, true),
            (3, 0, 1, 1, false),
            (4, 0, 1, 1, true),
            (4, 0, 2, 1, false),
            (4, 0, 200, 1, false),
        ] {
            assert_eq!(asks(n).takes(flags, kind, marks), drawn, "{n} {flags:#x} {kind} {marks:#x}");
        }
        let mut f = Fake::new(BOTH | 8, 5);
        assert_eq!(f.look().unwrap().items.len(), 1);
        f.objects[1][0x125] = 1;
        assert_eq!(f.look().unwrap().items.len(), 0);
    }

    #[test]
    fn which_things_by_the_lamps_flags() {
        let rule = |must, never, asks| Some(Rule { must, never, asks });
        assert_eq!(Rule::of(2, true, false), rule(BUILDING, 0, 0));
        assert_eq!(Rule::of(4 | 8, true, false), rule(0, BUILDING, 0));
        assert_eq!(Rule::of(6, true, false), rule(0, 0, 0));
        assert_eq!(Rule::of(0, true, false), None);
        // With a kept place: nothing for a lamp with fixed shadows only, unless it changed.
        assert_eq!(Rule::of(2, false, false), None);
        assert_eq!(Rule::of(2 | 0x40, false, false), rule(BUILDING, 0, 0));
        assert_eq!(Rule::of(2 | 0x40 | 8, false, false), rule(0, PERSON, 1));
        assert_eq!(Rule::of(6, false, false), rule(0, BUILDING, 0));
        assert_eq!(Rule::of(6 | 0x40, false, false), rule(0, 0, 0));
        assert_eq!(Rule::of(6 | 8, false, false), rule(0, BUILDING, 3));
        assert_eq!(Rule::of(6 | 8 | 1 << 20, false, false), rule(0, BUILDING, 4));
        assert_eq!(Rule::of(6 | 8 | 1 << 20, false, true), rule(0, BUILDING, 3));
    }

    #[test]
    fn memory_that_is_not_there_is_not_read() {
        assert_eq!(look(0x10, 0x10), None);
        assert_eq!(look(usize::MAX, usize::MAX), None);
        let mut f = Fake::new(BOTH, 5);
        put(&mut f.base, LISTS + PHASE_NUMBER * 24, &0x10usize.to_le_bytes());
        assert!(f.look().unwrap().unread);
        let mut f = Fake::new(BOTH, 5);
        put(&mut f.buckets, 0x24, &u32::MAX.to_le_bytes());
        assert!(f.look().unwrap().unread);
        // The frame's list has another lamp there by now.
        let mut f = Fake::new(BOTH, 5);
        f.base[LAMPS + 0x246] ^= 1;
        assert_eq!(f.look(), None);
    }

    #[test]
    fn the_book_goes_by_the_lamp_and_by_the_frame_before() {
        let mut book = Book { known: Vec::new(), sums: Sums::NONE };
        let map = Fake::new(BOTH, 5).look().unwrap();
        book.add(map.clone(), 0, 7);
        assert_eq!(book.before(78, 8), None);
        assert_eq!(book.before(77, 8), Some(map.clone()));
        book.add(map.clone(), 0, 8);
        assert_eq!(book.before(77, 10), None);
        book.add(map, 0, 10);
        assert_eq!(book.frame(11 + FORGOTTEN, &AtomicU64::new(0)), None);
        assert!(book.known.is_empty());
    }

    #[test]
    fn the_line_has_the_means_of_its_frames() {
        let mut book = Book { known: Vec::new(), sums: Sums::NONE };
        let took = AtomicU64::new(600_000_000);
        let whole = Fake::new(BOTH | 0x40, -1).look().unwrap();
        let mut copied = Fake::new(BOTH, 5).look().unwrap();
        copied.skins = 1;
        for now in 1..=EVERY {
            book.add(whole.clone(), 0, now - 1);
            book.add(copied.clone(), Why::Skin.bit(), now - 1);
            book.add(copied.clone(), Why::Skin.bit() | Why::Matrix.bit(), now - 1);
            let line = book.frame(now, &took);
            assert_eq!(line.is_some(), now == EVERY);
            if let Some(line) = line {
                for has in [
                    "lamps: 300 frames, maps in each: whole 1.00 (2.00 objects), as before 1.00 (2.00 objects), but for skin 0.00 (kind 1 alone 0.00), but for order 0.00; in the way: nothing;",
                    "why whole: taken for moving 1.00, moving shadows only 0.00, no kept place 0.00 |",
                    "copied 2.00 (2.00 objects), as before 0.00 (0.00 objects), but for skin 1.00 (kind 1 alone 1.00), but for order 0.00; in the way: matrix 1.00, skin 2.00; skin of kind: 1 2.00 |",
                    "counting took 2.00 ms of processor a frame",
                ] {
                    assert!(line.contains(has), "{has}\n{line}");
                }
            }
        }
        assert_eq!((book.sums, took.load(Relaxed)), (Sums::NONE, 0));
    }

    /// Reads the game's own file, if there is one on this PC.
    #[test]
    fn the_function_begins_as_expected() {
        let Some(file) = super::super::mapped::program() else { return };
        assert_eq!(super::super::mapped::code(&file, DRAW, DRAW_ENTRY.len()), Some(&DRAW_ENTRY[..]));
    }
}
