//! The game's side of the system: what it asked of the console, asked of Windows (docs/PC_SYSTEM.md).
mod absent;
mod aim;
mod alone;
pub mod census;
pub(crate) mod comfort;
pub(crate) mod cores;
pub(crate) mod ending;
pub(crate) mod file_reads;
mod files;
mod heap_check;
mod heap_watch;
mod icon;
mod imports;
mod layouts;
pub(crate) mod memory;
mod movies;
mod network;
pub(crate) mod own;
pub(crate) mod pieces;
mod prepare;
pub mod program;
mod reads;
mod saves;
mod services;
mod skip;
pub(crate) mod stays;
mod store;
mod streamed;
mod streams;
mod tasks;
mod threads;
mod title;
#[cfg(leonida_native_profile_train)]
mod training;
pub(crate) mod trim;
mod user;
pub(crate) mod window;

use std::ffi::{CStr, c_char};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use windows::Win32::Foundation::{E_INVALIDARG, S_OK};
use windows::core::HRESULT;

pub use alone::alone;
pub use ending::{after_the_one_before, end};
pub(crate) use ending::{again, gone, log_beside, lost};
pub(crate) use imports::Ours;
pub(crate) use memory::{Allocate, Free, allocator};
pub use movies::libraries;
pub use prepare::{Prepared, prepare_textures};
pub(crate) use leonida_native_core::patience::Patience;
pub(crate) use saves::{copy_to as copy_saves, free_on_disk, lacking, roomy};
pub(crate) use skip::skip_films;
pub(crate) use threads::{hold_render_threads, somebody_waits};
pub(crate) use title::own_ultimate_edition;
pub use window::Messages;

/// The game as the system knows it.
pub struct Game {
    pub id: u32,
    /// The folder with its files, and the one for what it needs only for a while.
    pub folder: PathBuf,
    pub temporary: PathBuf,
    /// Where textures are kept as they are once unpacked, and how many bytes of them; nothing: they are unpacked each time.
    pub unpacked: Option<(PathBuf, u64)>,
    /// The folders for its saves and for what else it keeps, and how much the latter may hold.
    pub saves: PathBuf,
    pub storage: PathBuf,
    pub storage_bytes: u64,
    /// The machine it takes this one for.
    pub model: &'static str,
    /// Where copies of the libraries go that come with the game.
    pub copies: PathBuf,
    /// What else the program asks others for and gets from us: of gamepads and of sound.
    pub answers: Vec<(&'static str, &'static str, usize)>,
    /// Who gets the window's messages for keys and the mouse, and what stops gamepads at the end.
    pub messages: Messages,
    pub stop: fn(),
    /// What the sound has to say in the log every ten seconds.
    pub says: fn() -> String,
    /// How many bytes of the world the game should aim to have in memory; nothing: as many as it wants to.
    pub stream_budget: Option<u64>,
}

static GAME: OnceLock<Game> = OnceLock::new();

/// The machine the game takes this one for (nothing before there is a game).
pub(crate) fn model() -> &'static str {
    GAME.get().map_or("", |game| game.model)
}

/// A window of the game's gets the game's own icon (none before there is a game).
pub(crate) fn iconed(window: windows_sys::Win32::Foundation::HWND) {
    if let Some(game) = GAME.get() {
        icon::dress(window, &game.folder);
    }
}

/// Where the game's program is mapped.
static BASE: AtomicUsize = AtomicUsize::new(0);
fn base() -> usize {
    BASE.load(Relaxed)
}

#[cfg(not(test))]
fn game() -> &'static Game {
    GAME.get().expect("the services are installed with a game")
}
#[cfg(test)]
fn game() -> &'static Game {
    GAME.get_or_init(|| {
        let folder = std::env::temp_dir().join(format!("leonida-native-system-{}", std::process::id()));
        Game {
            id: 0x1234_ABCD,
            folder: folder.join("game"),
            temporary: folder.join("temporary"),
            unpacked: None,
            saves: folder.join("saves"),
            storage: folder.join("storage"),
            storage_bytes: 1000,
            model: "A PC",
            copies: folder.join("copies"),
            answers: Vec::new(),
            messages: |_, _, _, _| None,
            stop: || {},
            says: String::new,
            stream_budget: None,
        }
    })
}

