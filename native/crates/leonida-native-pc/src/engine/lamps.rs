//! `LEONIDA_NATIVE_LAMPS_AT_REST=1` (off): counts how many of the lamps' shadow maps are drawn again just as they were the frame before. It only looks:
//! every map is drawn as the engine has it. Without the switch nothing is hooked.
//!
//! The engine draws the map of a lamp in one of two ways ([`DRAW`]). A lamp with a kept place has its fixed part there: that is copied into the place the
//! lamp has in this frame, and what is not fixed is drawn over it ("copied"). One without has all of it drawn anew ("whole"). For each map this
//! looks at the lamp and at what the engine is about to draw (the same buckets, by the same rules, in the same order), and holds it against what the
//! lamp had the frame before.
//!
//! A lamp is known by where it is, where it points and how far it reaches, as the phase that draws it has them. The engine has numbers for its lamps too,
//! but in tables it already fills for the next frame while this one is recorded, and there one number can have two maps: a lamp that is near what the
//! frame is about gets a second, finer one there, which never has a kept place. Lamps that are the same in all of this are told apart by their order in
//! the frame.
//!
//! What keeps a map from being the same is counted by reason ([`Why`]); a map can have several. How to read the line:
//! * `as before`: maps without any reason, the ones that could be left out. `cut alike`: those of them for which the next point is no question either.
//! * `cut by other planes`: while the card draws a map it leaves out what is outside of some planes, and those are made of what the camera sees too: what
//!   throws no shadow into the picture is not drawn. They are no reason here, for they say nothing of what is inside. But a map that is kept while they
//!   move lacks what they cut off when it was drawn. The gap is the largest difference of a number in them, row 0 is the sphere around the lamp.
//! * `but for skin`: maps whose only reason is that something in them has bones. Those count as changed always, for bones move without the matrix.
//! * `but for order`: the same things in another order. In a depth map that should make the same picture.
//! * `turned`: a lamp was there the frame before, but pointed elsewhere or reached further. `new`: there was none.
//! * `marks` are the object's other bytes about how it is drawn, and its model. If they alone are in the way, look closer before believing it.
//! * `not counted`: phases that were to draw a map and are in none of these numbers, by reason ([`Not`]).
//! * What a vertex program does by itself (wind) and what a texture shows are not seen from here: `as before` is the most there can be, not what there is.
//!
//! A map's second pass (coloured shadows, into another target) is not looked at. A frame counts if a lamp's phase was recorded in it.
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use super::image::read;

const SWITCH: &str = "LEONIDA_NATIVE_LAMPS_AT_REST";
/// The build these addresses are of.
const KNOWN_BLAKE3: &str = super::image::BUILD;

/// Draws a lamp's map: rcx the lamp's phase, dl the pass; push r15, r14, r13, r12, rsi, rdi, rbp, rbx.
const DRAW: usize = 0x32A_E9F0;
const DRAW_ENTRY: [u8; 12] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53];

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
/// The card cuts with no more planes than so many.
const PLANES_MOST: usize = 14;
/// How much of an object is looked at.
const OBJECT: usize = 0x140;
/// How much of the phase: from [`PHASE_FROM`] on.
const PHASE_FROM: usize = 0x14E0;
const PHASE: usize = 0x162C + 4 - PHASE_FROM;

/// A line every so many frames.
const EVERY: u32 = 300;
static ON: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// Whether a lamp's phase was recorded since the last frame began.
static DRAWN: AtomicBool = AtomicBool::new(false);
/// Nanoseconds all of this took.
static TOOK: AtomicU64 = AtomicU64::new(0);
static BOOK: Mutex<Book> = Mutex::new(Book::NEW);

