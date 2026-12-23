//! The running menu: a thread of its own reads the keys and the pads,
//! moves the menu and paints it when it changes; a present asks what there
//! is to do ([`knobs::work`], one atomic load, all a present pays while the
//! menu is closed) and takes the newest picture when it is open
//! ([`frame`]). Closed, the thread looks at its key and the pads sixty times a
//! second. `LEONIDA_MENU_OPEN=1` starts it open, for a test with no
//! keyboard.

use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use crate::actions::Player;
use crate::font::FontSource;
use crate::input::{Held, Keys, VK_F4, VK_MENU, WindowKeys, Withheld};
use crate::knobs;
use crate::model::{Input, Menu, View};
use crate::paint::{Fonts, Layers, paint};
use crate::tree::{Leonida, MODS, pages_with_mods};

/// Rows shown at once.
pub const VISIBLE: usize = 12;

/// The settings' `trainer` option (`leonida_game::settings`, F1, the
/// launcher): off until it is turned on.
static TRAINER: AtomicBool = AtomicBool::new(false);

/// The settings' `trainer` option changed (or was read at the start): the
/// menu's thread follows it from its next sample, started the first time it
/// is on ([`start`]), and closed, keeping nothing from the title, while off.
pub fn set_trainer(on: bool) {
    TRAINER.store(on, Ordering::Relaxed);
}

/// The opens and closes the pad's chord asked for, counted ([`pad_toggle`]).
static PAD_TOGGLES: AtomicU32 = AtomicU32::new(0);

/// The pad's chord (LB + RB, then Menu held) asks the menu to open or close.
/// The runtime reads it on every pad, whatever reads them (XInput, native
/// PlayStation, SDL3; `leonida-hle`, `gameinput`), and keeps Menu from the
/// title itself: the menu's thread does not look for it on the pads.
pub fn pad_toggle() {
    PAD_TOGGLES.fetch_add(1, Ordering::Relaxed);
}

/// How many opens and closes the pad's chord has asked for so far.
pub fn pad_toggles() -> u32 {
    PAD_TOGGLES.load(Ordering::Relaxed)
}

/// Whether the pad's chord asked for an open or close since `seen`, which
/// it brings up to date. Asks that came between two samples of the menu's
/// thread are one: two opens or closes within 8 ms are no player's.
fn pad_asked(seen: &mut u32) -> bool {
    let asked = pad_toggles();
    std::mem::replace(seen, asked) != asked
}

/// The host's pad buttons, every pad together, as XInput's bits, from the
/// runtime's last read of them; [`PUBLISHED`] once it has read them.
static HOST_PADS: AtomicU32 = AtomicU32::new(0);
const PUBLISHED: u32 = 1 << 16;

/// Told by the runtime at each read of the host's pads (`leonida-hle`,
/// `gameinput`): what every pad presses (XInput, native PlayStation, SDL3,
/// a script), as XInput's bits, before anything is kept from the title. The
/// menu moves with those, not with XInput's pads alone.
pub fn set_host_pad_buttons(buttons: u16) {
    HOST_PADS.store(PUBLISHED | u32::from(buttons), Ordering::Relaxed);
}

/// The host's pad buttons the runtime told last; `None` until it has.
pub fn host_pad_buttons() -> Option<u16> {
    let v = HOST_PADS.load(Ordering::Relaxed);
    (v & PUBLISHED != 0).then_some(v as u16)
}

/// What the environment fixes, over the option: `LEONIDA_MENU=0` (or `off`)
/// turns the menu off whatever the option says, `LEONIDA_MENU=1` (or `on`)
/// and `LEONIDA_MENU_OPEN=1` (a test with no keyboard) turn it on.
fn forced_by(menu: Option<&std::ffi::OsStr>, open: Option<&std::ffi::OsStr>) -> Option<bool> {
    let menu = menu.and_then(|v| v.to_str()).map(str::trim);
    if menu.is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("off")) {
        return Some(false);
    }
    if menu.is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("on")) || opens_at_start(open) {
        return Some(true);
    }
    None
}