/// Ours in the place of a function of the game's. Another program's hook that was there first (a mod's, an overlay's) goes, for ours needs nothing of
/// what was there; the log says so. `what`: for the log and for an error.
///
/// # Safety
/// As for [`leonida_native_loader::take`].
unsafe fn take(what: &str, base: usize, rva: usize, entry: &[u8], ours: usize) -> Result<(), String> {
    // SAFETY: by this function's contract.
    let was = unsafe { leonida_native_loader::take(base + rva, entry, ours) }.map_err(|e| format!("{what} at +{rva:x}: {e}"))?;
    if let Some(was) = was {
        tracing::warn!("{what} at +{rva:x}: another program's hook was there first (it began {was:02x?}); ours is in its place, and what a mod did there does not work");
    }
    Ok(())
}

/// What the program asks others for and gets from us.
fn ours(base: usize) -> Vec<Ours> {
    let lists = [
        memory::imports(base),
        files::imports(),
        title::imports(),
        window::imports(),
        ending::imports(),
        threads::imports(),
        network::imports(),
        layouts::imports(),
        crate::render::libraries::imports(),
    ];
    lists.concat()
}

/// What the process asks of Windows for as long as it runs. On its first thread, before there is a window.
pub fn process() {
    threads::process();
}

/// Puts ours in the place of the console's, before any code of the game's runs. On the process's first thread, which the game goes on with.
///
/// # Safety
/// `base` is where the program whose BLAKE3 is `hash` is mapped.
pub unsafe fn install(hash: &str, base: usize, game: Game) -> Result<(), String> {
    if hash != crate::title::BUILD {
        return Err("the system's side is known for one build of the game, and this is another".into());
    }
    let own = program::own().ok_or("this is not the game's own PC program")?;
    BASE.store(base, Relaxed);
    let card = crate::render::card_memory();
    let asks = crate::render::limit::is_set() || (small_card(card).is_some() && game.stream_budget.is_none());
    let others = if asks { others_hold() } else { 0 };
    crate::render::limit::others_hold(others);
    let may = crate::render::limit::of(card);
    let small = small_card(may).filter(|_| game.stream_budget.is_none());
    let taken = small.map(|_| aim::taken(others, card, may));
    let _ = TAKEN.set(taken);
    let asked = streamed::Asked {
        target: game.stream_budget.or(small),
        taken: taken.unwrap_or(0),
        // (What the player says, counts.)
        follows: game.stream_budget.is_none(),
        // (Or the card may still read what lay there.)
        awaited: |at, bytes| reads::into(at, bytes) || crate::render::memory_is_still_read(at, bytes),
    };
    let store = game.unpacked.as_ref().and_then(|(folder, bytes)| {
        let store = store::Store::open(folder, *bytes);
        store.inspect_err(|why| tracing::warn!("files: textures are unpacked each time, for {} cannot be used: {why}", folder.display())).ok()
    });
    reads::install(reading_threads(), store)?;
    let _ = SAYS.set(game.says);
    window::tell(game.messages);
    ending::stops(game.stop);
    ending::install();
    let mut places = imports::places(&own.info, &[ours(base), game.answers.clone()].concat())?;
    places.extend(absent::places(&own.info)?);
    places.extend(movies::places(&own.info, &game.folder, &game.copies, &[memory::imports(base), threads::imports()].concat())?);
    // SAFETY: the build all of these are for, by its hash.
    unsafe {
        window::watched(base);
        files::install(base, &game.folder, &game.temporary, &game.storage)?;
        streams::install(base)?;
        services::install(base, game)?;
        memory::install(base)?;
        heap_check::install(base)?;
        heap_watch::install(base)?;
        streamed::install(base, asked)?;
        crate::render::read_back::install(base)?;
        imports::fill(base, &places)?;
        let empty = imports::empty(base, &own.info);
        if empty.is_empty() { Ok(()) } else { Err(format!("nobody has what the program asks for: {}", empty.join(", "))) }
    }
}

