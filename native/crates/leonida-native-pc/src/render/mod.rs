//! The renderer: what draws the game's frame (`docs/PC_RENDER.md`).
//!
//! The engine's own graphics functions are replaced as a whole: what they would have written as console commands is read from the
//! engine's state and recorded into D3D12 command lists of ours. No console command, table or descriptor is made or read on the way.
//!
//! * [`desc`]: a pipeline as the engine describes it (programs by hash, fixed-function state).
//! * [`plan`]: what a pipeline of ours wants set before a draw or dispatch, in root parameter order.
//! * [`pack`]: the finished PC programs and their binding data ([`bindings`]). [`rootsig`]: a pipeline's root signature and its plan, made
//!   of that data. [`pipelines`]: all of it for a description, and the pipeline state from a thread of its own ([`values`] and [`joined`]: which
//!   programs fit each other; [`formats`]: the engine's formats as the card has them). [`programs`]: the engine's pipeline objects.
//! * [`card`]: which card, and its device. [`space`]: the title's memory on the card, [`buffers`]: what the engine puts into it. [`textures`], [`targets`], [`views`]: what is
//!   drawn into and read from. [`files`]: the textures of the game's files. [`rays`]: the structures rays are traced through.
//! * [`device`]: what the engine takes for the console's device; [`objects`], [`resources`], [`samplers`]: what that gives it; [`sizes`], [`pace`],
//!   [`met`]: what it answers and hears.
//! * [`engine`]: what is read of the engine's state. [`recorder`]: draws, dispatches, clears, copies and queries, made of it; [`layouts`]: the
//!   barriers between them. [`submit`]: the lists on the card's queues. [`present`]: the end of a frame. [`screen`]: the window.
//! * [`dlss`]: NVIDIA's upscaler in the place of the engine's. [`generate`], [`dlssg`]: pictures between the engine's frames.
//! * [`hooks`]: the engine's functions that all this takes the place of, [`on256`]: numbers changed in others; [`start`]: how it gets there. [`sheet`]: what is in our textures,
//!   [`listing`]: what was drawn, [`figures`]: what the player's panel shows of it, [`crash`]: what the card was at when it stopped, [`driver`]: what the driver does about pipelines,
//!   [`broken`]: those its compiler crashes on.
pub(crate) mod ab;
/// What the card can do, in one line for the log: the usual engine's own look at it.
#[path = "../../../../../crates/leonida-gpu/src/abilities.rs"]
mod abilities;
pub(crate) mod advisor;
mod again;
mod ahead;
mod alike;
mod arch;
mod arrived;
pub mod bindings;
mod broken;
mod brought;
pub(crate) mod buffers;
pub(crate) mod busy;
mod by_depth;
mod cached;
mod carry;
pub(crate) mod canvas;
mod card;
mod clean;
pub(crate) mod clock;
pub(crate) mod compiled;
mod crash;
pub(crate) mod crawl;
pub(crate) use crash::after_loss as watch_the_card;
pub(crate) use guests::lost_so_before as lost_to_a_guest;
pub(crate) mod cvv;
mod driver;
mod drops;
mod driver_aside;
/// Both engines have it.
#[path = "../../../../../crates/leonida-gpu/src/drivers_own.rs"]
mod drivers_own;
mod driver_profile;
pub(crate) mod created;
pub mod desc;
mod depth16;
mod detile_fast;
pub(crate) mod dlss;
mod dlss_memory;
mod dlssg;
mod many;
pub(crate) mod neural;
mod asked;
mod asleep;
mod before_input;
mod behind;
pub mod beside;
mod noughts;
mod nvidia_files;
pub(crate) use nvidia_files::signed as is_signed;
mod device;
pub mod formats;
pub mod joined;
pub mod pack;
pub mod packed;
pub mod pipelines;
pub mod plan;
pub(crate) mod pool;
pub mod rootsig;
pub(crate) mod rr;
pub mod values;
pub(crate) mod decode;
mod ends;
mod even;
mod exposure;
pub(crate) mod engine;
mod fast;
mod field;
pub(crate) mod figures;
mod filling;
mod finished;
mod fresh;
pub mod generate;
mod given_back;
mod guests;
pub(crate) mod files;
pub(crate) mod host_cache;
mod files_card;
mod files_spares;
mod files_tiles;
pub mod frames;
pub(crate) mod fsr;
#[path = "handles.rs"]
mod handle_api;
/// What the engine asks: the books' answers, and where those may have another source than the game's files, the cache's ([`gdeflate_loader`]).
pub(crate) mod handles {
    pub(crate) use super::gdeflate_loader::{hand_out, release, set_levels, wants_reads};
    pub(crate) use super::handle_api::*;
}
mod gdeflate_bridge;
pub(crate) mod gdeflate_encode;
pub(crate) mod gdeflate_loader;
mod gdeflate_mod_guard;
mod gdeflate_store;
pub(crate) use gdeflate_bridge::{flush as flush_gdeflate, start as start_gdeflate};
pub(crate) use rest::all_rest;
pub(crate) mod hdr;
mod hits;
mod hooks;
pub(crate) mod kept;
pub(crate) mod labels;
pub(crate) mod laid;
mod lead;
pub(crate) mod leave_out;
mod left;
mod lend;
pub(crate) mod light;
mod layouts;
pub(crate) mod libraries;
pub(crate) mod limit;
pub(crate) mod mapper;
mod meanwhile;
mod met;
mod mirror;
mod filled;
mod folded;
mod first_drawn;
mod moved;
mod mvfg;
pub(crate) mod noted;
mod objects;
mod on256;
pub(crate) mod ours;
pub(crate) mod idle;
mod pace;
#[allow(unused_imports, reason = "the line is for the menu")]
pub(crate) use pace::{even_line, keep_even};
pub(crate) use tick::{has_room, slow_cores};
pub(crate) use whose::clock as noted_at;
mod passes;
pub(crate) mod path_tracing;
pub mod pictures;
mod present;
mod list_bias;
mod listing;
mod looks;
mod screen;
pub(crate) mod sharpen;
mod sheet;
pub(crate) mod sparkles;
pub(crate) mod places;
mod preload;
mod rest;
mod prepare;
pub(crate) mod refresh;
pub(crate) mod programs;
pub(crate) mod page_file;
pub(crate) mod promise;
mod put_off;
pub(crate) mod queues;
pub(crate) mod rays;
pub(crate) mod read_back;
mod ready_tables;
pub(crate) mod recorder;
mod rectangles;
mod reserve;
pub(crate) mod reflex;
pub(crate) mod records;
pub(crate) mod renewed;
mod shorter;
pub(crate) mod resources;
mod rings;
mod rows_asked;
mod runaway;
mod sampler_places;
pub(crate) mod samplers;
mod sizes;
pub(crate) mod slots;
pub(crate) mod slow;
pub(crate) mod smooth;
pub(crate) mod space;
mod stale;
mod standing;
mod start;
mod steps;
mod stock;
mod stood;
mod strangers;
pub(crate) mod strayed;
pub(crate) mod streamline;
mod stretch;
mod stuck;
pub(crate) mod submit;
mod suns_rays;
mod target_spares;
pub(crate) mod targets;
mod taken_in;
mod targets_ahead;
mod targets_in_play;
pub(crate) mod textures;
mod unlocker;
pub mod upscaler;
mod tokens;
mod trial;
mod unbuilt;
mod unused;
mod unusual;
mod usual;
mod tick;
mod turns;
pub(crate) mod views;
pub(crate) mod warp;
mod whose;
pub(crate) mod xess;
pub(crate) mod work;
pub mod woven;
mod written;
#[cfg(test)]
pub(crate) mod testgpu;
#[cfg(test)]
mod barriers_cost;
#[cfg(test)]
mod indirect_cost;
#[cfg(test)]
mod mesh_forms;
mod itself;

