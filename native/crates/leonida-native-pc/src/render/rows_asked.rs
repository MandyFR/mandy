//! `LEONIDA_NATIVE_RENDER_ROWS_ASKED=1`, off unless asked for: the rows of a texture that the card writes are not carried to the title
//! ([`super::textures::InPlace`], `docs/PC_RENDER.md`) when the game made it without a view for its processor (its function for a square target).
//! The targets of its water queries are made that way and read all the same: they stay carried. And should the game ask for the processor's view
//! of any texture that is left, it is carried again, from this frame's end on and for good. What it reads at once then is what was there before.
//!
//! All of it rests on three of the game's functions. If one is not as expected, none is touched and everything is carried.
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Acquire, Ordering::Release};
use std::sync::{Mutex, MutexGuard};

use super::resources::{self, What};
use super::textures::{Tex, Textures};

/// Frames between two reports.
const SAYS_EVERY: u64 = 300;

/// `tex_water_uav_target_create_square(slot, format, size, lifetime, bind)`, and its first whole instructions.
const SQUARE: (usize, [u8; 8]) = (0x291_34B0, [0x48, 0x83, 0xEC, 0x38, 0x8B, 0x44, 0x24, 0x60]);
/// `tex_water_query_item_create(item, layout)`: it makes a square target at +0x278 and keeps its texture at +0x288.
const QUERY: (usize, [u8; 7]) = (0x292_60E0, [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30]);
/// The one call in `tex_cpu_address_of(memory, resource)`, to the function of the same arguments that says the address.
const VIEW_CALL: (usize, [u8; 5]) = (0x4FD_2944, [0xE8, 0x37, 0x00, 0x00, 0x00]);
/// Where that call goes.
const VIEW_CALLED: usize = 0x4FD_2980;

