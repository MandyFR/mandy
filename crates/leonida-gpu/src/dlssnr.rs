//! NVIDIA DLSS Neural Rendering (DLSS 5, `nvngx_dlssnr.dll`) over the
//! picture DLSS just upscaled. Off unless the settings menu or
//! `LEONIDA_DLSS_NR=1` turns it on; both it and its strengths may change while
//! the title runs.
//!
//! NGX feature 18, made and evaluated through the same core as super
//! sampling (`crate::dlss`). NVIDIA publishes no header for it: the feature's
//! number and the `DLSSNR.*` parameters were read from the DLL's own strings
//! and from what a third-party add-on gives it. NGX loads a DLL that
//! NVIDIA signed and no other. The DLL is NVIDIA's and is not distributed
//! here: NGX looks for it in `LEONIDA_DLSS_NR_DIR`, else where it looks for
//! `nvngx_dlss.dll`. NVIDIA made its network for GeForce RTX 50 cards.
//!
//! On a GeForce RTX 20, 30 or 40 card, a third-party build of the DLL that
//! NVIDIA did not sign is loaded by us instead, from its own folder,
//! when the launcher's experimental `dlss-nr-compat` runtime put it there
//! ([`direct`]): the same feature, made through its own exports. On another
//! card, or without the DLL its card takes, the feature is not asked for
//! ([`lacks`]).
//!
//! # The passes ([`record`])
//!
//! The network takes a picture as a screen shows it, 0 to 1 and gamma
//! encoded. DLSS's output is the title's linear HDR colour, far above 1 in
//! the light: given as it is, it came back as coloured blocks. So:
//!
//! 1. `encode`: the output, tone mapped by its largest channel (hues stay)
//!    and gamma encoded, into `shown`;
//! 2. the network, from `shown` into `reworked`;
//! 3. `decode`: the network's answer, linear again, times what `encode`
//!    divided by: the output times what the network changed, in the
//!    network's own hue. At most eight times as bright as it was, so that
//!    what the network still answers of a brighter frame before shows little.
//!
//! Without the context's FFX_HDR the output is already such a picture: it is
//! copied as it is, and what the network made of it is written back.
//!
//! # The level ([`ask_level`])
//!
//! At level 2 or 3 the network runs two or three times a frame, each pass
//! over the one before's answer, for a stronger look. Each pass is a feature
//! of its own, so each keeps its own history; passes two and three take
//! turns between `reworked` and a third picture, `ping`, and `decode` reads
//! the last answer. Each extra pass costs about as much card memory and time
//! as the first: a card of 8 GB or less stays at level 1 ([`level_cap`]), and
//! an extra pass the card has no room for, or whose making fails, is left out.
//!
//! # The network's size ([`ask_scale`])
//!
//! Below 100% the network works on a smaller picture, which costs less of the
//! card's time and memory: `encode_scaled` makes it from the output, and
//! `decode_scaled` lays what the network changed on the output at its own
//! size, as a ratio of each channel's light, so that the picture keeps its own
//! detail. At 100% the two passes above run, as before.
//!
//! # When the card's memory is short ([`backoff`])
//!
//! The extra passes go first, then the feature; it is made again once there
//! was room for a while. With "force on" ([`ask_force`]) neither goes: the
//! card then runs over its budget, which the player asked for.
//!
//! # Beside frame generation ([`apart`])
//!
//! On an RTX 20, 30 or 40 card the network and DLSS frame generation above 2x
//! together lose the card. Never both: it waits while more than 2x is asked
//! for, and some frames pass between the last of one and the first of the other.
//!
//! Both pictures of ours are at the network's size and rest in the unordered
//! access state. The output stays in the unordered access layout the title
//! hands it in. Root signature, pipelines and heap are ours: the title's next
//! draw or dispatch sets its own again (`crate::draw::State::after_foreign`).
//!
//! A failure (no DLL, a driver without the feature, the host's objects) is
//! said once and gives the feature up for the run: the picture stays as DLSS
//! made it.

use std::ffi::{CStr, CString, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::dlss::{Map, Ngx, Params, result_text, succeeded};
use crate::host::HostList;

pub(crate) mod apart;
mod backoff;
mod caller;
mod digest;
mod direct;

const NGX_FEATURE_NEURAL_RENDERING: i32 = 18;
/// What a lost card's report calls its work (`crate::standing`).
pub(crate) const CARD: &str = "layer: DLSS 5";
/// What the network's pictures are made in.
const PICTURE: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
const WRITTEN: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

/// Asked for: [`UNSET`] until the settings say ([`ask`]), then 0 or 1.
static ASKED: AtomicU32 = AtomicU32::new(UNSET);
const UNSET: u32 = u32::MAX;

/// Neural rendering on or off, taken at the next frame (the settings menu;
/// `LEONIDA_DLSS_NR` wins over the settings file there).
pub fn ask(on: bool) {
    ASKED.store(u32::from(on), Relaxed);
}

/// As the settings say; before they do, `LEONIDA_DLSS_NR=1`.
pub(crate) fn asked() -> bool {
    match ASKED.load(Relaxed) {
        UNSET => {
            let on = std::env::var("LEONIDA_DLSS_NR").is_ok_and(|v| v.trim() == "1");
            // (An answer of the settings' meanwhile stands.)
            let _ = ASKED.compare_exchange(UNSET, u32::from(on), Relaxed, Relaxed);
            ASKED.load(Relaxed) == 1
        }
        v => v == 1,
    }
}

/// Neural rendering is kept whatever the card's memory says: [`UNSET`] until the settings say ([`ask_force`]), then 0 or 1.
static FORCED: AtomicU32 = AtomicU32::new(UNSET);

/// "Force on", from the next frame on: neither the extra passes nor the feature make way for the title when the card's memory is short, and a wait for
/// room ends now. What it cannot do without (the card, the driver, NVIDIA's DLL) is asked for as before.
pub fn ask_force(on: bool) {
    if FORCED.swap(u32::from(on), Relaxed) != u32::from(on) && on {
        LEVEL_ROOM.store(LEVEL_MAX, Relaxed);
    }
}

/// As the settings say; before they do, `LEONIDA_DLSS_NR_FORCE=1`.
fn forced() -> bool {
    match FORCED.load(Relaxed) {
        UNSET => {
            let on = any_card_of(std::env::var("LEONIDA_DLSS_NR_FORCE").ok().as_deref());
            let _ = FORCED.compare_exchange(UNSET, u32::from(on), Relaxed, Relaxed);
            FORCED.load(Relaxed) == 1
        }
        v => v == 1,
    }
}

/// The folder NGX also looks for the DLL in (`LEONIDA_DLSS_NR_DIR`), whether
/// or not neural rendering is on yet: NGX takes its folders once, at its
/// init, and the menu may turn it on later.
pub(crate) fn folder() -> Option<String> {
    std::env::var("LEONIDA_DLSS_NR_DIR").ok().filter(|d| !d.trim().is_empty())
}

/// The strengths' places in [`STRENGTHS`], for [`ask_strength`].
pub const INTENSITY: usize = 0;
/// Light and colour, overall and locally.
pub const TONE: usize = 1;
/// Surfaces and fine detail.
pub const STRUCTURE: usize = 2;
pub const SKIN: usize = 3;
/// The skin's strength that follows the surfaces' ([`STRUCTURE`]).
pub const SKIN_AUTO: f32 = -1.0;

/// The network's sizes, each side as a part of the output's; the largest
/// first, which wins between two as near ([`ask_scale`]).
const SCALES: [f32; 4] = [1.0, 0.75, 0.5, 0.25];

/// The nearest of [`SCALES`]; none, or no number: the output's own size.
fn scale_of(asked: Option<f32>) -> f32 {
    let Some(v) = asked.filter(|v| v.is_finite()) else { return SCALES[0] };
    SCALES[1..].iter().fold(SCALES[0], |best, &s| if (s - v).abs() < (best - v).abs() { s } else { best })
}

/// A scale as text: a part (`0.5`) or a percentage (`50%`).
fn scale_text(text: &str) -> Option<f32> {
    let t = text.trim();
    match t.strip_suffix('%') {
        Some(n) => n.trim().parse::<f32>().ok().map(|v| v / 100.0),
        None => t.parse().ok(),
    }
}

/// The network's size for an output of `size` at `scale`: even, and at least
/// 64 pixels a side (the output's own at 1).
fn work_size(size: [u32; 2], scale: f32) -> [u32; 2] {
    if scale >= 1.0 {
        return size;
    }
    size.map(|v| (((v as f32 * scale).round() as u32) & !1).clamp(64.min(v), v))
}

/// Each strength's variable and what it is where nothing is set.
const STRENGTHS: [(&str, f32); 4] = [
    ("LEONIDA_DLSS_NR_INTENSITY", 1.0),
    ("LEONIDA_DLSS_NR_TONE", 0.5),
    ("LEONIDA_DLSS_NR_STRUCTURE", 0.5),
    ("LEONIDA_DLSS_NR_SKIN", 0.5),
];

/// The level's bounds ([`ask_level`]): passes of the network a frame.
pub const LEVEL_MIN: u32 = 1;
pub const LEVEL_MAX: u32 = 3;

/// A level as text (`2`, ` x3 `, `3x`), within [`LEVEL_MIN`]..=[`LEVEL_MAX`];
/// none, or no number: [`LEVEL_MIN`].
fn level_of(text: Option<&str>) -> u32 {
    text.map(|t| t.trim())
        .map(|t| t.strip_prefix(['x', 'X']).or_else(|| t.strip_suffix(['x', 'X'])).unwrap_or(t))
        .and_then(|t| t.parse::<u32>().ok())
        .map_or(LEVEL_MIN, |v| v.clamp(LEVEL_MIN, LEVEL_MAX))
}

/// How strongly the network changes the picture, 0 to 1 each.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// By [`INTENSITY`], [`TONE`], [`STRUCTURE`] and [`SKIN`].
    strengths: [f32; 4],
    /// `LEONIDA_DLSS_NR_STYLE`: one of NVIDIA's three; none: the DLL's own.
    style: Option<u32>,
    /// `LEONIDA_DLSS_NR_LEVEL`: passes of the network a frame, as asked
    /// (before [`level_cap`]).
    level: u32,
    /// `LEONIDA_DLSS_NR_SCALE`: one of [`SCALES`].
    scale: f32,
    /// `LEONIDA_DLSS_NR_LOCAL_TONE`: the local contrast's strength by itself;
    /// none: [`TONE`]'s, as before it had one.
    local_tone: Option<f32>,
    /// `LEONIDA_DLSS_NR_AUTO_MASK`: the network tells people and what stands
    /// in front apart by itself.
    auto_mask: bool,
    /// `LEONIDA_DLSS_NR_KEEP_LIGHTS`: what is bright keeps its brightness ([`LIGHT_KEPT`]).
    keep_lights: bool,
}

impl Look {
    /// From the variables' values (`value`, by name). The strengths are
    /// always given: the DLL's own are 0, with which it changes nothing.
    fn read(value: impl Fn(&str) -> Option<String>) -> Look {
        Look {
            strengths: STRENGTHS.map(|(name, default)| match value(name) {
                Some(v) if name == STRENGTHS[SKIN].0 && v.trim().eq_ignore_ascii_case("auto") => SKIN_AUTO,
                v => v.and_then(|v| strength_of(&v)).unwrap_or(default),
            }),
            style: value("LEONIDA_DLSS_NR_STYLE").and_then(|v| v.trim().parse().ok()).filter(|v| *v < 3),
            level: level_of(value("LEONIDA_DLSS_NR_LEVEL").as_deref()),
            scale: scale_of(value("LEONIDA_DLSS_NR_SCALE").and_then(|v| scale_text(&v))),
            local_tone: value("LEONIDA_DLSS_NR_LOCAL_TONE").and_then(|v| strength_of(&v)),
            auto_mask: any_card_of(value("LEONIDA_DLSS_NR_AUTO_MASK").as_deref()),
            keep_lights: any_card_of(value("LEONIDA_DLSS_NR_KEEP_LIGHTS").as_deref()),
        }
    }

    /// Strength `which` as asked; none, or no number: its default.
    fn set(&mut self, which: usize, value: Option<f32>) {
        self.strengths[which] = match value.filter(|v| v.is_finite()) {
            Some(v) if which == SKIN && v < 0.0 => SKIN_AUTO,
            v => v.map_or(STRENGTHS[which].1, |v| v.clamp(0.0, 1.0)),
        };
    }
}

