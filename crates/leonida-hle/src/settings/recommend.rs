//! Recommended settings for this PC, offered and never applied unasked.
//!
//! [`propose`] is the table of `docs/recommended-settings.md` as a function:
//! this PC (`leonida_gpu::hwinfo`) to `key = value` lines, each with the
//! message key of its reason, and to advice about what the layer does not set
//! itself (the driver's shader heap, tools the player installs). [`compare`]
//! puts each line beside what is set now and says whether it would change
//! something. `leonida recommend` prints that as JSON ([`json`]) and writes it
//! only with `--apply` ([`apply_to_files`]); the F1 menu's "Recommended
//! settings" row shows the same review and applies it on the player's yes
//! ([`open`]). A line only ever names an option of the F1 menu.

use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::Relaxed;

use leonida_game::settings::SETTINGS;
use leonida_game::tune;
use leonida_gpu::hwinfo::{Hardware, Os, Vendor};

use super::menu::{self, BACK, CONFIRM, DOWN, LEFT, RIGHT, UP};
use super::{State, extra, file};

/// The card's kind, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Rtx20,
    Rtx30,
    Rtx40,
    Rtx50,
    /// An NVIDIA card without ray tracing (GTX): the release builds do not start on it.
    NvidiaOld,
    /// Radeon RX 6000.
    Rdna2,
    /// Radeon RX 7000.
    Rdna3,
    /// Radeon RX 9000.
    Rdna4,
    /// A Radeon before the RX 6000 (no ray tracing) or one built into a processor.
    AmdOther,
    /// Arc B-series.
    ArcB,
    /// Arc A-series: lacks a D3D12 feature the layer needs.
    ArcA,
    IntelOther,
    Unknown,
}

impl Family {
    /// Its name in the JSON.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Rtx20 => "rtx20",
            Self::Rtx30 => "rtx30",
            Self::Rtx40 => "rtx40",
            Self::Rtx50 => "rtx50",
            Self::NvidiaOld => "nvidia-no-rt",
            Self::Rdna2 => "rdna2",
            Self::Rdna3 => "rdna3",
            Self::Rdna4 => "rdna4",
            Self::AmdOther => "amd-no-rt",
            Self::ArcB => "arc-b",
            Self::ArcA => "arc-a",
            Self::IntelOther => "intel-other",
            Self::Unknown => "unknown",
        }
    }
}

/// The card's own memory, as the table groups it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// Under 6 GB.
    Small,
    Gb6,
    Gb8,
    /// 10 to 12 GB.
    Gb12,
    /// 16 GB and more.
    Gb16,
}

impl Tier {
    /// Its name in the JSON.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Small => "under-6gb",
            Self::Gb6 => "6gb",
            Self::Gb8 => "8gb",
            Self::Gb12 => "10-12gb",
            Self::Gb16 => "16gb-plus",
        }
    }
}

/// The card's family, by its driver's name for it.
pub fn family(hw: &Hardware) -> Family {
    let name = hw.gpu.to_ascii_uppercase();
    let words: Vec<&str> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    // The number after `tag` ("RX 6700 XT" -> 6700).
    let number_after = |tag: &str| -> Option<u32> {
        let rest = &name[name.find(tag)? + tag.len()..];
        rest.trim_start()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .ok()
    };
    // An Arc model: its letter, then three or four digits (A770, B580).
    let arc_model = |letter: char| {
        words.iter().any(|w| {
            w.len() >= 4 && w.starts_with(letter) && w[1..4].chars().all(|c| c.is_ascii_digit())
        })
    };
    match hw.vendor {
        Vendor::Nvidia => {
            let workstation = name.contains("QUADRO");
            match number_after("RTX") {
                // "RTX 2000 Ada Generation": a workstation Ada card.
                _ if words.contains(&"ADA") => Family::Rtx40,
                Some(n) if (5000..6000).contains(&n) && !workstation => Family::Rtx50,
                Some(n) if (4000..5000).contains(&n) && !workstation => Family::Rtx40,
                Some(n) if (3000..4000).contains(&n) => Family::Rtx30,
                Some(n) if (2000..3000).contains(&n) => Family::Rtx20,
                // RTX A2000 and the like, Quadro RTX, Titan RTX.
                _ if name.contains("RTX") => Family::Rtx30,
                _ => Family::NvidiaOld,
            }
        }
        Vendor::Amd => match number_after("RX") {
            Some(n) if n >= 9000 => Family::Rdna4,
            Some(n) if n >= 7000 => Family::Rdna3,
            Some(n) if n >= 6000 => Family::Rdna2,
            _ => Family::AmdOther,
        },
        Vendor::Intel if words.contains(&"ARC") && arc_model('B') => Family::ArcB,
        Vendor::Intel if words.contains(&"ARC") && arc_model('A') => Family::ArcA,
        Vendor::Intel => Family::IntelOther,
        Vendor::Other => Family::Unknown,
    }
}

/// The tier of a card's memory in MiB. A driver reports a little under the
/// nominal size (an 8 GB card as 8031 MiB), so each bound sits well under it.
pub const fn tier(vram_mb: u64) -> Tier {
    match vram_mb {
        0..5500 => Tier::Small,
        5500..7000 => Tier::Gb6,
        7000..9000 => Tier::Gb8,
        9000..13500 => Tier::Gb12,
        _ => Tier::Gb16,
    }
}

/// The launcher's bound for Series X: from 11 GB of the card's own memory
/// (`launcher/src-tauri/src/pcsetup.rs`, `recommended_preset`: Series S under
/// 11 GB, Series X from it), so the game's table and the launcher agree. Under
/// it the table proposes Series S; from it the console is left alone.
pub const SERIES_X_FROM_MB: u64 = 11 * 1024;

/// Where a line's key is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// `settings.ini`: an option of `leonida_game::settings::SETTINGS`.
    Settings,
    /// The menu's own file (`menu_style.ini`): the console and the budgets,
    /// which the launcher gives on the command line instead.
    Menu,
}

impl Place {
    /// The file's name, for the JSON.
    pub const fn file(self) -> &'static str {
        match self {
            Self::Settings => "settings.ini",
            Self::Menu => "menu_style.ini",
        }
    }
}

/// When a line applies, by what is set now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// Whenever the value differs.
    Always,
    /// Only while a number of MiB above this is set.
    AboveMb(u64),
    /// Only while this value is set (a choice the player made is kept).
    Is(&'static str),
}

/// One recommended `key = value`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub place: Place,
    pub key: &'static str,
    pub value: &'static str,
    pub guard: Guard,
    /// The message key of its reason.
    pub why: &'static str,
    /// What it rests on (player reports, measurements), for the JSON.
    pub source: &'static str,
}

/// What the layer does not set itself: said, never done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    /// NVIDIA's shader heap is at the driver's default: `leonida nv-profile --mb`.
    Heap(u32),
    /// Multi frame generation tools are the player's to install.
    ThirdPartyFrameGeneration,
    /// OptiScaler on Radeon: known crashes.
    OptiScalerOnAmd,
    /// Radeon: menus that close by themselves.
    AmdMenus,
    ArcA,
    ArcB,
    /// No ray tracing: the release builds do not start.
    NoRayTracing,
    /// A GTX 16: the game starts, with ray tracing off (DirectX ray tracing 1.0).
    Gtx16,
    /// A processor's own graphics picked instead of the card.
    Integrated,
    /// 16 GB of system memory or less.
    LowMemory,
    /// Eight logical processors or fewer.
    FewThreads,
    /// No reports from a Steam Deck.
    SteamDeck,
}

