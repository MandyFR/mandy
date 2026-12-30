//! « Save & quit » in the title's own pause menu (`leonida_game::hooks::PauseMenu`, `LEONIDA_QUIT_ENTRY`).
//!
//! A console title has no such row: the console's own menu ends it. Here it is the title that makes the row, as one of
//! its own. Each time the menu opens the title reads the list of its rows from a source; the settings' row is copied
//! there, by the title's own function, and put after it. From then on the title places it, draws it and moves through
//! it with the others. When the widgets made of the list are put in place, the copy is given its words and its icon (a
//! door, which the title has).
//!
//! The press that confirms is looked at on its way to what has the focus: with the focus on our row it goes no
//! further, and the player is asked (`leonida_hle::leaving`), over the menu. What the title is asked for then, its menu
//! closed and its save made, it is asked at the end of an update, on its update thread ([`updated`]).
//!
//! On by default. `LEONIDA_QUIT_ENTRY=0` (or `off`) leaves the title's menu as it is. Nothing is placed unless every
//! function and table used is the one of the build the table is for, or where a mod loader is there that puts rows into
//! the same menu by itself ([`crate::mods::fills_the_pause_menu`]). A menu that is not laid out as expected is left
//! alone for the rest of the run.
//!
//! The row's words come from the title's lookup of a text, which is changed for them. A mod with rows of its own
//! ([`crate::mods::adds_to_the_pause_menu`]) begins only where that lookup is as the title has it: with it there the
//! lookup is left alone, and the words are given to the row itself, as the title gives a text words of its own.

use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use leonida_game::hooks::{Function, PauseMenu};
use leonida_hle::leaving::{self, Answer, Ask};

use crate::player::mem;

const SWITCH: &str = "LEONIDA_QUIT_ENTRY";
/// Our label: no text of the title's has it.
const OUR_LABEL: u32 = 0x4D51_5549;
/// Written over the beginning of the copied row's name, which the title tells its rows apart by.
const OUR_NAME: [u8; 8] = *b"MandyEnd";

// A node of the source.
const TAG: usize = 0x00;
const FLAGS: usize = 0x1A;
const HAS_TEXT: u8 = 0x20;
const PARENT: usize = 0x28;
const BESIDE: usize = 0x30;
const FIRST_CHILD: usize = 0x48;
const TEXT: usize = 0x50;
const TEXT_LEN: usize = 0x58;

// A widget: what it can do, its marks (one of them lights the picked row), and, of one with children, how many and which.
const BEHAVIOURS: usize = 0x78;
const MARKS: usize = 0x148;
const LIT: u32 = 0x2000;
const CHILDREN: usize = 0x16C;
const CHILD_LIST: usize = 0x170;
/// Of a text: the words found for its label, and the label. Of a picture: the set it is of, and which one it is.
const WORDS: usize = 0x190;
const LABEL: usize = 0x198;
const SET: usize = 0x188;
const PICTURE: usize = 0x190;
/// Of what can have the focus: whether it has it.
const FOCUS: usize = 0x40;
/// Of any: its name, by which the title tells it from those beside it (a hash of the text the source has; 0: none).
const NAMED: usize = 0x134;

#[derive(Clone, Copy)]
struct Menu {
    base: usize,
    table: PauseMenu,
    /// Our words are given to the row itself, and the title's lookup of a text is left as it is: a mod is there that needs it so.
    gives_words: bool,
}

static MENU: OnceLock<Menu> = OnceLock::new();
static READ_LIST: AtomicUsize = AtomicUsize::new(0);
static ATTACH: AtomicUsize = AtomicUsize::new(0);
static ROUTE: AtomicUsize = AtomicUsize::new(0);
static TEXT_OF: AtomicUsize = AtomicUsize::new(0);
/// Rows are put in; not any more after [`MISSES`] in a row were not found again.
static PUTS_IN: AtomicBool = AtomicBool::new(false);
/// How many in a row were not found again, and how many end it. (A menu closed while it opens, or a page put in place before
/// its rows, is one; a player lost the row for the whole run by it.)
static MISSED: AtomicU32 = AtomicU32::new(0);
const MISSES: u32 = 3;
/// One was put into a list whose widgets were not seen yet.
static PUT: AtomicBool = AtomicBool::new(false);
/// Our row's widget in the menu opened last (looked at again each time: it goes with its menu); 0: none.
static ROW: AtomicUsize = AtomicUsize::new(0);

/// The value at `at`, which the title itself reads right after or has just written.
///
/// # Safety
/// `at` is inside an object of the title's that is there.
unsafe fn there<T: Copy>(at: usize) -> T {
    // SAFETY: this function's contract.
    unsafe { (at as *const T).read_unaligned() }
}

fn pointer(at: usize) -> Option<usize> {
    mem::read_u64(at).map(|p| p as usize).filter(|p| *p >= 0x1_0000)
}

// ---- The source ----

/// The children of `node`, `most` at the most, and whether there are more.
///
/// # Safety
/// `node` is a node of a source the title is reading on this thread.
unsafe fn children(node: usize, most: usize) -> (Vec<usize>, bool) {
    let mut found = Vec::new();
    // SAFETY: nodes of one kind, each kept by the one before it.
    let mut child: usize = unsafe { there(node + FIRST_CHILD) };
    while child != 0 {
        if found.len() == most {
            return (found, true);
        }
        found.push(child);
        // SAFETY: as above.
        child = unsafe { there(child + BESIDE) };
    }
    (found, false)
}

/// Whether `node` has `many` children, without going further than one more. (For every list the title reads.)
///
/// # Safety
/// As [`children`].
unsafe fn has_children(node: usize, many: usize) -> bool {
    // SAFETY: as in [`children`].
    let mut child: usize = unsafe { there(node + FIRST_CHILD) };
    let mut left = many;
    while child != 0 && left != 0 {
        left -= 1;
        // SAFETY: as above.
        child = unsafe { there(child + BESIDE) };
    }
    child == 0 && left == 0
}

impl Menu {
    fn at(&self, f: &Function) -> usize {
        self.base + f.rva
    }

    /// Whether `node` is one of the title's panels, by the kind it names.
    ///
    /// # Safety
    /// As [`children`].
    unsafe fn is_panel(&self, node: usize) -> bool {
        // SAFETY: compared before anything was placed; it takes a node and a name, and only looks.
        let attribute: extern "system" fn(usize, *const c_char) -> usize =
            unsafe { std::mem::transmute(self.at(&self.table.attribute)) };
        let found = attribute(node, c"type".as_ptr());
        // SAFETY: an attribute the title found: a text where its kind is 0.
        found != 0 && unsafe { there::<u8>(found + 0x10) } == 0 && {
            // SAFETY: as above, ended by a zero.
            let kind: *const c_char = unsafe { there(found + 8) };
            !kind.is_null() && PauseMenu::PANEL.is(unsafe { CStr::from_ptr(kind) }.to_bytes())
        }
    }

    /// Puts a copy of the last row of `list` after it, where it is the pause menu's.
    ///
    /// # Safety
    /// As [`children`], and none of `list` was read yet.
    unsafe fn put_row(&self, list: usize) -> bool {
        // SAFETY: this function's contract, for the nodes [`last_row`] asks about too.
        let Some(last) = (unsafe { last_row(list, |node| self.is_panel(node)) }) else { return false };
        // SAFETY: compared before anything was placed, with what the title gives them: a node, and two.
        let (copy_node, put_after): (extern "system" fn(usize) -> usize, extern "system" fn(usize, usize)) = unsafe {
            (std::mem::transmute(self.at(&self.table.copy_node)), std::mem::transmute(self.at(&self.table.put_after)))
        };
        let row = copy_node(last);
        if row == 0 {
            return false;
        }
        // SAFETY: the copy, which is ours until it is put in.
        if !unsafe { rename(row) } {
            // (Of the same name the two rows would share the focus. The copy stays where it is, a few hundred bytes.)
            PUTS_IN.store(false, Ordering::Relaxed);
            tracing::warn!("quit entry: the menu's rows are not named as expected; no row is put in ({SWITCH})");
            return false;
        }
        put_after(row, last);
        true
    }
}