/// A strength as text: a number, held to 0 to 1.
fn strength_of(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0))
}

/// The look the next evaluation takes: the variables' until the settings
/// change it.
static LOOK: Mutex<Option<Look>> = Mutex::new(None);

fn with_look<T>(f: impl FnOnce(&mut Look) -> T) -> T {
    let mut held = LOOK.lock().unwrap_or_else(|e| e.into_inner());
    f(held.get_or_insert_with(|| Look::read(|name| std::env::var(name).ok())))
}

fn look() -> Look {
    with_look(|l| *l)
}

/// Strength `which` ([`INTENSITY`]..[`SKIN`]), 0 to 1 (the skin's also
/// [`SKIN_AUTO`]), from the next frame on; none: its default. The surfaces'
/// makes the feature again too ([`Slot::settled`]).
pub fn ask_strength(which: usize, value: Option<f32>) {
    with_look(|l| l.set(which, value));
}

/// One of NVIDIA's three looks, 0 to 2; none: the DLL's own.
pub fn ask_style(style: Option<u32>) {
    let style = style.filter(|v| *v < 3);
    if with_look(|l| std::mem::replace(&mut l.style, style)) != style && style.is_none() {
        // The feature's map keeps the style it was last given: made again,
        // it starts from the DLL's own.
        REMAKE.store(true, Relaxed);
    }
}

/// Passes of the network a frame, [`LEVEL_MIN`] to [`LEVEL_MAX`], from the
/// next frame on; none: [`LEVEL_MIN`]. A new level makes the feature again
/// (one feature a pass), once the old one's card memory is back.
pub fn ask_level(level: Option<u32>) {
    let level = level.map_or(LEVEL_MIN, |v| v.clamp(LEVEL_MIN, LEVEL_MAX));
    if with_look(|l| std::mem::replace(&mut l.level, level)) != level {
        // A pass that failed before is tried again at a level asked anew.
        LEVEL_ROOM.store(LEVEL_MAX, Relaxed);
    }
}

/// The network's size, a part of each side of the output's ([`SCALES`], the
/// nearest); none: the output's own. Another size makes the feature again,
/// once the choice has stood for a moment ([`Slot::settled`]).
pub fn ask_scale(scale: Option<f32>) {
    with_look(|l| l.scale = scale_of(scale));
}

/// The local contrast's strength by itself, 0 to 1, from the next frame on;
/// none: that of light and colour ([`TONE`]).
pub fn ask_local_tone(value: Option<f32>) {
    with_look(|l| l.local_tone = value.filter(|v| v.is_finite() && *v >= 0.0).map(|v| v.min(1.0)));
}

/// The network tells people and what stands in front apart by itself, from
/// the next frame on.
pub fn ask_auto_mask(on: bool) {
    with_look(|l| l.auto_mask = on);
}

/// So much of a light's own brightness stays at least, where that is asked for.
const LIGHT_KEPT: f32 = 0.95;

/// Lamps, signs and other bright places keep their brightness and their
/// colours, from the next frame on. (The network has no such say: the pass
/// after it does it.)
pub fn ask_keep_lights(on: bool) {
    with_look(|l| l.keep_lights = on);
}

/// Passes that ran in this run: lowered when an extra one fails to
/// evaluate, so the feature is made again without it, and when the card's
/// memory is short ([`makes_way`]).
static LEVEL_ROOM: AtomicU32 = AtomicU32::new(LEVEL_MAX);

/// The level a card of `dedicated` bytes of its own memory runs `asked` at:
/// as asked above 8 GiB, else [`LEVEL_MIN`] (each extra pass takes about as
/// much as the first; an unknown size, 0, is held to the same).
fn level_cap(dedicated: u64, asked: u32) -> u32 {
    if dedicated > 8 << 30 { asked.clamp(LEVEL_MIN, LEVEL_MAX) } else { LEVEL_MIN }
}

/// The level the feature is made for on this card.
fn wanted_level(host: &crate::host::Host) -> u32 {
    level_cap(host.adapter_memory(), look().level).min(LEVEL_ROOM.load(Relaxed)).max(LEVEL_MIN)
}

/// Passes of the feature that lives, 0 while none does (for the menu).
static MADE_LEVEL: AtomicU32 = AtomicU32::new(0);

/// For the settings menu: why the level runs below what is asked; empty
/// where it runs as asked, or neural rendering is off.
pub fn level_status() -> String {
    use leonida_core::i18n::{format, text};
    let level = look().level;
    if level == LEVEL_MIN || !asked() {
        return String::new();
    }
    let Some(host) = crate::host::host() else { return String::new() };
    if level_cap(host.adapter_memory(), level) < level {
        return text("status.neural_level_capped").to_owned();
    }
    match MADE_LEVEL.load(Relaxed) {
        made @ 1.. if made < level => format("status.neural_level_fewer", &[&made]),
        _ => String::new(),
    }
}

/// The feature is made again at the next evaluation.
static REMAKE: AtomicBool = AtomicBool::new(false);

/// How neural rendering stands, for the F3 pill and panel and the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Now {
    Off,
    /// The last upscaled frame went through the network.
    Running,
    /// On, and no frame has gone through it: DLSS does not upscale, or not yet.
    Waiting,
    /// On, and given up for this run.
    Failed,
}

/// What this run lacks for neural rendering, whatever is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lacks {
    /// A GeForce RTX card of the 20 to 50 series.
    Card,
    /// NVIDIA's DLL, in none of the folders NGX was given.
    Dll,
    /// On an RTX 20, 30 or 40 card: the compatibility DLL, in its folder.
    Compat,
    /// On an RTX 20, 30 or 40 card: a driver of 610.88 or newer.
    Driver,
    /// On an RTX 20, 30 or 40 card: a driver whose version can be read.
    DriverUnknown,
}

/// Which DLL makes the feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// NVIDIA's, signed, through NGX.
    Ngx,
    /// The compatibility DLL, through our direct loader ([`direct`]).
    Direct,
}

/// The card, for the route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Card {
    /// GeForce RTX 50, or a workstation card of its generation (Blackwell).
    Rtx50,
    /// A GeForce or workstation RTX card of the 20, 30 or 40 series.
    Earlier,
    Other,
}

const DLL: &str = "nvngx_dlssnr.dll";

/// The folders NGX looks for the DLL in: the program's own, then those it
/// was given at its init.
fn searched() -> Vec<std::path::PathBuf> {
    let own = std::env::current_exe().ok().and_then(|e| e.parent().map(std::path::Path::to_path_buf));
    own.into_iter().chain([folder(), crate::dlss::model_folder()].into_iter().flatten().map(Into::into)).collect()
}

/// The route, or what the run lacks: looked up once there is a host (the
/// card, the driver and NGX's folders do not change in a run); none before,
/// while the card is not known.
fn route() -> Option<Result<Route, Lacks>> {
    static ROUTE: OnceLock<Result<Route, Lacks>> = OnceLock::new();
    if let Some(known) = ROUTE.get() {
        return Some(*known);
    }
    let host = crate::host::host()?;
    Some(*ROUTE.get_or_init(|| {
        let card = if host.is_nvidia_blackwell() {
            Card::Rtx50
        } else if host.adapter_vendor_id() == Some(0x10de)
            && !crate::host::on_wine()
            && host.adapter_name().is_some_and(|(name, _)| earlier_rtx(&name))
        {
            Card::Earlier
        } else {
            Card::Other
        };
        let any = any_card();
        let compat = card == Card::Earlier && direct::present();
        let signed = || searched().iter().any(|f| f.join(DLL).is_file());
        let driver = host.nvidia_driver_version();
        let route = route_of(card, any, compat, signed, driver);
        if any && card != Card::Rtx50 && route == Ok(Route::Ngx) {
            tracing::warn!(
                "DLSS NR: LEONIDA_DLSS_NR_ANY_CARD=1 asks NGX for neural rendering on a card that is not a GeForce \
                 RTX 50; NVIDIA made it for those: NGX may refuse it (then it is given up and the log says why) or it \
                 may cost much more"
            );
        }
        match route {
            Ok(Route::Direct) => tracing::info!(
                driver,
                "DLSS NR: an RTX 20, 30 or 40 card and the compatibility DLL: neural rendering, when asked for, goes \
                 through the direct loader (unsigned, third-party, experimental)"
            ),
            Err(Lacks::Driver) => tracing::warn!(
                driver,
                "DLSS NR: the compatibility DLL needs NVIDIA driver 610.88 or newer; it is not used"
            ),
            Err(Lacks::DriverUnknown) => tracing::warn!(
                "DLSS NR: the NVIDIA driver's version could not be read, so the compatibility DLL cannot be checked \
                 against 610.88; it is not used"
            ),
            Err(Lacks::Dll) if folder().is_some() => {
                tracing::warn!("DLSS NR: no {DLL} in LEONIDA_DLSS_NR_DIR or where nvngx_dlss.dll is looked for")
            }
            _ => {}
        }
        route
    }))
}

/// The route for `card`. `any`: `LEONIDA_DLSS_NR_ANY_CARD=1`; `compat`: the
/// compatibility DLL is in its folder; `signed`: NVIDIA's DLL is in one of
/// NGX's folders (looked at only where it matters); `driver`: as
/// [`crate::host::Host::nvidia_driver_version`] gives it.
fn route_of(
    card: Card,
    any: bool,
    compat: bool,
    signed: impl FnOnce() -> bool,
    driver: Option<u32>,
) -> Result<Route, Lacks> {
    let ngx = |signed: bool| if signed { Ok(Route::Ngx) } else { Err(Lacks::Dll) };
    match card {
        Card::Rtx50 => ngx(signed()),
        // An unknown driver does not say the direct start is safe.
        Card::Earlier if compat => match driver {
            Some(v) if v >= direct::MIN_DRIVER => Ok(Route::Direct),
            Some(_) => Err(Lacks::Driver),
            None => Err(Lacks::DriverUnknown),
        },
        _ if any => ngx(signed()),
        Card::Earlier => Err(Lacks::Compat),
        Card::Other => Err(Lacks::Card),
    }
}

/// A GeForce RTX 2050 to 4090 (Ti, D, SUPER, laptop), or a workstation RTX
/// of the Ampere (`RTX A4000`) or Ada (`RTX 4000 Ada Generation`) series, by
/// the adapter's name. The launcher offers neural rendering by the same rule
/// (`isRtx20to40` in `launcher/src/lib/settings/rules.ts`): change both together.
fn earlier_rtx(name: &str) -> bool {
    let upper = name.trim_end_matches('\0').to_ascii_uppercase();
    let words: Vec<&str> = upper.split_ascii_whitespace().collect();
    let Some(at) = words.iter().position(|w| *w == "RTX") else { return false };
    let Some(model) = words.get(at + 1) else { return false };
    if at > 0 && words[at - 1] == "GEFORCE" {
        let digits = model.strip_suffix("TI").or_else(|| model.strip_suffix('D')).unwrap_or(model);
        return matches!(digits.as_bytes(), [b'2'..=b'4', b'0', b'1'..=b'9', b'0'..=b'9']);
    }
    // Workstation cards: "RTX" first, or after "NVIDIA".
    if at > 0 && !(at == 1 && words[0] == "NVIDIA") {
        return false;
    }
    let rest = &words[at + 2..];
    let rest = match rest {
        [base @ .., "LAPTOP" | "MOBILE", "GPU"] | [base @ .., "LAPTOP" | "MOBILE"] => base,
        _ => rest,
    };
    let ampere = model
        .strip_prefix('A')
        .is_some_and(|n| matches!(n, "400" | "500" | "1000" | "2000" | "3000" | "4000" | "4500" | "5000" | "5500" | "6000"))
        && matches!(rest, [] | ["6GB" | "8GB" | "12GB"]);
    let ada = matches!(*model, "2000" | "3000" | "3500" | "4000" | "5000" | "6000")
        && matches!(rest, ["ADA"] | ["ADA", "GENERATION"] | ["SFF", "ADA"] | ["SFF", "ADA", "GENERATION"]);
    ampere || ada
}

/// What the run lacks; nothing while the card is not known.
fn lacks() -> Option<Lacks> {
    route().and_then(Result::err)
}