impl Advice {
    /// Its message key, also its id in the JSON.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Heap(_) => "recommend.advice.heap",
            Self::ThirdPartyFrameGeneration => "recommend.advice.fg_third_party",
            Self::OptiScalerOnAmd => "recommend.advice.optiscaler_amd",
            Self::AmdMenus => "recommend.advice.amd_menus",
            Self::ArcA => "recommend.advice.arc_a",
            Self::ArcB => "recommend.advice.arc_b",
            Self::NoRayTracing => "recommend.advice.no_rt",
            Self::Gtx16 => "recommend.advice.gtx16",
            Self::Integrated => "recommend.advice.igpu",
            Self::LowMemory => "recommend.advice.ram16",
            Self::FewThreads => "recommend.advice.cpu",
            Self::SteamDeck => "recommend.advice.deck",
        }
    }

    /// Its words. The rows and the page of the menu it sends to are named as the menu names them, wherever they are.
    pub fn text(self) -> String {
        use leonida_core::i18n::{format, text};
        let page = |row: &str| text(super::look::page_of(row).unwrap_or("look.tab.advanced"));
        match self {
            Self::Heap(mb) => format(self.key(), &[&mb, &page("*heap"), &text("look.heap.label")]),
            Self::AmdMenus => {
                let [card, stream] = ["look.start.card_budget.label", "look.start.stream_budget.label"].map(text);
                format(self.key(), &[&card, &stream, &page("+stream_budget")])
            }
            _ => text(self.key()).to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub family: Family,
    pub tier: Tier,
    pub lines: Vec<Line>,
    pub advice: Vec<Advice>,
}

/// Whether the card runs the game at 4K as it is, so that no smaller size is proposed for a 4K display: 61 frames a
/// second on an RTX 5090 (32 GB), DLSS Quality, Series X, at the wheel (25 December 2026). No other card was measured
/// there above 60.
const fn carries_4k(family: Family, vram_mb: u64) -> bool {
    matches!(family, Family::Rtx50) && vram_mb >= 30 * 1024
}

/// A GeForce GTX 16: no RTX, but recent enough for the game to start.
fn gtx_16(hw: &Hardware) -> bool {
    hw.vendor == Vendor::Nvidia && hw.gpu.to_ascii_uppercase().contains("GTX 16")
}

/// Up to how much memory of its own, in MiB, a card is offered the game without ray tracing: 4 GB, as a driver may round
/// it. What that gives back is most of what such a card lacks; from 6 GB on nobody asked for it.
const RT_OFF_TO_MB: u64 = 4300;

/// The shader heap `leonida nv-profile` sets for a card with `vram_mb`
/// (`leonida_gpu::nvprofile::size_for`): 1 GiB up to 8 GB cards, 2 GiB above.
const fn heap_for(vram_mb: u64) -> u32 {
    if vram_mb <= 8 * 1024 { 1024 } else { 2048 }
}

/// What was measured to go well on a Mac, and what its first start begins with
/// (`tools/macos/mandy.sh`, docs/macos.md). Its card has no name to go by:
/// D3DMetal gives those of all Macs the same. The console is left to the
/// player, as one Mac alone was measured. On its own screen the size is one
/// that fills it: no slower there than the one for a PC's screen.
fn for_a_mac(hw: &Hardware) -> Proposal {
    let fills = |size| {
        hw.display
            .is_some_and(|d| leonida_game::settings::suits_a_macs_own_screen(size, (d.width, d.height)))
    };
    let size = if fills((2304, 1440)) { "2304x1440" } else { "2560x1440" };
    let line = |key, value, guard| Line {
        place: Place::Settings,
        key,
        value,
        guard,
        why: "recommend.why.on_a_mac",
        source: "measured on an M4 Max of 32 cores (docs/macos.md)",
    };
    Proposal {
        family: family(hw),
        tier: tier(hw.vram_mb),
        lines: vec![
            line("resolution", size, Guard::Always),
            line("upscaler", "dlss", Guard::Always),
            line("upscaler_mode", "performance", Guard::Always),
            line("frame_generation", "2x", Guard::Is("default")),
        ],
        advice: Vec::new(),
    }
}

/// The table: this PC to its recommended settings. `heap` is NVIDIA's shader
/// heap as read (`None`: not read; `Some(None)`: the driver's default).
/// `optiscaler_generates`: OptiScaler next to `leonida.exe` makes frames by
/// itself (from its own inputs, `apps/leonida` `fgtools::Route::ItsOwn`), so
/// no frame generation of the layer's is proposed: two generators at once
/// give frames out of step. The caller says it, as this crate does not look
/// for OptiScaler ([`set_optiscaler_generates`] for the F1 review).
///
/// Pure: the same PC gives the same lines; nothing is read or changed.
pub fn propose(hw: &Hardware, heap: Option<Option<u32>>, optiscaler_generates: bool) -> Proposal {
    use Guard::{AboveMb, Always, Is};
    use Place::{Menu, Settings};
    if hw.os == Os::Mac {
        return for_a_mac(hw);
    }
    let line = |place, key, value, guard, why, source| Line {
        place,
        key,
        value,
        guard,
        why,
        source,
    };
    let (family, tier) = (family(hw), tier(hw.vram_mb));
    let deck = hw.os == Os::SteamDeck;
    let mut lines = Vec::new();
    let mut advice = Vec::new();
    // Cards the release builds do not run on: advice, and no settings.
    let unsupported = match family {
        Family::NvidiaOld | Family::AmdOther if !deck => {
            advice.push(if hw.vram_mb < 3000 {
                Advice::Integrated
            } else if gtx_16(hw) {
                Advice::Gtx16
            } else {
                Advice::NoRayTracing
            });
            true
        }
        Family::ArcA => {
            advice.push(Advice::ArcA);
            true
        }
        Family::IntelOther | Family::Unknown => {
            advice.push(Advice::Integrated);
            true
        }
        _ => false,
    };
    if deck {
        advice.push(Advice::SteamDeck);
    }
    if !unsupported && !deck {
        if family == Family::ArcB {
            advice.push(Advice::ArcB);
        }
        // The console: Series S renders to 1080p with smaller pools; from 11 GB
        // Series X, as the launcher recommends.
        if hw.vram_mb >= SERIES_X_FROM_MB {
            lines.push(line(
                Menu,
                "console",
                "series-x",
                Always,
                "recommend.why.console_x",
                "the launcher's profile from 11 GB (Series X at 1440p on an RTX 4070, 12 GB)",
            ));
        } else {
            let source = match tier {
                Tier::Gb12 => {
                    "player reports: 5 on 10-12 GB cards (RTX 3060/3080/3080 Ti, RX 6700/6700 XT); 2 run Series X at 1440p on an RTX 4070"
                }
                Tier::Gb8 => "player reports: 10+ on 8 GB cards (Series X at 2 to 12 fps)",
                _ => "player reports: 3 on 6 GB cards",
            };
            lines.push(line(
                Menu,
                "console",
                "series-s",
                Always,
                "recommend.why.console_s",
                source,
            ));
        }
        // The output size: 4K down on small cards; 1440p where the card and a 16:9 display of 1440p or more carry it. A
        // card that runs a larger display at its own size keeps it.
        let carries = carries_4k(family, hw.vram_mb);
        let wide = hw
            .display
            .is_some_and(|d| d.width * 9 == d.height * 16 && (d.height == 1440 || d.height > 1440 && !carries));
        if tier <= Tier::Gb8 {
            lines.push(line(
                Settings,
                "resolution",
                "1920x1080",
                Is("3840x2160"),
                "recommend.why.resolution_1080",
                "player reports: Series X at 4K on 8-12 GB cards gives 2 to 12 fps (4 reports)",
            ));
        } else if wide {
            lines.push(line(
                Settings,
                "resolution",
                "2560x1440",
                Always,
                "recommend.why.resolution_1440",
                "player reports: 7 (RTX 3080, 4070 family, RX 6700, RX 9060 XT 16 GB)",
            ));
        }
        // The upscaler's mode barely moves the frame rate (the processor is
        // the limit): it follows the card's memory.
        if matches!(tier, Tier::Gb8 | Tier::Gb12 | Tier::Gb16) {
            lines.push(line(Settings, "upscaler_mode", "quality", Always, "recommend.why.mode_quality", "player reports: 8 (RTX 3080, 4070 family, 4090, RX 6700/6700 XT); 4 say the mode does not change the frame rate"));
        }
        // Texture detail: memory on the card. (On the Series S a card of 8 GB has room for the whole textures.)
        if matches!(tier, Tier::Small | Tier::Gb6) {
            lines.push(line(
                Settings,
                "texture_detail",
                "2 levels down",
                Always,
                "recommend.why.tex_2",
                "player reports: 2 (low confidence); the launcher's 6 GB preset",
            ));
        }
        // Frame generation where the base frame rate carries it, only while
        // the player left it at its default, and not where OptiScaler
        // already makes the frames.
        if !optiscaler_generates
            && tier >= Tier::Gb12
            && matches!(
                family,
                Family::Rtx40 | Family::Rtx50 | Family::Rdna2 | Family::Rdna3 | Family::Rdna4
            )
        {
            lines.push(line(Settings, "frame_generation", "2x", Is("default"), "recommend.why.fg_2x", "player reports: 6 (RTX 4070 family, 4090, RX 6700, RX 9070 XT); 2 of a lower base rate on 8 GB cards, so not there"));
        }
        // The budgets: never above what the card has.
        if tier <= Tier::Gb8 {
            lines.push(line(Menu, "stream_budget", "default", Always, "recommend.why.stream_default", "measured: a stream budget above the card's share ends in eviction and a frame-rate collapse, one under the title's pool starves streaming"));
        } else {
            lines.push(line(
                Menu,
                "stream_budget",
                "default",
                AboveMb(hw.vram_mb / 2),
                "recommend.why.stream_default",
                "measured: a stream budget near the card's memory ends in eviction",
            ));
        }
        if hw.vram_mb > 0 {
            lines.push(line(
                Menu,
                "card_budget",
                "default",
                AboveMb(hw.vram_mb),
                "recommend.why.card_default",
                "a VRAM limit above the card's memory limits nothing",
            ));
        }
        if family == Family::Rdna4 {
            lines.push(line(
                Settings,
                "global_illumination_quality",
                "high",
                Is("ultra"),
                "recommend.why.gi_high",
                "reports: triangle artifacts on cars at ultra on the RX 9070 XT",
            ));
        }
        // Advice: what the layer does not set.
        if hw.vendor == Vendor::Nvidia && heap.is_some_and(|h| h.is_none_or(|mb| mb < 1024)) {
            advice.push(Advice::Heap(heap_for(hw.vram_mb)));
        }
        if matches!(family, Family::Rtx20 | Family::Rtx30) {
            advice.push(Advice::ThirdPartyFrameGeneration);
        }
        if hw.vendor == Vendor::Amd {
            advice.push(Advice::OptiScalerOnAmd);
            if tier >= Tier::Gb12 {
                advice.push(Advice::AmdMenus);
            }
        }
    }
    // Shown to the player and written only if they take it, as every line here; one who turned it on or off keeps theirs.
    if (!unsupported || gtx_16(hw)) && !deck && (3000..=RT_OFF_TO_MB).contains(&hw.vram_mb) {
        lines.push(line(
            Menu,
            "ray_tracing",
            "0",
            Is("default"),
            "recommend.why.rt_off",
            "one player's RX 6400, 4 GB: about 15 fps at 720p with ray tracing off",
        ));
    }
    if (1..=16).contains(&hw.ram_gb) {
        advice.push(Advice::LowMemory);
    }
    if (1..=8).contains(&hw.threads) {
        advice.push(Advice::FewThreads);
    }
    Proposal {
        family,
        tier,
        lines,
        advice,
    }
}

/// A line beside what is set now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compared {
    pub line: Line,
    /// What is set now, as the file has it (`default` when nothing is).
    pub from: String,
    /// The line would change something: its guard holds and the value differs.
    pub change: bool,
    /// What fixes the option elsewhere (a variable, the command line), if
    /// anything: shown, never changed.
    pub fixed: Option<String>,
}

impl Compared {
    /// Applying it would write something.
    pub fn applies(&self) -> bool {
        self.change && self.fixed.is_none()
    }
}

/// Every line of `p` beside its key's value now (`current`; empty or
/// `default` when none is set).
pub fn compare(p: &Proposal, current: &dyn Fn(Place, &str) -> String) -> Vec<Compared> {
    p.lines
        .iter()
        .map(|&line| {
            let now = current(line.place, line.key);
            let from = if now.trim().is_empty() {
                "default".to_owned()
            } else {
                now.trim().to_owned()
            };
            let holds = match line.guard {
                Guard::Always => true,
                Guard::AboveMb(mb) => from.parse::<u64>().is_ok_and(|n| n > mb),
                Guard::Is(v) => same_value(line.place, line.key, &from, v),
            };
            let change = holds && !same_value(line.place, line.key, &from, line.value);
            Compared {
                line,
                from,
                change,
                fixed: None,
            }
        })
        .collect()
}