/// The three places, and what is there before this module changes it.
#[cfg(test)]
pub(super) fn places() -> [(usize, &'static [u8]); 3] {
    [(SQUARE.0, &SQUARE.1), (QUERY.0, &QUERY.1), (VIEW_CALL.0, &VIEW_CALL.1)]
}

static ARMED: AtomicBool = AtomicBool::new(false);
static O_SQUARE: AtomicUsize = AtomicUsize::new(0);
static O_QUERY: AtomicUsize = AtomicUsize::new(0);
static ADDRESS: AtomicUsize = AtomicUsize::new(0);
static RULE: Mutex<Option<Rule>> = Mutex::new(None);

struct Mark {
    /// Where the texture's memory begins.
    address: u64,
    /// When its rows were last left out, by [`Rule::turns`] (0: never).
    left: u64,
}

/// Which textures are left, by their resource object. (An object's place is used again: what is said of it goes with it.)
#[derive(Default)]
struct Rule {
    /// All three functions are ours.
    armed: bool,
    marks: HashMap<usize, Mark>,
    /// Objects the processor reads: never marked again.
    read: HashSet<usize>,
    /// How often rows were left out: of two textures in the same memory the later one's are what lies there.
    turns: u64,
    /// Since the last report: the textures left, and the bytes not carried.
    window: HashSet<u32>,
    bytes: u64,
    frames: u64,
    given_back: u64,
}

impl Rule {
    fn mark(&mut self, object: usize, address: u64) {
        if self.armed && !self.read.contains(&object) {
            // (Marked again, it was left all the same.)
            self.marks.entry(object).or_insert(Mark { address, left: 0 }).address = address;
        }
    }

    /// The object is gone, or another is at its place.
    fn forget(&mut self, object: usize) {
        self.marks.remove(&object);
        self.read.remove(&object);
    }

    /// Whether the rows of this object's texture `id` stay where they are.
    fn leaves(&mut self, object: usize, id: u32, bytes: u64) -> bool {
        let Some(mark) = self.marks.get_mut(&object) else { return false };
        self.turns += 1;
        mark.left = self.turns;
        self.window.insert(id);
        self.bytes += bytes;
        true
    }

    /// The processor reads this object. When its rows were last left out (0: never).
    fn exempt(&mut self, object: usize) -> u64 {
        if self.armed {
            self.read.insert(object);
        }
        self.marks.remove(&object).map_or(0, |m| m.left)
    }

    /// The game asks where the processor reads `object` (0: none named), which is at `address`. The marks that fall by it: the object, and when
    /// its rows were last left out, the latest last.
    fn asked(&mut self, object: usize, address: u64) -> Vec<(usize, u64)> {
        let fall: Vec<usize> = self.marks.iter().filter(|&(&o, m)| o == object || (address != 0 && m.address == address)).map(|(&o, _)| o).collect();
        self.given_back += fall.len() as u64;
        let mut fall: Vec<_> = fall.into_iter().map(|o| (o, self.exempt(o))).collect();
        fall.sort_by_key(|&(_, left)| left);
        fall
    }

    fn frame(&mut self) -> Option<String> {
        self.frames += 1;
        if !self.armed || !self.frames.is_multiple_of(SAYS_EVERY) {
            return None;
        }
        let line = format!(
            "rows asked: {} textures left, {} KiB not carried in {SAYS_EVERY} frames ({} marked, {} marks ended since the start because the game asked)",
            self.window.len(),
            self.bytes >> 10,
            self.marks.len(),
            self.given_back
        );
        self.window.clear();
        self.bytes = 0;
        Some(line)
    }
}

fn rule<T>(f: impl FnOnce(&mut Rule) -> T) -> T {
    let mut all: MutexGuard<'_, Option<Rule>> = RULE.lock().unwrap_or_else(|e| e.into_inner());
    f(all.get_or_insert_default())
}

fn armed() -> bool {
    ARMED.load(Acquire)
}

/// Whether these rows need not be carried.
pub(crate) fn leaves(t: &Tex) -> bool {
    armed() && t.in_place.as_ref().is_some_and(|p| rule(|r| r.leaves(p.object, t.id, p.rows.bytes)))
}

/// The object is gone, or a new one is at its place.
pub(crate) fn forget(object: usize) {
    if armed() {
        rule(|r| r.forget(object));
    }
}

pub(crate) fn frame() {
    if armed()
        && let Some(line) = rule(Rule::frame)
    {
        tracing::info!("PC renderer: {line}");
    }
}

/// A texture that was left and is read after all goes with the next rows.
fn carry_again(textures: Option<&Textures>, object: usize) {
    if let Some(textures) = textures
        && let Some(t) = textures.get(object).filter(|t| t.in_place.is_some())
    {
        textures.wrote_before(t);
    }
}

/// The resource object of a texture of the game's (+0x20).
///
/// # Safety
/// `texture` is 0 or one of the game's textures.
unsafe fn resource_of(texture: usize) -> Option<usize> {
    if texture == 0 {
        return None;
    }
    // SAFETY: the caller's.
    Some(unsafe { *((texture + 0x20) as *const usize) }).filter(|&r| r != 0)
}

extern "system" fn square(slot: usize, format: u64, size: u64, lifetime: u64, bind: u64) -> u64 {
    // SAFETY: what the detour left there: the game's function, with this signature.
    let original: extern "system" fn(usize, u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(O_SQUARE.load(Acquire)) };
    let result = original(slot, format, size, lifetime, bind);
    // SAFETY: the game's slot, which its function has just filled: its target (or none), whose texture is at +8.
    let object = unsafe {
        let target = *(slot as *const usize);
        if target == 0 { None } else { resource_of(*((target + 8) as *const usize)) }
    };
    if let Some(object) = object
        && let Some(What::Texture { address, .. }) = resources::what(object)
    {
        rule(|r| r.mark(object, address));
    }
    result
}

extern "system" fn query_item(item: usize, layout: u64) -> u64 {
    // SAFETY: what the detour left there: the game's function, with this signature.
    let original: extern "system" fn(usize, u64) -> u64 = unsafe { std::mem::transmute(O_QUERY.load(Acquire)) };
    let result = original(item, layout);
    // SAFETY: the game's item, made: its target's texture.
    let object = unsafe { resource_of(*((item + 0x288) as *const usize)) };
    if let Some(object) = object
        && rule(|r| r.exempt(object)) != 0
    {
        carry_again(super::hooks::textures(), object);
    }
    result
}

/// In place of the call inside `tex_cpu_address_of`.
extern "system" fn processor_view(memory: u64, resource: usize) -> u64 {
    // SAFETY: the function that was called there, with its arguments.
    let original: extern "system" fn(u64, usize) -> u64 = unsafe { std::mem::transmute(ADDRESS.load(Acquire)) };
    let address = original(memory, resource);
    seen(super::hooks::textures(), resource, address);
    address
}

/// The game was told where the processor reads `resource`: what was left out for that is carried from now on. (Of several in the same memory the one
/// left last goes with the next rows: an older one's would lie over it.)
fn seen(textures: Option<&Textures>, resource: usize, address: u64) {
    let fell = rule(|r| r.asked(resource, address));
    for (object, _) in &fell {
        // (Once for each: the mark is gone.)
        tracing::warn!("PC renderer: rows asked: the game asks for the processor's view of a texture made without one ({object:#x}, at {address:#x}): carried from now on");
    }
    if let Some(&(object, left)) = fell.last()
        && left != 0
    {
        carry_again(textures, object);
    }
}

/// Compares all three places before anything is written.
///
/// # Safety
/// The image at `base` is mapped, and none of its code runs yet.
unsafe fn place(base: usize) -> Result<(), String> {
    let found = |(rva, was): (usize, &[u8])| {
        // SAFETY: mapped code of the image.
        let there = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, was.len()) };
        if there == was { Ok(()) } else { Err(format!("the code at {rva:#x} is not as expected")) }
    };
    found((SQUARE.0, &SQUARE.1))?;
    found((QUERY.0, &QUERY.1))?;
    found((VIEW_CALL.0, &VIEW_CALL.1))?;
    ADDRESS.store(base + VIEW_CALLED, Release);
    // SAFETY: the caller's; whole instructions, compared, with no branch or operand relative to them (the call site is a call, replaced by one).
    unsafe {
        // (The marking goes in last: nothing is marked unless what takes marks away is there.)
        leonida_native_loader::call_site(base + VIEW_CALL.0, &VIEW_CALL.1, processor_view as *const () as usize).map_err(|e| e.to_string())?;
        leonida_native_loader::detour(base + QUERY.0, &QUERY.1, &[], query_item as *const () as usize, &O_QUERY).map_err(|e| e.to_string())?;
        leonida_native_loader::detour(base + SQUARE.0, &SQUARE.1, &[], square as *const () as usize, &O_SQUARE).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn wanted(said: Option<&str>) -> bool {
    said.is_some_and(|v| v.trim() == "1")
}

/// Puts the rule in place, if it is asked for. It never stops the engine: without it everything is carried.
///
/// # Safety
/// As [`place`].
pub(super) unsafe fn install(base: usize) {
    if !wanted(std::env::var("LEONIDA_NATIVE_RENDER_ROWS_ASKED").ok().as_deref()) {
        return;
    }
    // SAFETY: the caller's.
    match unsafe { place(base) } {
        Ok(()) => {
            rule(|r| r.armed = true);
            ARMED.store(true, Release);
            tracing::info!("PC renderer: rows asked: on");
        }
        Err(why) => tracing::warn!("PC renderer: rows asked: not in place, every row is carried: {why}"),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::resources::tests as api;
    use super::*;

    /// The rule of the process is on, as after [`install`]. (Each test that uses it has objects and addresses of its own.)
    pub(in super::super) fn arm() {
        rule(|r| r.armed = true);
        ARMED.store(true, Release);
    }

    pub(in super::super) fn mark(object: usize, address: u64) {
        rule(|r| r.mark(object, address));
    }

    pub(in super::super) fn marked(object: usize) -> bool {
        rule(|r| r.marks.contains_key(&object))
    }

    /// What [`processor_view`] does once it has the address, with textures of the test's.
    pub(in super::super) fn asked_for(textures: &Textures, object: usize, address: u64) {
        seen(Some(textures), object, address);
    }

    fn armed_rule() -> Rule {
        Rule { armed: true, ..Rule::default() }
    }

    #[test]
    fn nothing_is_left_while_it_is_off_or_a_function_is_missing() {
        assert!(!wanted(None) && !wanted(Some("0")) && wanted(Some(" 1 ")));
        let mut r = Rule::default();
        r.mark(0x10, 0x1000);
        assert!(!r.leaves(0x10, 1, 64));
    }

    /// Two of the three places are right: none is touched.
    #[test]
    fn one_wrong_function_leaves_all_three_alone() {
        let mut image = vec![0u8; VIEW_CALL.0 + 16];
        image[SQUARE.0..][..SQUARE.1.len()].copy_from_slice(&SQUARE.1);
        image[VIEW_CALL.0..][..VIEW_CALL.1.len()].copy_from_slice(&VIEW_CALL.1);
        // SAFETY: a buffer of ours that holds all three places; nothing runs it.
        let why = unsafe { place(image.as_ptr() as usize) }.unwrap_err();
        assert!(why.contains("0x29260e0"), "{why}");
        assert_eq!(image[SQUARE.0..][..SQUARE.1.len()], SQUARE.1);
        assert_eq!(image[VIEW_CALL.0..][..VIEW_CALL.1.len()], VIEW_CALL.1);
    }

    #[test]
    fn another_object_at_the_same_place_is_not_left() {
        let mut r = armed_rule();
        r.mark(0x10, 0x1000);
        assert!(r.leaves(0x10, 1, 64));
        r.forget(0x10);
        assert!(!r.leaves(0x10, 2, 64));
        // And one that was read does not keep the next from being left.
        r.mark(0x10, 0x1000);
        r.asked(0x10, 0x1000);
        r.forget(0x10);
        r.mark(0x10, 0x2000);
        assert!(r.leaves(0x10, 3, 64));
    }

    /// The game's function for a square target: it puts its target (here the one it is given as `size`) into the slot.
    extern "system" fn target_made(slot: usize, _: u64, target: u64, _: u64, _: u64) -> u64 {
        // SAFETY: the test's slot.
        unsafe { *(slot as *mut usize) = target as usize };
        7
    }

    #[test]
    fn a_square_target_is_marked_when_it_is_made() {
        arm();
        O_SQUARE.store(target_made as *const () as usize, Release);
        let object = api::plain([3, 0, 0, 0, 8, 0, 8, 1 | 1 << 16, 28, 1, 0, 0, 1, 0], 0x5100_0000);
        // A texture has its object at +0x20, a target its texture at +8.
        let texture = [0, 0, 0, 0, object];
        let target = [0, texture.as_ptr() as usize];
        let mut slot = 0usize;
        assert_eq!(square(&raw mut slot as usize, 0, target.as_ptr() as u64, 0, 0), 7);
        assert!(marked(object));
    }

    /// The game's function for a water query: its square target is made (and marked), and its texture (here the one it is given as `layout`) is kept.
    extern "system" fn item_made(item: usize, texture: u64) -> u64 {
        // SAFETY: the test's item and texture.
        let object = unsafe {
            *((item + 0x288) as *mut usize) = texture as usize;
            *((texture as usize + 0x20) as *const usize)
        };
        mark(object, 0x5200_0000);
        9
    }

    #[test]
    fn a_target_of_a_water_query_stays_carried() {
        arm();
        O_QUERY.store(item_made as *const () as usize, Release);
        let mut texture = [0usize; 5];
        let object = texture.as_ptr() as usize;
        texture[4] = object;
        let mut item = [0usize; 0x290 / 8];
        assert_eq!(query_item(item.as_mut_ptr() as usize, texture.as_ptr() as u64), 9);
        assert!(!marked(object));
        // Nor is it left if its square target is made again.
        mark(object, 0x5200_0000);
        assert!(!marked(object));
    }

    extern "system" fn view_at(_: u64, _: usize) -> u64 {
        0x5300_0000
    }

    #[test]
    fn the_call_for_the_processors_view_ends_the_mark() {
        arm();
        ADDRESS.store(view_at as *const () as usize, Release);
        let own = 0u8;
        let object = &raw const own as usize;
        mark(object, 0x5300_0000);
        assert_eq!(processor_view(0, object), 0x5300_0000);
        assert!(!marked(object));
    }

    #[test]
    fn a_view_the_game_asks_for_ends_the_mark_for_good() {
        let mut r = armed_rule();
        r.mark(0x10, 0x1000);
        r.mark(0x20, 0x2000);
        r.mark(0x30, 0x3000);
        assert!(r.leaves(0x10, 1, 64));
        assert_eq!(r.asked(0x10, 0x1000), [(0x10, 1)]);
        assert_eq!(r.asked(0x10, 0x1000), [], "said once");
        // (Named by its memory only.)
        assert_eq!(r.asked(0, 0x2000), [(0x20, 0)]);
        r.mark(0x10, 0x1000);
        assert!(!r.leaves(0x10, 1, 64) && !r.leaves(0x20, 2, 64) && r.leaves(0x30, 3, 64));
    }

    /// Several in the same memory are said in the order in which they were left, and marking one again does not make it one never left.
    #[test]
    fn of_several_in_the_same_memory_the_one_left_last_counts() {
        let mut r = armed_rule();
        (1..=9).for_each(|object| r.mark(object, 0x1000));
        let order = [4, 9, 1, 7, 3, 8, 2, 6, 5];
        assert!(order.iter().all(|&object| r.leaves(object, 1, 64)));
        r.mark(order[0], 0x1000);
        assert_eq!(r.asked(1, 0x1000), order.into_iter().zip(1..).collect::<Vec<_>>());
    }

    #[test]
    fn a_target_left_before_its_query_is_known_says_so() {
        let mut r = armed_rule();
        r.mark(0x10, 0x1000);
        assert!(r.leaves(0x10, 1, 64));
        assert_ne!(r.exempt(0x10), 0);
        assert!(!r.leaves(0x10, 1, 64));
    }

    #[test]
    fn the_report_counts_textures_once_and_every_byte() {
        let mut r = armed_rule();
        r.mark(0x10, 0x1000);
        let line = (0..SAYS_EVERY).filter_map(|_| {
            r.leaves(0x10, 1, 1024);
            r.frame()
        });
        let line: Vec<_> = line.collect();
        assert_eq!(line.len(), 1);
        assert!(line[0].contains("1 textures left, 300 KiB"), "{}", line[0]);
    }
}