/// Whether the menu is on now: as the environment fixes it, else as the
/// settings' `trainer` option says (off by default). F4 opens nothing while
/// it is off; the Lua mods run either way (`leonida-lua`).
pub fn enabled() -> bool {
    static FORCED: OnceLock<Option<bool>> = OnceLock::new();
    let forced = *FORCED.get_or_init(|| {
        forced_by(
            std::env::var_os("LEONIDA_MENU").as_deref(),
            std::env::var_os("LEONIDA_MENU_OPEN").as_deref(),
        )
    });
    on_with(forced, TRAINER.load(Ordering::Relaxed))
}

/// [`enabled`] from what the environment fixes and the option.
fn on_with(forced: Option<bool>, option: bool) -> bool {
    forced.unwrap_or(option)
}

/// Whether the menu starts open on its first page: `LEONIDA_MENU_OPEN=1`
/// (a test that cannot press F4 sees it, and what it keeps from the title,
/// from the first present).
fn opens_at_start(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

/// Whether the keys pressed now type a name in the menu.
pub fn typing() -> bool {
    TYPING.load(Ordering::Relaxed)
}

/// Keys (bits of `input::KEYS`) and pad buttons (XInput's) kept from the title.
static WITHHELD_KEYS: AtomicU16 = AtomicU16::new(0);
static WITHHELD_PAD: AtomicU16 = AtomicU16::new(0);
/// The height of the picture presented, for the menu's scale.
static HEIGHT: AtomicU32 = AtomicU32::new(1080);

/// The newest picture of the menu and its number.
static PAINTED: Mutex<(u64, Option<Arc<Layers>>)> = Mutex::new((0, None));

/// Whether the menu is open.
pub fn is_open() -> bool {
    knobs::work() & knobs::DRAW != 0
}

/// Whether the search page is open: the keys typed on it ([`crate::input::typed`]) are kept from the title.
static TYPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the title must not see virtual key `vk` now.
pub fn withheld_key(vk: u8) -> bool {
    // The F1 settings menu open: the keys are its own, even over the search page.
    if knobs::keyboard_elsewhere() {
        return false;
    }
    if TYPING.load(Ordering::Relaxed) && crate::input::typed(vk).is_some() {
        return true;
    }
    let mask = WITHHELD_KEYS.load(Ordering::Relaxed);
    mask != 0 && crate::input::withheld(mask, vk)
}

/// The XInput buttons the title must not see now.
pub fn withheld_pad() -> u16 {
    if knobs::keyboard_elsewhere() {
        return 0;
    }
    WITHHELD_PAD.load(Ordering::Relaxed) | SETTINGS_PAD.load(Ordering::Relaxed)
}

/// Leonida: the pad buttons the F1 settings menu (`leonida-gpu`) keeps from
/// the title, and whether it takes the whole pad (open: sticks and triggers
/// too).
static SETTINGS_PAD: AtomicU16 = AtomicU16::new(0);
static SETTINGS_TAKES_PAD: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Told by the F1 settings menu: the buttons it keeps (its opening
/// combination until let go) and whether it takes the whole pad.
pub fn set_settings_pad(buttons: u16, whole: bool) {
    SETTINGS_PAD.store(buttons, Ordering::Relaxed);
    SETTINGS_TAKES_PAD.store(whole, Ordering::Relaxed);
}

/// Whether the title must see no pad at all (the F1 settings menu is open).
pub fn pad_taken() -> bool {
    SETTINGS_TAKES_PAD.load(Ordering::Relaxed)
}

/// What a present draws.
pub struct Frame {
    /// Changes whenever the picture does.
    pub version: u64,
    pub layers: Arc<Layers>,
}

/// The height of the picture presented: the menu is painted for it. Told
/// when the presenter is made or its size changes, and by [`frame`].
pub fn set_height(height: u32) {
    if HEIGHT.load(Ordering::Relaxed) != height {
        HEIGHT.store(height, Ordering::Relaxed);
    }
}

/// The menu's picture while it is open, for a present of a picture
/// `height` lines high. A present asks [`knobs::work`] first and comes here
/// only when that says [`knobs::DRAW`].
pub fn frame(height: u32) -> Option<Frame> {
    set_height(height);
    if !is_open() {
        return None;
    }
    let painted = PAINTED.lock().unwrap_or_else(|e| e.into_inner());
    let layers = painted.1.clone()?;
    Some(Frame {
        version: painted.0,
        layers,
    })
}

/// The height of the picture presented last told to [`set_height`].
pub(crate) fn height() -> u32 {
    HEIGHT.load(Ordering::Relaxed)
}

/// The scale for a picture `height` lines high.
pub fn scale_for(height: u32) -> f32 {
    (height.max(1) as f32 / 1080.0 * knobs::MENU_SCALE.get()).max(0.25)
}

/// Starts the menu's thread the first time the menu is on ([`enabled`]);
/// nothing while it is off, or off Windows. The presenter calls it at each
/// present: one load while it is off, so the option turned on in F1 starts
/// it without a restart.
pub fn start() {
    static STARTED: Once = Once::new();
    if !enabled() {
        return;
    }
    STARTED.call_once(|| {
        #[cfg(windows)]
        {
            let _ = std::thread::Builder::new()
                .name("leonida-menu".into())
                .spawn(run);
        }
    });
}

/// The menu, its backend and the fonts at the scale painted last.
pub struct App {
    pub menu: Menu,
    pub backend: Leonida,
    fonts: Option<Fonts>,
    source: Box<dyn FontSource + Send>,
    last: Option<(View, f32, u8)>,
    painted_at: Option<Instant>,
    /// The generation of the Lua mods' pages the menu was made from.
    /// The mods' and the Together page's.
    mods_seen: (u64, u64),
}

impl App {
    pub fn new(source: Box<dyn FontSource + Send>) -> App {
        App {
            mods_seen: (crate::mods::generation(), crate::together::generation()),
            menu: {
                let mut menu = Menu::new(pages_with_mods(), VISIBLE);
                for (page, find) in crate::tree::SEARCHES {
                    menu.add_search(page, find);
                }
                for (page, make, empty) in crate::tree::LISTS {
                    menu.add_list(page, make, empty);
                }
                menu
            },
            backend: Leonida::new(Box::new(Player)),
            fonts: None,
            source,
            last: None,
            painted_at: None,
        }
    }

    /// Takes in the Lua mods' pages, and the Together page's line, if they changed; whether they did.
    pub fn refresh_mods(&mut self) -> bool {
        let now = (crate::mods::generation(), crate::together::generation());
        if now == self.mods_seen {
            return false;
        }
        self.mods_seen = now;
        self.menu.replace_pages(pages_with_mods(), MODS + 1);
        true
    }

    /// Applies `input`; whether something changed.
    pub fn handle(&mut self, input: Input) -> bool {
        self.menu.handle(input, &mut self.backend)
    }

    /// A new picture if the view or the scale changed since the last.
    pub fn repaint(&mut self, scale: f32) -> Option<Layers> {
        if let Some((line, warns)) = knobs::told() {
            self.menu.tell(line, warns);
        }
        let view = crate::i18n_trainer::view(self.menu.view(&self.backend));
        // (Painted beside the page: `crate::paint`.)
        let key = crate::input::toggle_key();
        if self
            .last
            .as_ref()
            .is_some_and(|(v, s, k)| *v == view && *s == scale && *k == key)
        {
            return None;
        }
        if self.fonts.as_ref().is_none_or(|f| f.scale != scale) {
            self.fonts = Some(Fonts::new(&*self.source, scale));
        }
        let fonts = self.fonts.as_mut()?;
        let hints = crate::paint::HINTS.map(crate::i18n_trainer::tr);
        let mut texts = vec![view.caption.as_str(), view.footer.as_str()];
        texts.extend(view.query.as_deref());
        texts.extend(view.path.iter().map(String::as_str));
        texts.extend(hints.iter().map(String::as_str));
        for row in &view.rows {
            texts.push(&row.label);
            if let crate::model::Right::Value(value) = &row.right {
                texts.push(value);
            }
        }
        fonts.learn(&*self.source, texts);
        let layers = paint(&view, fonts);
        self.last = Some((view, scale, key));
        self.painted_at = Some(Instant::now());
        Some(layers)
    }
}

/// The trainer's fonts: the F1 menu's, the built-in face with the system's for what it lacks (elsewhere the dot font's).
fn menu_fonts() -> Box<dyn FontSource + Send> {
    #[cfg(windows)]
    let system = crate::gdi::GdiSmooth;
    #[cfg(not(windows))]
    let system = crate::font::Dots;
    Box::new(crate::embedded::Embedded::new(system))
}

/// The system's fonts where there are, else the dot font.
pub fn system_fonts() -> Box<dyn FontSource + Send> {
    #[cfg(windows)]
    return Box::new(crate::gdi::Gdi);
    #[cfg(not(windows))]
    Box::new(crate::font::Dots)
}

/// A picture of the menu after `inputs` (it is opened first), at `scale`:
/// for previews.
pub fn preview(inputs: &[Input], scale: f32) -> Layers {
    preview_typed(inputs, "", scale)
}

/// As [`preview`], with `typed` typed after the inputs (on the search page).
pub fn preview_typed(inputs: &[Input], typed: &str, scale: f32) -> Layers {
    let mut app = App::new(menu_fonts());
    app.handle(Input::Toggle);
    for &i in inputs {
        app.handle(i);
    }
    for c in typed.chars() {
        app.menu.type_char(c);
    }
    app.repaint(scale).expect("a first picture")
}

/// The thread: samples, moves, paints.
#[cfg(windows)]
fn run() {
    let mut app = App::new(menu_fonts());
    if opens_at_start(std::env::var_os("LEONIDA_MENU_OPEN").as_deref()) {
        app.handle(Input::Toggle);
    }
    let mut keys = Keys::default();
    let mut typed = crate::input::Typed::default();
    let mut withheld = Withheld::default();
    let mut window_keys = WindowKeys::default();
    let mut pads = crate::poll::Pads::default();
    let mut version = 0u64;
    let mut pad_kept = 0u16;
    let mut pad_seen = pad_toggles();
    let mut settle = Settle::default();
    loop {
        let now = Instant::now();
        // The settings' `trainer` option turned off in F1: the menu closes
        // and no press is acted on ([`apply`]) until it is on again.
        let on = enabled();
        // The keyboard is read with one of our windows in front. While
        // something else of ours has the input (the F1 settings menu), the
        // presses are still followed but none is acted on, nor any until
        // all are let go of after it closed ([`Settle`]).
        let away = knobs::keyboard_elsewhere();
        let focused = crate::poll::focused() && !away;
        // Every pad the runtime reads; XInput's alone until it has read them.
        let pad = host_pad_buttons().unwrap_or_else(|| pads.buttons());
        let held = if crate::poll::focused() {
            let f4 = window_keys.leaves_f4(crate::poll::down(VK_F4), crate::poll::down(VK_MENU));
            Held::of_keys(crate::poll::held_keys().filter(|&vk| vk != VK_F4 || f4))
        } else {
            Held::default()
        };
        let held = held.union(Held::of_pad(pad));
        let acts = settle.acts(away || !on, held);
        let mut changed = apply(&mut app, on, acts, keys.step(held, now));
        // The pad's chord: the runtime asks only with F1 closed and has kept
        // Menu from the title already, so it is not held back here while
        // what F1 left down is let go ([`Settle`]).
        if pad_asked(&mut pad_seen) {
            changed |= apply(&mut app, on, true, [Input::Toggle]);
        }
        // Letters, digits and space typed on the search page: each press once, while the window is ours.
        let typing = focused && acts && app.menu.typing();
        for vk in typed.step(typing, crate::poll::down) {
            if let Some(c) = crate::input::typed(vk) {
                changed |= app.menu.type_char(c);
            }
        }
        TYPING.store(app.menu.typing() || typed.any_held(), Ordering::Relaxed);
        changed |= app.refresh_mods();
        let open = app.menu.is_open();
        // Closed: presents stop drawing at once. Opened: once its picture
        // is painted (below), so no present shows the one from last time.
        if !open && is_open() {
            knobs::set_work(knobs::DRAW, false);
        }
        let mask = withheld.update(open, |vk| focused && crate::poll::down(vk));
        WITHHELD_KEYS.store(mask, Ordering::Relaxed);
        // Closed: a button still held from the menu stays kept from the
        // title until let go, or the title would see it as a new press.
        pad_kept = kept_pad(open, pad_kept, pad);
        WITHHELD_PAD.store(pad_kept, Ordering::Relaxed);
        if open {
            // Things change behind the menu too (F3, a screenshot saved):
            // looked at twice a second.
            let stale = app
                .painted_at
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(500));
            if changed
                || stale
                || app
                    .last
                    .as_ref()
                    .is_some_and(|(_, s, _)| *s != scale_for(HEIGHT.load(Ordering::Relaxed)))
            {
                if let Some(layers) = app.repaint(scale_for(HEIGHT.load(Ordering::Relaxed))) {
                    version += 1;
                    *PAINTED.lock().unwrap_or_else(|e| e.into_inner()) =
                        (version, Some(Arc::new(layers)));
                } else {
                    app.painted_at = Some(Instant::now());
                }
            }
            if !is_open() {
                knobs::set_work(knobs::DRAW, true);
            }
        }
        std::thread::sleep(Duration::from_millis(if open { 8 } else { 16 }));
    }
}

/// One sample's presses applied to the menu: none unless `acts`
/// ([`Settle`]), and the menu closed while it is off (`on`: [`enabled`]);
/// whether something changed.
fn apply(app: &mut App, on: bool, acts: bool, inputs: impl IntoIterator<Item = Input>) -> bool {
    let mut changed = false;
    for input in inputs {
        if acts && on {
            changed |= app.handle(input);
        }
    }
    if !on && app.menu.is_open() {
        changed |= app.handle(Input::Toggle);
    }
    changed
}

/// Whether the trainer acts on what is pressed: not while the F1 settings
/// menu has the input, and after it closed not until every key and button
/// is let go of. The press that closed F1 (B, Backspace, View + Menu) is
/// read on its own thread and may reach this one's next sample with F1
/// already gone; held on, it would also repeat here.
#[derive(Default)]
struct Settle {
    settling: bool,
}

impl Settle {
    fn acts(&mut self, away: bool, held: Held) -> bool {
        if away {
            self.settling = true;
            return false;
        }
        if self.settling && held != Held::default() {
            return false;
        }
        self.settling = false;
        true
    }
}

/// The pad buttons kept from the title: the menu's while it is open, then
/// those still held from it until let go.
fn kept_pad(open: bool, kept: u16, held: u16) -> u16 {
    if open {
        crate::input::PAD_MENU
    } else {
        kept & held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_acted_on_while_f1_has_the_input_nor_until_all_is_let_go() {
        let mut settle = Settle::default();
        let back = Held::of_pad(crate::input::PAD_B);
        assert!(settle.acts(false, back), "no F1: the trainer acts");
        assert!(!settle.acts(true, Held::default()), "F1 open");
        // F1 closed on B, still held when this thread looks: not a press here.
        assert!(!settle.acts(false, back));
        assert!(!settle.acts(false, back), "held on: no repeat either");
        assert!(
            settle.acts(false, Held::default()),
            "let go: the trainer acts again"
        );
        assert!(settle.acts(false, back), "a new press counts");
    }

    #[test]
    fn a_button_held_from_the_menu_is_kept_from_the_title_until_let_go() {
        use crate::input::PAD_MENU;
        let a = PAD_MENU & PAD_MENU.wrapping_neg(); // the lowest of the menu's buttons
        let kept = kept_pad(true, 0, a);
        assert_eq!(kept, PAD_MENU, "open: all the menu's buttons");
        let kept = kept_pad(false, kept, a);
        assert_eq!(kept, a, "closed, still held: kept");
        assert_eq!(
            kept_pad(false, kept, a | 0x8000),
            a,
            "a button pressed after closing reaches the title"
        );
        assert_eq!(kept_pad(false, kept, 0), 0, "let go: no longer kept");
    }

    #[test]
    fn the_keys_and_buttons_the_open_menu_reads_are_kept_from_the_title() {
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Every key the menu reads, withheld as an open menu withholds them.
        WITHHELD_KEYS.store(u16::MAX, Ordering::Relaxed);
        WITHHELD_PAD.store(crate::input::PAD_MENU, Ordering::Relaxed);
        let up = 0x26;
        assert!(withheld_key(up), "the arrows go to the menu");
        assert!(
            !withheld_key(b'W'),
            "a key the menu does not read goes to the title"
        );
        assert_eq!(
            withheld_pad() & crate::input::PAD_MENU,
            crate::input::PAD_MENU
        );
        WITHHELD_KEYS.store(0, Ordering::Relaxed);
        WITHHELD_PAD.store(0, Ordering::Relaxed);
        assert!(!withheld_key(up), "closed: nothing is kept");
        assert_eq!(withheld_pad() & crate::input::PAD_MENU, 0);
    }

    #[test]
    fn a_preview_is_painted_and_repaints_only_on_change() {
        let _one = crate::i18n::ONE_LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = App::new(Box::new(crate::font::Dots));
        app.handle(Input::Toggle);
        assert!(app.repaint(1.0).is_some());
        assert!(app.repaint(1.0).is_none());
        app.handle(Input::Down);
        let l = app.repaint(1.0).unwrap();
        assert_eq!((l.highlight, l.rows), (1, VISIBLE));
        assert!(app.repaint(1.5).is_some(), "a new scale paints again");
    }

    #[test]
    fn only_one_asks_for_the_menu_open_at_start() {
        use std::ffi::OsStr;
        assert!(opens_at_start(Some(OsStr::new("1"))));
        assert!(!opens_at_start(Some(OsStr::new("0"))));
        assert!(!opens_at_start(Some(OsStr::new(""))));
        assert!(!opens_at_start(None));
        // What the thread does then: the first page, open, painted.
        let mut app = App::new(Box::new(crate::font::Dots));
        app.handle(Input::Toggle);
        assert!(app.menu.is_open() && app.menu.depth() == 0);
        assert_eq!(app.repaint(1.0).map(|l| l.page), Some(0));
    }

    #[test]
    fn the_trainer_is_off_unless_its_option_or_the_environment_turns_it_on() {
        use std::ffi::OsStr;
        let v = |t: &'static str| Some(OsStr::new(t));
        // Nothing in the environment: the option decides, off by default.
        assert_eq!(forced_by(None, None), None);
        assert!(!on_with(None, false), "off by default");
        assert!(on_with(None, true), "the option turned on");
        // `LEONIDA_MENU=0` is a hard stop, over the option and the test's open menu.
        assert_eq!(forced_by(v("0"), None), Some(false));
        assert_eq!(forced_by(v("off"), v("1")), Some(false));
        assert!(!on_with(forced_by(v("0"), None), true));
        // `LEONIDA_MENU=1` and `LEONIDA_MENU_OPEN=1` turn it on with the option off.
        assert_eq!(forced_by(v("1"), None), Some(true));
        assert_eq!(forced_by(v("ON"), None), Some(true));
        assert_eq!(forced_by(None, v("1")), Some(true));
        assert!(on_with(forced_by(None, v("1")), false));
        // Anything else fixes nothing.
        assert_eq!(forced_by(v(""), v("0")), None);
        // As the settings give it, when the environment fixes nothing.
        let env_free = ["LEONIDA_MENU", "LEONIDA_MENU_OPEN"]
            .iter()
            .all(|k| std::env::var_os(k).is_none());
        if env_free {
            let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            assert!(!enabled(), "the option's default: off");
            set_trainer(true);
            assert!(enabled(), "turned on in F1: on at once");
            set_trainer(false);
            assert!(!enabled(), "turned off again");
        }
    }

    /// The menu's thread, as `run` samples the keys and the pads.
    struct Thread {
        app: App,
        keys: Keys,
        settle: Settle,
        t0: Instant,
    }

    impl Thread {
        fn new() -> Thread {
            Thread {
                app: App::new(Box::new(crate::font::Dots)),
                keys: Keys::default(),
                settle: Settle::default(),
                t0: Instant::now(),
            }
        }

        /// One sample of `held` at `ms`, the trainer `on` or not.
        fn sample(&mut self, on: bool, held: Held, ms: u64) {
            let acts = self.settle.acts(!on, held);
            let now = self.t0 + Duration::from_millis(ms);
            apply(&mut self.app, on, acts, self.keys.step(held, now));
        }

        /// A sample at `ms` of `held`, with the pad's chord told by the
        /// runtime, as `run` acts on it.
        fn pad_chord(&mut self, on: bool, held: Held, ms: u64) {
            self.sample(on, held, ms);
            apply(&mut self.app, on, true, [Input::Toggle]);
        }
    }

    #[test]
    fn f4_opens_nothing_while_the_trainer_is_off_and_opens_it_once_on() {
        let f4 = Held::of_keys([crate::input::VK_F4]);
        let none = Held::default();
        // Off: F4 pressed and let go, and the pad's chord: nothing opens.
        let mut t = Thread::new();
        for (held, ms) in [(f4, 0), (none, 100)] {
            t.sample(false, held, ms);
        }
        t.pad_chord(false, none, 200);
        assert!(!t.app.menu.is_open(), "off: F4 opens nothing");
        // Turned on in F1 while the game runs: the next F4 opens it.
        t.sample(true, none, 400);
        t.sample(true, f4, 500);
        assert!(t.app.menu.is_open(), "on: F4 opens the menu");
        // The pad's chord, as the runtime tells it, closes it and opens it
        // again; RB with the d-pad (players reported it switches the
        // character in game), and LB + RB + Menu on the pads here, do neither.
        t.sample(true, none, 600);
        t.pad_chord(true, none, 900);
        assert!(!t.app.menu.is_open(), "the pad's chord closes it");
        use crate::input::{PAD_LB, PAD_LEFT, PAD_RB, PAD_RIGHT, PAD_START};
        for (buttons, ms) in [(PAD_RB | PAD_LEFT, 1300), (0, 1400), (PAD_RB | PAD_RIGHT, 1700), (0, 1800), (PAD_LB | PAD_RB | PAD_START, 2100), (0, 2700)] {
            t.sample(true, Held::of_pad(buttons), ms);
        }
        assert!(!t.app.menu.is_open(), "nothing on the pads opens it here");
        t.pad_chord(true, none, 2800);
        assert!(t.app.menu.is_open(), "the pad's chord opens it");
        // Right after F1 closed on B, still held: no press of B acts here
        // until let go, but the pad's chord does (the runtime kept Menu).
        let mut t = Thread::new();
        let back = Held::of_pad(crate::input::PAD_B);
        t.sample(true, none, 0);
        t.settle.acts(true, none); // F1 has the input
        t.pad_chord(true, back, 100);
        assert!(t.app.menu.is_open(), "not lost to the settling");
        // F4 held while it is turned on is no press until let go.
        let mut t = Thread::new();
        t.sample(false, f4, 0);
        t.sample(true, f4, 100);
        assert!(!t.app.menu.is_open(), "held from before: not a press");
        t.sample(true, none, 200);
        t.sample(true, f4, 300);
        assert!(t.app.menu.is_open(), "pressed again: open");
    }

    #[test]
    fn the_pads_asks_are_read_once_and_merge_between_samples() {
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut seen = pad_toggles();
        assert!(!pad_asked(&mut seen));
        pad_toggle();
        assert!(pad_asked(&mut seen), "asked");
        assert!(!pad_asked(&mut seen), "once");
        // Two asks before the thread samples again: one open or close.
        pad_toggle();
        pad_toggle();
        assert!(pad_asked(&mut seen));
        assert!(!pad_asked(&mut seen), "merged into one");
    }

    #[test]
    fn the_menu_moves_with_the_pads_the_runtime_reads() {
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use crate::input::{PAD_A, PAD_DOWN};
        set_host_pad_buttons(PAD_DOWN | PAD_A);
        assert_eq!(host_pad_buttons(), Some(PAD_DOWN | PAD_A));
        let held = Held::of_pad(host_pad_buttons().unwrap());
        assert!(held.has(Input::Down) && held.has(Input::Select));
        set_host_pad_buttons(0);
        assert_eq!(host_pad_buttons(), Some(0), "told: nothing pressed, not XInput's");
    }

    #[test]
    fn the_trainer_turned_off_while_open_closes_it() {
        let mut app = App::new(Box::new(crate::font::Dots));
        app.handle(Input::Toggle);
        assert!(app.menu.is_open());
        assert!(apply(&mut app, false, false, []), "closing it is a change");
        assert!(!app.menu.is_open(), "off: the menu closes");
        let again = apply(&mut app, false, true, [Input::Toggle]);
        assert!(!again, "and stays closed");
        assert!(!app.menu.is_open());
    }

    #[test]
    fn scale_follows_the_picture() {
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        knobs::MENU_SCALE.set(1.0);
        assert_eq!(scale_for(2160), 2.0);
        assert_eq!(scale_for(1080), 1.0);
    }
}