/// The lines of `p` that would change something.
pub fn changes(p: &Proposal, current: &dyn Fn(Place, &str) -> String) -> Vec<Compared> {
    compare(p, current)
        .into_iter()
        .filter(|c| c.change)
        .collect()
}

/// Whether two texts are the same value of a key: an option's choice by its
/// name or number, any case (`4k` is `3840x2160`).
fn same_value(place: Place, key: &str, a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    match (place, SETTINGS.iter().find(|s| s.key == key)) {
        (Place::Settings, Some(def)) => {
            matches!((super::parse(def, a), super::parse(def, b)), (Some(x), Some(y)) if x == y)
        }
        _ => false,
    }
}

/// This PC in one line: "NVIDIA GeForce RTX 4070, 12 GB · 32 GB RAM · 16 threads · Windows 11 · 2560x1440 144 Hz".
pub fn hardware_line(hw: &Hardware) -> String {
    let mut parts = Vec::new();
    // (Of a Mac's card D3DMetal says neither its name nor memory of its own.)
    let mac = hw.os == Os::Mac;
    let gpu = if mac {
        "Mac"
    } else if hw.gpu.is_empty() {
        "?"
    } else {
        hw.gpu.as_str()
    };
    parts.push(if hw.vram_mb > 0 && !mac {
        format!("{gpu}, {} GB", (hw.vram_mb + 512) >> 10)
    } else {
        gpu.to_owned()
    });
    if hw.ram_gb > 0 {
        parts.push(format!("{} GB RAM", hw.ram_gb));
    }
    if hw.threads > 0 {
        parts.push(format!("{} threads", hw.threads));
    }
    parts.push(hw.os.name().to_owned());
    if let Some(d) = hw.display {
        let mut s = format!("{}x{}", d.width, d.height);
        if d.refresh_hz > 0 {
            s.push_str(&format!(" {} Hz", d.refresh_hz));
        }
        if d.hdr {
            s.push_str(" HDR");
        }
        parts.push(s);
    }
    parts.join(" \u{b7} ")
}

/// This PC, read once.
pub fn hardware() -> &'static Hardware {
    static HW: OnceLock<Hardware> = OnceLock::new();
    HW.get_or_init(leonida_gpu::hwinfo::detect)
}

// ------------------------------------------------------------- the files

/// The menu file's key that remembers the player's answer: `done` (applied)
/// or `never` (declined). The launcher reads it to ask a new install once.
pub const PROMPT_KEY: &str = "recommend_prompt";

/// What `settings.ini` at `settings` and the menu's file beside it have for
/// a key now (`leonida recommend`, no title running).
pub fn current_in_files(settings: &Path) -> impl Fn(Place, &str) -> String {
    let text = super::read_text(settings).unwrap_or_default();
    let file = file::File::parse(&text);
    // The last line of a key counts, as the start reads it.
    let kept: std::collections::BTreeMap<String, String> = file
        .entries()
        .map(|e| (e.key.to_owned(), e.value.to_owned()))
        .collect();
    let menu = super::menu_values(settings);
    move |place, key| match place {
        Place::Settings => kept.get(key).cloned().unwrap_or_default(),
        // With no choice in the menu, the start takes Series X.
        Place::Menu if key == "console" => menu
            .get(key)
            .cloned()
            .unwrap_or_else(|| "series-x".to_owned()),
        Place::Menu => menu.get(key).cloned().unwrap_or_default(),
    }
}

/// The player's answer kept beside `settings` ([`PROMPT_KEY`]), if any.
pub fn answer_in_files(settings: &Path) -> Option<String> {
    super::menu_value(settings, PROMPT_KEY)
}

/// Writes the menu's file beside `settings` with `values`.
fn save_menu_values(
    settings: &Path,
    values: &std::collections::BTreeMap<String, String>,
) -> std::io::Result<()> {
    if let Some(dir) = settings.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text: String = values.iter().map(|(k, v)| format!("{k} = {v}\n")).collect();
    super::save(&super::menu_path(settings), &text)
}

/// Writes the lines of `list` that apply to `settings.ini` at `settings` and
/// the menu's file beside it (`leonida recommend --apply`), every other line
/// kept, and notes the answer as `done`. The number written.
pub fn apply_to_files(settings: &Path, list: &[Compared]) -> std::io::Result<usize> {
    let text = match super::read_text(settings) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => file::default_text(),
        Err(e) => return Err(e),
    };
    let mut file = file::File::parse(&text);
    let mut menu = super::menu_values(settings);
    let mut n = 0;
    for c in list.iter().filter(|c| c.applies()) {
        match c.line.place {
            Place::Settings => {
                let Some(def) = SETTINGS.iter().find(|s| s.key == c.line.key) else {
                    continue;
                };
                file.set(def.key, c.line.value, def.page);
            }
            Place::Menu if c.line.value == "default" => {
                menu.remove(c.line.key);
            }
            Place::Menu => {
                menu.insert(c.line.key.to_owned(), c.line.value.to_owned());
            }
        }
        n += 1;
    }
    menu.insert(PROMPT_KEY.to_owned(), "done".to_owned());
    if let Some(dir) = settings.parent() {
        std::fs::create_dir_all(dir)?;
    }
    super::save(settings, &file.text())?;
    save_menu_values(settings, &menu)?;
    Ok(n)
}

/// Notes beside `settings` that the player declined (`leonida recommend
/// --decline`): nothing else is written.
pub fn decline_in_files(settings: &Path) -> std::io::Result<()> {
    let mut menu = super::menu_values(settings);
    menu.insert(PROMPT_KEY.to_owned(), "never".to_owned());
    save_menu_values(settings, &menu)
}

// --------------------------------------------------------------- the JSON

/// A string as a JSON string, quotes included.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The launcher's own option for a line of the menu's file (it gives these
/// on the command line, which goes before the menu's file).
pub const fn launcher_option(line: &Line) -> Option<&'static str> {
    match (line.place, line.key.as_bytes()) {
        (Place::Menu, b"console") => Some("console"),
        (Place::Menu, b"stream_budget") => Some("stream_budget"),
        (Place::Menu, b"card_budget") => Some("card_budget"),
        _ => None,
    }
}

/// What `leonida recommend` prints.
pub struct Report<'a> {
    pub hw: &'a Hardware,
    pub proposal: &'a Proposal,
    pub lines: &'a [Compared],
    /// The `settings.ini` compared with, none when no title was found (then
    /// against a new install's: nothing set).
    pub settings: Option<&'a Path>,
    /// No `settings.ini` yet: the launcher may offer it once.
    pub new_install: bool,
    /// The player's answer so far ([`PROMPT_KEY`]).
    pub answer: Option<String>,
    /// How many lines `--apply` wrote, if it was given.
    pub applied: Option<usize>,
}

/// The report as one JSON object (pretty, UTF-8). Fields:
/// `version`, `hardware` {`gpu`, `vendor`, `vram_mb`, `ram_gb`, `threads`,
/// `os`, `display` {`width`, `height`, `refresh_hz`, `hdr`} or null,
/// `summary`}, `class` {`family`, `tier`}, `settings_file`, `new_install`,
/// `answer`, `settings` [{`key`, `file`, `launcher_option`, `current`,
/// `proposed`, `change`, `reason_key`, `reason`, `source`}], `changes`,
/// `advice` [{`key`, `text`}], `applied`.
pub fn json(r: &Report) -> String {
    let opt_str = |v: Option<&str>| v.map_or_else(|| "null".to_owned(), quoted);
    let hw = r.hw;
    let display = hw.display.map_or_else(
        || "null".to_owned(),
        |d| {
            format!(
                "{{\"width\": {}, \"height\": {}, \"refresh_hz\": {}, \"hdr\": {}}}",
                d.width, d.height, d.refresh_hz, d.hdr
            )
        },
    );
    let mut out = String::from("{\n  \"version\": 1,\n");
    out.push_str(&format!(
        "  \"hardware\": {{\n    \"gpu\": {},\n    \"vendor\": {},\n    \"vram_mb\": {},\n    \"ram_gb\": {},\n    \"threads\": {},\n    \"os\": {},\n    \"display\": {},\n    \"summary\": {}\n  }},\n",
        quoted(&hw.gpu),
        quoted(hw.vendor.name()),
        hw.vram_mb,
        hw.ram_gb,
        hw.threads,
        quoted(hw.os.name()),
        display,
        quoted(&hardware_line(hw)),
    ));
    out.push_str(&format!(
        "  \"class\": {{\"family\": {}, \"tier\": {}}},\n",
        quoted(r.proposal.family.name()),
        quoted(r.proposal.tier.name())
    ));
    let path = r.settings.map(|p| p.display().to_string());
    out.push_str(&format!(
        "  \"settings_file\": {},\n",
        opt_str(path.as_deref())
    ));
    out.push_str(&format!("  \"new_install\": {},\n", r.new_install));
    out.push_str(&format!(
        "  \"answer\": {},\n",
        opt_str(r.answer.as_deref())
    ));
    out.push_str("  \"settings\": [");
    for (i, c) in r.lines.iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        out.push_str(&format!(
            "    {{\"key\": {}, \"file\": {}, \"launcher_option\": {}, \"current\": {}, \"proposed\": {}, \"change\": {}, \"reason_key\": {}, \"reason\": {}, \"source\": {}}}",
            quoted(c.line.key),
            quoted(c.line.place.file()),
            opt_str(launcher_option(&c.line)),
            quoted(&c.from),
            quoted(c.line.value),
            c.change,
            quoted(c.line.why),
            quoted(leonida_core::i18n::text(c.line.why)),
            quoted(c.line.source),
        ));
    }
    out.push_str(if r.lines.is_empty() {
        "],\n"
    } else {
        "\n  ],\n"
    });
    out.push_str(&format!(
        "  \"changes\": {},\n",
        r.lines.iter().filter(|c| c.change).count()
    ));
    out.push_str("  \"advice\": [");
    for (i, a) in r.proposal.advice.iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        out.push_str(&format!(
            "    {{\"key\": {}, \"text\": {}}}",
            quoted(a.key()),
            quoted(&a.text())
        ));
    }
    out.push_str(if r.proposal.advice.is_empty() {
        "],\n"
    } else {
        "\n  ],\n"
    });
    out.push_str(&format!(
        "  \"applied\": {}\n}}\n",
        r.applied
            .map_or_else(|| "null".to_owned(), |n| n.to_string())
    ));
    out
}

