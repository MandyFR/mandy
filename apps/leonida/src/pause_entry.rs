//! « Quit game » in the title's own pause menu (`leonida_game::hooks::PauseMenu`, `LEONIDA_QUIT_ENTRY`).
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
//! function and table used is the one of the build the table is for, or where a mod loader or a mod is there that puts
//! rows into the same menu by itself ([`crate::mods::fills_the_pause_menu`]). A menu that is not laid out as expected is
//! left alone for the rest of the run.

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

struct Menu {
    base: usize,
    table: PauseMenu,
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
        all.retain(|w| {
            self.kind(*w).is_some_and(|kind| self.table.texts.contains(&kind)) && mem::read_u32(w + LABEL) == Some(label)
        });
        all
    }

    /// Our row among the widgets under `root`, by where it is: the one after the settings' with the settings' label, or
    /// already ours.
    ///
    /// # Safety
    /// As [`Menu::inside`].
    unsafe fn find_row(&self, root: usize) -> Option<usize> {
        // SAFETY: forwarded, as below.
        for widget in unsafe { self.all_of(root, 32, 4096) } {
            let mut rows = unsafe { self.inside(widget) };
            rows.retain(|w| self.kind(*w) == Some(self.table.row));
            if rows.len() <= PauseMenu::ROWS {
                continue;
            }
            let has = |row: usize, label: u32| !unsafe { self.texts(row, label) }.is_empty();
            let ours = rows[PauseMenu::ROWS];
            if has(rows[PauseMenu::ROWS - 1], PauseMenu::SETTINGS_LABEL)
                && (has(ours, PauseMenu::SETTINGS_LABEL) || has(ours, OUR_LABEL))
            {
                return Some(ours);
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
        for text in unsafe { self.texts(row, PauseMenu::SETTINGS_LABEL) } {
            mem::write(text + LABEL, &OUR_LABEL.to_le_bytes());
            // (Looked up anew. They are the title's table's, not this text's.)
            mem::write(text + WORDS, &[0; 8]);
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
        if self.kind(row) != Some(self.table.row) || unsafe { self.texts(row, OUR_LABEL) }.is_empty() {
            return false;
        }
        // SAFETY: a widget of the kind it was, with our label.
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
            let row = unsafe { menu.find_row(root) };
            if let Some(row) = row {
                // SAFETY: as above.
                unsafe { menu.dress(row) };
                MISSED.store(0, Ordering::Relaxed);
                static SAID: AtomicBool = AtomicBool::new(false);
                if !SAID.swap(true, Ordering::Relaxed) {
                    tracing::info!("quit entry: the pause menu has its row (said once)");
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
    static ALL: OnceLock<Vec<(&'static str, CString)>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let words = |tag| CString::new(leonida_core::i18n::text_of(tag, "leave.entry").unwrap_or("Quit game"));
        leonida_core::i18n::languages().filter_map(|(tag, _)| Some((tag, words(tag).ok()?))).collect()
    });
    all.iter().find(|(of, _)| *of == tag).or(all.first()).map_or(c"Quit game".as_ptr(), |(_, words)| words.as_ptr())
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

/// The functions of the title that are used.
fn compared(t: &PauseMenu) -> [Function; 13] {
    [
        t.read_list, t.attach, t.route, t.text, t.copy_node, t.put_after, t.as_container, t.attribute, t.close_menus,
        t.ask_save, t.is_saving, t.autosave_on, t.reads_language,
    ]
}

/// The first of `used` that is not what the table says; none: all of them are.
///
/// # Safety
/// The image their table is for is mapped at `base`, and nothing of it runs yet.
unsafe fn differs(used: &[Function], base: usize) -> Option<usize> {
    // SAFETY: this function's contract.
    used.iter().find(|f| !unsafe { f.stands(base) }).map(|f| f.rva)
}

/// Puts the row in the menu of the image at `base` if there is a table for its build and the switch has not turned it
/// off. Call before the title runs, after the mods are loaded.
pub fn install(blake3_hex: &str, base: usize) {
    let table = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.pause_menu);
    // A save the title is making is let end however the game is left (`leaving::a_save_is_let_end`), with a row of ours or
    // without: what it is asked with stands by itself.
    let mut answers = false;
    if let Some(table) = table {
        // SAFETY: the table is for this image (its hash), and this function is called before the title runs.
        if let Some(at) = unsafe { differs(&asked(&table), base) } {
            tracing::warn!("quit entry: the title's code is not the one the table names at title+{at:#x}; it is not asked for its saves");
        } else if MENU.set(Menu { base, table }).is_ok() && crate::hooks::updates_are_seen() {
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
    if let Some(at) = unsafe { differs(&compared(&table), base) } {
        tracing::warn!("quit entry: the title's code is not the one the table names at title+{at:#x}; no row in its menu");
        return;
    }
    let hooks = [
        (table.text, text_looked_up as *const () as usize, &TEXT_OF),
        (table.route, event_routed as *const () as usize, &ROUTE),
        (table.attach, page_attached as *const () as usize, &ATTACH),
        // (The last one: without it none of the others has anything to do.)
        (table.read_list, list_read as *const () as usize, &READ_LIST),
    ];
    for (f, ours, original) in hooks {
        // SAFETY: whole instructions of this exact image (compared), none of them a branch or the target of one; ours has
        // the function's signature; no title code runs yet.
        if let Err(e) = unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, ours, original) } {
            tracing::warn!("quit entry: no row in the pause menu: title+{:#x}: {e}", f.rva);
            return;
        }
    }
    if !answers {
        tracing::warn!("quit entry: the title's updates are not seen: the game can be left, not saved, from its row");
    }
    PUTS_IN.store(true, Ordering::Release);
    tracing::info!("hook: « Quit game » in the pause menu ({SWITCH})");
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
        const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
        let t = leonida_game::hooks::hooks(BUILD).and_then(|h| h.pause_menu).expect("the build's entry");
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
        for f in compared(&t) {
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
