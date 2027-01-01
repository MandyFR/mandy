//! The mods' runtime: the mods, each in a Lua state of its own, and the
//! passes that call their handlers. It runs on one thread and knows the host
//! only through [`Platform`], so the tests drive it without a title.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use leonida_menu::model::Value as MenuValue;
use leonida_menu::mods::{ModItem, ModKind, ModPage};
use leonida_menu::overlay::Cmd;
use mlua::{Function, IntoLuaMulti, Lua, MultiValue};

use crate::api;
use crate::files::{BUILT_IN, Files};
use crate::keys;
use crate::manifest::{self, Manifest};
use crate::platform::Platform;
use crate::sandbox::{self, Budget, Guard};

/// Handlers one mod may have in all.
pub const MAX_HANDLERS: usize = 64;
/// Items and pages one mod may add are limited by the menu (`leonida_menu::mods`).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Frame,
    Key,
    MenuOpen,
}

impl Event {
    pub fn parse(name: &str) -> Option<Event> {
        match name {
            "frame" => Some(Event::Frame),
            "key" => Some(Event::Key),
            "menu_open" => Some(Event::MenuOpen),
            _ => None,
        }
    }
}

pub struct Handler {
    pub mod_idx: usize,
    pub event: Event,
    pub function: Function,
}

/// A mod, as loaded.
pub struct ModState {
    pub name: String,
    /// Why it is off, once it is.
    pub error: Option<String>,
}

pub struct ItemDef {
    pub label: String,
    pub help: String,
    pub kind: ModKind,
    pub callback: Option<Function>,
}

pub struct PageDef {
    /// Never reused: what a page object in a mod holds on to.
    pub uid: u64,
    pub mod_idx: usize,
    pub title: String,
    pub items: Vec<ItemDef>,
}

/// What the API's functions and the passes share.
pub struct Shared {
    pub platform: Rc<dyn Platform>,
    pub mods: Vec<ModState>,
    pub handlers: Vec<Handler>,
    /// What is drawn this pass.
    pub draw: Vec<Cmd>,
    /// The points of its shapes.
    pub points: usize,
    pub pages: Vec<PageDef>,
    pub next_page: u64,
    pub pages_dirty: bool,
    /// The keys each mod holds for the title.
    pub held: Vec<Vec<u8>>,
    pub held_dirty: bool,
    /// The mod that pushes the right stick (`leonida.look`), while it does.
    pub looking: Option<usize>,
    pub frame: u64,
    pub started: Instant,
    pub guard: Guard,
}

/// Lets go of the right stick a script pushed.
fn let_go_of_the_view() {
    if let Some(hook) = leonida_menu::knobs::script() {
        (hook.look)(0.0, 0.0);
    }
}

impl Shared {
    /// Logs a line for a mod.
    pub fn log(&self, idx: usize, line: &str) {
        let name = self.mods.get(idx).map_or("lua", |m| m.name.as_str());
        self.platform.log(name, line);
    }

    /// Switches mod `idx` off: no handlers, no pages, no held keys.
    pub fn disable(&mut self, idx: usize, why: &str) {
        let Some(m) = self.mods.get_mut(idx) else {
            return;
        };
        if m.error.is_some() {
            return;
        }
        m.error = Some(why.to_owned());
        let name = m.name.clone();
        self.platform
            .log(&name, &format!("disabled (the other mods go on): {why}"));
        self.handlers.retain(|h| h.mod_idx != idx);
        let before = self.pages.len();
        self.pages.retain(|p| p.mod_idx != idx);
        self.pages_dirty |= self.pages.len() != before;
        if let Some(held) = self.held.get_mut(idx)
            && !held.is_empty()
        {
            held.clear();
            self.held_dirty = true;
        }
        if self.looking == Some(idx) {
            self.looking = None;
            let_go_of_the_view();
        }
    }

    pub fn active(&self, idx: usize) -> bool {
        self.mods.get(idx).is_some_and(|m| m.error.is_none())
    }
}