// -------------------------------------------------------------- the menu

/// The review over the F1 menu: what would change, and the buttons.
pub(super) struct Review {
    /// This PC in one line.
    hardware: String,
    /// The lines that would change something (fixed ones too, shown dimmed).
    changes: Vec<Compared>,
    advice: Vec<Advice>,
    /// The change the cursor is on (the cards' detail says its reason).
    picked: usize,
    /// The button the cursor is on.
    pub(super) button: usize,
    /// What a run in the game said (`super::tune`), in the place of the table's reasons.
    answer: Option<tune::Answer>,
    /// The minutes a run would take; none: it is not offered.
    minutes: Option<u32>,
    /// There is something to bring back ([`tune::UNDO_KEY`]).
    undo: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Button {
    Apply,
    /// Measures in the game (`super::tune`).
    Measure,
    /// Back to what was before the last Apply.
    Undo,
    Cancel,
    Close,
}

impl Review {
    pub(super) fn buttons(&self) -> Vec<Button> {
        let applies = self.changes.iter().any(Compared::applies);
        let all = [
            (Button::Apply, applies),
            (Button::Measure, self.minutes.is_some()),
            (Button::Undo, self.undo),
            (Button::Cancel, applies),
            (Button::Close, !applies),
        ];
        all.into_iter().filter(|b| b.1).map(|b| b.0).collect()
    }
}

fn t(key: &str) -> &str {
    leonida_core::i18n::text(key)
}

fn button_name(b: Button) -> &'static str {
    t(match b {
        Button::Apply => "recommend.button.apply",
        Button::Measure => "tune.button.measure",
        Button::Undo => "tune.button.undo",
        Button::Cancel => "recommend.button.cancel",
        Button::Close => "recommend.button.close",
    })
}

/// A change's row label, as the menu names the option.
fn label(c: &Compared) -> String {
    match (c.line.place, c.line.key) {
        (Place::Menu, "console") => t("look.console.label").to_owned(),
        (Place::Menu, key) => t(&format!("look.start.{key}.label")).to_owned(),
        (Place::Settings, key) => SETTINGS
            .iter()
            .find(|s| s.key == key)
            .map_or_else(|| key.to_owned(), menu::setting_label),
    }
}

/// A value as the menu's rows show it.
fn shown(place: Place, key: &str, value: &str) -> String {
    let default = || t("menu.value.default").to_owned();
    match place {
        Place::Menu => match value {
            "series-s" => "Xbox Series S".to_owned(),
            "series-x" => "Xbox Series X".to_owned(),
            "default" | "" => default(),
            choice if key == "ray_tracing" => t(if choice == "0" { "menu.choice.off" } else { "menu.choice.on" }).to_owned(),
            mb => format!("{mb} MB"),
        },
        Place::Settings => match SETTINGS
            .iter()
            .find(|s| s.key == key)
            .and_then(|def| Some((def, super::parse(def, value)?)))
        {
            Some((_, None)) => default(),
            Some((def, Some(i))) => super::choices::figure(super::display_choice(def.target, def.choices[i].text)),
            None => value.to_owned(),
        },
    }
}

/// What the running menu has for a key now.
fn current_in(s: &State, place: Place, key: &str) -> String {
    match place {
        Place::Settings => s
            .opts
            .iter()
            .find(|o| o.def.key == key)
            .and_then(|o| o.wanted.map(|i| o.def.choices[i].text.to_owned()))
            .unwrap_or_default(),
        Place::Menu if key == "console" => if menu::series_s(s) {
            "series-s"
        } else {
            "series-x"
        }
        .to_owned(),
        Place::Menu => menu::value(s, key).unwrap_or_default(),
    }
}

/// What fixes a change's option elsewhere this run, if anything.
fn fixed_by(s: &State, c: &Compared) -> Option<String> {
    match (c.line.place, c.line.key) {
        (Place::Settings, key) => {
            let o = s.opts.iter().find(|o| o.def.key == key)?;
            o.env.as_ref().and(o.def.env).map(str::to_owned)
        }
        (Place::Menu, "console") => menu::console_fixed().then(|| "--console".to_owned()),
        (Place::Menu, key) => {
            let i = extra::start(key)?;
            extra::fixed(i).then(|| extra::STARTS[i].first.unwrap_or_default().to_owned())
        }
    }
}

/// The review of `p` against what the menu has now.
fn review(s: &State, hw: &Hardware, p: &Proposal) -> Review {
    let mut list = changes(p, &|place: Place, key: &str| current_in(s, place, key));
    for c in &mut list {
        c.fixed = fixed_by(s, c);
    }
    let mut r = Review {
        hardware: hardware_line(hw),
        changes: list,
        advice: p.advice.clone(),
        picked: 0,
        button: 0,
        answer: None,
        minutes: None,
        undo: false,
    };
    r.button = at_rest(&r);
    r
}

/// The button that changes nothing: the cursor starts there.
fn at_rest(r: &Review) -> usize {
    r.buttons().iter().position(|b| matches!(b, Button::Cancel | Button::Close)).unwrap_or(0)
}

/// What a run in the game came to, `end`, as the review of its proposal: nothing is changed yet.
pub(super) fn answered(s: &mut State, levers: &[tune::Lever], end: &Result<tune::Verdict, tune::Stop>) {
    let made = s.opts.iter().find(|o| o.def.target == leonida_game::settings::Target::FrameGeneration);
    let can_generate = !OPTISCALER_GENERATES.load(Relaxed) && made.is_some_and(|o| o.written().unwrap_or(0.0) == 0.0);
    let answer = tune::said(levers, end, can_generate);
    let changes = answer.changes.iter().map(|c| {
        let line = Line { place: Place::Settings, key: c.key, value: c.value, guard: Guard::Always, why: "tune.about", source: "measured in the game" };
        let from = current_in(s, line.place, line.key);
        Compared { line, from: if from.is_empty() { "default".to_owned() } else { from }, change: true, fixed: None }
    });
    let mut r = Review {
        hardware: hardware_line(hardware()),
        changes: changes.collect(),
        advice: Vec::new(),
        picked: 0,
        button: 0,
        answer: Some(answer),
        minutes: None,
        undo: false,
    };
    r.button = at_rest(&r);
    s.menu.review = Some(r);
}

/// OptiScaler makes frames by itself in this run ([`set_optiscaler_generates`]).
static OPTISCALER_GENERATES: AtomicBool = AtomicBool::new(false);

/// Records, at the start (`apps/leonida` `mods`), that OptiScaler next to
/// `leonida.exe` makes frames by itself: the F1 review ([`open`]) then
/// proposes no frame generation ([`propose`]).
pub fn set_optiscaler_generates() {
    OPTISCALER_GENERATES.store(true, Relaxed);
}

/// Opens the review over the menu (the F1 row "Recommended settings").
pub(super) fn open(s: &mut State) {
    let hw = hardware();
    let optiscaler = OPTISCALER_GENERATES.load(Relaxed);
    let mut r = review(s, hw, &propose(hw, extra::heap(), optiscaler));
    let levers = super::tune::levers(s);
    r.minutes = tune::offered().then(|| tune::length(&levers));
    r.undo = menu::value(s, tune::UNDO_KEY).is_some();
    r.button = at_rest(&r);
    println!("settings       recommended for {}:", r.hardware);
    for c in &r.changes {
        let by = c
            .fixed
            .as_ref()
            .map_or_else(String::new, |by| format!(", fixed by {by}"));
        println!(
            "settings         {} = {} (now {}){by}",
            c.line.key, c.line.value, c.from
        );
    }
    s.menu.review = Some(r);
}

/// Gives one option a value as the menu's rows would; false where there is no such option or value.
fn give(s: &mut State, place: Place, key: &str, value: &str) -> bool {
    match (place, key) {
        (Place::Settings, key) => {
            let Some(o) = s.opts.iter().position(|o| o.def.key == key) else { return false };
            let Some(pick) = super::parse(s.opts[o].def, value) else { return false };
            menu::change(s, o, pick);
        }
        (Place::Menu, "console") => {
            if menu::series_s(s) != (value == "series-s") {
                menu::switch_console(s);
            }
        }
        (Place::Menu, key) => {
            let Some(i) = extra::start(key) else { return false };
            let value = if value == "default" { "" } else { value };
            let Some(to) = extra::STARTS[i].values.iter().position(|(v, _)| *v == value) else { return false };
            extra::set(s, i, to);
        }
    }
    true
}

/// Applies the changes, and keeps what was before for [`undo`]. The number applied.
fn apply(s: &mut State, list: &[Compared]) -> usize {
    let applied: Vec<&Compared> = list.iter().filter(|c| c.applies()).filter(|c| give(s, c.line.place, c.line.key, c.line.value)).collect();
    if !applied.is_empty() {
        let before = tune::undo_text(applied.iter().map(|c| (c.line.place.file(), c.line.key, c.from.as_str())));
        menu::set_value(s, tune::UNDO_KEY, Some(&before));
    }
    applied.len()
}

/// Brings back what was before the last [`apply`]. The number brought back.
fn undo(s: &mut State) -> usize {
    let Some(before) = menu::value(s, tune::UNDO_KEY) else { return 0 };
    menu::set_value(s, tune::UNDO_KEY, None);
    let place = |file: &str| [Place::Settings, Place::Menu].into_iter().find(|p| p.file() == file);
    let one = |&(file, key, value): &(&str, &str, &str)| place(file).is_some_and(|place| give(s, place, key, value));
    tune::undo_of(&before).iter().map(one).filter(|done| *done).count()
}

/// Begins a run in the game, or says why there is none.
fn measure(s: &mut State) {
    let why = if !super::tune::can_begin() {
        "tune.not_now"
    } else if super::tune::levers(s).is_empty() {
        "tune.nothing_to_try"
    } else if super::tune::begin(s) {
        return;
    } else {
        "tune.not_now"
    };
    s.menu.note = Some(t(why).to_owned());
}