/// The last row of the pause menu, where `list` is its list: six rows with something in them, then a hidden panel, all
/// in a panel. (The list of another screen looks the same but for what it is in.)
///
/// # Safety
/// As [`children`].
unsafe fn last_row(list: usize, is_panel: impl Fn(usize) -> bool) -> Option<usize> {
    // SAFETY: this function's contract.
    let ((all, more), item): (_, usize) = unsafe { (children(list, PauseMenu::ROWS + 1), there(list + PARENT)) };
    // SAFETY: nodes of the list.
    let inside = |node: &usize| unsafe { there::<usize>(node + FIRST_CHILD) } != 0;
    let is_it = !more
        && all.len() == PauseMenu::ROWS + 1
        && all.iter().all(inside)
        && is_panel(all[PauseMenu::ROWS])
        && item != 0
        && is_panel(item);
    is_it.then(|| all[PauseMenu::ROWS - 1])
}

/// The name of our row as its widget has it, once one was put in ([`names_of`]); 0: none yet.
static OUR_NAMES: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

/// The title's two hashes of a name, up to its end: with its letters as they are, and as small ones. (Both are Jenkins' one at a
/// time. Which one a name gets goes by its kind; the names the title makes up for widgets itself get the first.)
fn names_of(name: &[u8]) -> [u32; 2] {
    let of = |letter: fn(u8) -> u8| {
        let mixed = name.iter().take_while(|c| **c != 0).fold(0u32, |hash, c| {
            let hash = hash.wrapping_add(u32::from(letter(*c))).wrapping_mul(0x401);
            hash ^ (hash >> 6)
        });
        let hash = mixed.wrapping_mul(9);
        (hash ^ (hash >> 11)).wrapping_mul(0x8001)
    };
    [of(|c| c), of(|c| c.to_ascii_lowercase())]
}

/// Gives the copied `row` a name of its own, as long as the one it had.
///
/// # Safety
/// `row` is a copy that nothing reads yet.
unsafe fn rename(row: usize) -> bool {
    // SAFETY: this function's contract, for every read; the text is the copy's own.
    unsafe {
        let (inside, _) = children(row, 64);
        let named = inside.into_iter().find(|node| {
            let tag: *const c_char = there(node + TAG);
            !tag.is_null() && CStr::from_ptr(tag).to_bytes() == PauseMenu::NAME.as_bytes()
        });
        let Some(node) = named else { return false };
        let (text, len): (usize, u32) = (there(node + TEXT), there(node + TEXT_LEN));
        let begins = PauseMenu::ROW_NAME.length();
        if there::<u8>(node + FLAGS) & HAS_TEXT == 0 || text == 0 || !(begins + 2..=256).contains(&(len as usize)) {
            return false;
        }
        let name = std::slice::from_raw_parts_mut(text as *mut u8, len as usize);
        if !PauseMenu::ROW_NAME.is(&name[..begins]) || name.last() != Some(&0) {
            return false;
        }
        name[..OUR_NAME.len()].copy_from_slice(&OUR_NAME);
        for (kept, hash) in OUR_NAMES.iter().zip(names_of(name)) {
            kept.store(hash, Ordering::Release);
        }
        true
    }
}

/// In place of the title's reader of lists.
extern "system" fn list_read(reader: usize, list: usize, to: usize) -> usize {
    // SAFETY: the title reads the children of this node next.
    if PUTS_IN.load(Ordering::Relaxed) && list != 0 && unsafe { has_children(list, PauseMenu::ROWS + 1) } {
        guarded(|menu| {
            // SAFETY: as above; the title has read nothing of it yet. (Read a second time it has our row, and is
            // another list.)
            if unsafe { menu.put_row(list) } {
                PUT.store(true, Ordering::Release);
            }
        });
    }
    // SAFETY: the function as it was, set before it was replaced, with its arguments.
    let original: extern "system" fn(usize, usize, usize) -> usize =
        unsafe { std::mem::transmute(READ_LIST.load(Ordering::Acquire)) };
    original(reader, list, to)
}

/// Does `work`; a failure of ours leaves the menu alone from then on.
fn guarded(work: impl FnOnce(&Menu)) {
    let Some(menu) = MENU.get() else { return };
    if catch_unwind(AssertUnwindSafe(|| work(menu))).is_err() {
        PUTS_IN.store(false, Ordering::Relaxed);
        ROW.store(0, Ordering::Release);
        tracing::error!("quit entry: our work on the pause menu failed; it is left alone ({SWITCH})");
    }
}

// ---- The widgets ----

/// A widget with how deep it is under the one looked from.
type Deep = (usize, usize);

impl Menu {
    /// The table of functions of `widget`, as an offset in the image; none where it is no widget (any more).
    fn kind(&self, widget: usize) -> Option<usize> {
        let table = pointer(widget)?.checked_sub(self.base)?;
        if !(self.table.code_to..self.table.tables_to).contains(&table) {
            return None;
        }
        // (Its fourth function says what it is, and is about to be called.)
        let asks = pointer(self.base + table + 0x18)?.checked_sub(self.base)?;
        (asks < self.table.code_to).then_some(table)
    }

    /// The widgets in `widget`, in order.
    ///
    /// # Safety
    /// On the title's thread that has the menu, `widget` a widget that is there.
    unsafe fn inside(&self, widget: usize) -> Vec<usize> {
        // SAFETY: compared before anything was placed; it takes a widget, whose own function it calls.
        let as_container: extern "system" fn(usize) -> usize =
            unsafe { std::mem::transmute(self.at(&self.table.as_container)) };
        if self.kind(widget).is_none() {
            return Vec::new();
        }
        let container = as_container(widget);
        let many = mem::read_u32(container.wrapping_add(CHILDREN)).filter(|n| container != 0 && *n <= 512);
        let list = pointer(container.wrapping_add(CHILD_LIST));
        let (Some(many), Some(list)) = (many, list) else { return Vec::new() };
        (0..many as usize).map_while(|i| pointer(list + i * 8)).collect()
    }