/// How the runtime runs.
#[derive(Clone, Copy, Debug, Default)]
pub struct Config {
    pub budget: Budget,
}

pub struct Runtime {
    /// Each loaded mod's state, kept for its handlers and callbacks.
    states: Vec<Lua>,
    guard: Guard,
    shared: Rc<RefCell<Shared>>,
    config: Config,
    platform: Rc<dyn Platform>,
    last_frame: u64,
    last_frame_at: Instant,
    keys_down: [bool; 256],
    menu_was_open: bool,
    drew: bool,
}

/// How a mod stands after loading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    /// `"enabled": false`.
    Off,
    /// Failed: why.
    Failed(String),
}

impl Runtime {
    pub fn new(platform: Rc<dyn Platform>, config: Config) -> Runtime {
        let guard = Guard::default();
        let shared = Rc::new(RefCell::new(Shared {
            platform: platform.clone(),
            mods: Vec::new(),
            handlers: Vec::new(),
            draw: Vec::new(),
            points: 0,
            pages: Vec::new(),
            next_page: 1,
            pages_dirty: false,
            held: Vec::new(),
            looking: None,
            held_dirty: false,
            frame: 0,
            started: Instant::now(),
            guard: guard.clone(),
        }));
        Runtime {
            states: Vec::new(),
            guard,
            shared,
            config,
            platform,
            last_frame: 0,
            last_frame_at: Instant::now(),
            keys_down: [false; 256],
            menu_was_open: false,
            drew: false,
        }
    }

    /// The mods and how each stands.
    pub fn mods(&self) -> Vec<(String, Status)> {
        let s = self.shared.borrow();
        s.mods
            .iter()
            .map(|m| {
                (
                    m.name.clone(),
                    m.error.clone().map_or(Status::Running, Status::Failed),
                )
            })
            .collect()
    }

    /// Loads every enabled Lua mod of `dir`; what was found, by folder.
    pub fn load_dir(&mut self, dir: &Path) -> Vec<(String, Status)> {
        let mut report = Vec::new();
        for folder in manifest::folders(dir) {
            if let Some(entry) = self.load_mod(&folder) {
                report.push(entry);
            }
        }
        self.after_pass(true);
        report
    }

    /// Loads the mods of the executable's own ([`BUILT_IN`]). One of the player's in `dir` with the same name (its
    /// folder's or the one it gives), on or off, stands in its place.
    pub fn load_built_in(&mut self, dir: Option<&Path>) -> Vec<(String, Status)> {
        let mut theirs = Vec::new();
        for folder in dir.map(manifest::folders).unwrap_or_default() {
            let files = Files::Folder(folder);
            theirs.push(files.name().to_lowercase());
            theirs.extend(files.manifest().map(|m| m.name.to_lowercase()));
        }
        let mut report = Vec::new();
        for built_in in &BUILT_IN {
            let files = Files::BuiltIn(built_in);
            let named = files.manifest().map(|m| m.name.to_lowercase());
            if theirs.iter().any(|t| t == built_in.folder || Ok(t) == named.as_ref()) {
                continue;
            }
            report.extend(self.load(&files));
        }
        self.after_pass(true);
        report
    }

    /// Loads one mod folder; `None` for a folder that is not a Lua mod.
    pub fn load_mod(&mut self, folder: &Path) -> Option<(String, Status)> {
        self.load(&Files::Folder(folder.to_path_buf()))
    }

    fn load(&mut self, files: &Files) -> Option<(String, Status)> {
        let folder_name = files.name();
        let manifest = match files.manifest() {
            Ok(m) => m,
            Err(e) => {
                self.platform.log(&folder_name, &format!("not loaded: {e}"));
                return Some((folder_name, Status::Failed(e)));
            }
        };
        let Manifest {
            name,
            enabled,
            script,
            ..
        } = manifest;
        let script = script?;
        if !enabled {
            return Some((name, Status::Off));
        }
        let idx = {
            let mut s = self.shared.borrow_mut();
            s.mods.push(ModState {
                name: name.clone(),
                error: None,
            });
            s.held.push(Vec::new());
            s.mods.len() - 1
        };
        let status = match self.run_script(idx, files, &script) {
            Ok(()) => Status::Running,
            Err(e) => {
                self.shared.borrow_mut().disable(idx, &e);
                Status::Failed(e)
            }
        };
        Some((name, status))
    }