/// A button of the review chosen: Apply applies and says how many; the
/// others close it. The menu stays open either way.
pub(super) fn choose(s: &mut State, b: Button) {
    let Some(r) = s.menu.review.take() else {
        return;
    };
    match b {
        Button::Apply => {
            let n = apply(s, &r.changes);
            menu::set_value(s, PROMPT_KEY, Some("done"));
            println!("settings       recommended settings: {n} applied on the player's yes");
            s.menu.note = Some(leonida_core::i18n::format("recommend.applied", &[&n]));
        }
        Button::Undo => {
            let n = undo(s);
            println!("settings       recommended settings: {n} brought back as they were");
            s.menu.note = Some(leonida_core::i18n::format("tune.undone", &[&n]));
        }
        Button::Measure => measure(s),
        Button::Cancel | Button::Close => {}
    }
}

/// The review's share of a press: Left and Right pick a button, Up and Down
/// move through the changes, Enter takes the button, back
/// closes the review.
pub(super) fn act_on(s: &mut State, act: u32) {
    let Some(r) = s.menu.review.as_mut() else {
        return;
    };
    let buttons = r.buttons();
    let n = buttons.len();
    if act & LEFT != 0 {
        r.button = (r.button + n - 1) % n;
    } else if act & RIGHT != 0 {
        r.button = (r.button + 1) % n;
    } else if act & UP != 0 {
        r.picked = r.picked.saturating_sub(1);
    } else if act & DOWN != 0 {
        r.picked = (r.picked + 1).min(r.changes.len().saturating_sub(1));
    } else if act & CONFIRM != 0 {
        let b = buttons[r.button.min(n - 1)];
        choose(s, b);
    } else if act & BACK != 0 {
        // (It changes nothing, whichever of the two is there.)
        choose(s, Button::Cancel);
    }
}

/// The review as cards (`super::cards`): a card per change (its current and
/// proposed value, the proposed one chosen), the reason and the advice in
/// the detail panel, Apply and Cancel along the bottom.
pub(super) fn card_view(r: &Review, pad: bool) -> leonida_menu::settings::MenuView {
    use leonida_menu::settings::{
        ButtonKind, Control, Detail, Device, Entry, MenuView, Setting, Tone as CardTone,
    };
    let mut entries = vec![Entry::Group(t("recommend.changes").to_owned(), String::new())];
    for c in &r.changes {
        let (from, to) = (
            shown(c.line.place, c.line.key, &c.from),
            shown(c.line.place, c.line.key, c.line.value),
        );
        entries.push(Entry::Setting(Setting {
            label: label(c),
            shown: to.clone(),
            values: vec![from, to],
            chosen: Some(1),
            // What it is, then what it would be.
            control: if c.fixed.is_some() { Control::Info } else { Control::Choice },
            ..Default::default()
        }));
    }
    let about = [
        r.minutes.map(|n| leonida_core::i18n::format("tune.about", &[&n])),
        r.undo.then(|| t("tune.undo.about").to_owned()),
    ];
    let measured = r.answer.iter().flat_map(|a| a.lines.iter().cloned());
    let advice: Vec<(String, CardTone)> =
        measured.chain(r.advice.iter().map(|a| a.text())).chain(about.into_iter().flatten()).map(|text| (text, CardTone::Info)).collect();
    let (selected, detail) = match r.changes.get(r.picked) {
        Some(c) => {
            let mut status = Vec::new();
            if let Some(by) = &c.fixed {
                status.push((
                    leonida_core::i18n::format("recommend.fixed", &[by]),
                    CardTone::Warn,
                ));
            }
            status.extend(advice);
            let detail = Detail {
                title: label(c),
                text: r.answer.as_ref().and_then(|a| a.changes.get(r.picked)).map_or_else(|| t(c.line.why).to_owned(), |c| c.why.clone()),
                status,
                ..Detail::default()
            };
            (Some(r.picked + 1), Some(detail))
        }
        None => {
            let detail = Detail {
                title: t("recommend.title").to_owned(),
                text: r.answer.as_ref().map_or_else(|| t("recommend.none").to_owned(), |a| a.title.clone()),
                status: advice,
                ..Detail::default()
            };
            (None, Some(detail))
        }
    };
    let buttons = r
        .buttons()
        .iter()
        .map(|&b| {
            (
                button_name(b).to_owned(),
                if b == Button::Apply {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Ghost
                },
            )
        })
        .collect();
    MenuView {
        pages: vec![t("recommend.title").to_owned()],
        page: 0,
        heading: Some((r.answer.as_ref().map_or_else(|| t("recommend.ask").to_owned(), |a| a.title.clone()), r.hardware.clone())),
        entries,
        selected,
        buttons,
        button: Some(r.button),
        device: if pad { Device::Pad } else { Device::Keyboard },
        lang: leonida_menu::i18n::Lang::En,
        detail,
        ..Default::default()
    }
}