    /// `widget` and all that is under it, `depth` deep and `most` at the most.
    ///
    /// # Safety
    /// As [`Menu::inside`].
    unsafe fn all_of(&self, widget: usize, depth: usize, most: usize) -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        let mut to_do: Vec<Deep> = vec![(widget, 0)];
        while let Some((widget, deep)) = to_do.pop() {
            if found.len() >= most {
                break;
            }
            found.push(widget);
            if deep < depth {
                // SAFETY: forwarded.
                to_do.extend(unsafe { self.inside(widget) }.into_iter().rev().map(|w| (w, deep + 1)));
            }
        }
        found
    }

    /// The texts of `row` with the label `label`.
    ///
    /// # Safety
    /// As [`Menu::inside`].
    unsafe fn texts(&self, row: usize, label: u32) -> Vec<usize> {
        // SAFETY: forwarded.
        let mut all = unsafe { self.all_of(row, 8, 256) };
        all.retain(|w| self.is_text(*w) && mem::read_u32(w + LABEL) == Some(label));
        all
    }

    fn is_text(&self, widget: usize) -> bool {
        self.kind(widget).is_some_and(|kind| self.table.texts.contains(&kind))
    }

    /// Whether `row` has our words: a text with our label, or with the words themselves where they are given to it.
    ///
    /// # Safety
    /// As [`Menu::inside`].
    unsafe fn is_ours(&self, row: usize) -> bool {
        if !self.gives_words {
            // SAFETY: forwarded, as below.
            return !unsafe { self.texts(row, OUR_LABEL) }.is_empty();
        }
        !unsafe { self.given(row) }.is_empty()
    }

    /// The texts of `row` that have words of ours, in any language: the title's may be another one since.
    ///
    /// # Safety
    /// As [`Menu::inside`].
    unsafe fn given(&self, row: usize) -> Vec<usize> {
        // SAFETY: forwarded.
        let mut all = unsafe { self.texts(row, 0) };
        all.retain(|text| all_words().iter().any(|(_, ours)| says(*text, ours)));
        all
    }

    /// Our row among the widgets under `root`, by where it is: behind the settings'. It is ours already, or has the settings' label
    /// still. A mod's rows may stand there too, and one of them may be a copy of the settings' as well, to which the title gives a name
    /// of its own: ours is the one with the name it was given in the source ([`rename`]). Where no row has that one it is the last one
    /// with another name than the settings', or else the one right behind them. `was_put`: one was put into this menu's source, as far
    /// as is known (not any more after a page was put in place before its rows were there), and has not been found yet.
    ///
    /// # Safety
    /// As [`Menu::inside`].
    unsafe fn find_row(&self, root: usize, was_put: bool) -> Option<usize> {
        // SAFETY: forwarded, as below.
        for widget in unsafe { self.all_of(root, 32, 4096) } {
            let mut rows = unsafe { self.inside(widget) };
            rows.retain(|w| self.kind(*w) == Some(self.table.row));
            if rows.len() <= PauseMenu::ROWS {
                continue;
            }
            let is_the_settings = |row: &usize| !unsafe { self.texts(*row, PauseMenu::SETTINGS_LABEL) }.is_empty();
            let (before, behind) = rows.split_at(PauseMenu::ROWS);
            if !before.last().is_some_and(is_the_settings) {
                continue;
            }
            let name = |row: &usize| mem::read_u32(*row + NAMED).filter(|name| *name != 0);
            let another_name = |row: &&usize| name(row).is_some() && name(row) != before.last().and_then(name);
            let ours = (behind.iter().find(|row| unsafe { self.is_ours(**row) }))
                .or_else(|| behind.iter().find(|row| is_the_settings(row) && has_our_name(**row)));
            // (Beside a mod's rows one without our name is only looked for where one was put in just now: a mod's might be taken for it.)
            if ours.is_none() && self.gives_words && !was_put {
                continue;
            }
            let ours = ours
                .or_else(|| behind.iter().rfind(|row| is_the_settings(row) && another_name(row)))
                .or_else(|| behind.first().filter(|row| is_the_settings(row)));
            if let Some(ours) = ours {
                return Some(*ours);
            }
        }
        None
    }

    /// Gives `row` its words and its icon.
    ///
    /// # Safety
    /// As [`Menu::inside`], before the menu is shown.
    unsafe fn dress(&self, row: usize) {
        // SAFETY: forwarded.
        let mut texts = unsafe { self.texts(row, PauseMenu::SETTINGS_LABEL) };
        if self.gives_words {
            // SAFETY: our words, for good.
            let words = unsafe { CStr::from_ptr(our_words()) };
            // (Those that have them already, but in the language before.)
            // SAFETY: forwarded.
            texts.extend(unsafe { self.given(row) }.into_iter().filter(|text| !says(*text, words)));
            // SAFETY: compared before anything was placed.
            let (set_text, mark): (extern "system" fn(usize, *const c_char), extern "system" fn(usize, u32)) = unsafe {
                (std::mem::transmute(self.at(&self.table.set_text)), std::mem::transmute(self.at(&self.table.mark)))
            };
            for text in texts {
                // (Without a label it looks nothing up, whatever way it has of doing so.)
                mem::write(text + LABEL, &0u32.to_le_bytes());
                // (A text of the title's, on its thread. It keeps a copy, and frees the one it had.)
                set_text(text, words.as_ptr());
                // (That marks it as changed only in some styles. The title does so itself behind it.)
                mark(text, PauseMenu::WORDS_CHANGED);
            }
        } else {
            for text in texts {
                mem::write(text + LABEL, &OUR_LABEL.to_le_bytes());
                // (Looked up anew. A text with a label has no words of its own, so none are lost here.)
                mem::write(text + WORDS, &[0; 8]);
            }
        }
        // SAFETY: as above.
        for picture in unsafe { self.all_of(row, 8, 256) } {
            if self.kind(picture) != Some(self.table.picture) || mem::read_u64(picture + SET) != Some(PauseMenu::ICONS) {
                continue;
            }
            let shows = mem::read_u32(picture + PICTURE);
            if let Some(i) = PauseMenu::SETTINGS_ICON.iter().position(|icon| Some(*icon) == shows) {
                mem::write(picture + PICTURE, &PauseMenu::DOOR_ICON[i].to_le_bytes());
            }
        }
    }

    /// Whether `row` is still our row, and has the focus.
    ///
    /// # Safety
    /// As [`Menu::inside`], but that `row` may be gone.
    unsafe fn has_focus(&self, row: usize) -> bool {
        if self.kind(row) != Some(self.table.row) || !unsafe { self.is_ours(row) } {
            return false;
        }
        // SAFETY: a widget of the kind it was, with our words.
        unsafe { self.all_of(row, 8, 256) }.into_iter().any(|widget| self.is_focused(widget))
    }

    /// Whether one of the things `widget` can do is to have the focus, and it has it.
    fn is_focused(&self, widget: usize) -> bool {
        let Some(set) = pointer(widget + BEHAVIOURS) else { return false };
        let (Some(list), Some(many)) = (pointer(set), mem::read_u32(set + 8)) else { return false };
        (0..(many & 0xFFFF).min(64) as usize).any(|i| {
            pointer(list + i * 8).is_some_and(|one| {
                let mut has = [0u8];
                pointer(one) == Some(self.base + self.table.focusable) && mem::read(one + FOCUS, &mut has) && has[0] != 0
            })
        })
    }
}

/// Whether the widget `row` has the name our row was given in the source.
fn has_our_name(row: usize) -> bool {
    mem::read_u32(row + NAMED).is_some_and(|name| name != 0 && OUR_NAMES.iter().any(|ours| ours.load(Ordering::Acquire) == name))
}

/// Whether `text` has these words of its own.
fn says(text: usize, words: &CStr) -> bool {
    let words = words.to_bytes_with_nul();
    pointer(text + WORDS).and_then(|at| mem::read_vec(at, words.len())).is_some_and(|is| is == words)
}

/// One more was not found again: whether it is the last to be put in.
fn missed(so_far: &AtomicU32) -> bool {
    so_far.fetch_add(1, Ordering::Relaxed) + 1 >= MISSES
}

