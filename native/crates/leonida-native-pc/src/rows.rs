//! The rows "Memory" and "Advanced" of an earlier port's menu, by their keys there: what the native program does with each (`docs/F1_MENU.md`).
//!
//! The menu asks [`about`] whether a row can be changed, and calls [`set`] with an earlier port's key and value. Only rows that change something here take one: the
//! others say why not, so that none pretends to work. At the start the same come from the environment ([`begins`]), under the names in [`ROWS`].
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};

use crate::render::{self, limit};
use crate::system::{cores, trim};

/// What a row can do here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// A change counts at once. These are its values, an earlier port's; the first is the native program's own.
    Now(&'static [&'static str]),
    /// The native renderer always works the way the row asks for.
    Always(&'static str),
    /// There is nothing here that the row could change.
    Nothing(&'static str),
}

pub struct Row {
    pub key: &'static str,
    /// The variable that sets it at the start.
    pub var: Option<&'static str>,
    pub does: Does,
}

const fn now(key: &'static str, var: &'static str, values: &'static [&'static str]) -> Row {
    Row { key, var: Some(var), does: Does::Now(values) }
}

const fn always(key: &'static str, why: &'static str) -> Row {
    Row { key, var: None, does: Does::Always(why) }
}

const fn nothing(key: &'static str, why: &'static str) -> Row {
    Row { key, var: None, does: Does::Nothing(why) }
}

pub static ROWS: &[Row] = &[
    now("card_budget", "LEONIDA_NATIVE_CARD_BUDGET_MB", &["", "4096", "6144", "8192", "10240", "12288", "16384", "20480"]),
    now("rrb", "LEONIDA_NATIVE_RRB", &["0", "1"]),
    now("host_cache", "LEONIDA_NATIVE_HOST_CACHE", crate::render::host_cache::CHOICES),
    now("ram_trim", "LEONIDA_NATIVE_RAM_TRIM", &["driver-cache", "soft", "whole", "off"]),
    now("pipeline_release", "LEONIDA_NATIVE_PIPELINE_RELEASE", &["1", "0"]),
    now("audio_heap_lock", "LEONIDA_NATIVE_AUDIO_HEAP_LOCK", &["0", "1"]),
    now("skip_title_asserts", "LEONIDA_NATIVE_SKIP_TITLE_ASSERTS", &["0", "1"]),
    now("controls", "LEONIDA_CONTROLS", &["auto", "mnk", "pad"]),
    now("advisor", "LEONIDA_NATIVE_ADVISOR", &["1", "0"]),
    now("steadier_sound", "LEONIDA_STEADIER_SOUND", &["0", "1"]),
    now("cores", "LEONIDA_NATIVE_CORES", &["free", "ccd"]),
    now("fog_filter", "LEONIDA_NATIVE_FOG_FILTER", &["0", "1"]),
    now("water_filter", "LEONIDA_NATIVE_WATER_FILTER", &["0", "1"]),
    now("path_tracing", "LEONIDA_NATIVE_PATH_TRACING", &["off", "lite", "full"]),
    now("hair", "LEONIDA_NATIVE_RENDER_HAIR", crate::render::hair::CHOICES),
    always("rebar", "The game writes straight into the card's memory. The renderer needs that and has no other way."),
    always("wc_no_back", "Only the few pictures the game itself reads are copied back."),
    always("inplace_view", "The card reads the game's memory where it is; nothing is copied for it first."),
    always("soft_views", "No Windows views of the memory are made or cut, so there is nothing to freeze at."),
    nothing("texture_no_wait", "A draw waits, 50 ms at most, only for a texture whose result the game keeps. Without the wait such a picture would stay wrong."),
    nothing("texture_pass_budget", "Textures are not looked through once a frame: they go to the card from a thread of their own, on its copy queue."),
    always("relay", "The game's own threads record the card's lists, and its own thread hands them over in order."),
    always("card_steps", "Queues wait for each other on the card, not on the processor."),
    always("placed_fills", "Constants and copies run on the card in the order the game gave them."),
    nothing("narrow_barriers", "Changes of a texture's layout name exactly what they wait for. Those of memory wait for everything, as the game asks: it does not say for what."),
    nothing("indirect_batch", "Each of the game's indirect draws goes to the card by itself, with nothing translated that could be shared."),
    nothing("card_buffers_min_kb", "Memory is not compared to find changes: the card works in the game's own."),
    always("port_constants", "Constants are read where the game wrote them."),
    always("thin", "There is one list, the one the game records. No second one is made from it."),
    nothing("join_parts", "The game's lists are not cut into parts, so there are none to join. What follows without a wait goes to the card in one call."),
    always("async_submit", "The game's own thread for it hands the lists over, beside the one that records."),
    always("bake_flush_narrow", "Work that the game keeps waits for its own textures, not for all."),
    nothing("early_depth", "The finished programs have the depth test the game's have. Nothing is translated while it runs."),
];

/// Which of its values each row has.
static AT: [AtomicUsize; 40] = [const { AtomicUsize::new(0) }; 40];
const _: () = assert!(ROWS.len() <= AT.len());
/// Whether the start's advice is wanted.
static ADVICE: AtomicBool = AtomicBool::new(true);

/// What the driver's profile had for the game's programs at this start, in MiB; nought: no answer.
pub(crate) static SHADER_HEAP: AtomicU32 = AtomicU32::new(0);