/// `LEONIDA_DLSS_NR_ANY_CARD=1`: neural rendering is asked of NGX on any card,
/// not only a GeForce RTX 50 one. Whether NGX takes it is NGX's to say. On
/// an RTX 20, 30 or 40 card the compatibility DLL, when there, goes first.
fn any_card() -> bool {
    any_card_of(std::env::var("LEONIDA_DLSS_NR_ANY_CARD").ok().as_deref())
}

fn any_card_of(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "on" | "true"))
}

/// For the settings menu: why neural rendering cannot be turned on in this
/// run; none where it can (or before the card is known).
pub fn missing() -> Option<&'static str> {
    lacks().map(|l| {
        leonida_core::i18n::text(match l {
            Lacks::Card => "status.neural_needs_card",
            Lacks::Dll => "status.neural_no_dll",
            Lacks::Compat => "status.neural_no_compat",
            Lacks::Driver => "status.neural_needs_driver",
            Lacks::DriverUnknown => "status.neural_driver_unknown",
        })
    })
}

/// DLSS is the upscaler that answers ([`now`] asks nothing else of it).
pub(crate) fn now(dlss_answers: bool) -> Now {
    now_of(asked(), GIVEN_UP.get().is_some() || lacks().is_some(), dlss_answers && LIVE.load(Relaxed) != 0)
}

fn now_of(asked: bool, given_up: bool, live: bool) -> Now {
    match (asked, given_up, live) {
        (false, ..) => Now::Off,
        (_, true, _) => Now::Failed,
        (_, _, true) => Now::Running,
        _ => Now::Waiting,
    }
}

/// 1 while the feature lives and its last evaluation was recorded.
static LIVE: AtomicU32 = AtomicU32::new(0);

/// For the settings menu: whether it runs, or why not.
pub fn status() -> String {
    use leonida_core::i18n::{format, text};
    // Said while it is off too: on is not offered then.
    if let Some(why) = missing() {
        return why.to_owned();
    }
    match now(crate::dlss::upscaler() == crate::dlss::DLSS) {
        Now::Off => text("status.neural_off").to_owned(),
        Now::Running => text("status.neural_active").to_owned(),
        Now::Waiting if crate::dlss::upscaler() != crate::dlss::DLSS => text("status.neural_needs_dlss").to_owned(),
        Now::Waiting if route() == Some(Ok(Route::Direct)) && apart::waits() => text("status.neural_generation").to_owned(),
        Now::Waiting if PAUSED.load(Relaxed) != 0 => {
            format("status.neural_paused", &[&PAUSED.load(Relaxed)])
        }
        Now::Waiting if NO_ROOM.load(Relaxed) => text("status.neural_no_room").to_owned(),
        Now::Waiting => text("status.neural_next_frame").to_owned(),
        Now::Failed => format("status.not_there", &[&GIVEN_UP.get().map_or("", String::as_str)]),
    }
}

/// u0 the upscaled picture (read and written), u1 `shown`, u2 `reworked`;
/// b0 the picture's size, whether it is linear HDR (FFX_HDR), how much of a
/// light's own brightness stays at least (0: as the network has it), and the size
/// `shown` and `reworked` are of (the `_scaled` passes; the others are for a
/// network that works at the picture's own).
const PASSES: &str = r#"
cbuffer Picture : register(b0) { uint2 size; uint hdr; float lights; uint2 work; };
RWTexture2D<float4> upscaled : register(u0);
RWTexture2D<float4> shown : register(u1);
RWTexture2D<float4> reworked : register(u2);
static const float GAMMA = 2.2;
// The linear level the tone map takes to one half.
static const float HALF = 1.0;
// How many times brighter than it was the network may make a pixel, and the level below which it counts as this dark.
static const float BRIGHTER = 8.0;
static const float DARK = 1e-3;
float3 to_linear(float3 c) { return pow(saturate(c), GAMMA); }

// The network turns what is bright in a dark scene grey: lamps, signs, beacons. What is bright as shown (from `LIT_FROM` on, wholly from
// `LIT_FULL`) keeps `lights` of each of its colours: the result goes toward the picture as it was by the smallest share that is enough. What the
// network does not darken stays as it made it. Both are linear light. The rule and its numbers: NOTICE.md.
static const float LIT_FROM = 0.6;
static const float LIT_FULL = 0.9;
float3 keep_lights(float3 before, float3 result) {
    if (lights <= 0.0) return result;
    float largest = max(max(before.r, before.g), before.b);
    // As a screen shows it: rolled off, then coded as sRGB.
    float rolled = largest / sqrt(largest * largest + 1.0);
    float level = rolled <= 0.0031308 ? rolled * 12.92 : 1.055 * pow(rolled, 1.0 / 2.4) - 0.055;
    float3 least = before * (lights * smoothstep(LIT_FROM, LIT_FULL, level));
    float3 part = result < least ? (least - result) / max(before - result, 1e-6) : 0.0;
    return lerp(result, before, max(max(part.r, part.g), part.b));
}

[numthreads(8, 8, 1)]
void encode(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float3 rgb = upscaled[id.xy].rgb;
    // No number, or infinite: black, which the network leaves alone.
    if (any(isnan(rgb)) || any(isinf(rgb))) rgb = 0.0;
    rgb = max(rgb, 0.0);
    if (!hdr) {
        shown[id.xy] = float4(saturate(rgb), 1.0);
        return;
    }
    float largest = max(max(rgb.r, rgb.g), rgb.b);
    shown[id.xy] = float4(pow(saturate(rgb / (HALF + largest)), 1.0 / GAMMA), 1.0);
}

[numthreads(8, 8, 1)]
void decode(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float4 c = upscaled[id.xy];
    if (!hdr) {
        float3 made = reworked[id.xy].rgb;
        if (any(isnan(made)) || any(isinf(made))) return;
        made = saturate(made);
        if (lights > 0.0) made = pow(saturate(keep_lights(to_linear(c.rgb), to_linear(made))), 1.0 / GAMMA);
        upscaled[id.xy] = float4(made, c.a);
        return;
    }
    float3 made = reworked[id.xy].rgb;
    if (any(isnan(made)) || any(isinf(made))) return;
    float3 was = c.rgb;
    if (any(isnan(was)) || any(isinf(was))) was = 0.0;
    float largest = max(max(max(was.r, was.g), was.b), 0.0);
    // The answer taken back by what `encode` divided by: the picture times what the network changed, in one colour.
    float3 rgb = to_linear(made) * (HALF + largest);
    // At most so much brighter than it was, all three channels by the same factor: a channel held back or let go by
    // itself tints the dark edges on which the network still answers the bright picture of a frame before.
    float most = BRIGHTER * max(largest, DARK);
    float brightest = max(max(rgb.r, rgb.g), rgb.b);
    if (brightest > most) rgb *= most / brightest;
    upscaled[id.xy] = float4(keep_lights(max(was, 0.0), rgb), c.a);
}

// The network's picture is smaller than the output.
// Where the answer goes from a change (below) to a ratio (above), in linear light.
static const float K = 0.05;
float3 number_or_black(float3 c) { return any(isnan(c)) || any(isinf(c)) ? 0.0 : max(c, 0.0); }

[numthreads(8, 8, 1)]
void encode_scaled(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= work)) return;
    // Four taps across the pixel's footprint in the picture, averaged as linear light in the network's range.
    float2 span = float2(size) / float2(work);
    float2 centre = (float2(id.xy) + 0.5) * span;
    float3 sum = 0.0;
    [unroll] for (int i = 0; i < 4; ++i) {
        float2 offset = float2((i & 1) != 0 ? 0.25 : -0.25, (i & 2) != 0 ? 0.25 : -0.25) * span;
        uint2 at = uint2(clamp(int2(floor(centre + offset)), int2(0, 0), int2(size) - 1));
        float3 rgb = number_or_black(upscaled[at].rgb);
        sum += hdr ? rgb / (HALF + max(max(rgb.r, rgb.g), rgb.b)) : to_linear(rgb);
    }
    shown[id.xy] = float4(pow(saturate(sum * 0.25), 1.0 / GAMMA), 1.0);
}

[numthreads(8, 8, 1)]
void decode_scaled(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    // What the network was shown and what it gave, enlarged alike.
    float2 at = (float2(id.xy) + 0.5) * float2(work) / float2(size) - 0.5;
    int2 corner = int2(floor(at));
    float2 part = at - float2(corner);
    float3 from = 0.0;
    float3 to = 0.0;
    [unroll] for (int i = 0; i < 4; ++i) {
        int2 next = int2(i & 1, i >> 1);
        uint2 tap = uint2(clamp(corner + next, int2(0, 0), int2(work) - 1));
        float2 share = lerp(1.0 - part, part, float2(next));
        from += shown[tap].rgb * share.x * share.y;
        to += reworked[tap].rgb * share.x * share.y;
    }
    if (any(isnan(to)) || any(isinf(to))) return;
    float4 c = upscaled[id.xy];
    float3 was = number_or_black(c.rgb);
    float3 before = hdr ? was : to_linear(was);
    float3 rgb = max((before + K) * (to_linear(to) + K) / (to_linear(from) + K) - K, 0.0);
    // As in `decode`: at most so much brighter, all three channels by the same factor.
    float most = BRIGHTER * max(max(max(before.r, before.g), before.b), DARK);
    float brightest = max(max(rgb.r, rgb.g), rgb.b);
    if (brightest > most) rgb *= most / brightest;
    rgb = keep_lights(before, rgb);
    upscaled[id.xy] = float4(hdr ? rgb : pow(saturate(rgb), 1.0 / GAMMA), c.a);
}
"#;

/// When a feature may be made, while there is none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pace {
    #[default]
    Now,
    /// The one before was let go: once the lists that hold it have run, so its
    /// card memory is back before the budget is looked at, or at this time.
    Leaving(Instant),
    /// The card had no room: looked at again at this time.
    Short(Instant),
}

/// The longest a new feature waits for the one before it to go.
const LEAVING: Duration = Duration::from_secs(1);
/// Between two looks at a card that had no room.
const SHORT: Duration = Duration::from_secs(5);

impl Pace {
    /// `gone`: nothing holds the feature before any more.
    fn due(self, now: Instant, gone: bool) -> bool {
        match self {
            Pace::Now => true,
            Pace::Leaving(until) => gone || now >= until,
            Pace::Short(until) => now >= until,
        }
    }
}

/// A choice that makes the feature again is taken once it has stood for a
/// moment: the feature in use goes on while the player goes through the
/// values.
struct Debounced<T> {
    applied: T,
    pending: Option<(T, Instant)>,
}

impl<T: Copy + PartialEq> Debounced<T> {
    fn new(applied: T) -> Self {
        Self { applied, pending: None }
    }

    fn update(&mut self, requested: T, now: Instant) -> T {
        const DEBOUNCE: Duration = Duration::from_millis(250);
        match self.pending {
            _ if requested == self.applied => self.pending = None,
            Some((value, since)) if value == requested => {
                if now.duration_since(since) >= DEBOUNCE {
                    self.applied = value;
                    self.pending = None;
                }
            }
            _ => self.pending = Some((requested, now)),
        }
        self.applied
    }
}

/// Root constants of the passes: the output's size, HDR, how much of a light stays, the
/// network's size.
const CONSTANTS: u32 = 6;
/// Dispatches whose three views are kept before their slots come round again.
const RING: u32 = 64;

struct Passes {
    root: ID3D12RootSignature,
    encode: ID3D12PipelineState,
    decode: ID3D12PipelineState,
    encode_scaled: ID3D12PipelineState,
    decode_scaled: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
}

impl Passes {
    fn new(device: &ID3D12Device) -> windows::core::Result<Passes> {
        Self::of(PASSES, device)
    }