/// In place of the title's function that puts the widgets of a page in place.
extern "system" fn page_attached(page: usize, root: usize, first: u8) -> usize {
    // SAFETY: the page the title's function reads next, further on in it.
    if page != 0 && root != 0 && unsafe { there::<u32>(page + PauseMenu::PAGE_AT) } == PauseMenu::FIRST_PAGE {
        guarded(|menu| {
            // SAFETY: the title's own thread for its menu, the widgets just made and not shown yet.
            let row = unsafe { menu.find_row(root, PUT.load(Ordering::Acquire)) };
            if let Some(row) = row {
                // SAFETY: as above.
                unsafe { menu.dress(row) };
                MISSED.store(0, Ordering::Relaxed);
                static SAID: AtomicBool = AtomicBool::new(false);
                if !SAID.swap(true, Ordering::Relaxed) {
                    let known = if has_our_name(row) { "by its name" } else { "by where it is, not by its name" };
                    tracing::info!("quit entry: the pause menu has its row, known {known} (said once)");
                }
            } else if PUT.load(Ordering::Acquire) {
                // A row that is not found again is a second one of the title's settings: not in every menu.
                let last = missed(&MISSED);
                if last {
                    PUTS_IN.store(false, Ordering::Relaxed);
                }
                let then = if last { "no other is" } else { "the next menu gets one again" };
                tracing::warn!("quit entry: the row put into the pause menu was not found again; {then} ({SWITCH})");
            }
            PUT.store(false, Ordering::Release);
            ROW.store(row.unwrap_or(0), Ordering::Release);
        });
    }
    // SAFETY: the function as it was, set before it was replaced, with its arguments.
    let original: extern "system" fn(usize, usize, u8) -> usize =
        unsafe { std::mem::transmute(ATTACH.load(Ordering::Acquire)) };
    original(page, root, first)
}

/// In place of the title's function that hands an event to what has the focus.
extern "system" fn event_routed(router: usize, event: usize) -> usize {
    // SAFETY: the function as it was, set before it was replaced; called with its arguments.
    let original: extern "system" fn(usize, usize) -> usize =
        unsafe { std::mem::transmute(ROUTE.load(Ordering::Acquire)) };
    let row = ROW.load(Ordering::Acquire);
    if row == 0 || !leonida_hle::mousehook::is_pause_menu_open() {
        return original(router, event);
    }
    let has_focus = || {
        let mut has = false;
        // SAFETY: the title's own thread for its menu, which is open.
        guarded(|menu| has = unsafe { menu.has_focus(row) });
        has
    };
    let had = has_focus();
    if had && is_confirm(event) {
        if leaving::row_confirmed() {
            tracing::info!("quit entry: confirmed");
        }
        // Taken: the row is a copy of the settings', and would open them.
        return 1;
    }
    let taken = original(router, event);
    // (Where B closes the menu, the title may have let the row go meanwhile: what is there now is looked at first.)
    let still_a_row = || MENU.get().is_some_and(|menu| menu.kind(row) == Some(menu.table.row));
    if had && !has_focus() && ROW.load(Ordering::Acquire) == row && still_a_row() {
        // The focus went on from our row: the title may send the word that it is not lit any more to the row it was
        // copied from.
        // SAFETY: a widget of the title's that was there a moment ago, on its thread; one word of its marks, which the
        // title changes the same way.
        unsafe { AtomicU32::from_ptr((row + MARKS) as *mut u32) }.fetch_and(!LIT, Ordering::AcqRel);
    }
    taken
}

/// Whether `event` is the press that confirms, by its table of functions.
fn is_confirm(event: usize) -> bool {
    MENU.get().is_some_and(|menu| pointer(event) == Some(menu.base + menu.table.confirm))
}

// ---- The words ----

/// In place of the title's lookup of a text.
extern "system" fn text_looked_up(context: usize, label: u32, exact: u32) -> *const c_char {
    if label == OUR_LABEL {
        return our_words();
    }
    // SAFETY: the function as it was, set before it was replaced, with its arguments.
    let original: extern "system" fn(usize, u32, u32) -> *const c_char =
        unsafe { std::mem::transmute(TEXT_OF.load(Ordering::Acquire)) };
    original(context, label, exact)
}

/// The row's words in the title's language, for good: a text of the title's keeps where they are.
fn our_words() -> *const c_char {
    let title = MENU.get().and_then(|menu| mem::read_u32(menu.base + menu.table.language));
    let tag = title.and_then(tag_of).unwrap_or_else(leonida_core::i18n::language);
    let all = all_words();
    all.iter().find(|(of, _)| *of == tag).or(all.first()).map_or(c"Save & quit".as_ptr(), |(_, words)| words.as_ptr())
}

/// The row's words in each of our languages, for good.
fn all_words() -> &'static [(&'static str, CString)] {
    static ALL: OnceLock<Vec<(&'static str, CString)>> = OnceLock::new();
    ALL.get_or_init(|| {
        let words = |tag| CString::new(leonida_core::i18n::text_of(tag, "leave.entry").unwrap_or("Save & quit"));
        leonida_core::i18n::languages().filter_map(|(tag, _)| Some((tag, words(tag).ok()?))).collect()
    })
}

/// Our language for the title's, by the hash of its short name. The title has two we have not (Korean, Japanese): the
/// row is in English there, whose letters every one of its fonts has.
fn tag_of(language: u32) -> Option<&'static str> {
    const NAMES: [(&str, &[&str]); 13] = [
        ("en", &["en", "en-us", "en-gb", "american"]),
        ("fr", &["fr", "fr-fr", "french"]),
        ("de", &["de", "de-de", "german"]),
        ("es", &["es", "es-es", "es-mx", "mx", "spanish", "mexican"]),
        ("it", &["it", "it-it", "italian"]),
        ("pl", &["pl", "pl-pl", "polish"]),
        ("pt-BR", &["pt", "pt-br", "br", "portuguese"]),
        ("ru", &["ru", "ru-ru", "russian"]),
        ("tr", &["tr", "tr-tr", "turkish"]),
        ("zh-TW", &["zh-tw", "zh-hant", "tc", "cht", "tw", "chinese"]),
        ("zh-CN", &["zh", "zh-cn", "zh-hans", "sc", "chs", "cn", "chinesesimp"]),
        ("en", &["ko", "ko-kr", "kr", "korean"]),
        ("en", &["ja", "ja-jp", "jp", "japanese"]),
    ];
    let is_it = |names: &[&str]| names.iter().any(|name| crate::game_actions::joaat(name) == language);
    NAMES.iter().find(|(_, names)| is_it(names)).map(|(tag, _)| *tag)
}

// ---- What the title is asked ----

/// At the end of each of the title's updates, on its update thread, its menu open or not.
pub fn updated() {
    leaving::on_update(|ask| MENU.get().map_or(Answer::Refused, |menu| menu.does(ask)));
}

impl Menu {
    fn on_a_mission(&self) -> bool {
        let mut on = [0u8];
        mem::read(self.base + self.table.on_a_mission, &mut on) && on[0] != 0
    }

    fn does(&self, ask: Ask) -> Answer {
        let native = |f: &Function| {
            // SAFETY: a native's handler of this build, compared before anything was placed, that takes nothing; on the
            // title's update thread, between two updates.
            let answer = unsafe { crate::game_actions::call_native(self.at(f), &[]) };
            answer[0] as u32 != 0
        };
        match ask {
            Ask::CloseMenus => {
                // SAFETY: as above; a function without arguments that leaves word for the menus' own thread.
                let close: extern "system" fn() -> u8 = unsafe { std::mem::transmute(self.at(&self.table.close_menus)) };
                close();
                Answer::Done
            }
            Ask::Saving => Answer::Saving(native(&self.table.is_saving)),
            Ask::Save if !native(&self.table.autosave_on) => Answer::TurnedOff,
            Ask::Save if self.on_a_mission() => {
                tracing::info!("quit entry: not saved: a mission is on");
                Answer::Refused
            }
            Ask::Save if native(&self.table.is_saving) => Answer::Busy,
            Ask::Save if native(&self.table.ask_save) => Answer::Accepted,
            Ask::Save => Answer::Refused,
        }
    }
}