    fn run_script(&mut self, idx: usize, files: &Files, script: &str) -> Result<(), String> {
        let code = files.script(script)?;
        let lua =
            sandbox::new_lua(&self.guard).map_err(|e| format!("cannot set the mod up: {e}"))?;
        let env = api::build_env(&lua, &self.guard, &self.shared, idx, files)
            .map_err(|e| format!("cannot set the mod up: {e}"))?;
        let function = lua
            .load(code)
            .set_name(format!("={}/{script}", files.name()))
            .set_mode(mlua::prelude::LuaChunkMode::Text)
            .set_environment(env)
            .into_function()
            .map_err(|e| e.to_string())?;
        self.guard
            .run(self.config.budget.load, || function.call::<()>(()))
            .map_err(|e| e.to_string())?;
        // Kept only for a mod that loaded: a failed one's state (and its
        // memory) goes now, and the handles it left behind go with `disable`.
        self.states.push(lua);
        Ok(())
    }

    /// Calls `function` for mod `idx` with `args`, within the call budget; an
    /// error switches the mod off.
    fn call(&self, idx: usize, function: &Function, args: impl IntoLuaMulti) {
        if !self.shared.borrow().active(idx) {
            return;
        }
        let called = self.guard.run(self.config.budget.call, || {
            function.call::<MultiValue>(args)
        });
        if let Err(e) = called {
            self.shared.borrow_mut().disable(idx, &e.to_string());
        }
    }

    fn handlers(&self, event: Event) -> Vec<(usize, Function)> {
        self.shared
            .borrow()
            .handlers
            .iter()
            .filter(|h| h.event == event)
            .map(|h| (h.mod_idx, h.function.clone()))
            .collect()
    }

    /// One pass of the mods' thread: what the menu did, keys, the menu
    /// opening, and, when presents have passed, the frame handlers; then what
    /// they drew and added is handed to the host. `frame` counts presents.
    pub fn pass(&mut self, frame: u64, now: Instant) {
        self.platform.refresh_input();
        {
            let mut s = self.shared.borrow_mut();
            s.draw.clear();
            s.points = 0;
            s.frame = frame;
        }
        let key_handlers = self.handlers(Event::Key);
        if !key_handlers.is_empty() {
            for vk in keys::watched() {
                let down = self.platform.key_down(vk);
                if down != std::mem::replace(&mut self.keys_down[usize::from(vk)], down) {
                    let name = keys::name(vk);
                    for (idx, f) in &key_handlers {
                        self.call(*idx, f, (name.clone(), down));
                    }
                }
            }
        }
        let open_handlers = self.handlers(Event::MenuOpen);
        if !open_handlers.is_empty() {
            let open = self.platform.menu_open();
            if open && !self.menu_was_open {
                for (idx, f) in &open_handlers {
                    self.call(*idx, f, ());
                }
            }
            self.menu_was_open = open;
        }
        // Named by page before any of them runs: a mod that fails on the
        // first leaves the pages (and their numbers) of the others behind.
        let events: Vec<_> = {
            let s = self.shared.borrow();
            self.platform
                .menu_events()
                .into_iter()
                .filter_map(|e| Some((s.pages.get(e.page)?.uid, e.item, e.value)))
                .collect()
        };
        for (uid, item, value) in events {
            self.menu_event(uid, item, value);
        }
        // A pass with no new present runs no frame handler: what the last one drew stays on the screen (the
        // thread passes every 16 ms; under 60 frames a second most passes are of this kind, and handing the
        // host an empty list for each made every mod's drawing flicker).
        let presented = frame != self.last_frame;
        if presented {
            let dt = now
                .saturating_duration_since(self.last_frame_at)
                .as_secs_f64();
            self.last_frame = frame;
            self.last_frame_at = now;
            for (idx, f) in self.handlers(Event::Frame) {
                self.call(idx, &f, dt);
            }
        }
        self.after_pass(presented);
    }