    /// [`Passes::new`] with `source` for [`PASSES`] (the tests give an earlier one).
    fn of(source: &str, device: &ID3D12Device) -> windows::core::Result<Passes> {
        use windows::core::s;
        let encode = crate::host::compile(source, s!("encode"), s!("cs_5_1"))?;
        let decode = crate::host::compile(source, s!("decode"), s!("cs_5_1"))?;
        let encode_scaled = crate::host::compile(source, s!("encode_scaled"), s!("cs_5_1"))?;
        let decode_scaled = crate::host::compile(source, s!("decode_scaled"), s!("cs_5_1"))?;
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 3,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        };
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            ..Default::default()
        };
        // SAFETY: descriptions that point at live data through the calls; the
        // blob's bytes are used before it is dropped.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let pipeline = |code: &[u8]| -> windows::core::Result<ID3D12PipelineState> {
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                })
            };
            let (encode, decode) = (pipeline(&encode)?, pipeline(&decode)?);
            let (encode_scaled, decode_scaled) = (pipeline(&encode_scaled)?, pipeline(&decode_scaled)?);
            let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: RING * 3,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(Passes {
                root,
                encode,
                decode,
                encode_scaled,
                decode_scaled,
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
            })
        }
    }

    /// The passes before and after a network that works at `work` over an
    /// output of `size`.
    fn around(&self, size: [u32; 2], work: [u32; 2]) -> [&ID3D12PipelineState; 2] {
        if size == work { [&self.encode, &self.decode] } else { [&self.encode_scaled, &self.decode_scaled] }
    }

    /// Records `pipeline` over the three pictures, their views made in the
    /// ring's next slots. `sizes`: the output's and the network's; it runs
    /// over `over` pixels, one of the two. `lights`: how much of a light's own
    /// brightness stays at least, for the pass after the network.
    #[allow(clippy::too_many_arguments)]
    fn dispatch(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        pipeline: &ID3D12PipelineState,
        pictures: [(&ID3D12Resource, DXGI_FORMAT); 3],
        [size, work]: [[u32; 2]; 2],
        over: [u32; 2],
        hdr: bool,
        lights: f32,
    ) {
        let constants = [size[0], size[1], u32::from(hdr), lights.to_bits(), work[0], work[1]];
        let slot = self.next.fetch_add(1, Relaxed) % RING * 3;
        // SAFETY: an open list; slots of our heap; live resources; our heap,
        // root signature and pipelines, which live as long as the process.
        unsafe {
            for (at, (picture, format)) in pictures.into_iter().enumerate() {
                let cpu = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.cpu + (slot as usize + at) * self.step as usize };
                let view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                };
                device.CreateUnorderedAccessView(picture, None::<&ID3D12Resource>, Some(&view), cpu);
                crate::shows::wrote(cpu, Some(picture), "as a view of the passes around neural rendering");
            }
            list.SetDescriptorHeaps(&[Some(self.views.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(pipeline);
            list.SetComputeRoot32BitConstants(0, CONSTANTS, constants.as_ptr().cast(), 0);
            let table = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.gpu + u64::from(slot) * u64::from(self.step) };
            list.SetComputeRootDescriptorTable(1, table);
            list.Dispatch(over[0].div_ceil(8), over[1].div_ceil(8), 1);
        }
    }
}

/// One pass of the network: a feature of the DLL's with its parameter map
/// and its own history.
struct Stage {
    handle: usize,
    params: usize,
    /// The context dispatch that would follow its last evaluation.
    next_dispatch: std::sync::atomic::AtomicU64,
}

/// The passes ([`Stage`], one at level 1) and the pictures they read and
/// write. Every list that used them holds a share until it has run.
struct Feature {
    /// At least one; the first reads `shown`.
    stages: Vec<Stage>,
    release: crate::dlss::ReleaseFeature,
    destroy: crate::dlss::DestroyParams,
    shown: ID3D12Resource,
    reworked: ID3D12Resource,
    /// The third picture, for passes two and three; none at level 1.
    ping: Option<ID3D12Resource>,
    output: [u32; 2],
    /// The network's size, its pictures' too ([`work_size`]).
    work: [u32; 2],
    /// The surfaces' strength it was made with.
    detail: f32,
    /// The level it was made for ([`wanted_level`]); it may have fewer
    /// stages, where the card had no room for more.
    level: u32,
    /// Whose feature it is. Dropped after the feature is released: the
    /// compatibility DLL is shut down only after its last feature.
    via: Via,
}

impl Feature {
    /// What pass `at` reads and writes: the first from `shown` into
    /// `reworked`, the next ones in turn between `reworked` and `ping`.
    fn pass_pictures(&self, at: usize) -> Option<(&ID3D12Resource, &ID3D12Resource)> {
        let ping = self.ping.as_ref();
        match at {
            0 => Some((&self.shown, &self.reworked)),
            at if at % 2 == 1 => Some((&self.reworked, ping?)),
            _ => Some((ping?, &self.reworked)),
        }
    }
}

/// Where a feature's calls go.
#[derive(Clone)]
enum Via {
    Ngx,
    /// The compatibility DLL, started on the device; its calls run with the
    /// caller's name answered as NGX's core (`caller::scoped`).
    Direct(Arc<direct::Session>),
}

impl Via {
    fn calls(&self, ngx: &Ngx) -> direct::Calls {
        match self {
            Via::Ngx => direct::Calls { create: ngx.create, evaluate: ngx.evaluate, release: ngx.release },
            Via::Direct(session) => session.calls,
        }
    }

    fn call<T>(&self, call: impl FnOnce() -> T) -> T {
        match self {
            Via::Ngx => call(),
            Via::Direct(_) => caller::scoped(call),
        }
    }
}

/// The compatibility DLL while neural rendering is on through it; its
/// features hold it too.
static SESSION: Mutex<Option<Arc<direct::Session>>> = Mutex::new(None);
/// [`SESSION`] may hold one (read at each frame without its lock).
static SESSION_HELD: AtomicBool = AtomicBool::new(false);

/// The route's calls for a new feature: the compatibility DLL started on the
/// device first where it is the route (the one still alive, if any).
fn via(ngx: &Ngx, device: &ID3D12Device) -> Option<Via> {
    if route() != Some(Ok(Route::Direct)) {
        return Some(Via::Ngx);
    }
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(open) = session.as_ref() {
        return Some(Via::Direct(open.clone()));
    }
    match direct::compat(&searched()).and_then(|compat| direct::session(compat, device, ngx)) {
        Ok(open) => {
            *session = Some(open.clone());
            SESSION_HELD.store(true, Relaxed);
            Some(Via::Direct(open))
        }
        Err(why) => {
            // (Each reason names the compatibility DLL or the driver.)
            give_up(format_args!("{why}"));
            None
        }
    }
}

/// Room on the card for our two pictures of `output` (a lower bound: the
/// feature's own memory comes on top, and its making may still be refused).
/// `memory`: the card's budget and use, as [`crate::host::Host::video_memory`]
/// gives them; unknown is no room.
fn fits_budget(memory: Option<[u64; 4]>, output: [u32; 2]) -> bool {
    let Some([budget, used, ..]) = memory else { return false };
    let pixels = u64::from(output[0]) * u64::from(output[1]);
    budget.saturating_sub(used) >= pixels.saturating_mul(2 * 8)
}

// SAFETY: the core's objects are used under `crate::dlss::lock`; D3D12
// objects are free-threaded.
unsafe impl Send for Feature {}
// SAFETY: as above.
unsafe impl Sync for Feature {}

impl Drop for Feature {
    fn drop(&mut self) {
        let _held = crate::dlss::lock();
        for stage in &self.stages {
            // SAFETY: a handle of the DLL that made it and a map from the
            // core, used by nothing still to run (every list that evaluated
            // it held a share).
            unsafe {
                let result = self.via.call(|| (self.release)(stage.handle as *mut c_void));
                if !succeeded(result) {
                    tracing::warn!(result = %result_text(result), "DLSS NR: the feature could not be released");
                }
                (self.destroy)(stage.params as *mut Params);
            }
        }
    }
}

/// Why, once given up.
static GIVEN_UP: OnceLock<String> = OnceLock::new();
static FEATURE: Mutex<Slot> =
    Mutex::new(Slot { feature: None, before: Weak::new(), pace: Pace::Now, asked: None });

/// The feature, or when the next one may be made.
struct Slot {
    feature: Option<Arc<Feature>>,
    /// The feature let go last; lists still to run may hold it.
    before: Weak<Feature>,
    pace: Pace,
    /// The network's size and the surfaces' strength, which are taken when
    /// the feature is made.
    asked: Option<Debounced<(f32, f32)>>,
}

impl Slot {
    /// The scale and the surfaces' strength the feature is to be made with:
    /// those asked for, once they have stood for a moment.
    fn settled(&mut self, look: &Look, now: Instant) -> (f32, f32) {
        let asked = (look.scale, look.strengths[STRUCTURE]);
        self.asked.get_or_insert_with(|| Debounced::new(asked)).update(asked, now)
    }

    /// Takes the feature out, for the caller to drop outside the lock.
    fn let_go(&mut self) -> Option<Arc<Feature>> {
        let old = self.feature.take();
        self.pace = match &old {
            Some(old) => {
                self.before = Arc::downgrade(old);
                Pace::Leaving(Instant::now() + LEAVING)
            }
            // (The one before may still be going.)
            None if matches!(self.pace, Pace::Leaving(_)) => self.pace,
            None => Pace::Now,
        };
        old
    }
}
/// The card had no room for a feature at the last look ([`Pace::Short`]), for
/// the settings menu.
static NO_ROOM: AtomicBool = AtomicBool::new(false);
/// [`FEATURE`] may hold one (read at each frame without its lock).
static HELD: AtomicBool = AtomicBool::new(false);

/// How it makes way for the title when the card's memory is short.
static BACKOFF: Mutex<backoff::Backoff> = Mutex::new(backoff::Backoff::NEW);
/// The frames with room it waits for while it does, else 0 (for the menu, and
/// read at each frame without the lock).
static PAUSED: AtomicU32 = AtomicU32::new(0);

/// What the card's own memory in use grew by when the feature was last made, and for which size of the network's pictures.
static COST: Mutex<Option<([u32; 2], u64)>> = Mutex::new(None);

/// Beyond what the feature took last time: the game's own use goes up and down by as much from one second to the next.
const RETURN_MARGIN: u64 = 256 << 20;

/// Whether a paused feature may come back: there is room for its pictures, and for all it took the last time it was made at this
/// size. Asked for its pictures alone it came back to a card with 60 MiB to spare, went over the budget with the frame after its
/// making and was let go again: a pause of the game each time, for one frame of it.
fn fits_again(memory: Option<[u64; 4]>, work: [u32; 2], cost: Option<([u32; 2], u64)>) -> bool {
    let took = cost.filter(|(size, _)| *size == work).map(|(_, bytes)| bytes + RETURN_MARGIN);
    fits_budget(memory, work) && took.is_none_or(|took| memory.is_some_and(|[budget, used, ..]| budget.saturating_sub(used) >= took))
}

/// Whether neural rendering stays away this frame for want of card memory,
/// the network's pictures at `work`. Extra passes go first, for the run (as
/// one that failed, [`LEVEL_ROOM`]).
fn makes_way(work: [u32; 2]) -> bool {
    if forced() {
        if PAUSED.swap(0, Relaxed) != 0 {
            tracing::info!("DLSS NR: forced on, it does not wait for room on the card");
        }
        *BACKOFF.lock().unwrap_or_else(|e| e.into_inner()) = backoff::Backoff::NEW;
        return false;
    }
    let frame = crate::frame::current();
    let memory = crate::cardmem::figures();
    let (stages, gone) = {
        let slot = FEATURE.lock().unwrap_or_else(|e| e.into_inner());
        (slot.feature.as_ref().map(|f| f.stages.len()), slot.before.strong_count() == 0)
    };
    let mut backoff = BACKOFF.lock().unwrap_or_else(|e| e.into_inner());
    let pressed = backoff.pressed(frame, memory);
    if pressed && stages.is_some_and(|n| n > 1) {
        LEVEL_ROOM.store(LEVEL_MIN, Relaxed);
        backoff.shed();
        tracing::warn!("DLSS NR: the card's memory is short; the extra passes are left out");
        return false;
    }
    let cost = *COST.lock().unwrap_or_else(|e| e.into_inner());
    let fits = fits_again(memory.map(|f| [f.budget, f.used, 0, 0]), work, cost);
    let blocked = backoff.blocked(frame, pressed, gone, stages.is_none(), fits);
    let waits = if blocked { backoff.waits_for().unwrap_or(1) } else { 0 };
    drop(backoff);
    if PAUSED.swap(waits, Relaxed) != waits {
        if blocked {
            tracing::warn!(frames = waits, "DLSS NR: paused, the card's memory is short; back after so many frames with room");
        } else {
            tracing::info!("DLSS NR: there is room on the card again");
        }
    }
    blocked
}