// ---- In place ----

/// What is called to ask the title for a save, or whether it makes one: with the row and without it.
fn asked(t: &PauseMenu) -> [Function; 4] {
    [t.close_menus, t.ask_save, t.is_saving, t.autosave_on]
}

/// The functions of the title that are used: its lookup of a text, or beside a mod that may have changed that one already
/// those that give a text its words.
fn compared(t: &PauseMenu, gives_words: bool) -> Vec<Function> {
    let words: &[Function] = if gives_words { &[t.set_text, t.set_words, t.mark] } else { &[t.text] };
    let others = [
        t.copy_node, t.put_after, t.as_container, t.attribute, t.close_menus, t.ask_save, t.is_saving, t.autosave_on,
        t.reads_language,
    ];
    [t.read_list, t.attach, t.route].iter().chain(words).chain(&others).copied().collect()
}

/// The first of `used` that is not what the table says; none: all of them are.
///
/// # Safety
/// The image their table is for is mapped at `base`, and nothing of it runs yet.
unsafe fn differs(used: &[Function], base: usize) -> Option<usize> {
    // SAFETY: this function's contract.
    used.iter().find(|f| !unsafe { f.stands(base) }).map(|f| f.rva)
}

/// Where the title's functions are changed for the row: which, ours in its place, and where the function as it was is kept.
fn places(t: &PauseMenu, gives_words: bool) -> Vec<(Function, usize, &'static AtomicUsize)> {
    let mut all = vec![
        (t.text, text_looked_up as *const () as usize, &TEXT_OF),
        (t.route, event_routed as *const () as usize, &ROUTE),
        (t.attach, page_attached as *const () as usize, &ATTACH),
        // (The last one: without it none of the others has anything to do.)
        (t.read_list, list_read as *const () as usize, &READ_LIST),
    ];
    if gives_words {
        all.remove(0);
    }
    all
}

impl Menu {
    /// Changes the title's functions for the row, or says why there is none.
    ///
    /// # Safety
    /// The image the table is for is mapped at the menu's base, and nothing of it runs yet.
    unsafe fn put_in_place(&self) -> Result<(), String> {
        // SAFETY: this function's contract.
        if let Some(at) = unsafe { differs(&compared(&self.table, self.gives_words), self.base) } {
            return Err(format!("the title's code is not the one the table names at title+{at:#x}; no row in its menu"));
        }
        for (f, ours, original) in places(&self.table, self.gives_words) {
            // SAFETY: whole instructions of this exact image (compared), none of them a branch or the target of one; ours has
            // the function's signature; no title code runs yet.
            unsafe { leonida_loader::detour(self.base + f.rva, &f.entry, f.rip_relative, ours, original) }
                .map_err(|e| format!("no row in the pause menu: title+{:#x}: {e}", f.rva))?;
        }
        Ok(())
    }
}

