//! Process-wide state the implementations need.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

static MAIN_IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);

/// Records where the title's main image is mapped. The title expects
/// `GetModuleHandle(NULL)` and friends to return this, not our own exe.
pub fn set_main_image(base: usize) {
    MAIN_IMAGE_BASE.store(base, Ordering::Release);
}

pub fn main_image() -> Option<usize> {
    match MAIN_IMAGE_BASE.load(Ordering::Acquire) {
        0 => None,
        base => Some(base),
    }
}

/// The `SizeOfImage` of the image mapped at `base`.
pub(crate) fn image_size(base: usize) -> usize {
    // SAFETY: a mapped image keeps its headers: `e_lfanew` at 0x3c, and the
    // 64-bit optional header's `SizeOfImage` at NT headers + 0x50.
    unsafe {
        let nt = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
        ((nt + 0x50) as *const u32).read_unaligned() as usize
    }
}

/// Original file of each title image we mapped, by base address.
static IMAGE_PATHS: Mutex<Vec<(usize, PathBuf)>> = Mutex::new(Vec::new());

/// Records the file a title image was mapped from: the title asks for its
/// own path (`GetModuleFileName`) to find its data, and must not get our
/// cache copy.
pub fn set_image_path(base: usize, path: &Path) {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths.retain(|(b, _)| *b != base);
    paths.push((base, path));
}

/// Forgets a title image that was unmapped again.
pub fn forget_image(base: usize) {
    let mut paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths.retain(|(b, _)| *b != base);
}

pub fn image_path(base: usize) -> Option<PathBuf> {
    let paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths
        .iter()
        .find(|(b, _)| *b == base)
        .map(|(_, p)| p.clone())
}

/// The title image whose original file is called `file` (any case).
pub fn image_named(file: &str) -> Option<usize> {
    let paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths
        .iter()
        .find(|(_, p)| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(file)))
        .map(|(b, _)| *b)
}

/// Maps a title DLL the title loads itself (`LoadLibrary`) and returns its
/// base; `Ok(None)` if `file` is not one of the title's DLLs.
pub type TitleDllLoader = Box<dyn Fn(&str) -> Result<Option<usize>, String> + Send + Sync>;

static TITLE_DLL_LOADER: std::sync::OnceLock<TitleDllLoader> = std::sync::OnceLock::new();

/// Set once, by whoever mapped the title (it knows the folders and the
/// resolver); later calls are ignored.
pub fn set_title_dll_loader(loader: TitleDllLoader) {
    let _ = TITLE_DLL_LOADER.set(loader);
}

pub fn load_title_dll(file: &str) -> Result<Option<usize>, String> {
    TITLE_DLL_LOADER.get().map_or(Ok(None), |load| load(file))
}

/// What the title's manifest (`MicrosoftGame.config` beside its executable)
/// says about it, and where its persistent local storage lives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Title {
    pub id: u32,
    /// The store's product id (empty if the manifest has none).
    pub store_id: String,
    /// Persistent local storage: our folder for it and the title's quota.
    /// Game saves live beside it ([`Title::saves`]).
    pub storage: PathBuf,
    pub storage_bytes: u64,
}