/// What keeps a map from being the one of the frame before.
#[derive(Clone, Copy)]
#[repr(u32)]
enum Why {
    /// There was no lamp there the frame before, or its map was made the other way.
    New,
    /// There was one, but it pointed elsewhere, or its reach was another.
    Turned,
    /// The faces that are drawn.
    Faces,
    /// The lamp's other numbers for the programs.
    Numbers,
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
const WHYS: [(&str, Why); 13] = [
    ("new", Why::New),
    ("turned", Why::Turned),
    ("faces", Why::Faces),
    ("numbers", Why::Numbers),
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

/// Why a phase that was to draw a map is not counted.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Not {
    /// The phase itself could not be read.
    Unread,
    /// A lamp of a kind the engine does not draw either.
    Kind,
    /// Nothing is drawn into the frame's place: the lamp's shadows are all in its kept one, or it has none.
    Nothing,
    /// Which of the two frames it is could not be read.
    Frame,
}
const NOTS: [&str; 4] = ["phase not read", "of no kind", "nothing to draw", "frame not read"];

/// The kinds of objects with bones.
const SKINS: [u8; 4] = [1, 3, 13, 16];

/// Why all of a map is drawn anew.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cause {
    /// The engine takes the lamp for one that moves.
    Moves,
    /// It has shadows of moving things only.
    MovingOnly,
    /// It has fixed shadows and does not move, and has no kept place all the same: the engine gives none to a lamp's second map, and as far as its code
    /// was read no other lamp is left with none.
    Second,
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
    /// Which of the frame's lamps it is.
    order: u32,
    /// Where it is; that, where it points and how far it reaches.
    spot: u64,
    shape: u64,
    /// Drawn whole, and why.
    whole: Option<Cause>,
    faces: u8,
    numbers: u64,
    /// The planes the card cuts with: a sphere, then so many planes, four numbers each.
    planes: Vec<[f32; 4]>,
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

/// Reads the map `phase` is about to draw.
fn look(base: usize, phase: usize) -> Result<Map, Not> {
    let p = phase.checked_add(PHASE_FROM).and_then(bytes::<PHASE>).ok_or(Not::Unread)?;
    let of = |at: usize| u32_of(&p, at - PHASE_FROM);
    let lamp = &p[0x14F0 - PHASE_FROM..];
    let (kept, place, flags, kind) = (of(0x14E0), of(0x14E4), of(0x14E8), of(0x14F0));
    if !(1..=3).contains(&kind) {
        return Err(Not::Kind);
    }
    let whole = kept == u32::MAX;
    let kinds = flags & 6;
    let [state, changed] = part(&p, 0x1610 - PHASE_FROM);
    let mut map = Map { order: of(0x162C), place, kept, ..Map::default() };
    if whole {
        map.whole = Some(match kinds {
            _ if flags & 0x40 != 0 => Cause::Moves,
            4 => Cause::MovingOnly,
            _ => Cause::Second,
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
    let rule = Rule::of(flags, whole, map.anew).ok_or(Not::Nothing)?;
    let frame = bytes::<4>(base + FRAME).map(u32::from_le_bytes).filter(|&f| f < 2).ok_or(Not::Frame)? as usize;

    // Three numbers each: the axes and the place. (The fourth is not the lamp's.)
    let row = |at: usize| hash(&lamp[at..at + 12]);
    map.spot = row(0x40);
    map.shape = [row(0x10), row(0x20), row(0x30), hash(&lamp[..8]), hash(&lamp[0xC..0x10])].iter().fold(map.spot, |h, part| h.rotate_left(7) ^ part);
    map.faces = lamp[0x11C];
    // The matrices (a cone has two), how near it begins, the push away from it, and how far its moving shadows are faded.
    let matrices = if kind == 2 { 0x50..0xD0 } else { 0x50..0x90 };
    map.numbers = hash(&lamp[matrices]) ^ hash(&[&lamp[0xD0..0xD4], &lamp[0xD8..0xDC], &lamp[0xE0..0xE4], &[lamp[0x11D] & 0x20]].concat()).rotate_left(1);
    match bytes::<0x100>(phase + 0x9B0 + usize::from(kinds & 4 != 0) * 0x200 + frame * 0x100) {
        Some(b) => {
            let planes = (u32_of(&b, 0xF0) as usize).min(PLANES_MOST);
            map.planes = b.chunks_exact(16).take(1 + planes).map(|r| [0, 4, 8, 12].map(|at| f32::from_bits(u32_of(r, at)))).collect();
        }
        None => map.unread = true,
    }

    let more = lamp[0x11D];
    // (A lamp drawn by the engine's other way: what that draws is not known here.)
    if more & 0x10 != 0 {
        map.unread = true;
        return Ok(map);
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
        return Ok(map);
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
    Ok(map)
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

/// What the lamp of a map had the frame before.
#[derive(Clone, Copy)]
enum Before<'a> {
    None,
    Turned,
    Had(&'a Map),
}

/// Every reason `now` is not that.
fn reasons(before: Before, now: &Map) -> u32 {
    let mut why = 0;
    let mut if_so = |so: bool, reason: Why| why |= if so { reason.bit() } else { 0 };
    if_so(now.skins != 0, Why::Skin);
    if_so(now.unread || matches!(before, Before::Had(b) if b.unread), Why::Unread);
    if_so(now.anew, Why::Kept);
    let before = match before {
        Before::None => return why | Why::New.bit(),
        Before::Turned => return why | Why::Turned.bit(),
        Before::Had(before) => before,
    };
    if_so(before.faces != now.faces, Why::Faces);
    if_so(before.numbers != now.numbers, Why::Numbers);
    if_so(before.place != now.place, Why::Place);
    if_so(before.kept != now.kept, Why::Kept);
    why | differ(&before.items, &now.items)
}

/// For each of `now`, what its lamp had: the same lamps in the order they have in their frame.
fn pairs<'a>(before: &'a [Map], now: &[Map]) -> Vec<Before<'a>> {
    let alike = |a: &Map, b: &Map| a.whole.is_some() == b.whole.is_some();
    now.iter()
        .map(|m| {
            let nth = now.iter().filter(|n| alike(n, m) && n.shape == m.shape && n.order < m.order).count();
            let mut had: Vec<&Map> = before.iter().filter(|b| alike(b, m) && b.shape == m.shape).collect();
            had.sort_by_key(|b| b.order);
            match had.get(nth) {
                Some(b) => Before::Had(b),
                None if had.is_empty() && before.iter().any(|b| alike(b, m) && b.spot == m.spot) => Before::Turned,
                None => Before::None,
            }
        })
        .collect()
}

/// How the planes of two maps differ.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Planes {
    /// Of maps whose lamp had one: how many are cut by others, and by another number of them.
    others: u64,
    number: u64,
    /// The largest gap of each, summed, and the largest of all.
    gaps: f64,
    most: f32,
    /// How often each row differs.
    rows: [u64; 1 + PLANES_MOST],
}

impl Planes {
    const NONE: Planes = Planes { others: 0, number: 0, gaps: 0.0, most: 0.0, rows: [0; 1 + PLANES_MOST] };

    /// Whether they are the same.
    fn add(&mut self, before: &[[f32; 4]], now: &[[f32; 4]]) -> bool {
        let bits = |r: &[f32; 4]| r.map(f32::to_bits);
        let mut largest = 0f32;
        let mut same = before.len() == now.len();
        self.number += u64::from(!same);
        for ((a, b), n) in before.iter().zip(now).zip(&mut self.rows) {
            if bits(a) != bits(b) {
                same = false;
                *n += 1;
                // (No number at all is no gap.)
                largest = a.iter().zip(b).map(|(a, b)| (a - b).abs()).filter(|gap| gap.is_finite()).fold(largest, f32::max);
            }
        }
        if !same {
            self.others += 1;
            self.gaps += f64::from(largest);
            self.most = self.most.max(largest);
        }
        same
    }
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
    /// Without a reason, and cut by the same planes.
    cut_alike: u64,
    planes: Planes,
    whys: [u64; WHYS.len()],
    skins: [u64; SKINS.len()],
}

impl Way {
    const NONE: Way = Way {
        maps: 0,
        objects: 0,
        same: 0,
        same_objects: 0,
        skin_only: 0,
        first_skin_only: 0,
        order_only: 0,
        cut_alike: 0,
        planes: Planes::NONE,
        whys: [0; WHYS.len()],
        skins: [0; SKINS.len()],
    };

    fn add(&mut self, before: Before, map: &Map) {
        let why = reasons(before, map);
        let alike = matches!(before, Before::Had(b) if self.planes.add(&b.planes, &map.planes));
        let objects = map.items.len() as u64;
        self.maps += 1;
        self.objects += objects;
        if why == 0 {
            self.same += 1;
            self.same_objects += objects;
            self.cut_alike += u64::from(alike);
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
        let p = &self.planes;
        let rows = list(&mut p.rows.iter().enumerate().map(|(i, n)| (i.to_string(), *n)));
        format!(
            "{} ({} objects), as before {} ({} objects; cut alike {}), but for skin {} (kind 1 alone {}), but for order {}; in the way: {}; skin of kind: {}; cut by other planes {} (another number of them {}; largest gap {:.6} on average, {:.6} at most; by row: {rows})",
            per(self.maps),
            per(self.objects),
            per(self.same),
            per(self.same_objects),
            per(self.cut_alike),
            per(self.skin_only),
            per(self.first_skin_only),
            per(self.order_only),
            list(&mut WHYS.iter().zip(self.whys).map(|((name, _), n)| ((*name).to_owned(), n))),
            list(&mut SKINS.iter().zip(self.skins).map(|(kind, n)| (kind.to_string(), n))),
            per(p.others),
            per(p.number),
            p.gaps / p.others.max(1) as f64,
            p.most,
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
    /// By [`Not`].
    nots: [u64; NOTS.len()],
}

impl Sums {
    const NONE: Sums = Sums { frames: 0, whole: Way::NONE, copied: Way::NONE, causes: [0; 3], nots: [0; NOTS.len()] };

    fn line(&self, took: u64) -> String {
        let per = |n: u64| n as f64 / f64::from(self.frames.max(1));
        let [moves, only, second] = self.causes.map(per);
        let nots: Vec<String> = NOTS.iter().zip(self.nots).filter(|(_, n)| *n != 0).map(|(name, n)| format!("{name} {:.2}", per(n))).collect();
        format!(
            "lamps: {} frames, maps in each: whole {}; why whole: taken for moving {moves:.2}, moving shadows only {only:.2}, a lamp's second map {second:.2} | copied {} | not counted: {} | counting took {:.2} ms of processor a frame",
            self.frames,
            self.whole.line(self.frames),
            self.copied.line(self.frames),
            if nots.is_empty() { "none".to_owned() } else { nots.join(", ") },
            per(took) / 1e6,
        )
    }
}

struct Book {
    /// The maps of the frame before, and of this one so far.
    before: Vec<Map>,
    now: Vec<Map>,
    sums: Sums,
}

impl Book {
    const NEW: Book = Book { before: Vec::new(), now: Vec::new(), sums: Sums::NONE };

    fn add(&mut self, seen: Result<Map, Not>) {
        match seen {
            Ok(map) => self.now.push(map),
            Err(not) => {
                if let Some(n) = self.sums.nots.get_mut(not as usize) {
                    *n += 1;
                }
            }
        }
    }

    /// The frame is over: holds its maps against those of the one before.
    fn ends(&mut self) {
        for (map, before) in self.now.iter().zip(pairs(&self.before, &self.now)) {
            match map.whole {
                Some(cause) => {
                    self.sums.whole.add(before, map);
                    if let Some(n) = self.sums.causes.get_mut(cause as usize) {
                        *n += 1;
                    }
                }
                None => self.sums.copied.add(before, map),
            }
        }
        self.before = std::mem::take(&mut self.now);
        self.sums.frames += 1;
    }

    /// The line, if it is time for one.
    fn line(&mut self, took: &AtomicU64) -> Option<String> {
        (self.sums.frames >= EVERY).then(|| std::mem::replace(&mut self.sums, Sums::NONE).line(took.swap(0, Relaxed)))
    }
}

/// Runs `what` and adds the time it took. (Nothing here should panic; if it does, the game goes on without the count.)
fn timed<T>(what: impl FnOnce() -> T) -> Option<T> {
    let began = Instant::now();
    let done = catch_unwind(AssertUnwindSafe(what));
    if done.is_err() {
        ON.store(false, Relaxed);
    }
    TOOK.fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    done.ok()
}

/// The render thread is about to queue a frame's first job; those of the frame before are done. (Some frames have more than one such batch of jobs: only
/// one with a lamp's phase in it counts.)
pub(super) fn frame_begins() {
    if !ON.load(Relaxed) || !DRAWN.swap(false, AcqRel) {
        return;
    }
    timed(|| BOOK.lock().unwrap_or_else(PoisonError::into_inner).ends());
    let line = BOOK.lock().unwrap_or_else(PoisonError::into_inner).line(&TOOK);
    if let Some(line) = line {
        tracing::info!("{line}");
    }
}

/// In place of [`DRAW`].
extern "system" fn draw(phase: usize, pass: u64) {
    if pass as u8 == 0 && ON.load(Relaxed) {
        DRAWN.store(true, Release);
        timed(|| {
            // (Not held while it is read: the engine records several lamps at once.)
            let seen = look(BASE.load(Relaxed), phase);
            BOOK.lock().unwrap_or_else(PoisonError::into_inner).add(seen);
        });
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
            f.set(flags, kept, 0x54);
            f
        }

        fn set(&mut self, flags: u32, kept: i32, place: i32) {
            for (at, value) in [(0x14E0, kept), (0x14E4, place), (0x14E8, flags as i32)] {
                put(&mut self.phase, at, &value.to_le_bytes());
            }
        }

        fn look(&self) -> Result<Map, Not> {
            look(self.base.as_ptr() as usize, self.phase.as_ptr() as usize)
        }

        /// The reasons after `change`.
        fn after(mut self, change: impl FnOnce(&mut Fake)) -> u32 {
            let before = [self.look().unwrap()];
            change(&mut self);
            let now = [self.look().unwrap()];
            reasons(pairs(&before, &now)[0], &now[0])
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
        assert_eq!((whole.items.len(), whole.whole), (2, Some(Cause::Second)));
        let f = Fake::new(BOTH, 5);
        let copied = f.look().unwrap();
        assert_eq!((copied.items.len(), copied.whole, copied.anew), (1, None, false));
        assert_eq!(copied.items[0].object, f.objects[1].as_ptr() as usize);
    }

    #[test]
    fn why_a_map_is_drawn_whole() {
        for (flags, cause) in [(BOTH | 0x40, Cause::Moves), (4 | 0x40, Cause::Moves), (4, Cause::MovingOnly), (2, Cause::Second)] {
            assert_eq!(Fake::new(flags, -1).look().unwrap().whole, Some(cause), "{flags:#x}");
        }
        assert_eq!(Fake::new(1, -1).look(), Err(Not::Nothing));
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
        // It moved, turned, reaches further; what is behind three of the numbers is not its own.
        is(|f| f.phase[0x14F0 + 0x40] ^= 1, &[Why::New]);
        is(|f| f.phase[0x14F0 + 0x30] ^= 1, &[Why::Turned]);
        is(|f| f.phase[0x14F0 + 0xC] ^= 1, &[Why::Turned]);
        is(|f| f.phase[0x14F0 + 0x4C] ^= 1, &[]);
        is(|f| f.phase[0x160C] ^= 2, &[Why::Faces]);
        is(|f| f.phase[0x14F0 + 0x50] ^= 1, &[Why::Numbers]);
        is(|f| f.phase[0x14F0 + 0xE0] ^= 1, &[Why::Numbers]);
        // (A cone's second matrix, and this is none; what the engine puts the lamps in order by.)
        is(|f| f.phase[0x14F0 + 0x90] ^= 1, &[]);
        is(|f| f.phase[0x14F0 + 0x108] ^= 1, &[]);
        // The planes are counted by themselves; the other place in the frame's list says nothing.
        is(|f| f.phase[0xBB0] ^= 1, &[]);
        is(|f| f.phase[0x162C] ^= 1, &[]);
        is(|f| f.set(BOTH, 5, 0x55), &[Why::Place]);
        is(|f| f.set(BOTH, 6, 0x54), &[Why::Kept]);
        is(|f| f.phase[0x1610] = 3, &[Why::Kept]);
        is(|f| f.phase[0x1611] = 1, &[Why::Kept]);
        is(|f| f.base[KEPT + 5 * KEPT_SIZE + 0x14B] = 0x20, &[Why::Kept]);
        is(|f| f.elements[0x12] = 0, &[Why::List]);
        is(|f| f.phase[0x160D] = 0x10, &[Why::List, Why::Unread]);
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
        assert_eq!(look(0x10, 0x10), Err(Not::Unread));
        assert_eq!(look(usize::MAX, usize::MAX), Err(Not::Unread));
        let mut f = Fake::new(BOTH, 5);
        put(&mut f.base, LISTS + PHASE_NUMBER * 24, &0x10usize.to_le_bytes());
        assert!(f.look().unwrap().unread);
        let mut f = Fake::new(BOTH, 5);
        put(&mut f.buckets, 0x24, &u32::MAX.to_le_bytes());
        assert!(f.look().unwrap().unread);
        let mut f = Fake::new(BOTH, 5);
        f.base[FRAME] = 2;
        assert_eq!(f.look(), Err(Not::Frame));
        let mut f = Fake::new(BOTH, 5);
        f.phase[0x14F0] = 4;
        assert_eq!(f.look(), Err(Not::Kind));
    }

    #[test]
    fn lamps_are_paired_by_what_they_are_and_then_by_their_order() {
        let map = |order, shape, spot, whole: bool, place| Map { order, shape, spot, whole: whole.then_some(Cause::Second), place, ..Map::default() };
        // Two that are the same, one that turns, and the second map of the first one.
        let before = [map(3, 1, 1, false, 13), map(0, 1, 1, false, 10), map(1, 2, 2, false, 11), map(2, 1, 1, true, 12)];
        let now = [map(4, 1, 1, false, 0), map(5, 1, 1, true, 0), map(2, 1, 1, false, 0), map(3, 3, 2, false, 0), map(6, 1, 1, false, 0), map(7, 4, 4, true, 0)];
        let had: Vec<Option<u32>> = pairs(&before, &now)
            .into_iter()
            .map(|b| match b {
                Before::Had(b) => Some(b.place),
                Before::Turned => Some(0),
                Before::None => None,
            })
            .collect();
        assert_eq!(had, [Some(13), Some(12), Some(10), Some(0), None, None]);
    }

    #[test]
    fn how_the_planes_differ() {
        let mut f = Fake::new(BOTH, 5);
        // Those of moving things, in the first of the two frames: the sphere and two planes. What is behind them is of no use.
        put(&mut f.phase, 0xBB0 + 0xF0, &2u32.to_le_bytes());
        put(&mut f.phase, 0xBB0 + 0x24, &3f32.to_le_bytes());
        let before = f.look().unwrap().planes;
        assert_eq!(before, [[0.0; 4], [0.0; 4], [0.0, 3.0, 0.0, 0.0]]);
        let mut p = Planes::NONE;
        f.phase[0xBB0 + 0x30] = 1;
        assert!(p.add(&before, &f.look().unwrap().planes));
        assert_eq!(p, Planes::NONE);
        put(&mut f.phase, 0xBB0 + 0x24, &3.5f32.to_le_bytes());
        put(&mut f.phase, 0xBB0, &0.25f32.to_le_bytes());
        put(&mut f.phase, 0xBB0 + 0x10, &f32::NAN.to_le_bytes());
        assert!(!p.add(&before, &f.look().unwrap().planes));
        assert!(!p.add(&before, &before[..2]));
        assert_eq!((p.others, p.number, p.gaps, p.most, &p.rows[..4]), (2, 1, 0.5, 0.5, &[1, 1, 1, 0][..]));
        put(&mut f.phase, 0xBB0 + 0xF0, &u32::MAX.to_le_bytes());
        assert_eq!(f.look().unwrap().planes.len(), 1 + PLANES_MOST);
    }

    #[test]
    fn the_line_has_the_means_of_its_frames() {
        let mut book = Book::NEW;
        let took = AtomicU64::new(600_000_000);
        let mut whole = Fake::new(BOTH | 0x40, -1).look().unwrap();
        whole.planes = vec![[0.0; 4]];
        let copied = Fake::new(BOTH, 5).look().unwrap();
        let mut skin = copied.clone();
        (skin.skins, skin.shape) = (1, 1);
        // (The first frame has none before it: one more.)
        for n in 0..=EVERY {
            if n == 1 {
                book.sums = Sums::NONE;
            }
            whole.planes[0][3] = n as f32 * 0.5;
            for map in [&whole, &copied, &skin] {
                book.add(Ok(map.clone()));
            }
            book.add(Err(Not::Nothing));
            book.ends();
            let line = book.line(&took);
            assert_eq!(line.is_some(), n == EVERY);
            if let Some(line) = line {
                for has in [
                    "lamps: 300 frames, maps in each: whole 1.00 (2.00 objects), as before 1.00 (2.00 objects; cut alike 0.00), but for skin 0.00 (kind 1 alone 0.00), but for order 0.00; in the way: nothing;",
                    "cut by other planes 1.00 (another number of them 0.00; largest gap 0.500000 on average, 0.500000 at most; by row: 0 1.00);",
                    "why whole: taken for moving 1.00, moving shadows only 0.00, a lamp's second map 0.00 |",
                    "copied 2.00 (2.00 objects), as before 1.00 (1.00 objects; cut alike 1.00), but for skin 1.00 (kind 1 alone 1.00), but for order 0.00; in the way: skin 1.00; skin of kind: 1 1.00;",
                    "| not counted: nothing to draw 1.00 | counting took 2.00 ms of processor a frame",
                ] {
                    assert!(line.contains(has), "{has}\n{line}");
                }
            }
        }
        assert_eq!((book.sums, took.load(Relaxed)), (Sums::NONE, 0));
    }

    /// A frame in which nothing could be read is one all the same: what comes after it has nothing before it.
    #[test]
    fn a_frame_that_was_not_read_counts() {
        let mut book = Book::NEW;
        book.add(Fake::new(BOTH, 5).look());
        book.ends();
        book.add(Err(Not::Unread));
        book.ends();
        assert_eq!((book.sums.frames, book.sums.nots, book.before.len()), (2, [1, 0, 0, 0], 0));
    }

    /// Reads the game's own file, if there is one on this PC.
    #[test]
    fn the_function_begins_as_expected() {
        let Some(file) = super::super::mapped::program() else { return };
        assert_eq!(super::super::mapped::code(&file, DRAW, DRAW_ENTRY.len()), Some(&DRAW_ENTRY[..]));
    }
}