/// Puts the row in the menu of the image at `base` if there is a table for its build and the switch has not turned it
/// off. Call before the title runs, after the mods are loaded.
pub fn install(blake3_hex: &str, base: usize) {
    let table = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.pause_menu);
    let beside = crate::mods::adds_to_the_pause_menu();
    let menu = |table| Menu { base, table, gives_words: beside.is_some() };
    // A save the title is making is let end however the game is left (`leaving::a_save_is_let_end`), with a row of ours or
    // without: what it is asked with stands by itself.
    let mut answers = false;
    if let Some(table) = table {
        // SAFETY: the table is for this image (its hash), and this function is called before the title runs.
        if let Some(at) = unsafe { differs(&asked(&table), base) } {
            tracing::warn!("quit entry: the title's code is not the one the table names at title+{at:#x}; it is not asked for its saves");
        } else if MENU.set(menu(table)).is_ok() && crate::hooks::updates_are_seen() {
            leaving::provide();
            answers = true;
        }
    }
    if !leonida_core::switch::on_by_default(SWITCH) {
        tracing::info!("quit entry: off ({SWITCH})");
        return;
    }
    let Some(table) = table else {
        return;
    };
    if !leonida_hle::mousehook::knows_the_menus() {
        tracing::warn!("quit entry: whether the pause menu is open cannot be told in this game; no row in it");
        return;
    }
    if let Some(host) = crate::mods::fills_the_pause_menu() {
        tracing::info!("quit entry: left to {host}, which puts the mods' rows into the same menu");
        return;
    }
    // SAFETY: as above.
    if let Err(why) = unsafe { menu(table).put_in_place() } {
        tracing::warn!("quit entry: {why}");
        return;
    }
    if !answers {
        tracing::warn!("quit entry: the title's updates are not seen: the game can be left, not saved, from its row");
    }
    PUTS_IN.store(true, Ordering::Release);
    match beside {
        None => tracing::info!("hook: « Save & quit » in the pause menu ({SWITCH})"),
        Some(file) => tracing::info!("hook: « Save & quit » in the pause menu, beside the rows of {file}: the title's lookup of a text is left to it ({SWITCH})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A node of the tests, as large as the title's: its fields at their places, its words kept beside it.
    #[repr(C, align(8))]
    struct Node([u8; 0x68]);

    fn put(node: usize, at: usize, value: usize) {
        // SAFETY: inside a node of the tests, which are never freed.
        unsafe { ((node + at) as *mut usize).write_unaligned(value) };
    }

    fn node(tag: &'static CStr) -> usize {
        let node = Box::leak(Box::new(Node([0; 0x68]))) as *mut Node as usize;
        put(node, TAG, tag.as_ptr() as usize);
        node
    }

    fn with(tag: &'static CStr, inside: &[usize]) -> usize {
        let of = node(tag);
        for child in inside {
            put(*child, PARENT, of);
        }
        for two in inside.windows(2) {
            put(two[0], BESIDE, two[1]);
        }
        put(of, FIRST_CHILD, inside.first().copied().unwrap_or(0));
        of
    }

    fn named(name: &str) -> (usize, &'static [u8]) {
        let text: &'static mut [u8] = Box::leak([name.as_bytes(), &[0]].concat().into_boxed_slice());
        let of = node(c"Name");
        put(of, TEXT, text.as_mut_ptr() as usize);
        // SAFETY: as in [`put`].
        unsafe {
            ((of + TEXT_LEN) as *mut u32).write_unaligned(text.len() as u32);
            ((of + FLAGS) as *mut u8).write(HAS_TEXT);
        }
        (of, text)
    }

    #[test]
    fn one_menu_without_its_row_does_not_end_it_for_the_run() {
        let so_far = AtomicU32::new(0);
        assert_eq!([missed(&so_far), missed(&so_far), missed(&so_far)], [false, false, true]);
    }

    #[test]
    fn a_list_is_counted_no_further_than_asked() {
        let list = with(c"Children", &[node(c"Item"), node(c"Item"), node(c"Item")]);
        // SAFETY: nodes of the tests.
        unsafe {
            assert!(has_children(list, 3));
            assert!(!has_children(list, 2) && !has_children(list, 4) && !has_children(node(c"Item"), 1));
            let (all, more) = children(list, 2);
            assert!(all.len() == 2 && more);
            let (all, more) = children(list, 3);
            assert!(all.len() == 3 && !more);
        }
    }

    /// The menu's list and no other gets a row, and that one once: with ours in it, it is another list.
    #[test]
    fn only_the_pause_menu_s_list_gets_a_row() {
        let row = || with(c"Item", &[node(c"Name")]);
        let list_of = |rows: usize, ends_in_panel: bool, in_panel: bool| {
            let mut all: Vec<usize> = (0..rows).map(|_| row()).collect();
            let last = row();
            all.push(last);
            let list = with(c"Children", &all);
            let item = with(c"Item", &[list]);
            let panels: Vec<usize> = [(last, ends_in_panel), (item, in_panel)].iter().filter(|p| p.1).map(|p| p.0).collect();
            // SAFETY: nodes of the tests.
            (unsafe { last_row(list, |node| panels.contains(&node)) }, all)
        };
        let (found, all) = list_of(PauseMenu::ROWS, true, true);
        assert_eq!(found, Some(all[PauseMenu::ROWS - 1]));
        for (rows, ends_in_panel, in_panel) in [(6, false, true), (6, true, false), (5, true, true), (7, true, true), (0, true, true)] {
            assert_eq!(list_of(rows, ends_in_panel, in_panel).0, None, "{rows} {ends_in_panel} {in_panel}");
        }
        // One of the rows with nothing in it, or a list that is in nothing.
        let empty: Vec<usize> = (0..6).map(|i| if i == 3 { node(c"Item") } else { row() }).chain([row()]).collect();
        let list = with(c"Children", &empty);
        with(c"Item", &[list]);
        // SAFETY: as above.
        assert_eq!(unsafe { last_row(list, |_| true) }, None);
        let all: Vec<usize> = (0..7).map(|_| row()).collect();
        // SAFETY: as above.
        assert_eq!(unsafe { last_row(with(c"Children", &all), |_| true) }, None);
    }

    /// Only a name of the kind the menu's rows have is changed, and stays as long as it was.
    #[test]
    fn only_a_name_like_the_rows_is_changed() {
        for name in ["", "x", "Something_Else_Than_A_Row", "ROW"] {
            let (of, text) = named(name);
            let row = with(c"Item", &[node(c"Position"), of]);
            // SAFETY: nodes of the tests.
            assert!(!unsafe { rename(row) }, "{name}");
            assert_eq!(&text[..text.len() - 1], name.as_bytes());
        }
        // SAFETY: as above.
        assert!(!unsafe { rename(with(c"Item", &[node(c"Position")])) }, "a row without a name");
        // SAFETY: as above.
        assert!(!unsafe { rename(node(c"Item")) }, "nor one with nothing in it");
    }

    #[test]
    fn the_title_s_languages_have_their_words() {
        let hash = crate::game_actions::joaat;
        // (As the title names Russian, and the English it takes when nothing else is chosen.)
        assert_eq!((hash("ru"), hash("en")), (0xCF07_9985, 0x0865_9ED8));
        for (name, tag) in [("en", "en"), ("fr", "fr"), ("pt", "pt-BR"), ("zh", "zh-CN"), ("tc", "zh-TW"), ("ja", "en")] {
            assert_eq!(tag_of(hash(name)), Some(tag), "{name}");
        }
        assert_eq!(tag_of(0), None);
        assert_eq!(tag_of(hash("xx")), None);
        for (tag, _) in leonida_core::i18n::languages() {
            assert!(leonida_core::i18n::text_of(tag, "leave.entry").is_some_and(|words| !words.contains('\0')), "{tag}");
        }
        // SAFETY: words of ours, ended by a zero and kept.
        assert!(!unsafe { CStr::from_ptr(our_words()) }.is_empty());
        assert_eq!(text_looked_up(0, OUR_LABEL, 1), our_words(), "and for good");
    }

    /// A page as the title makes it, as far as we look at it: a box with rows, each with a text in it.
    mod page {
        use super::*;

        const CODE_TO: usize = 0x3_0000;
        /// Tables of functions: of each the fourth is looked at, whether it is code.
        static BOX: [usize; 4] = [0, 0, 0, 0x2_0000];
        static ROW_OF: [usize; 4] = [0, 0, 1, 0x2_0000];
        static TEXT_KIND: [usize; 4] = [0, 0, 2, 0x2_0000];
        /// In a text: how it looks its label up. In any widget: what of it is marked as changed.
        const HOW: usize = 0x1DC;
        const MARKED: usize = 0x14C;
        /// In a text: what it was laid out with, if that was looked up.
        const LAID_OUT: usize = 0x1B0;

        #[repr(C, align(8))]
        struct Widget([u8; 0x1E0]);

        fn widget(kind: &'static [usize; 4], inside: &[usize]) -> usize {
            let widget = Box::leak(Box::new(Widget([0; 0x1E0]))) as *mut Widget as usize;
            put(widget, 0, kind.as_ptr() as usize);
            fill(widget, inside);
            widget
        }

        /// Puts these into a box or a row, for what was in it.
        pub fn fill(widget: usize, inside: &[usize]) {
            // SAFETY: inside a widget of the tests, which are never freed.
            unsafe { ((widget + CHILDREN) as *mut u32).write_unaligned(inside.len() as u32) };
            put(widget, CHILD_LIST, Box::leak(inside.to_vec().into_boxed_slice()).as_ptr() as usize);
        }

        /// A row of this name with a text of this label, which is looked up as `how` says.
        pub fn row(name: u32, label: u32, how: u8) -> usize {
            let text = widget(&TEXT_KIND, &[]);
            assert!(mem::write(text + LABEL, &label.to_le_bytes()) && mem::write(text + HOW, &[how]));
            let row = widget(&ROW_OF, &[text]);
            assert!(mem::write(row + NAMED, &name.to_le_bytes()));
            row
        }

        /// Gives a row's text other words, as the title does.
        pub fn say(row: usize, words: &CStr) {
            set_text(pointer(pointer(row + CHILD_LIST).unwrap()).unwrap(), words.as_ptr());
        }

        pub fn of(rows: &[usize]) -> usize {
            let list = widget(&BOX, rows);
            widget(&BOX, &[list])
        }

        /// What the title draws for a row's text: its own words, or `None` where it asks its lookup for the label.
        pub fn shown(row: usize) -> Option<CString> {
            let text = pointer(pointer(row + CHILD_LIST).unwrap()).unwrap();
            let looked_up = looks_up(text) || mem::read_u64(text + LAID_OUT) != Some(0);
            // SAFETY: words that [`set_text`] put there.
            (!looked_up).then(|| unsafe { CStr::from_ptr(pointer(text + WORDS).unwrap() as *const c_char) }.to_owned())
        }

        fn looks_up(text: usize) -> bool {
            let always = mem::read_vec(text + HOW, 1).unwrap()[0] >= 2;
            mem::read_u32(text + LABEL) != Some(0) && (always || pointer(text + WORDS).is_none())
        }

        extern "system" fn as_container(widget: usize) -> usize {
            if pointer(widget) == Some(TEXT_KIND.as_ptr() as usize) { 0 } else { widget }
        }

        /// As the title's: what is there is freed, so it must have been its own, and a copy of the new words stays.
        extern "system" fn set_text(text: usize, words: *const c_char) {
            if let Some(old) = pointer(text + WORDS) {
                // SAFETY: only this function puts words there.
                drop(unsafe { CString::from_raw(old as *mut c_char) });
            }
            // SAFETY: words with an end.
            put(text, WORDS, unsafe { CStr::from_ptr(words) }.to_owned().into_raw() as usize);
            // (It is laid out at once, with its label if it is one that always looks that up: the words alone do not help then.)
            put(text, LAID_OUT, usize::from(looks_up(text)));
        }

        extern "system" fn mark(widget: usize, what: u32) {
            let was = mem::read_u32(widget + MARKED).unwrap();
            assert!(mem::write(widget + MARKED, &(was | what).to_le_bytes()));
        }

        /// What of a row's text is marked as changed; it is not any more then, as once it was drawn.
        pub fn marked(row: usize) -> u32 {
            let text = pointer(pointer(row + CHILD_LIST).unwrap()).unwrap();
            let was = mem::read_u32(text + MARKED).unwrap();
            assert!(mem::write(text + MARKED, &[0; 4]));
            was
        }

        pub fn menu(gives_words: bool) -> Menu {
            let at = |f: usize| Function { rva: f, entry: leonida_core::title_code::Code::new(0, 0), rip_relative: &[] };
            let table = PauseMenu {
                as_container: at(as_container as *const () as usize),
                set_text: at(set_text as *const () as usize),
                mark: at(mark as *const () as usize),
                code_to: CODE_TO,
                tables_to: usize::MAX,
                row: ROW_OF.as_ptr() as usize,
                texts: [TEXT_KIND.as_ptr() as usize; 2],
                ..table()
            };
            Menu { base: 0, table, gives_words }
        }
    }

    fn table() -> PauseMenu {
        const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
        leonida_game::hooks::hooks(BUILD).and_then(|h| h.pause_menu).expect("the build's entry")
    }

    /// The page with its six rows and the copy of the last one, whose texts look their label up as `how` says.
    fn with_a_copy(how: u8) -> Vec<usize> {
        let labels = [1, 2, 3, 4, 5, PauseMenu::SETTINGS_LABEL, PauseMenu::SETTINGS_LABEL];
        labels.into_iter().zip(0xA1..).map(|(label, name)| page::row(name, label, how)).collect()
    }

    /// Where the lookup is left alone the row shows our words without it, however its text looks its label up, and it is found again by them.
    #[test]
    fn words_that_are_given_are_shown_without_the_lookup() {
        for how in [0, 1, 2, 3] {
            let (menu, rows) = (page::menu(true), with_a_copy(how));
            let root = page::of(&rows);
            // SAFETY: widgets of the tests.
            unsafe {
                assert_eq!(menu.find_row(root, true), Some(rows[6]), "{how}");
                menu.dress(rows[6]);
                // SAFETY: our words, for good.
                assert_eq!(page::shown(rows[6]).as_deref(), Some(CStr::from_ptr(our_words())), "{how}");
                assert_eq!((page::shown(rows[5]), menu.find_row(root, false)), (None, Some(rows[6])), "{how}: the settings' row is as it was");
            }
        }
    }

    /// A menu that is shown again has a mod's row right behind the settings': ours is the one behind it, and the mod's is never taken for it.
    #[test]
    fn our_row_is_found_behind_a_mods() {
        for gives_words in [true, false] {
            let (menu, mut rows) = (page::menu(gives_words), with_a_copy(0));
            let (root, ours) = (page::of(&rows), rows[6]);
            let list = pointer(pointer(root + CHILD_LIST).unwrap()).unwrap();
            // SAFETY: widgets of the tests.
            unsafe { menu.dress(ours) };
            rows.insert(6, page::row(0xA6, 0x1234_5678, 0));
            page::fill(list, &rows);
            // SAFETY: as above.
            assert_eq!(unsafe { menu.find_row(root, false) }, Some(ours), "{gives_words}");
            rows.remove(7);
            page::fill(list, &rows);
            // SAFETY: as above.
            assert_eq!(unsafe { menu.find_row(root, false) }, None, "{gives_words}: only the mod's is there");
        }
    }

    /// The mod's row may be there before ours has its words: with a label of its own, or a copy of the settings' in all but its name, which is the settings'
    /// or none.
    #[test]
    fn our_row_is_told_from_a_mods_before_it_has_its_words() {
        for gives_words in [true, false] {
            for (name, label) in [(0xA6, 0x1234_5678), (0xA6, PauseMenu::SETTINGS_LABEL), (0, PauseMenu::SETTINGS_LABEL)] {
                // (Before ours, and behind it.)
                for at in [6, 7] {
                    let (menu, mut rows) = (page::menu(gives_words), with_a_copy(0));
                    let ours = rows[6];
                    rows.insert(at, page::row(name, label, 0));
                    // SAFETY: widgets of the tests.
                    assert_eq!(unsafe { menu.find_row(page::of(&rows), true) }, Some(ours), "{gives_words}, {name:#x}, {label:#x}, {at}");
                }
            }
        }
    }

    /// The title's language is another one when the menu is shown again: so are the words then.
    #[test]
    fn given_words_follow_the_language() {
        let (menu, rows) = (page::menu(true), with_a_copy(0));
        // SAFETY: our words, for good.
        let now = unsafe { CStr::from_ptr(our_words()) };
        let (_, before) = all_words().iter().find(|(_, words)| words.as_c_str() != now).expect("another language");
        // SAFETY: widgets of the tests.
        unsafe { menu.dress(rows[6]) };
        assert_eq!(page::marked(rows[6]), PauseMenu::WORDS_CHANGED, "drawn with the words");
        page::say(rows[6], before);
        // SAFETY: as above.
        unsafe { menu.dress(rows[6]) };
        assert_eq!(page::shown(rows[6]).as_deref(), Some(now));
        assert_eq!(page::marked(rows[6]), PauseMenu::WORDS_CHANGED, "drawn anew");
        // SAFETY: as above.
        unsafe { menu.dress(rows[6]) };
        assert_eq!(page::marked(rows[6]), 0, "it has its words: nothing is done");
    }

    /// The title makes a name's hash with its letters as they are, or as small ones: which of the two it is for a widget is not known, and ours
    /// is known by either.
    #[test]
    fn a_name_is_hashed_as_the_title_does() {
        let joaat = crate::game_actions::joaat;
        // (Up to its end, and no further.)
        assert_eq!(names_of(b"mandyend_1\0x"), [joaat("mandyend_1"); 2]);
        let [as_it_is, small] = names_of(b"MandyEnd_1\0");
        assert_eq!(small, joaat("mandyend_1"));
        assert_ne!(as_it_is, small);
        // The title's own two hashes of one letter, worked out by hand from its code: 0x41 and 0x61.
        assert_eq!((names_of(b"A\0"), names_of(b"a\0")), ([one(0x41), one(0x61)], [one(0x61); 2]));

        fn one(letter: u32) -> u32 {
            let mixed = letter * 0x401;
            let ninefold = (mixed ^ (mixed >> 6)) * 9;
            (ninefold ^ (ninefold >> 11)).wrapping_mul(0x8001)
        }
    }

    /// A page none of our rows was put into has none, though a mod's row there is a copy of the settings' with a name of its own.
    #[test]
    fn a_page_without_our_row_has_none() {
        let mut rows = with_a_copy(0);
        rows[6] = page::row(0x5EED, PauseMenu::SETTINGS_LABEL, 0);
        // SAFETY: widgets of the tests.
        assert_eq!(unsafe { page::menu(true).find_row(page::of(&rows), false) }, None);
        // (Without such a mod nobody else puts a row there: it is ours, whoever knows of it.)
        let rows = with_a_copy(0);
        // SAFETY: as above.
        assert_eq!(unsafe { page::menu(false).find_row(page::of(&rows), false) }, Some(rows[6]));
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is laid out in memory, and never run: these functions are changed in it for the
    /// row, and nothing else, with a mod that needs the lookup and without; and none where one that is used is another already.
    #[test]
    fn what_is_changed_in_the_title_for_the_row() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let was = laid_out(&file);
        let t = table();
        let [text, others] = [vec![t.text.rva], vec![t.route.rva, t.attach.rva, t.read_list.rva]];
        for (gives_words, already, wanted) in [
            (false, None, Some([text.clone(), others.clone()].concat())),
            (true, None, Some(others.clone())),
            (true, Some(t.text.rva), Some(others.clone())),
            (false, Some(t.text.rva), None),
            (true, Some(t.set_text.rva), None),
        ] {
            let mut now = was.clone();
            if let Some(at) = already {
                now[at] = 0xE9;
            }
            let before = already.map(|at| (at, now[at]));
            // SAFETY: the image the table is for; nothing of it ever runs.
            let done = unsafe { Menu { base: now.as_mut_ptr() as usize, table: t, gives_words }.put_in_place() };
            let mut changed: Vec<usize> = (0..was.len().div_ceil(4096))
                .map(|page| page * 4096)
                .filter(|&page| now[page..(page + 4096).min(was.len())] != was[page..(page + 4096).min(was.len())])
                .flat_map(|page| (page..(page + 4096).min(was.len())).filter(|&at| now[at] != was[at] && before != Some((at, now[at]))).collect::<Vec<_>>())
                .collect();
            // (Of each place its first byte: a jump and what is left of the instructions under it.)
            changed.dedup_by(|at, first| *at - *first < 19);
            let mut wanted = wanted.map(|all| if done.is_ok() { all } else { vec![usize::MAX] }).unwrap_or_default();
            wanted.sort_unstable();
            assert_eq!(changed, wanted, "{gives_words}, {already:x?}: {done:?}");
        }
    }

    /// The file's sections where they stand in memory.
    fn laid_out(file: &[u8]) -> Vec<u8> {
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let head = word(0x3c);
        let mut image = vec![0; word(head + 0x50)];
        let sections = head + 24 + (word(head + 20) & 0xFFFF);
        for section in (sections..).step_by(40).take(word(head + 6) & 0xFFFF) {
            let [room, at, len, from] = [8, 12, 16, 20].map(|of| word(section + of));
            let len = len.min(room);
            image[at..at + len].copy_from_slice(&file[from..from + len]);
        }
        image
    }

    /// A mod's row may have the settings' label and a name of its own, before ours or behind it: the one with the name we gave is ours. So it is where
    /// nobody knows any more that one was put in: a page may have been put in place before its rows were there.
    #[test]
    fn our_row_is_the_one_with_the_name_we_gave_it() {
        let names = names_of(b"MandyEnd_of_the_tests\0");
        OUR_NAMES.iter().zip(names).for_each(|(kept, name)| kept.store(name, Ordering::Release));
        for gives_words in [true, false] {
            for name in names {
                for at in [6, 7] {
                    let (menu, mut rows) = (page::menu(gives_words), with_a_copy(0));
                    let ours = page::row(name, PauseMenu::SETTINGS_LABEL, 0);
                    rows[6] = ours;
                    rows.insert(at, page::row(0x5EED, PauseMenu::SETTINGS_LABEL, 0));
                    for was_put in [true, false] {
                        // SAFETY: widgets of the tests.
                        assert_eq!(unsafe { menu.find_row(page::of(&rows), was_put) }, Some(ours), "{gives_words}, {name:#x}, {at}, {was_put}");
                    }
                }
            }
        }
    }

    /// A mod may have changed the lookup by the time the row is put in place. Beside it nobody asks how that function is, but how those are that are used.
    #[test]
    fn a_changed_lookup_is_no_hindrance_beside_such_a_mod() {
        use leonida_core::title_code::Code;
        let mut code: Vec<[u8; 8]> = (0..16u8).map(|i| [i; 8]).collect();
        let f = |i: usize| Function { rva: i * 8, entry: Code::of(&[i as u8; 8]), rip_relative: &[] };
        let t = PauseMenu {
            read_list: f(0), attach: f(1), route: f(2), text: f(3), set_text: f(4), set_words: f(5), copy_node: f(6), put_after: f(7), as_container: f(8),
            attribute: f(9), close_menus: f(10), ask_save: f(11), is_saving: f(12), autosave_on: f(13), reads_language: f(14), mark: f(15), ..table()
        };
        let other = |code: &[[u8; 8]], gives_words| {
            // SAFETY: the tests' own bytes, where the table says.
            unsafe { differs(&compared(&t, gives_words), code.as_ptr() as usize) }
        };
        assert_eq!([other(&code, false), other(&code, true)], [None, None]);
        code[3][0] = 0xE9;
        assert_eq!([other(&code, false), other(&code, true)], [Some(t.text.rva), None]);
        code[3][0] = 3;
        code[5][0] = 0xE9;
        assert_eq!([other(&code, false), other(&code, true)], [None, Some(t.set_words.rva)]);
        code[5][0] = 5;
        code[15][0] = 0xE9;
        assert_eq!([other(&code, false), other(&code, true)], [None, Some(t.mark.rva)]);
    }

    /// The mod begins only where the lookup of a text is as the title has it: with our words given to the row, it is.
    #[test]
    fn the_lookup_of_a_text_is_left_alone_beside_such_a_mod() {
        let t = table();
        let changed = |gives_words| places(&t, gives_words).iter().map(|(f, ..)| f.rva).collect::<Vec<_>>();
        assert_eq!(changed(false), [t.text.rva, t.route.rva, t.attach.rva, t.read_list.rva]);
        assert_eq!(changed(true), [t.route.rva, t.attach.rva, t.read_list.rva]);
    }

    /// Without the title nothing is taken, and nothing is asked of it.
    #[test]
    fn nothing_is_a_press_of_ours_without_the_menu() {
        let event = [0usize; 2];
        assert!(!is_confirm(event.as_ptr() as usize) && !is_confirm(0));
        updated();
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: what is compared before
    /// anything is placed is in it, the language is where its reader says, and what a detour moves has no branch in it.
    #[test]
    fn the_menu_is_the_title_s() {
        use iced_x86::{Decoder, DecoderOptions, FlowControl};
        let t = table();
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let there = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        for f in [t.read_list, t.attach, t.route, t.text] {
            let code = there(f.rva, 32);
            assert!(f.entry.is(&code[..f.entry.length()]), "title+{:#x}", f.rva);
            let mut moved = 0;
            for i in Decoder::with_ip(64, code, f.rva as u64, DecoderOptions::NONE).iter() {
                if moved >= f.entry.length() {
                    break;
                }
                assert!(i.flow_control() == FlowControl::Next && !i.is_ip_rel_memory_operand(), "title+{:#x}", i.ip());
                moved += i.len();
            }
            assert_eq!(moved, f.entry.length(), "whole instructions");
        }
        for f in [compared(&t, false), compared(&t, true)].concat() {
            let code = there(f.rva, f.entry.length());
            assert!(f.entry.is(code), "title+{:#x}", f.rva);
            // The loader has its own way to the thread's own words in the image by the time these are compared.
            for i in Decoder::with_ip(64, code, f.rva as u64, DecoderOptions::NONE).iter() {
                assert!(!i.has_segment_prefix(), "title+{:#x}", i.ip());
            }
        }
        let reads = Decoder::with_ip(64, there(t.reads_language.rva, 9), t.reads_language.rva as u64, DecoderOptions::NONE)
            .iter()
            .next()
            .unwrap();
        assert_eq!(reads.ip_rel_memory_address(), t.language as u64);
    }
}