fn give_up(why: std::fmt::Arguments<'_>) {
    LIVE.store(0, Relaxed);
    if GIVEN_UP.set(why.to_string()).is_ok() {
        tracing::warn!("DLSS NR: off for this run, the picture stays as DLSS made it: {why}");
    }
}

/// The passes, made at the first call; none once given up.
fn start(host: &crate::host::Host) -> Option<&'static Passes> {
    static PASSES_MADE: OnceLock<Option<Passes>> = OnceLock::new();
    PASSES_MADE
        .get_or_init(|| {
            Passes::new(&host.device).map_err(|e| give_up(format_args!("its passes ({e})"))).ok()
        })
        .as_ref()
}

/// A picture of `size`, in the unordered access state.
fn picture(device: &ID3D12Device, size: [u32; 2]) -> windows::core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: PICTURE,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, WRITTEN, None, &mut made)? };
    let made = made.ok_or_else(windows::core::Error::empty)?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    Ok(made)
}

/// The format shaders read and write a colour texture of `format` in.
fn typed(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_R32G32B32A32_TYPELESS => DXGI_FORMAT_R32G32B32A32_FLOAT,
        DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R10G10B10A2_TYPELESS => DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
        f => f,
    }
}

/// A transition of one of our pictures.
fn transition(
    list: &ID3D12GraphicsCommandList,
    picture: &ID3D12Resource,
    [before, after]: [D3D12_RESOURCE_STATES; 2],
) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer the barrier never releases.
                pResource: unsafe { std::mem::transmute_copy(picture) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    // SAFETY: an open list and a live resource.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// Every unordered access before is done before any after.
fn writes_done(list: &ID3D12GraphicsCommandList) {
    let barrier = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
    // SAFETY: an open list; no resource named: all of them.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// What the title's upscaler dispatch gave (`crate::dlss` `dispatch`).
pub(crate) struct Inputs {
    /// The host copies: the upscaled picture in the unordered access layout,
    /// depth and motion vectors as shaders read them.
    pub output: *mut c_void,
    pub depth: *mut c_void,
    pub vectors: *mut c_void,
    pub render: [u32; 2],
    pub vectors_scale: [f32; 2],
    /// The vectors are at the output's size, not the render's.
    pub vectors_at_output: bool,
    pub depth_inverted: bool,
    /// The output is linear HDR (FFX_HDR), not a 0 to 1 picture.
    pub hdr: bool,
    pub reset: bool,
    /// The context dispatch's number: one that does not follow the last
    /// evaluation restarts the history.
    pub dispatch: u64,
}

/// Why a pass's feature was not made: the core gave no map, or the DLL no
/// feature; with the result.
#[derive(Clone, Copy, Debug)]
enum Unmade {
    Params(u32),
    Feature(u32),
}

/// Makes one pass's feature for pictures of `work`, recorded into `list`, with
/// the surfaces' strength `detail`. The caller holds `crate::dlss::lock`. On a
/// failure the map is destroyed.
fn make_stage(ngx: &Ngx, via: &Via, list: &HostList, work: [u32; 2], detail: f32) -> Result<Stage, Unmade> {
    let calls = via.calls(ngx);
    let mut params = std::ptr::null_mut();
    // SAFETY: the core's exports; they write the map's pointer. The
    // compatibility DLL is given a capability map, as it was tried with.
    let result = unsafe {
        match via {
            Via::Ngx => (ngx.allocate)(&mut params),
            Via::Direct(_) => (ngx.capability)(&mut params),
        }
    };
    if !succeeded(result) || params.is_null() {
        return Err(Unmade::Params(result));
    }
    let map = Map { params, layout: ngx.layout };
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    map.set_u32(c"DLSSNR.Width", work[0]);
    map.set_u32(c"DLSSNR.Height", work[1]);
    map.set_u32(c"DLSSNR.Hint.Render.Preset", 0);
    map.set_f32(c"DLSSNR.ScalingRatio", 1.0);
    // Its card memory goes with it, at a new size or turned off in the menu.
    map.set_i32(c"FreeMemOnReleaseFeature", 1);
    // Max quality. The DLL takes 2, 4 and 5 only: another fails the making.
    map.set_i32(c"PerfQualityValue", 2);
    // What the network takes of the look when it is made; nothing is said of
    // it for a look that leaves both at their defaults, as before.
    if detail != STRENGTHS[STRUCTURE].1 {
        map.set_f32(c"DLSSNR.LocalStructureStrength", detail);
    }
    if look().auto_mask {
        map.set_i32(c"DLSSNR.UseAutoMask", 1);
    }
    // On, and no interface pictures: none is given.
    map.set_u32(c"DLSSNR.Enabled", 1);
    for name in [c"DLSSNR.ControlMask", c"DLSSNR.UI", c"DLSSNR.UIAlpha", c"DLSSNR.Backbuffer"] {
        map.set_resource(name, std::ptr::null_mut());
    }
    for picture in ["UI", "UIAlpha", "Backbuffer"] {
        for field in ["SubrectBaseX", "SubrectBaseY", "SubrectWidth", "SubrectHeight"] {
            map.set_u32(&CString::new(format!("DLSSNR.{picture}{field}")).unwrap_or_default(), 0);
        }
    }
    let mut handle = std::ptr::null_mut();
    // SAFETY: an open host list, a map of the core's and its out pointer.
    let result =
        via.call(|| unsafe { (calls.create)(list.list.as_raw(), NGX_FEATURE_NEURAL_RENDERING, params, &mut handle) });
    if !succeeded(result) || handle.is_null() {
        // SAFETY: a map from the core, which no feature uses.
        unsafe { (ngx.destroy)(params) };
        return Err(Unmade::Feature(result));
    }
    Ok(Stage { handle: handle as usize, params: params as usize, next_dispatch: 0.into() })
}

/// Card memory an extra pass is counted at: about what the first one takes
/// (NGX tells nothing of a feature's memory before its making).
const EXTRA_PASS: u64 = 1 << 30;
/// Left free past an extra pass, for the title's streaming.
const EXTRA_MARGIN: u64 = 256 << 20;

/// Room on the card for one more pass at `output`, and for the third
/// picture where it is not made yet (`ping`). `memory` as [`fits_budget`]
/// takes it; unknown is no room.
fn fits_extra(memory: Option<[u64; 4]>, output: [u32; 2], ping: bool) -> bool {
    let Some([budget, used, ..]) = memory else { return false };
    let picture = if ping { u64::from(output[0]) * u64::from(output[1]) * 8 } else { 0 };
    budget.saturating_sub(used) >= EXTRA_PASS + EXTRA_MARGIN + picture
}

/// Makes the feature for an output of `output`, the network's pictures at
/// `work` and the surfaces at strength `detail`, with up to `level` passes,
/// on a list of its own, run and waited for: it is evaluated from the next
/// frame on. None: given up, or no room on the card yet ([`NO_ROOM`], the
/// direct route only). The first pass is needed; an extra one the card has
/// no room for, or whose making fails, is left out.
fn make(
    ngx: &Ngx,
    host: &crate::host::Host,
    output: [u32; 2],
    (work, detail): ([u32; 2], f32),
    level: u32,
) -> Option<Feature> {
    let device = &host.device;
    let via = via(ngx, device)?;
    let no_room = matches!(via, Via::Direct(_)) && !forced() && !fits_budget(host.video_memory(), work);
    if NO_ROOM.swap(no_room, Relaxed) != no_room && no_room {
        tracing::warn!(
            output = format_args!("{}x{}", output[0], output[1]),
            "DLSS NR: too little card memory left for its pictures; the picture stays as DLSS made it, looked at \
             again every {} s",
            SHORT.as_secs()
        );
    }
    if no_room {
        return None;
    }
    let pictures = picture(device, work).and_then(|shown| Ok((shown, picture(device, work)?)));
    let (shown, reworked) = pictures.map_err(|e| give_up(format_args!("its pictures ({e})"))).ok()?;
    let list = host.new_list().map_err(|e| give_up(format_args!("a list for its making ({e})"))).ok()?;
    let calls = via.calls(ngx);
    let own_used = || crate::host::host().and_then(|h| h.video_memory_groups()).map(|[own, _]| own[1]);
    let before = own_used();
    let held = crate::dlss::lock();
    let mut stages = Vec::with_capacity(level as usize);
    let mut ping = None;
    let unmade = make_stage(ngx, &via, &list, work, detail).map(|first| stages.push(first)).err();
    while unmade.is_none() && (stages.len() as u32) < level {
        let pass = stages.len() + 1;
        if !fits_extra(host.video_memory(), work, ping.is_none()) {
            tracing::warn!(pass, level, "DLSS NR: too little card memory left for another pass; fewer are run");
            break;
        }
        if ping.is_none() {
            match picture(device, work) {
                Ok(made) => ping = Some(made),
                Err(e) => {
                    tracing::warn!(pass, level, "DLSS NR: no third picture for another pass ({e}); fewer are run");
                    break;
                }
            }
        }
        match make_stage(ngx, &via, &list, work, detail) {
            Ok(stage) => stages.push(stage),
            Err(Unmade::Params(result) | Unmade::Feature(result)) => {
                tracing::warn!(
                    pass,
                    level,
                    result = %result_text(result),
                    "DLSS NR: another pass could not be made; fewer are run"
                );
                break;
            }
        }
    }
    drop(held);
    // Run before anything evaluates the feature (the next frame).
    list.close();
    host.execute(&[&list]);
    if let Some(why) = unmade {
        match (why, &via) {
            (Unmade::Params(result), _) => give_up(format_args!("no parameters ({})", result_text(result))),
            (Unmade::Feature(result), Via::Ngx) => give_up(format_args!(
                "NGX made no feature ({}); it needs nvngx_dlssnr.dll as NVIDIA signed it, in LEONIDA_DLSS_NR_DIR or \
                 beside nvngx_dlss.dll",
                result_text(result)
            )),
            (Unmade::Feature(result), Via::Direct(_)) if result == direct::OUT_OF_DATE => {
                give_up(format_args!("{}", direct::UPDATE))
            }
            (Unmade::Feature(result), Via::Direct(_)) => give_up(format_args!(
                "the compatibility DLL made no feature ({}); check the driver and the dlss-nr-compat runtime",
                result_text(result)
            )),
        }
        return None;
    }
    // A single pass needs no third picture.
    if stages.len() == 1 {
        ping = None;
    }
    let pictures = if ping.is_some() { 3 } else { 2 };
    let grew = before.zip(own_used()).map(|(b, a)| a as i64 - b as i64);
    if let Some(bytes) = grew.and_then(|grew| u64::try_from(grew).ok()) {
        *COST.lock().unwrap_or_else(|e| e.into_inner()) = Some((work, bytes));
    }
    tracing::info!(
        output = format_args!("{}x{}", output[0], output[1]),
        network = format_args!("{}x{}", work[0], work[1]),
        through = if matches!(via, Via::Direct(_)) { "the compatibility DLL (direct)" } else { "NGX" },
        look = ?look(),
        passes = stages.len(),
        level,
        pictures_mb = (u64::from(work[0]) * u64::from(work[1]) * 8 * pictures) >> 20,
        card_mb = grew.map(|grew| grew >> 20),
        "DLSS NR: feature made (pictures_mb: our pictures, counted with sharpening; card_mb: what the card's own \
         memory in use grew by around the feature's making, by the system's count)"
    );
    Some(Feature {
        stages,
        release: calls.release,
        destroy: ngx.destroy,
        shown,
        reworked,
        ping,
        output,
        work,
        detail,
        level,
        via,
    })
}

/// Turned off, or given up: the feature goes, with its card memory, once the
/// lists that evaluated it have run (each holds a share).
fn let_go() {
    let feature = HELD.swap(false, Relaxed);
    // Whether a feature was made or not (a failed making after its start).
    let session = SESSION_HELD.swap(false, Relaxed);
    if !feature && !session {
        return;
    }
    LIVE.store(0, Relaxed);
    NO_ROOM.store(false, Relaxed);
    MADE_LEVEL.store(0, Relaxed);
    let old = FEATURE.lock().unwrap_or_else(|e| e.into_inner()).let_go();
    let session = if session { SESSION.lock().unwrap_or_else(|e| e.into_inner()).take() } else { None };
    // Outside the locks: the last share releases the feature, then shuts the
    // compatibility DLL down.
    drop(old);
    drop(session);
}

/// The feature for an output of `size`; none on a frame that stays as DLSS
/// made it. One of another size or look is let go first, the next made at a
/// later frame, once its card memory is back ([`Pace`]).
fn current(ngx: &Ngx, host: &crate::host::Host, size: [u32; 2]) -> Option<Arc<Feature>> {
    let level = wanted_level(host);
    let mut slot = FEATURE.lock().unwrap_or_else(|e| e.into_inner());
    let remake = REMAKE.swap(false, Relaxed);
    let (scale, detail) = slot.settled(&look(), Instant::now());
    let work = work_size(size, scale);
    if let Some(f) = &slot.feature {
        if f.output == size && f.work == work && f.detail == detail && f.level == level && !remake {
            return Some(f.clone());
        }
        LIVE.store(0, Relaxed);
        HELD.store(false, Relaxed);
        MADE_LEVEL.store(0, Relaxed);
        let old = slot.let_go();
        // Outside the lock: the last share releases the feature.
        drop(slot);
        drop(old);
        return None;
    }
    if !slot.pace.due(Instant::now(), slot.before.strong_count() == 0) {
        return None;
    }
    // Made on a list of its own: this frame stays as DLSS made it too.
    slot.feature = make(ngx, host, size, (work, detail), level).map(Arc::new);
    HELD.store(slot.feature.is_some(), Relaxed);
    MADE_LEVEL.store(slot.feature.as_ref().map_or(0, |f| f.stages.len() as u32), Relaxed);
    slot.pace = if NO_ROOM.load(Relaxed) { Pace::Short(Instant::now() + SHORT) } else { Pace::Now };
    None
}

/// DLSS's evaluation was recorded into `list`: neural rendering behind it,
/// over the same output, where it is asked for.
pub(crate) fn record(ngx: &Ngx, list: &HostList, state: &mut crate::draw::State, inputs: &Inputs) {
    if !asked() || GIVEN_UP.get().is_some() || lacks().is_some() {
        let_go();
        // (A wait for room is not shortened by turning it off and on.)
        if PAUSED.load(Relaxed) != 0 {
            BACKOFF.lock().unwrap_or_else(|e| e.into_inner()).off(crate::frame::current());
        }
        return;
    }
    // Diagnostics: on and off in turn (`LEONIDA_AB=<s>,LEONIDA_DLSS_NR`).
    #[cfg(feature = "diagnostics")]
    if crate::ab::pick("LEONIDA_DLSS_NR") == Some(false) {
        return;
    }
    let Some(host) = crate::host::host() else { return };
    let Some(passes) = start(host) else { return };
    // SAFETY: the host copy of the title's output, alive through this call.
    let Some(output) = (unsafe { ID3D12Resource::from_raw_borrowed(&inputs.output) }) else { return };
    // SAFETY: a live resource.
    let desc = unsafe { output.GetDesc() };
    let size = [desc.Width as u32, desc.Height];
    if makes_way(work_size(size, look().scale)) {
        let_go();
        return;
    }
    if route() == Some(Ok(Route::Direct)) && !apart::runs(crate::frame::current()) {
        let_go();
        return;
    }
    crate::cardzones::own(list, "layer: DLSS neural rendering");
    #[cfg(feature = "diagnostics")]
    list.note_op(|| "DLSS neural rendering (ours), over DLSS's output".to_owned());
    let Some(feature) = current(ngx, host, size) else { return };
    let _direct = list.list.section();
    let l = &list.list;
    let target = (output, typed(desc.Format));
    writes_done(l);
    let encode = [target, (&feature.shown, PICTURE), (&feature.reworked, PICTURE)];
    let work = feature.work;
    let [before, after] = passes.around(size, work);
    passes.dispatch(&host.device, l, before, encode, [size, work], work, inputs.hdr, 0.0);
    // The picture the last pass that ran wrote its answer into.
    let mut answer = None;
    for (at, stage) in feature.stages.iter().enumerate() {
        let Some((from, into)) = feature.pass_pictures(at) else { break };
        transition(l, from, [WRITTEN, READ]);
        let result = {
            let _held = crate::dlss::lock();
            let map = Map { params: stage.params as *mut Params, layout: ngx.layout };
            set_inputs(&map, stage, [from, into], [feature.output, work], inputs);
            let evaluate = feature.via.calls(ngx).evaluate;
            // (For a lost card's report: whether it stood in this.)
            let noted = crate::standing::upscales(l, CARD);
            // SAFETY: an open host list, a live feature and its map, of the
            // DLL that made it.
            let result = feature.via.call(|| unsafe {
                evaluate(l.as_raw(), stage.handle as *const c_void, map.params, std::ptr::null())
            });
            if let Some(noted) = noted {
                crate::standing::upscaled(l, noted);
            }
            let next = if succeeded(result) { inputs.dispatch.wrapping_add(1) } else { 0 };
            stage.next_dispatch.store(next, Relaxed);
            result
        };
        transition(l, from, [READ, WRITTEN]);
        writes_done(l);
        if succeeded(result) {
            answer = Some(into);
        } else if at == 0 {
            give_up(format_args!("an evaluation failed ({})", result_text(result)));
            break;
        } else {
            // The passes before stand; the feature is made again without
            // this one.
            tracing::warn!(pass = at + 1, result = %result_text(result), "DLSS NR: a pass failed; fewer are run");
            LEVEL_ROOM.store(at as u32, Relaxed);
            break;
        }
    }
    if let Some(answer) = answer {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::info!("DLSS NR: first evaluation recorded"));
        LIVE.store(1, Relaxed);
        let decode = [target, (&feature.shown, PICTURE), (answer, PICTURE)];
        passes.dispatch(&host.device, l, after, decode, [size, work], size, inputs.hdr, if look().keep_lights { LIGHT_KEPT } else { 0.0 });
        writes_done(l);
    }
    state.after_foreign(list);
    // The list's run needs the feature and its pictures.
    list.hold(Box::new(feature));
}

/// Pass `stage`'s inputs: it reads `from` and writes `into`, both of `work`,
/// for a picture of `output`.
fn set_inputs(
    map: &Map,
    stage: &Stage,
    [from, into]: [&ID3D12Resource; 2],
    [output, work]: [[u32; 2]; 2],
    inputs: &Inputs,
) {
    let vectors = if inputs.vectors_at_output { output } else { inputs.render };
    for (name, resource, size) in [
        ("DLSSNR.Color", from.as_raw(), work),
        ("DLSSNR.Output", into.as_raw(), work),
        ("DLSSNR.Depth", inputs.depth, inputs.render),
        ("DLSSNR.MVec", inputs.vectors, vectors),
    ] {
        let named = |field: &str| CString::new(format!("{name}{field}")).unwrap_or_default();
        map.set_resource(&named(""), resource);
        map.set_u32(&named("SubrectBaseX"), 0);
        map.set_u32(&named("SubrectBaseY"), 0);
        map.set_u32(&named("SubrectWidth"), size[0]);
        map.set_u32(&named("SubrectHeight"), size[1]);
    }
    let scale = |v: f32| if v == 0.0 { 1.0 } else { v };
    map.set_f32(c"DLSSNR.MVecScaleX", scale(inputs.vectors_scale[0]));
    map.set_f32(c"DLSSNR.MVecScaleY", scale(inputs.vectors_scale[1]));
    map.set_i32(c"DLSSNR.DepthInverted", i32::from(inputs.depth_inverted));
    let reset = inputs.reset || stage.next_dispatch.load(Relaxed) != inputs.dispatch;
    map.set_i32(c"DLSSNR.Reset", i32::from(reset));
    map.set_i32(c"DLSSNR.Enabled", 1);
    let look = look();
    map.set_i32(c"DLSSNR.UseAutoMask", i32::from(look.auto_mask));
    map.set_u32(c"DLSSNR.MaskBlendMode", 0);
    map.set_i32(c"DLSSNR.UICorrection", 0);
    if let Some(style) = look.style {
        map.set_u32(c"DLSSNR.Style", style);
    }
    let strengths: [(&CStr, f32); 5] = [
        (c"DLSSNR.Intensity", look.strengths[INTENSITY]),
        (c"DLSSNR.GlobalToneStrength", look.strengths[TONE]),
        (c"DLSSNR.LocalToneStrength", look.local_tone.unwrap_or(look.strengths[TONE])),
        (c"DLSSNR.LocalStructureStrength", look.strengths[STRUCTURE]),
        (c"DLSSNR.SkinStructureStrength", look.strengths[SKIN]),
    ];
    for (name, strength) in strengths {
        map.set_f32(name, strength);
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn forced_on_it_makes_no_way_and_waits_for_nothing() {
        super::ask_force(false);
        {
            let mut backoff = super::BACKOFF.lock().unwrap();
            assert!(backoff.blocked(0, true, true, true, false));
        }
        super::PAUSED.store(300, super::Relaxed);
        super::ask_force(true);
        assert!(super::forced() && !super::makes_way([1920, 1080]));
        assert_eq!(super::PAUSED.load(super::Relaxed), 0);
        assert_eq!(super::BACKOFF.lock().unwrap().waits_for(), None);
        super::ask_force(false);
        assert!(!super::forced());
    }

    #[test]
    fn any_card_is_asked_for_by_one_on_or_true_only() {
        assert!(super::any_card_of(Some("1")));
        assert!(super::any_card_of(Some(" on ")));
        assert!(super::any_card_of(Some("true")));
        assert!(!super::any_card_of(None));
        assert!(!super::any_card_of(Some("0")));
        assert!(!super::any_card_of(Some("yes please")));
    }

    use std::time::Instant;

    use super::{INTENSITY, LEAVING, Lacks, Look, Now, PASSES, Pace, SHORT, SKIN, TONE, now_of, route_of};

    #[test]
    fn strengths_are_given_where_nothing_is_set_and_kept_in_range() {
        let unset = Look::read(|_| None);
        let plain =
            Look { strengths: [1.0, 0.5, 0.5, 0.5], style: None, level: 1, scale: 1.0, local_tone: None, auto_mask: false, keep_lights: false };
        assert_eq!(unset, plain);
        let set = Look::read(|name| {
            Some(
                match name {
                    "LEONIDA_DLSS_NR_INTENSITY" => " 0.25 ",
                    "LEONIDA_DLSS_NR_TONE" => "7",
                    "LEONIDA_DLSS_NR_STRUCTURE" => "NaN",
                    "LEONIDA_DLSS_NR_SKIN" => "-1",
                    "LEONIDA_DLSS_NR_SCALE" => " 50% ",
                    "LEONIDA_DLSS_NR_LOCAL_TONE" => "0.75",
                    "LEONIDA_DLSS_NR_AUTO_MASK" | "LEONIDA_DLSS_NR_KEEP_LIGHTS" => "on",
                    _ => "2",
                }
                .to_owned(),
            )
        });
        let all = Look {
            strengths: [0.25, 1.0, 0.5, 0.0],
            style: Some(2),
            level: 2,
            scale: 0.5,
            local_tone: Some(0.75),
            auto_mask: true,
            keep_lights: true,
        };
        assert_eq!(set, all);
        // The skin can follow the surfaces, and the local contrast light and colour.
        let auto = Look::read(|_| Some("auto".to_owned()));
        assert_eq!((auto.strengths[SKIN], auto.local_tone, auto.scale), (super::SKIN_AUTO, None, 1.0));
        let mut look = auto;
        look.set(SKIN, Some(0.25));
        assert_eq!(look.strengths[SKIN], 0.25);
        look.set(SKIN, Some(-1.0));
        assert_eq!(look.strengths[SKIN], super::SKIN_AUTO);
        look.set(SKIN, None);
        assert_eq!(look.strengths[SKIN], 0.5);
        assert_eq!(Look::read(|_| Some("3".to_owned())).style, None);
    }

    #[test]
    fn a_level_is_read_as_a_number_or_x_and_kept_in_range() {
        use super::level_of;
        assert_eq!(level_of(None), 1);
        assert_eq!(level_of(Some("")), 1);
        assert_eq!(level_of(Some("2")), 2);
        assert_eq!(level_of(Some(" x3 ")), 3);
        assert_eq!(level_of(Some("X2")), 2);
        assert_eq!(level_of(Some("2x")), 2);
        assert_eq!(level_of(Some("0")), 1);
        assert_eq!(level_of(Some("9")), 3);
        assert_eq!(level_of(Some("strong")), 1);
        let level = |text: &'static str| Look::read(move |name| (name == "LEONIDA_DLSS_NR_LEVEL").then(|| text.to_owned())).level;
        assert_eq!(level("x2"), 2);
        assert_eq!(level("nope"), 1);
    }

    #[test]
    fn the_networks_size_is_one_of_four_even_and_never_tiny() {
        use super::{scale_of, scale_text, work_size};
        let of = |text: &str| scale_of(scale_text(text));
        assert_eq!(["1", "0.7", "50%", " 25 % ", "0", "9", "x", "NaN"].map(of), [1.0, 0.75, 0.5, 0.25, 0.25, 1.0, 1.0, 1.0]);
        assert_eq!(scale_of(None), 1.0);
        assert_eq!(work_size([2560, 1440], 1.0), [2560, 1440]);
        assert_eq!(work_size([1281, 721], 1.0), [1281, 721]);
        assert_eq!(work_size([2560, 1440], 0.75), [1920, 1080]);
        assert_eq!(work_size([1281, 721], 0.5), [640, 360]);
        assert_eq!(work_size([1366, 768], 0.25), [342, 192]);
        assert_eq!(work_size([100, 40], 0.25), [64, 40]);
    }

    #[test]
    fn scale_edits_coalesce_and_cancel() {
        use super::Debounced;
        use std::time::Duration;
        let start = Instant::now();
        let ms = Duration::from_millis;
        let mut r = Debounced::new(1.0_f32);
        assert_eq!(r.update(0.75, start), 1.0);
        assert_eq!(r.update(0.5, start + ms(200)), 1.0);
        assert_eq!(r.update(0.5, start + ms(449)), 1.0);
        assert_eq!(r.update(0.5, start + ms(450)), 0.5);
        assert_eq!(r.update(0.75, start + ms(500)), 0.5);
        assert_eq!(r.update(0.5, start + ms(600)), 0.5, "taken back");
        assert_eq!(r.update(0.75, start + ms(800)), 0.5, "from its own start");
    }

    #[test]
    fn a_card_of_8_gb_or_less_stays_at_level_1() {
        use super::level_cap;
        assert_eq!(level_cap(0, 3), 1);
        assert_eq!(level_cap(8 << 30, 3), 1);
        assert_eq!(level_cap(8188 << 20, 2), 1);
        assert_eq!(level_cap(12 << 30, 2), 2);
        assert_eq!(level_cap(16 << 30, 3), 3);
        assert_eq!(level_cap(32 << 30, 1), 1);
        assert_eq!(level_cap(32 << 30, 7), 3);
    }

    #[test]
    fn an_extra_pass_needs_its_memory_and_a_margin_and_unknown_is_none() {
        use super::{EXTRA_MARGIN, EXTRA_PASS, fits_extra};
        let output = [2560, 1440];
        let ping = 2560 * 1440 * 8;
        assert!(!fits_extra(None, output, false));
        let room = |free: u64| Some([free + (4 << 30), 4 << 30, 0, 0]);
        assert!(fits_extra(room(EXTRA_PASS + EXTRA_MARGIN), output, false));
        assert!(!fits_extra(room(EXTRA_PASS + EXTRA_MARGIN), output, true));
        assert!(fits_extra(room(EXTRA_PASS + EXTRA_MARGIN + ping), output, true));
        assert!(!fits_extra(room(EXTRA_PASS), output, false));
        // Past the budget already: no room, no wrap.
        assert!(!fits_extra(Some([1 << 30, 2 << 30, 0, 0]), output, false));
    }

    #[test]
    fn a_strength_of_the_menu_is_kept_in_range_and_default_goes_back() {
        let mut look = Look::read(|_| Some("0.25".to_owned()));
        look.set(TONE, Some(3.0));
        look.set(SKIN, Some(f32::NAN));
        look.set(INTENSITY, None);
        assert_eq!(look.strengths, [1.0, 1.0, 0.25, 0.5]);
    }

    #[test]
    fn it_runs_only_once_a_frame_went_through_the_network() {
        assert_eq!(now_of(false, true, true), Now::Off);
        assert_eq!(now_of(true, true, true), Now::Failed);
        assert_eq!(now_of(true, false, false), Now::Waiting);
        assert_eq!(now_of(true, false, true), Now::Running);
    }

    #[test]
    fn rtx_50_goes_through_ngx_and_earlier_rtx_through_the_compatibility_dll() {
        use super::Card::{Earlier, Other, Rtx50};
        use super::Route::{Direct, Ngx};
        let new = Some(61664);
        let unused = || -> bool { panic!("NGX's folders are not looked at for this route") };
        // RTX 50: NVIDIA's DLL, as before, whatever else is there.
        assert_eq!(route_of(Rtx50, false, false, || true, new), Ok(Ngx));
        assert_eq!(route_of(Rtx50, true, true, || false, new), Err(Lacks::Dll));
        // RTX 20/30/40 with the compatibility DLL: the direct loader, on a
        // driver of 610.88 or newer only (an unknown one is refused).
        assert_eq!(route_of(Earlier, false, true, unused, Some(61088)), Ok(Direct));
        assert_eq!(route_of(Earlier, true, true, unused, new), Ok(Direct));
        assert_eq!(route_of(Earlier, false, true, unused, Some(61087)), Err(Lacks::Driver));
        assert_eq!(route_of(Earlier, false, true, unused, None), Err(Lacks::DriverUnknown));
        // Without it: the launcher's runtime is missing, unless NGX is asked.
        assert_eq!(route_of(Earlier, false, false, unused, new), Err(Lacks::Compat));
        assert_eq!(route_of(Earlier, true, false, || true, new), Ok(Ngx));
        assert_eq!(route_of(Earlier, true, false, || false, new), Err(Lacks::Dll));
        // Other cards: never the compatibility DLL.
        assert_eq!(route_of(Other, false, false, unused, new), Err(Lacks::Card));
        assert_eq!(route_of(Other, true, false, || true, None), Ok(Ngx));
    }

    #[test]
    fn the_pictures_need_room_on_the_card_and_unknown_is_none() {
        let output = [2560, 1440];
        assert!(!super::fits_budget(None, output));
        assert!(!super::fits_budget(Some([100 << 20, 90 << 20, 0, 0]), output));
        assert!(super::fits_budget(Some([8 << 30, 6 << 30, 0, 0]), output));
        // Past the budget already: no room, no wrap.
        assert!(!super::fits_budget(Some([1 << 30, 2 << 30, 0, 0]), output));
    }

    #[test]
    fn a_paused_one_comes_back_only_where_all_it_took_has_room() {
        let work = [2560, 1440];
        let free = |mb: u64| Some([8 << 30, (8 << 30) - (mb << 20), 0, 0]);
        let took = Some((work, 378 << 20));
        assert!(!super::fits_again(free(80), work, took), "its pictures alone would fit");
        assert!(!super::fits_again(free(633), work, took));
        assert!(super::fits_again(free(634), work, took));
        // Never made, or made at another size: its pictures alone, as at the start.
        assert!(super::fits_again(free(80), work, None));
        assert!(super::fits_again(free(80), work, Some(([1280, 720], 378 << 20))));
        assert!(!super::fits_again(None, work, took));
    }

    #[test]
    fn a_feature_waits_for_the_one_before_and_a_full_card_is_not_asked_each_frame() {
        let t = Instant::now();
        assert!(Pace::default().due(t, false));
        // The one before still held by a list: until it is gone, or a second.
        let leaving = Pace::Leaving(t + LEAVING);
        assert!(!leaving.due(t, false));
        assert!(leaving.due(t, true));
        assert!(leaving.due(t + LEAVING, false));
        // No room: the time alone counts, and it comes round again.
        let short = Pace::Short(t + SHORT);
        assert!(!short.due(t, true));
        assert!(!short.due(t + SHORT / 2, true));
        assert!(short.due(t + SHORT, true));
    }

    #[test]
    fn rtx_20_30_and_40_cards_are_told_by_name() {
        for name in [
            "NVIDIA GeForce RTX 2050 Laptop GPU",
            "GeForce RTX 2080Ti",
            "nvidia geforce rtx 3060",
            "NVIDIA GeForce RTX 3070 Ti Laptop GPU",
            "NVIDIA GeForce RTX 4070 Laptop GPU",
            "NVIDIA GeForce RTX 4080 SUPER",
            "NVIDIA GeForce RTX 4090D\0",
            "NVIDIA RTX A4500",
            "RTX A2000 12GB",
            "RTX A5500 Laptop GPU",
            "RTX 2000 Ada Generation",
            "NVIDIA RTX 4000 SFF Ada Generation",
            "NVIDIA RTX 5000 Ada Generation",
            "RTX 3500 Ada Laptop GPU",
        ] {
            assert!(super::earlier_rtx(name), "{name}");
        }
        for name in [
            "NVIDIA GeForce RTX 5090",
            "NVIDIA GeForce RTX 5070 Ti Laptop GPU",
            "NVIDIA GeForce GTX 1080 Ti",
            "GeForce GTX 1660 SUPER",
            "GeForce RTX 2000",
            "GeForce RTX 4090fake",
            "NVIDIA Quadro RTX 5000",
            "RTX PRO 6000 Blackwell Workstation Edition",
            "RTX 5000 Blackwell",
            "RTX A9999",
            "RTX 9000 Ada Generation",
            "AMD Radeon RX 7900 XTX",
            "",
        ] {
            assert!(!super::earlier_rtx(name), "{name}");
        }
    }

    /// With the system's compiler, as at the first dispatch.
    #[test]
    fn the_passes_around_the_network_compile() {
        use windows::core::s;
        for entry in [s!("encode"), s!("decode"), s!("encode_scaled"), s!("decode_scaled")] {
            assert!(crate::host::compile(PASSES, entry, s!("cs_5_1")).is_ok());
        }
    }

    /// What `encode` then `decode` make of `pixels` (the title's linear colour and what the network answers for it, both
    /// linear, the answer as a share of the picture shown: `None` gives the picture back as shown), on the software
    /// device, so that no card is needed.
    fn through_the_passes(passes: &str, pixels: &[([f32; 3], Option<[f32; 3]>)]) -> Vec<[f32; 3]> {
        through_a_network_of(pixels.len() as u32, passes, pixels)
    }

    fn through_a_network_of(work: u32, passes: &str, pixels: &[([f32; 3], Option<[f32; 3]>)]) -> Vec<[f32; 3]> {
        through(work, passes, pixels, true, 0.0)
    }

    /// [`through_the_passes`] with a network that works on `work` pixels: where they are fewer than the picture's, the
    /// first answers are those of its own. `hdr`: whether the picture is linear light; `lights`: how much of a light stays.
    fn through(work: u32, passes: &str, pixels: &[([f32; 3], Option<[f32; 3]>)], hdr: bool, lights: f32) -> Vec<[f32; 3]> {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4};
        const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
        let _one = crate::cardwrite::tests::one_device_test();
        let size = [pixels.len() as u32, 1];
        let pitch = (size[0] * 16).next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT);
        // SAFETY: plain D3D12 calls on objects of this function, which waits for the device before it reads or leaves.
        unsafe {
            let dxgi: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            let warp: IDXGIAdapter = dxgi.EnumWarpAdapter().unwrap();
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(&warp, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() }).unwrap();
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let buffer = |heap: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES| {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: u64::from(pitch),
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                };
                let mut made: Option<ID3D12Resource> = None;
                let heap = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
                device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made).unwrap();
                made.unwrap()
            };
            let picture = || {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: u64::from(size[0]),
                    Height: size[1],
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: FORMAT,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    ..Default::default()
                };
                let mut made: Option<ID3D12Resource> = None;
                let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                let state = D3D12_RESOURCE_STATE_COPY_DEST;
                device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made).unwrap();
                made.unwrap()
            };
            let fill = |rows: Vec<[f32; 4]>| {
                let up = buffer(D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
                let mut at = std::ptr::null_mut();
                up.Map(0, None, Some(&mut at)).unwrap();
                std::ptr::copy_nonoverlapping(rows.as_ptr(), at.cast::<[f32; 4]>(), rows.len());
                up.Unmap(0, None);
                up
            };
            let footprint = |buffer: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(buffer),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: FORMAT,
                            Width: size[0],
                            Height: size[1],
                            Depth: 1,
                            RowPitch: pitch,
                        },
                    },
                },
            };
            let level = |texture: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let passes = super::Passes::of(passes, &device).unwrap();
            let (upscaled, shown, reworked) = (picture(), picture(), picture());
            let back = buffer(D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            let run = |ran: u64, record: &dyn Fn(&ID3D12GraphicsCommandList)| {
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).unwrap();
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, kind, &allocator, None::<&ID3D12PipelineState>).unwrap();
                record(&list);
                list.Close().unwrap();
                queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>().unwrap())]);
                queue.Signal(&fence, ran).unwrap();
                while fence.GetCompletedValue() < ran {
                    std::thread::yield_now();
                }
            };
            use windows::core::Interface;
            // As a list asks for it: `COPY_DEST` before, `WRITTEN` after.
            let into = |list: &ID3D12GraphicsCommandList, texture: &ID3D12Resource, from: &ID3D12Resource| {
                list.CopyTextureRegion(&level(texture), 0, 0, 0, &footprint(from), None);
                super::transition(list, texture, [D3D12_RESOURCE_STATE_COPY_DEST, super::WRITTEN]);
            };
            let colour = fill(pixels.iter().map(|(c, _)| [c[0], c[1], c[2], 0.25]).collect());
            // The network's answer, gamma encoded as `shown` is.
            let answer = fill(
                pixels
                    .iter()
                    .map(|(c, answer)| {
                        let largest = c.iter().fold(0.0f32, |a, &b| a.max(b));
                        let answer = answer.unwrap_or_else(|| c.map(|v| v.max(0.0) / (1.0 + largest)));
                        let [r, g, b] = answer.map(|v| v.powf(1.0 / 2.2));
                        [r, g, b, 1.0]
                    })
                    .collect(),
            );
            let three = [(&upscaled, FORMAT), (&shown, FORMAT), (&reworked, FORMAT)];
            let sizes = [size, [work, 1]];
            let [encode, decode] = passes.around(size, sizes[1]);
            run(1, &|list| {
                into(list, &upscaled, &colour);
                into(list, &reworked, &answer);
                super::transition(list, &shown, [D3D12_RESOURCE_STATE_COPY_DEST, super::WRITTEN]);
                passes.dispatch(&device, list, encode, three, sizes, sizes[1], hdr, 0.0);
            });
            run(2, &|list| {
                passes.dispatch(&device, list, decode, three, sizes, size, hdr, lights);
                super::transition(list, &upscaled, [super::WRITTEN, D3D12_RESOURCE_STATE_COPY_SOURCE]);
                list.CopyTextureRegion(&footprint(&back), 0, 0, 0, &level(&upscaled), None);
            });
            let mut at = std::ptr::null_mut();
            back.Map(0, None, Some(&mut at)).unwrap();
            let made = std::slice::from_raw_parts(at.cast::<[f32; 4]>(), pixels.len());
            assert!(made.iter().all(|c| c[3] == 0.25), "alpha is the title's: {made:?}");
            let made = made.iter().map(|c| [c[0], c[1], c[2]]).collect();
            back.Unmap(0, None);
            made
        }
    }

    /// What `decode` made of the network's change up to 2.1.4: each channel of its own, by a ratio of at most 8 or,
    /// at 0.001 or less, by the whole difference.
    const DECODE_BEFORE: &str = r#"
    float3 before = to_linear(shown[id.xy].rgb);
    float3 after = to_linear(reworked[id.xy].rgb);
    if (any(isnan(after)) || any(isinf(after))) return;
    float3 ratio = clamp(after / max(before, 1e-3), 0.0, 8.0);
    float3 dark = step(before, 1e-3);
    float3 rgb = lerp(c.rgb * ratio, c.rgb + (after - before) * HALF, dark);
    upscaled[id.xy] = float4(max(rgb, 0.0), c.a);
}
"#;

    /// The green smear along the eaves of a roof as the camera moves (#3858): a dark pixel lit by the blue of the sky,
    /// for which the network still answers the sky that was there. Blue alone was over 0.001 and held to 8 times what
    /// it was, red and green took the sky's whole: green. The pixel keeps the colour the network gave it, no more than
    /// 8 times as bright as it was.
    #[test]
    fn a_dark_edge_before_a_bright_sky_takes_no_colour_of_its_own() {
        let eave = [0.0006, 0.0009, 0.0013];
        let sky = [0.30, 0.45, 0.60];
        let cases = [(eave, Some(sky)), ([0.0009, 0.0013, 0.0009], Some(sky)), ([0.004, 0.0009, 0.0009], Some(sky))];
        // Seen to fail: green is 30 times blue.
        let old = PASSES.find("void decode(").and_then(|at| PASSES[at..].find("float4 c = ").map(|c| at + c));
        let old = old.and_then(|at| PASSES[at..].find("        return;\n    }\n").map(|e| at + e + "        return;\n    }\n".len()));
        // (The passes of a smaller network, behind it, are made with it.)
        let smaller = PASSES.find("// The network's picture is smaller").expect("the passes of a smaller network");
        let old = format!("{}{DECODE_BEFORE}{}", &PASSES[..old.expect("the place `decode` goes on at")], &PASSES[smaller..]);
        let [r, g, b] = through_the_passes(&old, &cases)[0];
        assert!(g > 0.4 && b < 0.02 && r > 0.25, "as before: {r} {g} {b}");
        for ((colour, _), made) in cases.iter().zip(through_the_passes(PASSES, &cases)) {
            let [r, g, b] = made;
            assert!((r / b - 0.5).abs() < 0.02 && (g / b - 0.75).abs() < 0.02, "the sky's hue: {made:?}");
            let was = colour.iter().fold(0.001f32, |a, &c| a.max(c));
            assert!((b / was - 8.0).abs() < 0.1, "8 times as bright at most: {made:?} from {colour:?}");
        }
    }

    /// What the network leaves alone comes back as it was, dark or far above 1, and a change it makes is the one it
    /// made before; a pixel that is no number, or that the network answers with none, takes no harm.
    #[test]
    fn the_networks_change_is_given_to_the_picture_and_nothing_else() {
        let same = [[0.5, 0.4, 0.3], [10.0, 11.0, 12.0], [900.0, 2.0, 0.1], [0.0005, 0.0002, 0.0001], [2.0, 0.0, 0.0], [0.0; 3]];
        let shown = |c: [f32; 3], by: [f32; 3]| {
            let largest = c.iter().fold(0.0f32, |a, &b| a.max(b));
            Some([0, 1, 2].map(|i| c[i] * by[i] / (1.0 + largest)))
        };
        let mut cases: Vec<_> = same.iter().map(|&c| (c, None)).collect();
        let tint = [1.2, 0.9, 1.05];
        cases.push(([0.5, 0.4, 0.3], shown([0.5, 0.4, 0.3], tint)));
        cases.push(([6.0, 7.0, 8.0], shown([6.0, 7.0, 8.0], tint)));
        cases.push(([f32::NAN, 1.0, 1.0], Some([0.0; 3])));
        let made = through_the_passes(PASSES, &cases);
        let near = |made: [f32; 3], want: [f32; 3]| {
            made.iter().zip(want).all(|(m, w)| (m - w).abs() <= 1e-6 + w * 2e-3)
        };
        for (c, m) in same.iter().zip(&made) {
            assert!(near(*m, *c), "{c:?} came back as {m:?}");
        }
        assert!(near(made[6], [0.6, 0.36, 0.315]), "{:?}", made[6]);
        assert!(near(made[7], [7.2, 6.3, 8.4]), "{:?}", made[7]);
        assert!(made[8].iter().all(|v| v.is_finite()), "{:?}", made[8]);
    }

    /// A network that works on half the pixels: what it leaves alone comes back as it was, and what it changes is laid
    /// on the pixels it stands for.
    #[test]
    fn a_smaller_network_leaves_the_picture_its_own_detail() {
        // Two of the picture's pixels to each of the network's, alike, so that what it is shown is known.
        let pairs = [[0.5, 0.4, 0.3], [10.0, 11.0, 12.0], [0.0005, 0.0002, 0.0001], [2.0, 0.0, 0.0]];
        let pixels = |change: f32| -> Vec<([f32; 3], Option<[f32; 3]>)> {
            let answer = |c: &[f32; 3]| {
                let largest = c.iter().fold(0.0f32, |a, &b| a.max(b));
                c.map(|v| v * change / (1.0 + largest))
            };
            let picture = pairs.iter().flat_map(|c| [*c, *c]).enumerate();
            picture.map(|(n, c)| (c, Some(pairs.get(n).map_or([0.0; 3], answer)))).collect()
        };
        for (c, m) in pixels(1.0).iter().zip(through_a_network_of(4, PASSES, &pixels(1.0))) {
            assert!(m.iter().zip(c.0).all(|(m, w)| (m - w).abs() <= 1e-4 + w * 5e-3), "{:?} came back as {m:?}", c.0);
        }
        let dimmed = through_a_network_of(4, PASSES, &pixels(0.5));
        for (c, m) in pixels(0.5).iter().zip(&dimmed) {
            assert!(m.iter().zip(c.0).all(|(m, w)| *m <= w + 1e-4 && *m >= 0.0), "{:?} dimmed to {m:?}", c.0);
        }
        assert!((4.0..7.0).contains(&dimmed[2][0]) && (4.0..7.0).contains(&dimmed[3][0]), "{dimmed:?}");
    }

    /// A light the network turned grey gets its brightness and its colours back where that is asked for; what is darker
    /// stays as the network made it, and so does what it made brighter. With a network of the picture's size and a smaller one.
    #[test]
    fn a_light_keeps_its_brightness_where_that_is_asked_for() {
        // As the network's answer for `was` is written: rolled off.
        let answer = |was: [f32; 3], light: [f32; 3]| {
            let largest = was.iter().fold(0.0f32, |a, &b| a.max(b));
            Some(light.map(|v| v / (1.0 + largest)))
        };
        let (lamp, grey) = ([3.0, 2.4, 1.1], [1.1, 1.1, 1.0]);
        let (wall, darker) = ([0.18, 0.16, 0.12], [0.08, 0.07, 0.06]);
        let (dim, brighter) = ([0.6, 0.6, 0.6], [0.9, 0.85, 0.8]);
        let near = |made: [f32; 3], want: [f32; 3], by: f32| made.iter().zip(want).all(|(m, w)| (m - w).abs() <= w * by);
        let cases = [(lamp, answer(lamp, grey)), (wall, answer(wall, darker)), (dim, answer(dim, brighter))];
        let off = through(3, PASSES, &cases, true, 0.0);
        assert!(near(off[0], grey, 0.01), "it is not asked for: {off:?}");
        let on = through(3, PASSES, &cases, true, super::LIGHT_KEPT);
        assert!(near(on[0], lamp, 0.051), "{on:?}");
        assert!(on[0].iter().zip(lamp).all(|(m, w)| *m >= w * 0.949), "{on:?}");
        assert!(near(on[1], darker, 0.01) && near(on[2], brighter, 0.01), "{on:?}");
        // Two pixels of the picture to one of the network's.
        let pairs = [(lamp, answer(lamp, grey)), (lamp, answer(wall, darker)), (wall, None), (wall, None)];
        let small = through(2, PASSES, &pairs, true, super::LIGHT_KEPT);
        assert!(small[0].iter().zip(lamp).all(|(m, w)| *m >= w * 0.94 && *m <= w * 1.01), "{small:?}");
        // A picture that is as a screen shows it already.
        let shown = [([1.0, 0.9, 0.6], Some([0.25, 0.25, 0.25])), ([0.3, 0.3, 0.3], Some([0.02, 0.02, 0.02]))];
        let coded = |v: f32| v.powf(1.0 / 2.2);
        let off = through(2, PASSES, &shown, false, 0.0);
        assert!((off[0][0] - coded(0.25)).abs() < 0.01, "{off:?}");
        let on = through(2, PASSES, &shown, false, super::LIGHT_KEPT);
        assert!(on[0][0] > 0.93 && on[0][1] > 0.83 && on[0][2] > 0.55, "{on:?}");
        assert!((on[1][0] - coded(0.02)).abs() < 0.01, "{on:?}");
    }
}