impl Title {
    /// Id, store id and storage quota from the manifest (zero or empty
    /// where it has none); the storage folder is left for the caller.
    pub fn from_manifest(text: &str) -> Title {
        let elements = elements(text);
        let get = |path: &str| {
            elements
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, text)| text.as_str())
        };
        let id = get("Game/TitleId").and_then(|v| u32::from_str_radix(v, 16).ok());
        let storage_mb = get("Game/PersistentLocalStorage/SizeMB").and_then(|v| v.parse().ok());
        Title {
            id: id.unwrap_or(0),
            store_id: get("Game/StoreId").unwrap_or_default().to_owned(),
            storage: PathBuf::new(),
            storage_bytes: storage_mb.unwrap_or(0) << 20,
        }
    }

    /// The title in the folder `dir`, from its manifest. Where that is
    /// missing or gives no title id or no storage quota, the title's own
    /// stand in, with a warning: with id 0 and no storage the title can
    /// neither read nor make its cache's configuration, and stops at its
    /// start (its `int3` at +0x2237178).
    /// Adapted from a GPL-3.0-or-later port (docs/credits.md).
    pub fn beside(dir: &std::path::Path) -> Title {
        let path = dir.join("MicrosoftGame.config");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let (title, stood_in) = Title::from_manifest(&text).with_its_own();
        if stood_in {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                tracing::warn!(
                    path = %path.display(),
                    found = !text.is_empty(),
                    "MicrosoftGame.config is missing beside the game, or has no title id or storage size: the title's \
                     own stand in (the file belongs in the game's folder)"
                );
            });
        }
        title
    }

    /// The title's own id and storage quota for those it has none of, and
    /// whether any was missing.
    fn with_its_own(mut self) -> (Title, bool) {
        const ID: u32 = 0x7952_987A;
        const STORAGE_BYTES: u64 = 2048 << 20;
        let missing = self.id == 0 || self.storage_bytes == 0;
        if self.id == 0 {
            self.id = ID;
        }
        if self.storage_bytes == 0 {
            self.storage_bytes = STORAGE_BYTES;
        }
        (self, missing)
    }

    /// Where game saves live: next to persistent local storage, under the
    /// data directory, never the cache.
    pub fn saves(&self) -> PathBuf {
        self.storage.with_file_name("saves")
    }

    /// The layer's settings file for the title (`crate::settings`): beside
    /// the saves.
    pub fn settings_file(&self) -> PathBuf {
        self.storage.with_file_name("settings.ini")
    }

    /// Where the game window was last (`leonida_gpu::windowplace`): beside
    /// the settings.
    pub fn window_file(&self) -> PathBuf {
        self.storage.with_file_name("game-window.txt")
    }
}

/// The package's version in a manifest's `text`: the `Version` of its `Identity`.
pub fn manifest_version(text: &str) -> Option<String> {
    let identity = text.split_once("<Identity")?.1.split_once('>')?.0;
    let at = identity.match_indices("Version").find(|(at, _)| identity[..*at].ends_with(char::is_whitespace))?.0;
    let value = identity[at + "Version".len()..].trim_start().strip_prefix('=')?.trim_start();
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let version = value[1..].split_once(quote)?.0.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

/// Each element of an XML text as its path from the root (`Game/TitleId`)
/// and its trimmed text up to the first child, the predefined entities
/// decoded; comments, CDATA sections, declarations and attributes are
/// skipped.
fn elements(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut path: Vec<&str> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        rest = &rest[open..];
        let end = if rest.starts_with("<!--") {
            rest.find("-->").map(|e| e + 3)
        } else if rest.starts_with("<![CDATA[") {
            rest.find("]]>").map(|e| e + 3)
        } else {
            rest.find('>').map(|e| e + 1)
        };
        let Some(end) = end else { break };
        let tag = &rest[1..end - 1];
        rest = &rest[end..];
        if tag.starts_with(['!', '?']) {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            if let Some(at) = path.iter().rposition(|n| *n == name.trim()) {
                path.truncate(at);
            }
            continue;
        }
        let closed = tag.ends_with('/');
        let name = tag
            .trim_end_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("");
        path.push(name);
        let body = rest[..rest.find('<').unwrap_or(rest.len())].trim();
        let body = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")]
            .iter()
            .fold(body.to_owned(), |b, (entity, c)| b.replace(entity, c));
        out.push((path.join("/"), body));
        if closed {
            path.pop();
        }
    }
    out
}

static TITLE: Mutex<Option<Title>> = Mutex::new(None);

pub fn set_title(title: Title) {
    *TITLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(title);
}

/// The running title; the default (id 0, no storage) until set.
pub fn title() -> Title {
    TITLE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

/// Has Windows run the process at full speed for the whole run, whatever window is in front
/// (`LEONIDA_FULL_SPEED=0` leaves that to Windows). Windows 11 may give a program whose window is not in front, or that
/// has none (the shaders' preparation, its processes), a slower clock or the efficiency cores alone, on battery most of
/// all. From other ports, see docs/credits.md.
pub fn keep_full_speed() {
    if !leonida_core::switch::on_by_default("LEONIDA_FULL_SPEED") {
        return;
    }
    if !not_throttled(windows_sys::Win32::System::Threading::PROCESS_POWER_THROTTLING_EXECUTION_SPEED) {
        tracing::debug!(error = %std::io::Error::last_os_error(), "process: Windows may slow it down behind another window");
    }
}

/// Gives the process the console's millisecond timers. Titles pace
/// themselves with short waits (the title's audio mixer sleeps
/// about 4 ms per 5.3 ms block) and cannot tune the timer on the console;
/// a desktop process waits in 15.6 ms ticks unless it asks for finer ones,
/// and Windows 11 drops that request while the window is hidden unless the
/// process opts out. Process-wide, for the whole run.
pub fn use_console_timers() {
    use windows_sys::Win32::Media::timeBeginPeriod;
    // (Windows 10 refuses this one, and drops no request.)
    not_throttled(windows_sys::Win32::System::Threading::PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION);
    // SAFETY: a plain process setting.
    unsafe { timeBeginPeriod(1) };
}

/// Opts the process out of one more kind of power throttling; false, and nothing changed, where Windows refuses. Each call
/// says all the kinds there are: one it does not name is Windows' again. And one Windows does not know has it refuse the
/// whole call, so a kind that was refused is not named again.
fn not_throttled(kind: u32) -> bool {
    static TAKEN: std::sync::Mutex<u32> = std::sync::Mutex::new(0);
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
        SetProcessInformation,
    };
    let mut taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: *taken | kind,
        StateMask: 0,
    };
    // SAFETY: a plain setting of this process; `state` outlives the call.
    let done = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        ) != 0
    };
    if done {
        *taken = state.ControlMask;
    }
    done
}

