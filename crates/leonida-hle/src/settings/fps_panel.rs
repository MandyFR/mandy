//! What F3 shows (`leonida_gpu::overlay::perf`), as the player left it: the next start begins with it.
//!
//! It is kept in the menu's own file, not a row of the menu: F3 is its button. `LEONIDA_FPS_PANEL` names the one of a
//! run, over the kept one; F3 still changes it then, for that run alone. Written half a second after the last press, by
//! a thread of its own: the press is taken at a present, which waits for no disk. A file that cannot be written loses
//! the choice and nothing else.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use leonida_gpu::overlay::perf::{self, Size};

/// Its key in the menu's file; nothing where it is as a first start's.
const KEY: &str = "fps_panel";
const SWITCH: &str = "LEONIDA_FPS_PANEL";
/// F3 goes through the sizes one press after the other: the last is written.
const SETTLES: Duration = Duration::from_millis(500);

/// The size this run begins with (none: a first start's), and whether F3's changes are kept.
fn at_start(forced: Option<&str>, kept: Option<&str>) -> (Option<Size>, bool) {
    let forced = forced.map(str::trim).filter(|text| !text.is_empty());
    let named = forced.and_then(Size::from_text);
    if let (Some(text), None) = (forced, named) {
        tracing::warn!("{SWITCH}: `{text}` is not off, small or full; what F3 showed last is used");
    }
    (named.or_else(|| kept.and_then(Size::from_text)), named.is_none())
}

/// The run's first size, from the menu's file beside `settings`.
pub(super) fn begin(settings: &Path) {
    let kept = super::menu_value(settings, KEY);
    let (size, keeps) = at_start(std::env::var(SWITCH).ok().as_deref(), kept.as_deref());
    if let Some(size) = size {
        perf::start_at(size);
    }
    if keeps {
        perf::kept_by(changed);
    }
}

/// The size to write, while a thread is on its way to write it.
static WAITS: Mutex<Option<Size>> = Mutex::new(None);

fn waits() -> std::sync::MutexGuard<'static, Option<Size>> {
    WAITS.lock().unwrap_or_else(|e| e.into_inner())
}

fn changed(size: Size) {
    if waits().replace(size).is_some() {
        return;
    }
    let made = std::thread::Builder::new().name("F3 kept".into()).spawn(|| {
        std::thread::sleep(SETTLES);
        let size = waits().take();
        if let (Some(size), Some(s)) = (size, super::state().as_mut()) {
            keep(s, size);
        }
    });
    if made.is_err() {
        *waits() = None;
    }
}

fn keep(s: &mut super::State, size: Size) {
    super::menu::set_value(s, KEY, (size != Size::Small).then(|| size.text()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_begins_as_the_last_one_was_left_and_a_variable_keeps_nothing() {
        // A first start: the pill, and what F3 does next is kept.
        assert_eq!(at_start(None, None), (None, true));
        assert_eq!(at_start(None, Some("off")), (Some(Size::Off), true));
        assert_eq!(at_start(Some("  "), Some("full")), (Some(Size::Medium), true));
        // The variable's, whatever was kept, and what was kept stays.
        assert_eq!(at_start(Some(" Off "), Some("full")), (Some(Size::Off), false));
        assert_eq!(at_start(Some("small"), Some("full")), (Some(Size::Small), false));
        // A word that is none of them, in the variable or in the file.
        assert_eq!(at_start(Some("big"), Some("full")), (Some(Size::Medium), true));
        assert_eq!(at_start(None, Some("big")), (None, true));
    }

    /// A menu with a folder of its own, taken away with it.
    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new(name: &str) -> (Folder, super::super::State) {
            let dir = std::env::temp_dir().join(format!("leonida-f3-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let mut s = super::super::cards::tests::state(None);
            s.path = dir.join("settings.ini");
            (Folder(dir), s)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_last_press_is_written_beside_what_the_launcher_wrote_meanwhile() {
        let (dir, mut s) = Folder::new("kept");
        let (file, settings) = (dir.0.join("menu_style.ini"), s.path.clone());
        let kept = || super::super::menu_value(&settings, KEY);
        std::fs::write(&file, "see = 30\n").unwrap();
        keep(&mut s, Size::Medium);
        assert_eq!(kept().as_deref(), Some("full"));
        // The launcher changes the window with the game open; F3 again.
        std::fs::write(&file, "see = 30\nfps_panel = full\ndisplay_mode = windowed\n").unwrap();
        keep(&mut s, Size::Off);
        assert_eq!(kept().as_deref(), Some("off"));
        assert_eq!(super::super::menu_value(&s.path, "display_mode").as_deref(), Some("windowed"));
        assert_eq!(super::super::menu_value(&s.path, "see").as_deref(), Some("30"));
        // As a first start's: no line of it.
        keep(&mut s, Size::Small);
        assert_eq!(kept(), None);
    }

    #[test]
    fn a_file_that_cannot_be_written_fails_nothing() {
        let (dir, mut s) = Folder::new("refused");
        // A folder in the place of the file that is written first.
        let new = dir.0.join("menu_style.ini.new");
        std::fs::create_dir(&new).unwrap();
        keep(&mut s, Size::Off);
        assert_eq!(super::super::menu_value(&s.path, KEY), None);
        // It can again: written with the next change of anything.
        std::fs::remove_dir(&new).unwrap();
        super::super::menu::set_see(&mut s, 40);
        assert_eq!(super::super::menu_value(&s.path, KEY).as_deref(), Some("off"));
    }
}