pub use card::{Enough, enough};
pub(crate) use files::Landing;
pub use prepare::{before_the_card, compile_everything, only_compiles};
pub use start::{NOT_WHOLE, ONLY_PREPARES, Places, install};

/// Makes the device this renderer draws with. An error says what the PC's cards lack. Call once, before anything else asks for a device.
pub fn card() -> Result<(), String> {
    card::make().map_err(|e| format!("PC renderer: {e}"))
}

/// The player's card: so many-th of [`cards`], from 1 (none: Windows' choice). Before [`card`].
pub(crate) fn choose_card(which: Option<usize>) {
    card::choose(which);
}

pub(crate) use canvas::{meant_for, stretches};
#[allow(unused_imports, reason = "the line and the picture before them are for the menu")]
pub(crate) use screen::{filter_value, filters_line, set_filter, show_before_filters};
pub(crate) use prepare::{ANEW, begins_again, set_threads as set_compile_threads};

/// How far the engine's bars above and below its scenes are in is known from here on.
///
/// # Safety
/// The program of this build is mapped at `base`, for good.
pub unsafe fn watch_scene_bars(base: usize) {
    // SAFETY: the caller's.
    unsafe { canvas::install(base) }
}

/// The names of the PC's graphics cards, in the order the setting `adapter` counts them: `#1` is the first.
pub fn cards() -> Vec<String> {
    card::names()
}