    fn menu_event(&mut self, uid: u64, item: usize, value: MenuValue) {
        let (callback, owner) = {
            let mut s = self.shared.borrow_mut();
            let Some(page) = s.pages.iter_mut().find(|p| p.uid == uid) else {
                return;
            };
            let owner = page.mod_idx;
            let Some(item) = page.items.get_mut(item) else {
                return;
            };
            match (&mut item.kind, value) {
                (ModKind::Toggle(on), MenuValue::Bool(v)) => *on = v,
                (ModKind::Number { value, .. }, MenuValue::Number(v)) => *value = v,
                (ModKind::Choice { options, index }, MenuValue::Index(v)) => {
                    // A name the choice does not have: no callback with it either.
                    if v >= options.len() {
                        return;
                    }
                    *index = v
                }
                _ => {}
            }
            (item.callback.clone(), owner)
        };
        let Some(function) = callback else { return };
        match value {
            MenuValue::Bool(v) => self.call(owner, &function, v),
            MenuValue::Number(v) => self.call(owner, &function, v),
            MenuValue::Index(v) => self.call(owner, &function, v as i64 + 1),
            _ => self.call(owner, &function, ()),
        }
    }

    /// Hands the host what a pass produced.
    fn after_pass(&mut self, presented: bool) {
        let (draw, pages, held) = {
            let mut s = self.shared.borrow_mut();
            let draw = if !presented {
                // Nothing a key or menu handler drew outlives this pass either: only frame handlers draw.
                s.draw.clear();
                s.points = 0;
                None
            } else if s.draw.is_empty() && !self.drew {
                None
            } else {
                Some(std::mem::take(&mut s.draw))
            };
            let pages = std::mem::take(&mut s.pages_dirty).then(|| {
                s.pages
                    .iter()
                    .map(|p| ModPage {
                        title: p.title.clone(),
                        items: p
                            .items
                            .iter()
                            .map(|i| ModItem {
                                label: i.label.clone(),
                                help: i.help.clone(),
                                kind: i.kind.clone(),
                            })
                            .collect(),
                    })
                    .collect::<Vec<_>>()
            });
            let held = std::mem::take(&mut s.held_dirty).then(|| {
                let mut all: Vec<u8> = s.held.iter().flatten().copied().collect();
                all.sort_unstable();
                all.dedup();
                all
            });
            (draw, pages, held)
        };
        if let Some(draw) = draw {
            self.drew = !draw.is_empty();
            self.platform.publish_overlay(&draw);
        }
        if let Some(pages) = pages {
            self.platform.set_menu_pages(pages);
        }
        if let Some(held) = held {
            self.platform.inject_keys(&held);
        }
    }

    /// Whether any mod listens for `event` (the thread polls what is listened to).
    pub fn listens(&self) -> bool {
        !self.shared.borrow().handlers.is_empty()
    }

    /// Drops everything a mod put out: drawings, pages, held keys.
    pub fn clear_host(&mut self) {
        {
            let mut s = self.shared.borrow_mut();
            s.draw.clear();
            s.points = 0;
            s.pages.clear();
            s.pages_dirty = true;
            s.held.iter_mut().for_each(Vec::clear);
            s.held_dirty = true;
            if s.looking.take().is_some() {
                let_go_of_the_view();
            }
        }
        self.drew = true;
        self.after_pass(true);
    }

    /// The time `leonida.time()` counts from.
    pub fn uptime(&self) -> Duration {
        self.shared.borrow().started.elapsed()
    }

    #[cfg(test)]
    pub(crate) fn shared(&self) -> &Rc<RefCell<Shared>> {
        &self.shared
    }
}