#[cfg(test)]
#[test]
fn full_speed_and_fine_timers_are_asked_for_together() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessInformation, PROCESS_POWER_THROTTLING_EXECUTION_SPEED as SPEED,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION as TIMERS, PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
    };
    let now = || {
        let mut state = PROCESS_POWER_THROTTLING_STATE { Version: 1, ControlMask: 0, StateMask: 0 };
        // SAFETY: a plain query of this process into a value of the size given.
        let got = unsafe {
            GetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw mut state).cast(), size_of_val(&state) as u32)
        };
        (got != 0).then_some((state.ControlMask, state.StateMask))
    };
    let speed = not_throttled(SPEED);
    let timers = not_throttled(TIMERS);
    // (A kind this Windows does not know, 1 << 30, is refused and takes nothing away.)
    assert!(!not_throttled(1 << 30));
    let kinds = if speed { SPEED } else { 0 } | if timers { TIMERS } else { 0 };
    println!("asked: speed {speed}, timers {timers}; Windows says {:?}", now());
    if let Some(now) = now() {
        assert_eq!(now, (kinds, 0));
    }
}

#[cfg(test)]
mod title_tests {
    use super::Title;

    const WHOLE: &str = "<Game><TitleId>1234ABCD</TitleId><PersistentLocalStorage><SizeMB>64</SizeMB>\
                         </PersistentLocalStorage></Game>";

    #[test]
    fn a_whole_manifest_is_taken_as_it_is() {
        let (title, stood_in) = Title::from_manifest(WHOLE).with_its_own();
        assert_eq!((title.id, title.storage_bytes, stood_in), (0x1234_ABCD, 64 << 20, false));
    }

    #[test]
    fn the_packages_version_is_its_identitys() {
        let of = |identity: &str| super::manifest_version(&format!("<Game configVersion=\"1\">{identity}</Game>"));
        let whole = "<Identity Name=\"A.B\" Publisher=\"CN=C, O=D\" Version=\"1.0.2.1\"/>";
        assert_eq!(of(whole).as_deref(), Some("1.0.2.1"));
        assert_eq!(of("<Identity\r\n  Version = '1.0.3.0'\r\n  Name='A'>").as_deref(), Some("1.0.3.0"));
        for none in ["", "<Identity Name=\"A\"/>", "<Identity Version=\"\"/>", "<Identity MinVersion=\"3\"/>", "<Identity Version=\"1"] {
            assert_eq!(of(none), None, "{none}");
        }
    }

    #[test]
    fn what_a_manifest_lacks_is_the_titles_own() {
        let (none, stood_in) = Title::from_manifest("").with_its_own();
        assert_eq!((none.id, none.storage_bytes, stood_in), (0x7952_987A, 2048 << 20, true));
        // An id without a quota keeps its id: the saves stay in its folder.
        let (id, stood_in) = Title::from_manifest("<Game><TitleId>1234ABCD</TitleId></Game>").with_its_own();
        assert_eq!((id.id, id.storage_bytes, stood_in), (0x1234_ABCD, 2048 << 20, true));
    }

    #[test]
    fn a_folder_without_a_manifest_has_the_titles_own_id() {
        let dir = std::env::temp_dir().join(format!("leonida-no-manifest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Title::beside(&dir).id, 0x7952_987A);
        std::fs::write(dir.join("MicrosoftGame.config"), WHOLE).unwrap();
        assert_eq!(Title::beside(&dir).id, 0x1234_ABCD);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