/// How many threads read the game's files: a quarter of what the processor has, for the game wants most of it.
fn reading_threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get() / 4).clamp(2, 6)
}

/// How much of the world the game should aim for at first with a card of so many bytes: for one with less than 10 GiB, a third of them.
fn small_card(bytes: u64) -> Option<u64> {
    (bytes != 0 && bytes < 10 << 30).then_some(bytes / 3)
}

/// Bytes of the card that other programs hold, for a card with little memory. Windows says at the start that nearly all of it is ours, and takes off what
/// others have only when the card fills up. `LEONIDA_NATIVE_OTHERS_MB`: as if it were so many MiB (0: nobody has any).
fn others_hold() -> u64 {
    if let Some(mib) = std::env::var("LEONIDA_NATIVE_OTHERS_MB").ok().and_then(|v| v.trim().parse::<u32>().ok()) {
        return u64::from(mib) << 20;
    }
    let others = crate::render::strayed::others_hold();
    let has = others.map_or("an unknown number of".into(), |bytes| (bytes >> 20).to_string());
    tracing::info!("streamed memory: other programs hold {has} MiB of the card");
    others.unwrap_or(0)
}

static TAKEN: OnceLock<Option<u64>> = OnceLock::new();

/// What other programs held of a card with little memory past the usual when the game began ([`aim::taken`]); nothing: nobody asked.
pub(crate) fn taken_by_others() -> Option<u64> {
    TAKEN.get().copied().flatten()
}

/// The engine begins a frame: once a second what it aims to have follows the room on the card, if that has little memory.
pub(crate) fn frame() {
    streamed::follow();
}

/// Whether all of these bytes were handed out for the card ([`streamed::is_the_cards`]).
pub(crate) fn streamed_for_the_card(address: u64, len: u64) -> bool {
    streamed::is_the_cards(address, len)
}

/// Bytes of what is streamed that are in use, and how many the engine aims for.
pub(crate) fn streamed_aim() -> Option<[u64; 2]> {
    (base() != 0).then(streamed::aim).flatten()
}

/// How the game's memory stands, for the log; nothing if it is not ours.
pub(crate) fn line() -> Option<String> {
    let trap = heap_check::line().or_else(heap_watch::line).map_or_else(String::new, |trap| format!("; {trap}"));
    (base() != 0).then(|| format!("system: {}; {}; {}{trap}", streamed::line(), reads::line(), memory::line()))
}

static SAYS: OnceLock<fn() -> String> = OnceLock::new();

/// What the rest of the system has to say there.
pub(crate) fn others() -> Option<String> {
    SAYS.get().map(|says| says())
}

/// The caller's place for an answer, if it gave one.
fn put<T>(out: *mut T, value: T) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: the game's place for a value of this type.
    unsafe { out.write(value) };
    S_OK
}

/// A text with its end into `size` bytes; `used` hears how many it took.
fn put_text(text: &str, size: usize, buffer: *mut u8, used: *mut usize) -> HRESULT {
    const TOO_SMALL: HRESULT = HRESULT(0x8007_007A_u32 as i32);
    if buffer.is_null() || size <= text.len() {
        return TOO_SMALL;
    }
    // SAFETY: the game's room, which holds this.
    unsafe {
        buffer.copy_from_nonoverlapping(text.as_ptr(), text.len());
        buffer.add(text.len()).write(0);
    }
    if !used.is_null() {
        let _ = put(used, text.len() + 1);
    }
    S_OK
}

/// A text of the game's, if it gave one.
fn text(at: *const c_char) -> Option<String> {
    // SAFETY: nothing, or a text with an end.
    (!at.is_null()).then(|| unsafe { CStr::from_ptr(at) }.to_string_lossy().into_owned())
}

/// The number of a registration for something that never happens here.
fn registration() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}