/// Wants pictures of everything this renderer draws into, at the end of the next frame: files whose names begin with `path`.
pub fn contact_sheet(path: &std::path::Path) {
    sheet::ask(path);
}

/// How many of the engine's pipelines are asked for and not made yet.
pub fn pipelines_waiting() -> u64 {
    hooks::pipelines_waiting()
}

/// Whether pipelines nobody wants any more stay ([`pipelines::all_stay`]).
pub(crate) fn pipelines_stay(on: bool) {
    pipelines::all_stay(on);
}

/// Whether pipelines are being made, or the driver's own threads work on some.
pub(crate) fn compiles() -> bool {
    /// Milliseconds in a second that are nothing (`driver::quiet` has the same measure).
    const NOTHING: f64 = 20.0;
    pipelines_waiting() > 0 || driver::lately() > NOTHING
}

/// How many bytes of the card's memory are in pictures that the engine gave up and that are not gone yet.
pub(crate) fn pictures_given_up() -> u64 {
    hooks::pictures_given_up()
}

/// How far the card has come with what it was given, for a game that stands still: in which of our lists it is and at which program, what memory Windows was
/// asked for and has not given, how many instances for rays had nothing in them, and what was cut of the calls the card makes of their hits.
pub(crate) fn how_far() -> String {
    let far = hooks::how_far().unwrap_or_else(|| "the card has been given nothing".into());
    far + card::where_it_stops() + &stood::told() + &asked::told() + &rays::told() + &hits::told()
}

/// What the game has of the card's memory and what Windows gives it, for the same. (Windows is asked, and may stand as well.)
pub(crate) fn how_full() -> Option<String> {
    card::memory().map(card::memory_line)
}

/// How many bytes of memory the card has (0: there is no card yet).
pub(crate) fn card_memory() -> u64 {
    card::get().map_or(0, |card| card.memory)
}

/// What the game has of the card's memory, and what it may have.
pub(crate) fn card_memory_used() -> Option<[u64; 2]> {
    card::memory_used()
}

/// What the game can still put on the card before that is near its limit; below nought: what is over. Textures that only stay for later make room, and
/// what is free in the heaps textures lie in is there already (`LEONIDA_NATIVE_ROOM_IN_HEAPS=0`: that counts as full).
/// And whether the PC has memory to spare besides.
pub(crate) fn card_memory_left() -> Option<(i64, bool)> {
    static HOLES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let holes = *HOLES.get_or_init(|| stays_on("LEONIDA_NATIVE_ROOM_IN_HEAPS"));
    let used = card::memory_used()?;
    let files = handles::files();
    let [later, free] = files.map_or([0, 0], |files| [files.kept_for_later(), if holes { files.room_in_heaps() } else { 0 }]);
    Some((left_for_textures(used, later, free), limit::ordinary_has(0)))
}

/// Bytes of the card the game has for what is neither a texture nor a buffer of the engine's ([`figures::Kept::rest`]).
pub(crate) fn card_memory_of_the_rest() -> Option<u64> {
    figures::rest()
}