/// The mouse over the review's cards: a click on a button takes it, one on
/// a card picks that change; the wheel moves through the changes. Whether
/// it changed the review.
pub(super) fn mouse(
    s: &mut State,
    act: menu::MouseAct,
    hit: Option<leonida_menu::settings::Hit>,
) -> bool {
    use leonida_menu::settings::Hit;
    let Some(r) = s.menu.review.as_mut() else {
        return false;
    };
    match (act, hit) {
        (menu::MouseAct::Click, Some(Hit::Button(b))) => {
            let Some(&b) = r.buttons().get(b) else {
                return false;
            };
            choose(s, b);
            true
        }
        (
            menu::MouseAct::Click,
            Some(Hit::Entry(e) | Hit::Choice { entry: e, .. } | Hit::Step { entry: e, .. }),
        ) => {
            // Entry 0 is the heading.
            let Some(i) = e.checked_sub(1).filter(|&i| i < r.changes.len()) else {
                return false;
            };
            let moved = r.picked != i;
            r.picked = i;
            moved
        }
        (menu::MouseAct::Wheel(n), _) => {
            let before = r.picked;
            r.picked = (r.picked as i64 - i64::from(n))
                .clamp(0, r.changes.len().saturating_sub(1) as i64) as usize;
            r.picked != before
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_game::settings::Page;
    use leonida_gpu::hwinfo::Display;

    fn pc(gpu: &str, vendor: Vendor, vram_mb: u64) -> Hardware {
        Hardware {
            gpu: gpu.to_owned(),
            vendor,
            vram_mb,
            ram_gb: 32,
            threads: 16,
            os: Os::Windows11,
            display: Some(Display {
                width: 2560,
                height: 1440,
                refresh_hz: 144,
                hdr: false,
            }),
        }
    }

    fn value<'a>(p: &'a Proposal, key: &str) -> Option<&'a str> {
        p.lines.iter().find(|l| l.key == key).map(|l| l.value)
    }

    fn nothing_set(_: Place, key: &str) -> String {
        if key == "console" {
            "series-x".to_owned()
        } else {
            String::new()
        }
    }

    #[test]
    fn cards_are_told_by_their_names() {
        let f = |name: &str, v| family(&pc(name, v, 8192));
        assert_eq!(
            f("NVIDIA GeForce RTX 2070 SUPER", Vendor::Nvidia),
            Family::Rtx20
        );
        assert_eq!(
            f("NVIDIA GeForce RTX 3060 Ti", Vendor::Nvidia),
            Family::Rtx30
        );
        assert_eq!(
            f("NVIDIA GeForce RTX 4060 Laptop GPU", Vendor::Nvidia),
            Family::Rtx40
        );
        assert_eq!(
            f("NVIDIA GeForce RTX 5070 Ti", Vendor::Nvidia),
            Family::Rtx50
        );
        assert_eq!(
            f("NVIDIA RTX 2000 Ada Generation", Vendor::Nvidia),
            Family::Rtx40
        );
        assert_eq!(f("NVIDIA RTX A2000", Vendor::Nvidia), Family::Rtx30);
        assert_eq!(
            f("NVIDIA GeForce GTX 1660 SUPER", Vendor::Nvidia),
            Family::NvidiaOld
        );
        assert_eq!(f("AMD Radeon RX 6700 XT", Vendor::Amd), Family::Rdna2);
        assert_eq!(f("AMD Radeon RX 7800 XT", Vendor::Amd), Family::Rdna3);
        assert_eq!(f("AMD Radeon RX 9070 XT", Vendor::Amd), Family::Rdna4);
        assert_eq!(f("AMD Radeon RX 5700 XT", Vendor::Amd), Family::AmdOther);
        assert_eq!(f("AMD Radeon RX 580 Series", Vendor::Amd), Family::AmdOther);
        assert_eq!(f("AMD Radeon(TM) Graphics", Vendor::Amd), Family::AmdOther);
        assert_eq!(
            f("Intel(R) Arc(TM) B580 Graphics", Vendor::Intel),
            Family::ArcB
        );
        assert_eq!(
            f("Intel(R) Arc(TM) A770 Graphics", Vendor::Intel),
            Family::ArcA
        );
        assert_eq!(
            f("Intel(R) UHD Graphics 770", Vendor::Intel),
            Family::IntelOther
        );
    }

    /// The memory a driver reports for a card of each nominal size.
    #[test]
    fn memory_tiers_take_what_drivers_report() {
        assert_eq!(tier(4096), Tier::Small);
        assert_eq!(tier(5980), Tier::Gb6);
        assert_eq!(tier(8031), Tier::Gb8);
        assert_eq!(tier(8192), Tier::Gb8);
        assert_eq!(tier(10053), Tier::Gb12);
        assert_eq!(tier(12282), Tier::Gb12);
        assert_eq!(tier(16200), Tier::Gb16);
        assert_eq!(tier(24576), Tier::Gb16);
    }

    /// The 8 GB row: Series S, quality, the textures as they are, the stream
    /// budget the layer's own, frame generation left alone.
    #[test]
    fn an_8_gb_card_gets_the_tables_row() {
        for (name, vendor) in [
            ("NVIDIA GeForce RTX 3070", Vendor::Nvidia),
            ("NVIDIA GeForce RTX 4060", Vendor::Nvidia),
            ("NVIDIA GeForce RTX 5060 Ti", Vendor::Nvidia),
            ("AMD Radeon RX 9060 XT", Vendor::Amd),
        ] {
            let p = propose(&pc(name, vendor, 8192), None, false);
            assert_eq!(p.tier, Tier::Gb8, "{name}");
            assert_eq!(value(&p, "console"), Some("series-s"), "{name}");
            assert_eq!(value(&p, "upscaler_mode"), Some("quality"), "{name}");
            assert_eq!(value(&p, "texture_detail"), None, "{name}");
            assert_eq!(value(&p, "stream_budget"), Some("default"), "{name}");
            assert_eq!(value(&p, "frame_generation"), None, "{name}");
        }
    }

    #[test]
    fn a_6_gb_card_gets_series_s_and_the_coarsest_textures() {
        let p = propose(&pc("NVIDIA GeForce RTX 2060", Vendor::Nvidia, 6144), None, false);
        assert_eq!(value(&p, "console"), Some("series-s"));
        assert_eq!(value(&p, "texture_detail"), Some("2 levels down"));
        assert_eq!(value(&p, "upscaler_mode"), None);
        assert_eq!(value(&p, "frame_generation"), None);
    }

    /// OptiScaler making frames by itself: the frame generation line goes,
    /// every other line and advice stays as without it.
    #[test]
    fn no_frame_generation_while_optiscaler_generates() {
        for (name, vendor, vram) in [
            ("NVIDIA GeForce RTX 4070", Vendor::Nvidia, 12282),
            ("NVIDIA GeForce RTX 5080", Vendor::Nvidia, 16303),
            ("AMD Radeon RX 9070 XT", Vendor::Amd, 16300),
        ] {
            let hw = pc(name, vendor, vram);
            let plain = propose(&hw, Some(None), false);
            assert_eq!(value(&plain, "frame_generation"), Some("2x"), "{name}");
            let with = propose(&hw, Some(None), true);
            assert_eq!(value(&with, "frame_generation"), None, "{name}");
            let rest: Vec<_> = plain
                .lines
                .iter()
                .filter(|l| l.key != "frame_generation")
                .cloned()
                .collect();
            assert_eq!(with.lines, rest, "{name}");
            assert_eq!(with.advice, plain.advice, "{name}");
            // A change list over a new install has no frame generation either.
            assert!(
                !changes(&with, &nothing_set).iter().any(|c| c.line.key == "frame_generation"),
                "{name}"
            );
        }
    }

    #[test]
    fn a_12_gb_card_gets_series_x_quality_and_1440p_on_a_1440p_display() {
        let p = propose(&pc("NVIDIA GeForce RTX 4070", Vendor::Nvidia, 12282), None, false);
        assert_eq!(value(&p, "console"), Some("series-x"));
        assert_eq!(value(&p, "upscaler_mode"), Some("quality"));
        assert_eq!(value(&p, "resolution"), Some("2560x1440"));
        assert_eq!(value(&p, "frame_generation"), Some("2x"));
        assert_eq!(value(&p, "texture_detail"), None);
        // A 1080p display, an ultrawide one and one not known: the size is left alone.
        for display in [
            Some(Display {
                width: 1920,
                height: 1080,
                refresh_hz: 60,
                hdr: false,
            }),
            Some(Display {
                width: 3440,
                height: 1440,
                refresh_hz: 165,
                hdr: false,
            }),
            None,
        ] {
            let mut hw = pc("NVIDIA GeForce RTX 4070", Vendor::Nvidia, 12282);
            hw.display = display;
            assert_eq!(
                value(&propose(&hw, None, false), "resolution"),
                None,
                "{display:?}"
            );
        }
    }

    #[test]
    fn only_a_card_measured_at_4k_keeps_a_4k_display_s_size() {
        let at = |name: &str, vram: u64, width: u32, height: u32| {
            let mut hw = pc(name, Vendor::Nvidia, vram);
            hw.display = Some(Display { width, height, refresh_hz: 120, hdr: false });
            value(&propose(&hw, None, false), "resolution").map(str::to_owned)
        };
        let small = Some("2560x1440".to_owned());
        let (large, others) = (("NVIDIA GeForce RTX 5090", 32_607), [("NVIDIA GeForce RTX 5080", 16_303), ("NVIDIA GeForce RTX 4090", 24_564)]);
        assert_eq!(at(large.0, large.1, 3840, 2160), None, "left as the player has it");
        assert_eq!(at(large.0, large.1, 2560, 1440), small);
        for (name, vram) in others {
            assert_eq!([at(name, vram, 3840, 2160), at(name, vram, 2560, 1440)], [small.clone(), small.clone()], "{name}");
        }
    }

    /// RTX 20 and 30 have no DLSS frame generation of their own: none is
    /// turned on, and the tools that add it are advice only.
    #[test]
    fn rtx_30_gets_no_frame_generation_but_the_advice() {
        let p = propose(&pc("NVIDIA GeForce RTX 3080", Vendor::Nvidia, 10053), None, false);
        assert_eq!(value(&p, "frame_generation"), None);
        assert!(p.advice.contains(&Advice::ThirdPartyFrameGeneration));
        assert_eq!(value(&p, "console"), Some("series-s"));
        assert_eq!(value(&p, "upscaler_mode"), Some("quality"));
    }

    /// The console as the launcher recommends it (`recommended_preset`): Series
    /// S under 11 GB, the console left alone from 11 GB (the launcher's Series
    /// X), at the nominal sizes and at sizes drivers report.
    #[test]
    fn the_console_follows_the_launcher_at_10_11_and_12_gb() {
        for (vram, console) in [
            (10 * 1024, Some("series-s")),
            (10053, Some("series-s")),
            (11 * 1024 - 1, Some("series-s")),
            (11 * 1024, Some("series-x")),
            (12 * 1024, Some("series-x")),
            (12282, Some("series-x")),
        ] {
            for (name, vendor) in [
                ("NVIDIA GeForce RTX 3080", Vendor::Nvidia),
                ("AMD Radeon RX 6700 XT", Vendor::Amd),
            ] {
                let p = propose(&pc(name, vendor, vram), None, false);
                assert_eq!(value(&p, "console"), console, "{name} {vram} MiB");
                // The rest of the 10-12 GB row stays as it was.
                assert_eq!(
                    value(&p, "upscaler_mode"),
                    Some("quality"),
                    "{name} {vram} MiB"
                );
                assert_eq!(value(&p, "texture_detail"), None, "{name} {vram} MiB");
            }
        }
    }

    #[test]
    fn a_16_gb_card_gets_series_x_and_quality_with_frame_generation() {
        for (name, vendor) in [
            ("NVIDIA GeForce RTX 4070 Ti SUPER", Vendor::Nvidia),
            ("AMD Radeon RX 7800 XT", Vendor::Amd),
            ("AMD Radeon RX 9070 XT", Vendor::Amd),
        ] {
            let p = propose(&pc(name, vendor, 16200), None, false);
            assert_eq!(value(&p, "console"), Some("series-x"), "{name}");
            assert_eq!(value(&p, "upscaler_mode"), Some("quality"), "{name}");
            assert_eq!(value(&p, "frame_generation"), Some("2x"), "{name}");
            assert_eq!(value(&p, "resolution"), Some("2560x1440"), "{name}");
        }
    }

    /// Nothing known to harm is proposed: no stream budget or VRAM limit but
    /// the layer's own, and OptiScaler on Radeon only as a warning.
    #[test]
    fn nothing_harmful_is_proposed_for_any_card() {
        let cards = [
            ("NVIDIA GeForce RTX 2060", Vendor::Nvidia, 6144),
            ("NVIDIA GeForce RTX 3070", Vendor::Nvidia, 8192),
            ("NVIDIA GeForce RTX 3080", Vendor::Nvidia, 10053),
            ("NVIDIA GeForce RTX 4070", Vendor::Nvidia, 12282),
            ("NVIDIA GeForce RTX 5080", Vendor::Nvidia, 16200),
            ("AMD Radeon RX 6600", Vendor::Amd, 8176),
            ("AMD Radeon RX 6700 XT", Vendor::Amd, 12272),
            ("AMD Radeon RX 9070 XT", Vendor::Amd, 16300),
            ("Intel(R) Arc(TM) B580 Graphics", Vendor::Intel, 12216),
        ];
        for (name, vendor, vram) in cards {
            let p = propose(&pc(name, vendor, vram), Some(None), false);
            for l in &p.lines {
                if matches!(l.key, "stream_budget" | "card_budget") {
                    assert_eq!(l.value, "default", "{name}: {}", l.key);
                }
                assert_ne!(
                    (l.key, l.value),
                    ("global_illumination_quality", "ultra"),
                    "{name}"
                );
            }
            assert_eq!(
                p.advice.contains(&Advice::OptiScalerOnAmd),
                vendor == Vendor::Amd,
                "{name}"
            );
        }
    }

    /// A card of 4 GB is offered the game without ray tracing, once: not where the player chose, and no larger card is.
    #[test]
    fn a_card_of_4_gb_is_offered_ray_tracing_off() {
        let offered = |name, vendor, vram| {
            let p = propose(&pc(name, vendor, vram), None, false);
            p.lines.into_iter().find(|l| l.key == "ray_tracing")
        };
        for (name, vendor, vram) in [
            ("AMD Radeon RX 6400", Vendor::Amd, 4080),
            ("AMD Radeon RX 6500 XT", Vendor::Amd, 4096),
            ("NVIDIA GeForce RTX 3050 Laptop GPU", Vendor::Nvidia, 3962),
            ("NVIDIA GeForce GTX 1650", Vendor::Nvidia, 3955),
        ] {
            let l = offered(name, vendor, vram).unwrap_or_else(|| panic!("{name}"));
            assert_eq!((l.place, l.value), (Place::Menu, "0"), "{name}");
            let p = propose(&pc(name, vendor, vram), None, false);
            for (kept, changes_it) in [("", true), ("default", true), ("0", false), ("1", false)] {
                let list = changes(&p, &|_, key: &str| if key == "ray_tracing" { kept.to_owned() } else { String::new() });
                assert_eq!(list.iter().any(|c| c.line.key == "ray_tracing"), changes_it, "{name}: {kept:?}");
            }
        }
        for (name, vendor, vram) in [
            ("NVIDIA GeForce GTX 1660 SUPER", Vendor::Nvidia, 6144),
            ("NVIDIA GeForce RTX 2060", Vendor::Nvidia, 5980),
            ("AMD Radeon RX 6600", Vendor::Amd, 8176),
            ("NVIDIA GeForce GTX 1050 Ti", Vendor::Nvidia, 4096),
            ("AMD Radeon(TM) Graphics", Vendor::Amd, 512),
        ] {
            assert!(offered(name, vendor, vram).is_none(), "{name}");
        }
        assert_eq!(shown(Place::Menu, "ray_tracing", "0"), t("menu.choice.off"));
        assert_eq!(shown(Place::Menu, "stream_budget", "3000"), "3000 MB");
    }

    /// Every line names an option of the F1 menu and one of its values, and
    /// has its reason in every language.
    #[test]
    fn every_line_is_an_option_of_the_menu_with_one_of_its_values() {
        for (name, vendor, vram) in [
            ("AMD Radeon RX 6400", Vendor::Amd, 4080),
            ("NVIDIA GeForce RTX 2060", Vendor::Nvidia, 6144),
            ("NVIDIA GeForce RTX 4060", Vendor::Nvidia, 8192),
            ("NVIDIA GeForce RTX 4070", Vendor::Nvidia, 12282),
            ("NVIDIA GeForce RTX 4090", Vendor::Nvidia, 24576),
            ("AMD Radeon RX 9070 XT", Vendor::Amd, 16300),
        ] {
            for l in propose(&pc(name, vendor, vram), Some(None), false).lines {
                match l.place {
                    Place::Settings => {
                        let def = SETTINGS
                            .iter()
                            .find(|s| s.key == l.key)
                            .unwrap_or_else(|| panic!("{}: not an option", l.key));
                        assert!(
                            super::super::parse(def, l.value).is_some(),
                            "{} = {}: not a value",
                            l.key,
                            l.value
                        );
                        assert!(matches!(def.page, Page::Picture | Page::Untested));
                    }
                    Place::Menu if l.key == "console" => {
                        assert!(matches!(l.value, "series-s" | "series-x"))
                    }
                    Place::Menu => {
                        let i = extra::start(l.key)
                            .unwrap_or_else(|| panic!("{}: not a start option", l.key));
                        let value = if l.value == "default" { "" } else { l.value };
                        assert!(
                            extra::STARTS[i].values.iter().any(|(v, _)| *v == value),
                            "{} = {}",
                            l.key,
                            l.value
                        );
                    }
                }
                assert!(
                    leonida_core::i18n::lookup(l.why).is_some(),
                    "{}: no text for {}",
                    l.key,
                    l.why
                );
                assert!(!l.source.is_empty());
            }
        }
    }

    #[test]
    fn every_advice_has_its_text() {
        for a in [
            Advice::Heap(1024),
            Advice::ThirdPartyFrameGeneration,
            Advice::OptiScalerOnAmd,
            Advice::AmdMenus,
            Advice::ArcA,
            Advice::ArcB,
            Advice::NoRayTracing,
            Advice::Gtx16,
            Advice::Integrated,
            Advice::LowMemory,
            Advice::FewThreads,
            Advice::SteamDeck,
        ] {
            assert!(leonida_core::i18n::lookup(a.key()).is_some(), "{}", a.key());
        }
        assert!(Advice::Heap(2048).text().contains("2048"));
    }

    /// Cards the release builds do not run on get advice and no settings.
    #[test]
    fn unsupported_cards_get_advice_and_no_settings() {
        for (name, vendor, vram, advice) in [
            (
                "NVIDIA GeForce GTX 1660 SUPER",
                Vendor::Nvidia,
                6144,
                Advice::Gtx16,
            ),
            (
                "NVIDIA GeForce GTX 1080",
                Vendor::Nvidia,
                8192,
                Advice::NoRayTracing,
            ),
            (
                "AMD Radeon RX 5700 XT",
                Vendor::Amd,
                8176,
                Advice::NoRayTracing,
            ),
            (
                "Intel(R) Arc(TM) A770 Graphics",
                Vendor::Intel,
                16256,
                Advice::ArcA,
            ),
            (
                "Intel(R) UHD Graphics 770",
                Vendor::Intel,
                128,
                Advice::Integrated,
            ),
            (
                "AMD Radeon(TM) Graphics",
                Vendor::Amd,
                512,
                Advice::Integrated,
            ),
            ("", Vendor::Other, 0, Advice::Integrated),
        ] {
            let p = propose(&pc(name, vendor, vram), None, false);
            assert!(p.lines.is_empty(), "{name}: {:?}", p.lines);
            assert!(p.advice.contains(&advice), "{name}: {:?}", p.advice);
        }
        let mut deck = pc("AMD Custom GPU 0405", Vendor::Amd, 1024);
        deck.os = Os::SteamDeck;
        let p = propose(&deck, None, false);
        assert!(p.lines.is_empty());
        assert_eq!(p.advice.first(), Some(&Advice::SteamDeck));
    }

    /// The shader heap is advice (it needs Administrator), sized as
    /// `leonida nv-profile` sizes it, and only while the driver's default or
    /// less is set.
    #[test]
    fn the_shader_heap_is_advice_by_the_cards_memory() {
        let eight = pc("NVIDIA GeForce RTX 3070", Vendor::Nvidia, 8192);
        let twelve = pc("NVIDIA GeForce RTX 4070", Vendor::Nvidia, 12282);
        assert!(
            propose(&eight, Some(None), false)
                .advice
                .contains(&Advice::Heap(1024))
        );
        assert!(
            propose(&eight, Some(Some(512)), false)
                .advice
                .contains(&Advice::Heap(1024))
        );
        assert!(
            propose(&twelve, Some(None), false)
                .advice
                .contains(&Advice::Heap(2048))
        );
        for read in [None, Some(Some(1024)), Some(Some(2048))] {
            assert!(
                !propose(&eight, read, false)
                    .advice
                    .iter()
                    .any(|a| matches!(a, Advice::Heap(_))),
                "{read:?}"
            );
        }
        let amd = pc("AMD Radeon RX 6600", Vendor::Amd, 8176);
        assert!(
            !propose(&amd, Some(None), false)
                .advice
                .iter()
                .any(|a| matches!(a, Advice::Heap(_)))
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_heap_size_is_the_one_nv_profile_sets() {
        for mb in [6144, 8192, 8193, 10240, 12282, 24576] {
            assert_eq!(heap_for(mb), leonida_gpu::nvprofile::size_for(mb), "{mb}");
        }
    }

    #[test]
    fn little_memory_and_few_threads_are_advice() {
        let mut hw = pc("NVIDIA GeForce RTX 4060", Vendor::Nvidia, 8192);
        hw.ram_gb = 16;
        hw.threads = 8;
        let p = propose(&hw, None, false);
        assert!(p.advice.contains(&Advice::LowMemory) && p.advice.contains(&Advice::FewThreads));
        let p = propose(&pc("NVIDIA GeForce RTX 4060", Vendor::Nvidia, 8192), None, false);
        assert!(!p.advice.contains(&Advice::LowMemory) && !p.advice.contains(&Advice::FewThreads));
    }

    /// D3DMetal calls the card of every Mac "AMD Compatibility Mode", which is
    /// none the table knows: without this it was told it has no ray tracing.
    #[test]
    fn a_mac_is_offered_what_was_measured_on_one() {
        let mut mac = pc("AMD Compatibility Mode", Vendor::Amd, 28753);
        mac.os = Os::Mac;
        let p = propose(&mac, None, false);
        assert!(p.advice.is_empty());
        assert_eq!(value(&p, "upscaler_mode"), Some("performance"));
        assert!(p.lines.iter().all(|l| l.place == Place::Settings && leonida_game::settings::on_a_mac(l.key).has(l.value)));
        let set = |_: Place, key: &str| if key == "frame_generation" { "4x" } else { "" }.to_owned();
        assert!(changes(&p, &set).iter().all(|c| c.line.key != "frame_generation"), "what the player generates stays");
        assert!(hardware_line(&mac).starts_with("Mac \u{b7} 32 GB RAM") && !hardware_line(&mac).contains("AMD"));
        // On its own screen the size that fills it; on one beside it, or one not known, a PC's.
        let screen = |width, height| Some(leonida_gpu::hwinfo::Display { width, height, refresh_hz: 0, hdr: false });
        for (display, size) in [
            (None, "2560x1440"),
            (screen(3456, 2234), "2304x1440"),
            (screen(2560, 1664), "2304x1440"),
            (screen(3840, 2160), "2560x1440"),
        ] {
            mac.display = display;
            assert_eq!(value(&propose(&mac, None, false), "resolution"), Some(size), "{display:?}");
        }
    }

    /// Only what differs is a change, and a guarded line only where its
    /// guard holds: a stream budget above the card's share, 4K on a small
    /// card, frame generation left at its default, ultra global illumination
    /// on an RX 9000.
    #[test]
    fn changes_are_what_differs_and_guards_hold() {
        let p = propose(&pc("NVIDIA GeForce RTX 3070", Vendor::Nvidia, 8192), None, false);
        let keys = |list: &[Compared]| list.iter().map(|c| c.line.key).collect::<Vec<_>>();
        assert_eq!(keys(&changes(&p, &nothing_set)), ["console", "upscaler_mode"]);
        let set = |place: Place, key: &str| match (place, key) {
            (Place::Menu, "console") => "series-s".to_owned(),
            (_, "upscaler_mode") => "Quality".to_owned(),
            (_, "texture_detail") => "1 level down".to_owned(),
            (_, "stream_budget") => "4000".to_owned(),
            (_, "resolution") => "4k".to_owned(),
            _ => String::new(),
        };
        let list = changes(&p, &set);
        assert_eq!(keys(&list), ["resolution", "stream_budget"]);
        assert_eq!(list[1].from, "4000");
        // Every line is in the comparison, changing or not.
        assert_eq!(compare(&p, &set).len(), p.lines.len());
        let p = propose(&pc("NVIDIA GeForce RTX 4070", Vendor::Nvidia, 12282), None, false);
        let with = |mb: &'static str| {
            move |_: Place, key: &str| {
                if key == "stream_budget" {
                    mb.to_owned()
                } else {
                    String::new()
                }
            }
        };
        assert!(!keys(&changes(&p, &with("4000"))).contains(&"stream_budget"));
        assert!(keys(&changes(&p, &with("7000"))).contains(&"stream_budget"));
        let off = |_: Place, key: &str| {
            if key == "frame_generation" {
                "off".to_owned()
            } else {
                String::new()
            }
        };
        assert!(!keys(&changes(&p, &off)).contains(&"frame_generation"));
        assert!(keys(&changes(&p, &nothing_set)).contains(&"frame_generation"));
        let p = propose(&pc("AMD Radeon RX 9070 XT", Vendor::Amd, 16300), None, false);
        let ultra = |_: Place, key: &str| {
            if key == "global_illumination_quality" {
                "ultra".to_owned()
            } else {
                String::new()
            }
        };
        assert!(keys(&changes(&p, &ultra)).contains(&"global_illumination_quality"));
        assert!(!keys(&changes(&p, &nothing_set)).contains(&"global_illumination_quality"));
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("leonida-recommend-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        dir
    }

    /// `leonida recommend --apply`: the changes reach the two files, the
    /// other lines stay, a second run has nothing left to change, and the
    /// answer is kept.
    #[test]
    fn applying_to_the_files_writes_the_changes_and_keeps_the_rest() {
        let dir = scratch("apply");
        let settings = dir.join("settings.ini");
        std::fs::write(
            &settings,
            "[picture]\nmotion_blur = off\nupscaler_mode = performance ; mine\n",
        )
        .expect("written");
        std::fs::write(
            dir.join("menu_style.ini"),
            "style = cards\nstream_budget = 4000\n",
        )
        .expect("written");
        let p = propose(&pc("NVIDIA GeForce RTX 3070", Vendor::Nvidia, 8192), None, false);
        let list = changes(&p, &current_in_files(&settings));
        let n = apply_to_files(&settings, &list).expect("applied");
        let text = std::fs::read_to_string(&settings).unwrap_or_default();
        let menu = std::fs::read_to_string(dir.join("menu_style.ini")).unwrap_or_default();
        let again = changes(&p, &current_in_files(&settings));
        let answer = answer_in_files(&settings);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(n, 3, "{list:?}");
        assert!(text.contains("motion_blur = off"), "{text}");
        assert!(text.contains("upscaler_mode = quality ; mine"), "{text}");
        assert!(!text.contains("texture_detail"), "{text}");
        assert!(
            menu.contains("console = series-s") && menu.contains("style = cards"),
            "{menu}"
        );
        assert!(!menu.contains("stream_budget"), "{menu}");
        assert_eq!(answer.as_deref(), Some("done"));
        assert!(again.is_empty(), "{again:?}");
    }

    /// Without `--apply` nothing is written: reading the files and making
    /// the JSON leave them as they were, and a new install's file is not
    /// made. Declining writes the answer alone.
    #[test]
    fn reading_and_reporting_change_no_file() {
        let dir = scratch("read");
        let settings = dir.join("settings.ini");
        // A 10 GB card: Series S is proposed over a new install's Series X.
        let p = propose(
            &pc("NVIDIA GeForce RTX 3080", Vendor::Nvidia, 10053),
            Some(None),
            false,
        );
        let lines = compare(&p, &current_in_files(&settings));
        let hw = pc("NVIDIA GeForce RTX 3080", Vendor::Nvidia, 10053);
        let out = json(&Report {
            hw: &hw,
            proposal: &p,
            lines: &lines,
            settings: Some(&settings),
            new_install: true,
            answer: None,
            applied: None,
        });
        let nothing_made = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(1);
        decline_in_files(&settings).expect("declined");
        let declined = answer_in_files(&settings);
        let settings_made = settings.exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(nothing_made, 0);
        assert_eq!(declined.as_deref(), Some("never"));
        assert!(!settings_made);
        for field in [
            "\"hardware\"",
            "\"class\"",
            "\"family\": \"rtx30\"",
            "\"tier\": \"10-12gb\"",
            "\"new_install\": true",
            "\"key\": \"console\"",
            "\"current\": \"series-x\"",
            "\"proposed\": \"series-s\"",
            "\"change\": true",
            "\"launcher_option\": \"console\"",
            "\"key\": \"recommend.advice.heap\"",
            "\"applied\": null",
        ] {
            assert!(out.contains(field), "{field} in {out}");
        }
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(quoted("a\"b\\c\nd\u{1}"), "\"a\\\"b\\\\c\\nd\\u0001\"");
        assert_eq!(quoted("C:\\Users\\é"), "\"C:\\\\Users\\\\é\"");
    }

    fn state_in(dir: &Path) -> State {
        State {
            path: dir.join("settings.ini"),
            file: file::File::parse(""),
            opts: SETTINGS
                .iter()
                .map(|def| super::super::Opt {
                    def,
                    wanted: None,
                    running: None,
                    queued: None,
                    title: None,
                    env: None,
                    auto: None,
                    preset: None,
                    own: None,
                })
                .collect(),
            menu: menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        }
    }

    /// The review changes nothing by itself: the cursor starts on Cancel,
    /// Enter there and Escape leave every setting as it was, and only Apply
    /// writes.
    /// What was measured is shown with its figures and its reasons, and applied on a yes alone; the way back is kept.
    #[test]
    fn what_was_measured_is_proposed_like_the_table() {
        let dir = scratch("measured");
        let mut s = state_in(&dir);
        let levers = [tune::Lever::of("upscaler_mode", None, 2.0 / 3.0).unwrap()];
        let rate = |fps| Some(tune::Rate { fps, low: fps / 2.0 });
        let verdict = |pick| tune::Verdict::made(tune::Outcome::Faster, vec![pick], rate(40.0), rate(62.0));
        let last = levers[0].rungs.len() - 1;
        answered(&mut s, &levers, &Ok(verdict(last)));
        let r = s.menu.review.as_ref().unwrap();
        assert_eq!((r.buttons(), r.buttons()[r.button]), (vec![Button::Apply, Button::Cancel], Button::Cancel));
        let view = card_view(r, false);
        assert_eq!(view.entries.len(), 2);
        let detail = view.detail.unwrap();
        assert!(detail.status.iter().any(|(text, _)| text.contains("40") && text.contains("62")), "{detail:?}");
        assert_eq!(detail.text, t("tune.why.lower"));
        act_on(&mut s, BACK);
        assert!(s.menu.review.is_none() && !dir.join("settings.ini").exists());
        answered(&mut s, &levers, &Ok(verdict(last)));
        choose(&mut s, Button::Apply);
        assert_eq!(current_in(&s, Place::Settings, "upscaler_mode"), "performance");
        assert_eq!(menu::value(&s, tune::UNDO_KEY).as_deref(), Some("settings.ini/upscaler_mode=default"));
        // One that ended early has nothing to apply, and says why.
        answered(&mut s, &levers, &Err(tune::Stop::Cancelled));
        let r = s.menu.review.as_ref().unwrap();
        assert_eq!(r.buttons(), [Button::Close]);
        assert_eq!(card_view(r, false).detail.unwrap().text, t("tune.stopped"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_changes_without_the_players_yes() {
        let dir = scratch("ask");
        let hw = pc("NVIDIA GeForce RTX 3080", Vendor::Nvidia, 10053);
        let p = propose(&hw, None, false);
        let mode = |s: &State| {
            s.opts
                .iter()
                .find(|o| o.def.key == "upscaler_mode")
                .and_then(|o| o.wanted)
        };
        let mut s = state_in(&dir);
        let r = review(&s, &hw, &p);
        assert_eq!(r.buttons(), [Button::Apply, Button::Cancel]);
        assert_eq!(r.buttons()[r.button], Button::Cancel);
        for press in [CONFIRM, BACK] {
            s.menu.review = Some(review(&s, &hw, &p));
            act_on(&mut s, press);
            assert!(s.menu.review.is_none());
            assert_eq!(mode(&s), None);
            assert_eq!(menu::value(&s, PROMPT_KEY), None);
            assert!(!dir.join("settings.ini").exists());
        }
        // Up, Down and Right move; nothing is applied.
        s.menu.review = Some(review(&s, &hw, &p));
        for press in [DOWN, UP, RIGHT] {
            act_on(&mut s, press);
        }
        assert!(s.menu.review.is_some());
        assert_eq!(mode(&s), None);
        // Left to Apply (Right went round to it), Enter: applied and written.
        s.menu.review = Some(review(&s, &hw, &p));
        act_on(&mut s, LEFT);
        act_on(&mut s, CONFIRM);
        let quality = SETTINGS
            .iter()
            .find(|d| d.key == "upscaler_mode")
            .and_then(|d| d.choices.iter().position(|c| c.text == "quality"));
        assert_eq!(mode(&s), quality);
        assert_eq!(menu::value(&s, PROMPT_KEY).as_deref(), Some("done"));
        assert!(s.menu.note.is_some());
        let text = std::fs::read_to_string(dir.join("settings.ini")).unwrap_or_default();
        let after = review(&s, &hw, &p);
        // The way back: what was there before, and once.
        s.menu.review = Some(Review { undo: true, ..review(&s, &hw, &p) });
        assert_eq!(s.menu.review.as_ref().unwrap().buttons(), [Button::Undo, Button::Close]);
        choose(&mut s, Button::Undo);
        assert_eq!((mode(&s), menu::value(&s, tune::UNDO_KEY)), (None, None));
        assert_eq!(undo(&mut s), 0);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(text.contains("upscaler_mode = quality"), "{text}");
        assert!(after.changes.is_empty(), "{:?}", after.changes);
        assert_eq!(after.buttons(), [Button::Close]);
    }

    /// The cards show a card per change with its current and proposed
    /// values, the reason of the picked one, and Apply and Cancel.
    #[test]
    fn the_cards_show_each_change_with_its_reason_and_the_buttons() {
        use leonida_menu::settings::Entry;
        let dir = scratch("cards");
        let hw = pc("NVIDIA GeForce RTX 3070", Vendor::Nvidia, 8192);
        let s = state_in(&dir);
        let r = review(&s, &hw, &propose(&hw, Some(None), false));
        let v = card_view(&r, false);
        let _ = std::fs::remove_dir_all(&dir);
        let cards = v
            .entries
            .iter()
            .filter(|e| matches!(e, Entry::Setting(_)))
            .count();
        assert_eq!(cards, r.changes.len());
        assert_eq!(v.selected, Some(1));
        assert_eq!(v.buttons.len(), 2);
        assert_eq!(v.button, Some(1));
        let detail = v.detail.expect("a detail panel");
        assert_eq!(detail.text, t(r.changes[0].line.why));
        assert!(
            detail
                .status
                .iter()
                .any(|(text, _)| text == &Advice::Heap(1024).text())
        );
    }
}