/// The row "NVIDIA shader heap", to be read: MiB the driver's profile had at this start (`render/driver_profile.rs` asks for 1024 if it is less).
pub fn shader_heap() -> Option<u32> {
    Some(SHADER_HEAP.load(Relaxed)).filter(|&mib| mib > 0)
}

/// Where the title's program is: its first address and how many bytes.
static TITLE: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();

fn find(key: &str) -> Option<usize> {
    ROWS.iter().position(|row| row.key == key)
}

/// What the row with an earlier port's `key` does here.
pub fn about(key: &str) -> Option<&'static Row> {
    find(key).map(|i| &ROWS[i])
}

/// Why this computer has nothing the row could change, where another has.
pub fn not_here(key: &str) -> Option<&'static str> {
    (key == "cores" && !cores::there())
        .then_some("For processors made of two parts with a cache each, such as a Ryzen 9 with 12 or 16 cores. Here there is nothing to choose.")
}

/// The value it has.
pub fn is(key: &str) -> Option<&'static str> {
    let i = find(key)?;
    let Does::Now(values) = ROWS[i].does else { return None };
    values.get(AT[i].load(Relaxed)).copied()
}

/// Gives a row one of its values. False: this row cannot be changed, or not to that.
pub fn set(key: &str, value: &str) -> bool {
    let Some(i) = find(key) else { return false };
    let Does::Now(values) = ROWS[i].does else { return false };
    let Some(at) = values.iter().position(|v| *v == value.trim()) else { return false };
    AT[i].store(at, Relaxed);
    let (value, on) = (values[at], values[at] == "1");
    match key {
        "card_budget" => limit::set_most(value.parse().ok()),
        "rrb" => limit::set_beside(on),
        "host_cache" => {
            if !render::host_cache::set(value) {
                return false;
            }
        }
        "ram_trim" => trim::set(trim::Mode::named(value).unwrap_or(trim::Mode::Off)),
        "pipeline_release" => render::pipelines_stay(!on),
        "cores" => cores::keep(value == "ccd"),
        "fog_filter" => render::smooth::ask_fog(on),
        "water_filter" => render::smooth::ask_water(on),
        "path_tracing" => render::path_tracing::ask(render::path_tracing::Mode::of(at as u8)),
        "hair" => {
            if !render::hair::set(value) {
                return false;
            }
        }
        "audio_heap_lock" => leonida_native_sound::stays(on),
        "skip_title_asserts" => {
            let Some(&(base, bytes)) = TITLE.get() else { return false };
            leonida_native_loader::step_over_checks(base, bytes, on);
        }
        // (Keys, mouse and pads play beside one another here, the last one used first: that is what both others ask for.)
        "controls" => leonida_native_input::ways::play_with_pads_alone(value == "pad"),
        "advisor" => {
            ADVICE.store(on, Relaxed);
            // (At the start it waits until what it is about is known.)
            if on && BEGUN.load(Relaxed) {
                advise();
            }
        }
        "steadier_sound" => leonida_native_sound::steadier(on),
        _ => return false,
    }
    tracing::info!("the menu's {key} is {}", if value.is_empty() { "as Windows has it" } else { value });
    true
}

pub(crate) fn advice() -> bool {
    ADVICE.load(Relaxed)
}

static BEGUN: AtomicBool = AtomicBool::new(false);

/// The card is open and the player's files are read: the advice about this PC goes into the log, where it is wanted.
pub(crate) fn begun() {
    if !BEGUN.swap(true, Relaxed) && advice() {
        advise();
    }
}

fn advise() {
    leonida_native_usual::advice();
}

/// Before the card, the sound and the system: the rows as the environment has them, else as they are by themselves. The title's program is at `base`.
pub(crate) fn begins(base: usize, bytes: usize) {
    let _ = TITLE.set((base, bytes));
    // (The one check that is always stepped over has to be known by its place.)
    leonida_native_loader::step_over_checks(base, bytes, false);
    for row in ROWS {
        let (Some(var), Does::Now(values)) = (row.var, row.does) else { continue };
        let asked = std::env::var(var).ok();
        if let Some(asked) = asked.as_deref().filter(|text| !set(row.key, text)) {
            tracing::warn!("{var}={asked}: it has to be one of {}", values.join(", "));
        } else if asked.is_some() {
            continue;
        }
        // (Only this one does something without being asked.)
        if row.key == "ram_trim" {
            set(row.key, values[0]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_takes_its_own_values_and_no_others() {
        // (One that no other test depends on.)
        assert!(set("advisor", "0") && !advice() && is("advisor") == Some("0"));
        assert!(!set("advisor", "2") && !advice());
        assert!(set("advisor", "1") && advice());
        assert!(!set("relay", "2") && is("relay").is_none() && !set("what", "1"));
    }

    #[test]
    fn every_row_that_cannot_change_says_why() {
        for (i, row) in ROWS.iter().enumerate() {
            assert_eq!(find(row.key), Some(i), "{} is there twice", row.key);
            match row.does {
                Does::Now(values) => assert!(values.len() > 1 && row.var.is_some()),
                Does::Always(why) | Does::Nothing(why) => assert!(!why.is_empty() && row.var.is_none()),
            }
        }
    }
}