/// `later`: bytes of textures nobody shows; `free`: bytes nobody has in the heaps they lie in. (Buffers' heaps hold no textures: their holes are no room.)
fn left_for_textures([used, room]: [u64; 2], later: u64, free: u64) -> i64 {
    limit::left([used.saturating_sub(later).saturating_sub(free), room])
}

/// The card's name.
pub(crate) fn card_name() -> Option<String> {
    figures::card_name()
}

/// Whether something that is on as a rule stays on: `variable` is not `0` (or `off`, `false`, `no`).
pub(crate) fn stays_on(variable: &str) -> bool {
    !is_off(std::env::var(variable).ok().as_deref())
}

/// Whether formats' families come from a table and the materials' constants are marked by whole words (`LEONIDA_NATIVE_RENDER_SHORTCUTS=0`: looked for in a
/// list, and marked one by one). Both ways say the same.
fn shortcuts() -> bool {
    ab::ab_on!("LEONIDA_NATIVE_RENDER_SHORTCUTS")
}

fn is_off(said: Option<&str>) -> bool {
    said.is_some_and(|said| matches!(said.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// Whether DLSS is to be had on this card.
pub(crate) fn has_dlss() -> bool {
    dlss::there()
}

/// The card is a Radeon RX 9000 with AMD's own driver.
pub(crate) fn is_rx_9000() -> bool {
    card::is_rx_9000()
}

/// NVIDIA's driver keeps so many MiB for this program's programs, from the next start on.
pub(crate) fn keep_room(mib: u32) -> Result<(), String> {
    driver_profile::keep_room(mib)
}

/// Whether rays find anything in this run: what the player chose and the card can do, settled when it is asked first.
pub(crate) fn finds_with_rays() -> bool {
    light::rays()
}

/// How busy the card is, in percent, by its driver's word and by the time of our own lists ([`work`]).
pub(crate) fn card_busy() -> Option<f32> {
    work::busier(driver_profile::busy(), work::share())
}

/// Whether anybody measures that. (On Intel's cards nobody does by itself: [`clock::may_be_taken`].)
pub(crate) fn card_is_measured() -> bool {
    clock::may_be_taken()
}

/// Where so many bytes of the game's files go that somebody wants at this address.
pub(crate) fn landing(at: usize, bytes: usize) -> Landing {
    handles::files().map_or(Landing::There, |files| files.landing(at, bytes))
}

/// They are there, or (`ok`) will not come.
pub(crate) fn landed(landing: Landing, bytes: usize, ok: bool) {
    if let (Landing::Texture(buffer, from), Some(files)) = (landing, handles::files()) {
        files.bytes_landed(&buffer, from, bytes, ok);
    }
}

/// The card may still read some of these bytes where they lie: nobody else gets them yet.
pub(crate) fn memory_is_still_read(address: usize, bytes: usize) -> bool {
    hooks::still_read(address, bytes)
}

/// Streamed memory goes back to its pool, and others get it: nothing of it may be seen any more.
pub(crate) fn memory_goes(address: usize, bytes: usize) {
    hooks::streamed_out(address, bytes);
}

/// Where the renderer changes the game, and what is there before it does.
#[cfg(test)]
pub(crate) fn places_of_ours() -> Vec<(usize, &'static [u8])> {
    hooks::places().into_iter().map(|(rva, code, _)| (rva, code)).chain(rows_asked::places()).chain([ready_tables::place()]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_free_in_the_textures_heaps_is_not_full() {
        const MIB: u64 = 1 << 20;
        let room = 7000 * MIB;
        let line = room - room / 10;
        let left = |used: u64, later: u64, free: u64| left_for_textures([used, room], later * MIB, free * MIB) / MIB as i64;
        // 50 MiB over by what Windows says, of which 80 are holes: nobody has to give anything back.
        assert_eq!([left(line + 50 * MIB, 0, 0), left(line + 50 * MIB, 0, 80), left(line + 50 * MIB, 30, 80)], [-50, 30, 60]);
        assert_eq!(left(10 * MIB, 40, 40), 6300, "no more than there is");
    }
}
