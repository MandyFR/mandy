//! LOCAL (11/26): the F1 settings menu. F1 shows and hides it while our
//! window has the focus; Up/Down pick a setting, Left/Right change it, Enter
//! runs the line picked (save, save and restart, reset), Esc closes. While it
//! is shown the title sees no keyboard (`crate::SETTINGS_MENU_OPEN`, read by
//! the input module) and no pad (`leonida_menu::pad_taken`).
//!
//! Most settings are read once at start, so a change is saved to the file
//! `LEONIDA_MENU_FILE` names (play.ps1 sets it to the play folder's
//! settings.txt and applies it at every start) and takes effect at the next
//! start; "Save and restart now" starts play.ps1 again (`LEONIDA_MENU_PLAY`,
//! with `LEONIDA_MENU_ARGS`) and ends this run. Lines marked Live change at
//! once.
//!
//! Leonida: in the launcher's look (`leonida_menu::settings`) by default:
//! pages in a rail (Tab and Shift+Tab, or LB and RB, turn them), the
//! settings as cards with their choices side by side, the keys or the pad's
//! buttons along the bottom. The pad: RB with d-pad Right opens and closes
//! it, the d-pad picks and changes, A confirms, B closes. Painted on a
//! thread of its own (`super::hud::Painter`) and laid over the picture as
//! the trainer menu is. With `LEONIDA_PANEL_STYLE=classic` (or when it
//! cannot be drawn) as before: white dot letters on a black box, copied onto
//! the swap chain's buffer in the middle of the picture, the keyboard alone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_DOWN, VK_ESCAPE, VK_F1, VK_F3, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use leonida_menu::input::settings_pad::{self, PREVIOUS_PAGE};
use leonida_menu::input::{PAD_RB, PAD_RIGHT};
use leonida_menu::i18n::{tr, trf};
use leonida_menu::settings::{Device, Entry, Mark, MenuView, Setting};

use super::font::{colours, glyph};
use super::{Host, HostList, hud, trainer, transition};

const GLYPH: (u32, u32) = (5, 7);
const CELL: (u32, u32) = (6, 9);
const COLUMNS: u32 = 60;
/// Lines of the box: a title, a help line, a blank, the settings shown, a
/// blank and a note.
const ROWS: usize = 20;
const LINES: u32 = ROWS as u32 + 5;
const RIM: u32 = 4;
const UPLOADS: usize = 4;

/// A setting: the variable, its name in the menu, a line of help (the
/// launcher's look only), the values it takes (`""`: not set, the build's
/// own default), whether a change applies at once, and the page and group
/// it stands in (the launcher's look).
struct Item {
    var: &'static str,
    label: &'static str,
    help: &'static str,
    values: &'static [(&'static str, &'static str)],
    live: bool,
    page: Page,
    group: &'static str,
}

/// The pages of the menu in the launcher's look, in the rail's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Picture,
    Lighting,
    Memory,
    FrameGeneration,
    Display,
    StatsPanel,
    Controls,
    Tools,
    Advanced,
}

const PAGES: [(Page, &str, &str); 9] = [
    (Page::Picture, "Picture", "Upscaling, DLSS and the console the game believes it runs on."),
    (Page::Lighting, "Lighting", "Ray tracing and the stand-ins for what the card cannot do."),
    (Page::Memory, "Memory", "What the card and the textures are given."),
    (Page::FrameGeneration, "Frame generation", "Frames made between the rendered ones."),
    (Page::Display, "Display", "Rows marked Live change the picture now. The others apply at the next start."),
    (Page::StatsPanel, "Stats panel", "F3: off, the fps pill, the full panel."),
    (Page::Controls, "Controls", "The keys and buttons of the game's own windows."),
    (Page::Tools, "Tools", "For finding out what went wrong."),
    (Page::Advanced, "Advanced", "Switches of the renderer. Leave them as they are unless asked."),
];

/// The console the game believes it runs on (`series-s`, `series-x`; play.ps1 sets it at every start).
const CONSOLE: &str = "LEONIDA_MENU_CONSOLE";
/// The Series X output's shape (`leonida_loader::output_aspect::ENV`): a Series X row, hidden on Series S.
const OUTPUT_ASPECT: &str = "LEONIDA_OUTPUT_ASPECT";

/// DLSS Ray Reconstruction's switch (`crate::rr`).
const RAY_RECONSTRUCTION: &str = "LEONIDA_DLSS_RR";

const OFF_ON: &[(&str, &str)] = &[("0", "Off"), ("1", "On")];
const UNSET_ON: &[(&str, &str)] = &[("", "Off"), ("1", "On")];

#[rustfmt::skip]
const ITEMS: &[Item] = &[
    // Series S: the game's own is FSR, slow here. Series X: its own temporal upscaler; with DLSS (or the stretch) the
    // launcher makes the title upscale through FidelityFX there (LEONIDA_FSR_UPSCALER), where DLSS takes over.
    Item { var: "LEONIDA_UPSCALE", label: "Upscaler", help: "DLSS needs an RTX card; the stretch is the cheapest", values: &[("dlss", "DLSS"), ("stretch", "Stretch"), ("", "Game own (S: FSR, slow)")], live: false, page: Page::Picture, group: "Upscaling" },
    // DLSS Ray Reconstruction (`crate::rr`), off by default: with DLSS and hardware ray tracing only, else DLSS Super
    // Resolution; greyed with the reason where it cannot run (`rr_unavailable`).
    Item { var: RAY_RECONSTRUCTION, label: "Ray Reconstruction", help: "DLSS denoises the ray traced light; needs DLSS and hardware ray tracing", values: UNSET_ON, live: false, page: Page::Picture, group: "Upscaling" },
    // DLSS's mode is its render height: of the output's lines 2/3 (quality), 0.6 (balanced), 1/2 (performance), 1/3
    // (ultra performance). Unset: Series S renders its own 2/3; the launcher gives Series X 2/3 with DLSS.
    // 1 is what -Resolution makes at the output's own height (1440 on Series X). On Series S it ended the title at
    // its own breakpoint on the loading screen (2026-12-01, RTX 3060), hence the note.
    Item { var: "LEONIDA_RENDER_SCALE", label: "Render scale (DLSS mode)", help: "The share of the output's lines the game renders", values: &[("", "Game"), ("0.6667", "0.667 Quality"), ("0.6", "0.6 Balanced"), ("0.5", "0.5 Performance"), ("0.3333", "0.333 Ultra perf."), ("0.75", "0.75"), ("1", "1 Native (Series X)")], live: false, page: Page::Picture, group: "Upscaling" },
    // The lowest scale of the title's own dynamic resolution (-Lowest; the loader's hooks.rs): it picks the scale
    // above it by itself. The render scale above wins over it when both are set.
    Item { var: "LEONIDA_RENDER_SCALE_MIN", label: "Lowest scale (dynamic res.)", help: "The game picks its scale above this one", values: &[("", "Game"), ("0.75", "0.75 (1080 of 1440)"), ("0.6667", "0.667"), ("0.5", "0.5")], live: false, page: Page::Picture, group: "Upscaling" },
    Item { var: "LEONIDA_OWN_UPSCALER", label: "Built-in game upscaler", help: "The game built-in upscaler instead of FSR on Series S; DLSS is not used", values: UNSET_ON, live: false, page: Page::Picture, group: "Upscaling" },
    Item { var: "LEONIDA_DLSS_PRESET", label: "DLSS model", help: "The transformer model DLSS uses", values: &[("", "Default (K)"), ("K", "K transformer"), ("J", "J transformer"), ("M", "M transformer"), ("L", "L transformer")], live: false, page: Page::Picture, group: "DLSS" },
    Item { var: "LEONIDA_DLSS_SHARPNESS", label: "DLSS sharpness", help: "0 is DLSS's own look", values: &[("0", "0"), ("0.25", "0.25"), ("0.5", "0.5"), ("0.75", "0.75"), ("1", "1")], live: true, page: Page::Picture, group: "DLSS" },
    Item { var: CONSOLE, label: "Console", help: "The game sizes its picture and memory by it", values: &[("series-s", "Series S"), ("series-x", "Series X")], live: false, page: Page::Picture, group: "Console" },
    // Series X only, hidden on Series S (`hidden`): the shape the title draws its output in at 1440 lines, read by
    // the loader (`leonida_loader::output_aspect`); unset, the game's own 16:9 output. After Darner (TrustNo1/Darner,
    // GPL-3.0-or-later) #143's ASPECT RATIO row.
    Item { var: OUTPUT_ASPECT, label: "Aspect ratio", help: "Series X: the game draws its picture in this shape", values: &[("", "16:9"), ("16:10", "16:10 (2304x1440)"), ("21:9", "21:9 (3440x1440)"), ("32:9", "32:9 (5120x1440)"), ("4:3", "4:3 (1920x1440)")], live: false, page: Page::Picture, group: "Console" },
    Item { var: "LEONIDA_ADAPTER", label: "Graphics card", help: "For a PC with more than one", values: &[("", "Windows default"), ("#0", "Card 0"), ("#1", "Card 1"), ("#2", "Card 2")], live: false, page: Page::Picture, group: "Console" },
    // The game patches after VI-Patch that have a switch (docs/vi_patch.md); the loader reads them when it maps the title.
    Item { var: "LEONIDA_VIPATCH_NO_VIGNETTE", label: "No vignette (VI-Patch)", help: "Takes the dark edges off the picture", values: UNSET_ON, live: false, page: Page::Picture, group: "Look" },
    Item { var: "LEONIDA_BVH_BUILDER", label: "Ray tracing (real lighting)", help: "Not together with frame generation", values: &[("", "Off"), ("1", "On")], live: false, page: Page::Lighting, group: "Ray tracing" },
    // A trial, off by default (`crate::hwrt`): the rays on the card's ray tracing cores, in place of the line above.
    Item { var: "LEONIDA_HW_RT", label: "Hardware ray tracing (trial)", help: "The rays on the card's ray tracing cores", values: &[("", "Off"), ("1", "On")], live: false, page: Page::Lighting, group: "Ray tracing" },
    Item { var: "LEONIDA_AMBIENT", label: "Ambient stand-in", help: "Light where the game's own is missing", values: OFF_ON, live: false, page: Page::Lighting, group: "Stand-ins" },
    Item { var: "LEONIDA_AMBIENT_AIR", label: "Fog cap", help: "How thick the stand-in's air may get", values: &[("1.5", "1.5"), ("1", "1"), ("2", "2"), ("", "None")], live: false, page: Page::Lighting, group: "Stand-ins" },
    Item { var: "LEONIDA_NULL_SAMPLER_LINEAR", label: "Linear stand-in sampler", help: "", values: UNSET_ON, live: false, page: Page::Lighting, group: "Stand-ins" },
    Item { var: "LEONIDA_CARD_BUFFERS_MB", label: "Card buffers MB", help: "Memory on the card for the game's buffers", values: &[("1536", "1536"), ("1024", "1024"), ("2048", "2048"), ("512", "512"), ("0", "0 off")], live: false, page: Page::Memory, group: "Card" },
    Item { var: "LEONIDA_DYNAMIC_SLOTS", label: "Descriptor slots", help: "", values: &[("524288", "524288"), ("262144", "262144"), ("1000000", "1000000")], live: false, page: Page::Memory, group: "Card" },
    Item { var: "LEONIDA_TEXTURE_NO_WAIT", label: "Texture no wait", help: "", values: OFF_ON, live: false, page: Page::Memory, group: "Textures" },
    Item { var: "LEONIDA_HEAP_RECHECK_EVERY", label: "Texture recheck (oil test)", help: "", values: &[("", "Off"), ("60", "Every 60 frames"), ("15", "Every 15 frames")], live: false, page: Page::Memory, group: "Textures" },
    // On Series X the launcher turns DLSS on with it: the generator's depth and motion vectors come from that upscale.
    Item { var: "LEONIDA_FRAME_GEN", label: "Frame gen (not with ray tr.)", help: "Live between 2x and 6x once it runs; turning it on needs a restart", values: &[("", "Off"), ("2", "2x"), ("3", "3x"), ("4", "4x"), ("5", "5x"), ("6", "6x")], live: false, page: Page::FrameGeneration, group: "DLSS frame generation" },
    // Leonida: AMD's FSR 3 frame generation (crate::fsr), 2X, for cards without DLSS frame generation (RTX 20 and 30).
    // Turned on, it applies at the next start (the swap chain is FidelityFX's); off and on again while it runs.
    // `4`: FSR 4's generator where the card is offered it (RDNA 4), FSR 3.1's elsewhere; AUTO: FSR 4 on AMD cards.
    Item { var: "LEONIDA_FSR_FRAMEGEN", label: "FSR frame gen 2x (FSR 3, FSR 4 on AMD)", help: "Cards without DLSS frame gen; FSR 4 not tested yet", values: &[("", "Off"), ("1", "FSR 3"), ("4", "FSR 4 (AMD)"), ("auto", "Auto (FSR 4 on AMD)")], live: false, page: Page::FrameGeneration, group: "FSR frame generation" },
    Item { var: "LEONIDA_MENU_SMOOTH_MOTION", label: "Smooth motion", help: "The driver's own frame generation", values: &[("1", "On"), ("0", "Off")], live: false, page: Page::FrameGeneration, group: "Driver" },
    // The window's shape, and the game's 16:9 picture in a window of another shape (`crate::aspect`).
    Item { var: "LEONIDA_ASPECT", label: "Window shape", help: "The game draws 16:9; wider windows get bars or a stretch", values: &[("", "16:9"), ("21:9", "21:9"), ("32:9", "32:9"), ("auto", "Screen")], live: false, page: Page::Display, group: "Window" },
    Item { var: "LEONIDA_PRESENT_SCALE", label: "Picture in another shape", help: "How the 16:9 picture fills a wider window", values: &[("", "Auto"), ("fit", "Bars"), ("stretch", "Stretch")], live: true, page: Page::Display, group: "Window" },
    // Leonida: the title's window borderless over its monitor from the start (leonida-hle's lifecycle.rs); Alt+Enter
    // switches while it runs either way.
    Item { var: "LEONIDA_FULLSCREEN", label: "Fullscreen (no border)", help: "Alt+Enter switches while the game runs", values: UNSET_ON, live: false, page: Page::Display, group: "Window" },
    // Leonida: HDR10 output (`super::hdr`), only on a display Windows shows in HDR; else SDR as before.
    // Its help line says whether HDR is shown now, or why not (`hdr_help`).
    Item { var: "LEONIDA_HDR", label: "HDR10", help: "Needs Windows HDR on; applies at the next start", values: UNSET_ON, live: false, page: Page::Display, group: "Window" },
    // Leonida: the scene's exposure and shadow lift (`crate::compose`'s `Look`), the interface left as it is; live.
    // After TrustNo1/Darner's EXPOSURE and GRAY SHADOW LIFT rows (GPL-3.0-or-later).
    Item { var: "LEONIDA_EXPOSURE", label: "Exposure (EV)", help: "Brighter or darker picture, in SDR and HDR; the interface stays as it is", values: &[("-1", "-1"), ("-0.5", "-0.5"), ("", "Off"), ("0.5", "+0.5"), ("1", "+1")], live: true, page: Page::Display, group: "Brightness" },
    Item { var: "LEONIDA_SHADOW_LIFT", label: "Shadow lift", help: "Lifts dark areas, SDR only; highlights and the interface stay", values: &[("", "Off"), ("0.05", "0.05"), ("0.1", "0.1"), ("0.15", "0.15"), ("0.2", "0.2"), ("0.25", "0.25"), ("0.3", "0.3")], live: true, page: Page::Display, group: "Brightness" },
    // The title's own pace is 60 with the loader's frame-rate patch (`leonida-loader`'s `vipatch.rs`), which is always on.
    Item { var: "LEONIDA_FPS_CAP", label: "Frame rate cap", help: "The game's own pace is 60", values: &[("", "Game"), ("30", "30"), ("60", "60"), ("120", "120"), ("0", "None")], live: true, page: Page::Display, group: "Frame rate" },
    Item { var: "LEONIDA_FPS_LINE", label: "Fps at the top (F3 pill)", help: "A small frame-rate pill in the top left corner", values: &[("1", "On"), ("0", "Off")], live: true, page: Page::StatsPanel, group: "On screen" },
    Item { var: "LEONIDA_PANEL", label: "Stats panel (F3)", help: "Every number of the run, for screenshots and support", values: UNSET_ON, live: true, page: Page::StatsPanel, group: "On screen" },
    // `LEONIDA_PANEL_STYLE=classic`: the old dot letters for the panel, the frame-rate line and this menu (`super::hud`).
    Item { var: "LEONIDA_PANEL_STYLE", label: "Look", help: "Classic: the old dot letters, this menu too", values: &[("", "Launcher"), ("classic", "Classic")], live: false, page: Page::StatsPanel, group: "Look" },
    Item { var: "LEONIDA_D3D12_DRED", label: "Crash breadcrumbs", help: "Says where the card stopped when it hangs", values: &[("light", "On"), ("", "Off")], live: false, page: Page::Tools, group: "When it crashes" },
    Item { var: "LEONIDA_NAN_SCRUB", label: "NaN scrub (shaders rebuild)", help: "", values: OFF_ON, live: false, page: Page::Tools, group: "Checks" },
    Item { var: "LEONIDA_FETCH_CHECK", label: "Fetch check", help: "", values: OFF_ON, live: false, page: Page::Tools, group: "Checks" },
    Item { var: "LEONIDA_RELAY", label: "Relay (speed, triangles)", help: "", values: &[("2", "2"), ("1", "1"), ("0", "0 off")], live: false, page: Page::Advanced, group: "Submitting" },
    Item { var: "LEONIDA_RELAY_COPY", label: "Relay copy queue", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Submitting" },
    Item { var: "LEONIDA_WIDE_BACK", label: "Wide copy back", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Submitting" },
    Item { var: "LEONIDA_CARD_STEPS", label: "Card steps", help: "", values: &[("2", "2"), ("1", "1"), ("0", "0 off")], live: false, page: Page::Advanced, group: "Submitting" },
    Item { var: "LEONIDA_THIN", label: "Thin", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Submitting" },
    Item { var: "LEONIDA_JOIN_PARTS", label: "Join parts", help: "", values: &[("8", "8"), ("4", "4"), ("16", "16"), ("1", "1")], live: false, page: Page::Advanced, group: "Submitting" },
    Item { var: "LEONIDA_JOIN_COPIES", label: "Join copies", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Submitting" },
    Item { var: "LEONIDA_UPLOAD_AHEAD", label: "Upload ahead", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Submitting" },
    Item { var: "LEONIDA_INDIRECT_WINDOW", label: "Indirect window", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Indirect draws" },
    Item { var: "LEONIDA_INDIRECT_BATCH", label: "Indirect batch", help: "", values: &[("2", "2"), ("1", "1"), ("0", "0 off")], live: false, page: Page::Advanced, group: "Indirect draws" },
    Item { var: "LEONIDA_CARD_REHASH_RUNS", label: "Card rehash runs", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Threads and waits" },
    Item { var: "LEONIDA_MAP_THREADS", label: "Map threads", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Threads and waits" },
    Item { var: "LEONIDA_TITLE_PRIORITIES", label: "Title thread priorities", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Threads and waits" },
    Item { var: "LEONIDA_CARD_AWAKE", label: "Keep card awake", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Threads and waits" },
    Item { var: "LEONIDA_SHOW_AFTER", label: "Show after", help: "", values: OFF_ON, live: false, page: Page::Advanced, group: "Threads and waits" },
    Item { var: "LEONIDA_PIPELINE_WAIT_MS", label: "Shader wait ms", help: "How long a frame waits for a shader being made", values: &[("10000", "10000"), ("30000", "30000"), ("1000", "1000"), ("0", "0 skip")], live: false, page: Page::Advanced, group: "Threads and waits" },
];

/// The Controls page: what each key and button does (nothing to change).
const CONTROLS: [(&str, &str, &str); 6] = [
    ("Settings (this menu)", "Keyboard, or the pad", "F1 / RB + d-pad right"),
    ("Stats", "Off, the fps pill, the full panel", "F3"),
    ("Trainer menu", "Keyboard, or the pad", "F4 / RB + d-pad left"),
    ("Fullscreen", "Borderless over the screen, or a window", "Alt+Enter"),
    ("Mouse look", "Click the window; Esc gives the mouse back", "Click"),
    ("Pages of this menu", "Next and previous", "Tab / LB, RB"),
];

/// The buttons along the bottom of the menu in the launcher's look, after the settings in the picking order.
const BUTTONS: [(&str, leonida_menu::settings::ButtonKind); 3] = [
    ("Reset", leonida_menu::settings::ButtonKind::Warn),
    ("Save for next start", leonida_menu::settings::ButtonKind::Ghost),
    ("Save and restart now", leonida_menu::settings::ButtonKind::Primary),
];

/// The lines after the settings.
const ACTIONS: [&str; 4] = ["SAVE AND RESTART NOW", "SAVE FOR NEXT START", "RESET ALL TO PLAY DEFAULTS", "CLOSE"];

/// The items of page `page`, as indices into [`ITEMS`].
fn items_of(page: Page) -> Vec<usize> {
    ITEMS.iter().enumerate().filter(|(_, i)| i.page == page).map(|(n, _)| n).collect()
}

fn get(var: &str) -> String {
    std::env::var(var).unwrap_or_default()
}

/// Whether the frame-rate line is shown at the top while the menu is closed
/// (`LEONIDA_FPS_LINE=0`: not; the menu changes it).
fn fps_line_on() -> &'static AtomicBool {
    static ON: OnceLock<AtomicBool> = OnceLock::new();
    ON.get_or_init(|| AtomicBool::new(std::env::var_os("LEONIDA_FPS_LINE").is_none_or(|v| v != "0")))
}

/// Whether the frame-rate line (or, in the launcher's look, F3's fps pill: `super::hud`) is wanted.
pub(super) fn fps_line_wanted() -> bool {
    fps_line_on().load(Ordering::Relaxed)
}

/// That line: the frames rendered a second and, while frame generation shows more, those shown. Only in the
/// classic look (`LEONIDA_PANEL_STYLE=classic`): otherwise F3's fps pill (`super::hud`) stands there.
fn fps_line() -> Option<String> {
    if !super::hud::classic() || !fps_line_on().load(Ordering::Relaxed) {
        return None;
    }
    // The stats panel has that corner (diagnostics builds, F3); the trainer menu stands against the right side
    // (`super::trainer`), so the line stays with it open.
    if super::hud::panel_shown() {
        return None;
    }
    let fps = f64::from(super::METER_FPS_TENTHS.load(Ordering::Relaxed)) / 10.0;
    if fps <= 0.0 {
        return None;
    }
    let line = match crate::fg::shown_per_frame() {
        1 => format!("FPS: {fps:.1}"),
        per => format!("FPS: {fps:.1}  FG: {:.1}", fps * f64::from(per)),
    };
    // While the driver is really compiling pipelines (minutes after a change of the translator or the driver):
    // frames wait for them, so the player is told. Those that load from a cache are not counted.
    Some(match crate::pipeline::compiling() {
        0 => line,
        n => format!("{line}  SHADERS COMPILING: {n}"),
    })
}

/// Whether a change of `item` shows at once.
fn live(item: &Item) -> bool {
    item.live
        || (item.var == "LEONIDA_FRAME_GEN" && crate::fg::active())
        || (item.var == "LEONIDA_FSR_FRAMEGEN" && crate::fsr::live_swap_chain())
        // Leonida: the upscaler taken at the title's frame reset (`LEONIDA_LIVE_UPSCALER=1`; the loader unsets the
        // switch when its hooks are not placed). The render scale is written in the title's code at the start: a
        // restart still.
        || (item.var == "LEONIDA_UPSCALE" && live_upscaler())
}

/// Whether `LEONIDA_LIVE_UPSCALER` asks for the upscaler to change while running.
fn live_upscaler() -> bool {
    std::env::var("LEONIDA_LIVE_UPSCALER").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

/// The index of `value` among the item's values (an unknown value: shown as
/// itself, at the end).
fn index_of(item: &Item, value: &str) -> Option<usize> {
    item.values.iter().position(|(v, _)| *v == value)
}

/// A key pressed (or a pad button, as the key it stands for: `settings_pad`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Press {
    vk: u16,
    pad: bool,
}

/// Held this long, an arrow repeats, then at this rate.
const REPEAT_DELAY: Duration = Duration::from_millis(320);
const REPEAT_RATE: Duration = Duration::from_millis(75);

fn repeats(vk: u16) -> bool {
    matches!(vk, VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT)
}

/// Presses from what is held, sampled over time: a key's going down, and an
/// arrow held again and again.
#[derive(Default)]
struct Presses {
    /// What is held, since when and when it last fired.
    held: Vec<(u16, Instant, Instant)>,
}

impl Presses {
    fn step(&mut self, down: &[u16], now: Instant) -> Vec<u16> {
        self.held.retain(|(vk, ..)| down.contains(vk));
        let mut out = Vec::new();
        for &vk in down {
            match self.held.iter_mut().find(|(k, ..)| *k == vk) {
                None => {
                    self.held.push((vk, now, now));
                    out.push(vk);
                }
                Some((_, since, fired)) if repeats(vk) => {
                    let due = if *fired == *since { *since + REPEAT_DELAY } else { *fired + REPEAT_RATE };
                    if now >= due {
                        *fired = now;
                        out.push(vk);
                    }
                }
                Some(_) => {}
            }
        }
        out
    }
}

/// Keys and pad buttons pressed, gathered on a thread of their own every 10
/// ms: a frame lasts 50 ms and more, and a short press would fall between
/// two frames. The thread also tells the input module which pad buttons the
/// title must not see (`leonida_menu::set_settings_pad`).
fn keys() -> &'static Mutex<Vec<Press>> {
    static KEYS: OnceLock<Mutex<Vec<Press>>> = OnceLock::new();
    KEYS.get_or_init(|| {
        let _ = std::thread::Builder::new().name("settings menu keys".into()).spawn(|| {
            // (F3 for `super::hud`, in the launcher's look; the classic panel asks for it itself.)
            const WATCHED: [u16; 9] = [VK_F1, VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_RETURN, VK_ESCAPE, VK_TAB, VK_F3];
            let (mut board, mut pad) = (Presses::default(), Presses::default());
            let mut pads = leonida_menu::poll::Pads::default();
            let mut bumper = settings_pad::Bumper::default();
            let mut kept = 0u16;
            let pad_on = !hud::classic();
            loop {
                std::thread::sleep(Duration::from_millis(10));
                let now = Instant::now();
                let mut process = 0;
                // SAFETY: plain queries; room for the answer.
                unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
                let ours = process == std::process::id();
                // SAFETY: plain queries.
                let down: Vec<u16> =
                    WATCHED.iter().copied().filter(|&vk| ours && unsafe { GetAsyncKeyState(i32::from(vk)) } < 0).collect();
                // SAFETY: a plain query.
                let shift = unsafe { GetAsyncKeyState(i32::from(VK_SHIFT)) } < 0;
                let mut out: Vec<Press> = board
                    .step(&down, now)
                    .into_iter()
                    .map(|vk| Press { vk: if vk == VK_TAB && shift { PREVIOUS_PAGE } else { vk }, pad: false })
                    .collect();
                if pad_on {
                    let open = crate::SETTINGS_MENU_OPEN.load(Ordering::Relaxed);
                    // Not while the trainer menu (RB with Left) has the pad.
                    let buttons = if ours && !leonida_menu::is_open() { pads.buttons() } else { 0 };
                    let held = settings_pad::held(buttons);
                    out.extend(pad.step(&held, now).into_iter().map(|vk| Press { vk, pad: true }));
                    if let Some(vk) = bumper.step(buttons)
                        && open
                    {
                        out.push(Press { vk, pad: true });
                    }
                    // Open: the whole pad is ours; the combination is kept from the title until let go.
                    let chord = PAD_RB | PAD_RIGHT;
                    kept = if open {
                        u16::MAX
                    } else if buttons & chord == chord {
                        chord
                    } else {
                        kept & buttons
                    };
                    leonida_menu::set_settings_pad(kept, open);
                }
                if !out.is_empty() {
                    keys().lock().unwrap_or_else(|e| e.into_inner()).extend(out);
                }
            }
        });
        Mutex::new(Vec::new())
    })
}

/// The box's size in pixels.
const fn size(scale: u32) -> (u32, u32) {
    ((COLUMNS * CELL.0 + 2 * RIM) * scale, (LINES * CELL.1 + 2 * RIM) * scale)
}

fn lit(lines: &[String], x: u32, y: u32) -> bool {
    let (Some(x), Some(y)) = (x.checked_sub(RIM), y.checked_sub(RIM)) else {
        return false;
    };
    if x % CELL.0 >= GLYPH.0 || y % CELL.1 >= GLYPH.1 || x / CELL.0 >= COLUMNS {
        return false;
    }
    let Some(&c) = lines.get((y / CELL.1) as usize).and_then(|l| l.as_bytes().get((x / CELL.0) as usize)) else {
        return false;
    };
    (glyph(c.to_ascii_uppercase())[(y % CELL.1) as usize] >> (GLYPH.0 - 1 - x % CELL.0)) & 1 != 0
}

fn painted(lines: &[String], scale: u32, colours: [&[u8]; 2], pitch: usize) -> Vec<u8> {
    let (width, height) = size(scale);
    let bytes = colours[0].len();
    let mut out = vec![0; pitch * height as usize];
    for y in 0..height / scale {
        let top = pitch * (y * scale) as usize;
        for x in 0..width / scale {
            let colour = colours[usize::from(lit(lines, x, y))];
            for i in 0..scale {
                let at = top + (x * scale + i) as usize * bytes;
                out[at..at + bytes].copy_from_slice(colour);
            }
        }
        for i in 1..scale as usize {
            out.copy_within(top..top + pitch, top + i * pitch);
        }
    }
    out
}

struct Buffers {
    format: DXGI_FORMAT,
    scale: u32,
    pitch: u32,
    uploads: Vec<(ID3D12Resource, *mut u8)>,
    card: ID3D12Resource,
    turn: usize,
    fresh: bool,
    /// The card's buffer was copied into before (it is in the copy-source state;
    /// at first it is in the common state, promoted by the first copy).
    used: bool,
}

// SAFETY: free-threaded resources, and memory only written under the presenter's lock.
unsafe impl Send for Buffers {}

impl Buffers {
    fn new(host: &Host, format: DXGI_FORMAT, scale: u32) -> Option<Buffers> {
        let (width, height) = size(scale);
        let pitch = (width * colours(format)?[0].len() as u32).next_multiple_of(256);
        let bytes = u64::from(pitch) * u64::from(height);
        let uploads = (0..UPLOADS).map(|_| host.upload_buffer(bytes)).collect::<Option<Vec<_>>>()?;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut card: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a buffer.
        unsafe {
            host.device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut card)
                .ok()?;
        }
        Some(Buffers { format, scale, pitch, uploads, card: card?, turn: 0, fresh: false, used: false })
    }

    fn write(&mut self, lines: &[String]) {
        let Some(colours) = colours(self.format) else { return };
        let picture = painted(lines, self.scale, colours, self.pitch as usize);
        self.turn = (self.turn + 1) % UPLOADS;
        // SAFETY: a mapped upload buffer of the picture's size, which the card read frames ago.
        unsafe { std::ptr::copy_nonoverlapping(picture.as_ptr(), self.uploads[self.turn].1, picture.len()) };
        self.fresh = true;
    }
}

/// What a button or an action line does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    SaveAndRestart,
    Save,
    Reset,
    Close,
}

/// [`BUTTONS`]' actions, in their order.
const BUTTON_ACTIONS: [Action; 3] = [Action::Reset, Action::Save, Action::SaveAndRestart];
/// [`ACTIONS`]' actions, in their order.
const LINE_ACTIONS: [Action; 4] = [Action::SaveAndRestart, Action::Save, Action::Reset, Action::Close];

/// The menu of a presenter.
pub(super) struct Menu {
    /// The values chosen, by item (as at start until changed).
    values: Vec<String>,
    /// The values at start.
    started: Vec<String>,
    /// The line picked: an item, or an action after them.
    at: usize,
    note: String,
    changed: bool,
    /// What the buffer holds: the frame-rate line, or (none) the menu's lines.
    painted: Option<String>,
    buffers: Option<Buffers>,
    failed: bool,
    /// Leonida: the launcher's look: the page shown and the line picked on
    /// it (its settings, then [`BUTTONS`]), what was used last, the painter,
    /// the overlay and the picture's size.
    page: usize,
    row: usize,
    device: Device,
    painter: hud::Painter,
    overlay: trainer::Overlay,
    size: (u32, u32),
}

// SAFETY: as `trainer::Overlay`: free-threaded objects, used under the presenter's lock.
unsafe impl Send for Menu {}

impl Menu {
    pub(super) fn new() -> Menu {
        // Start the key thread now: F1 must be seen while the menu is closed.
        let _ = keys();
        let values: Vec<String> = ITEMS.iter().map(|i| get(i.var)).collect();
        Menu::with_values(values)
    }

    fn with_values(values: Vec<String>) -> Menu {
        Menu {
            started: values.clone(),
            values,
            at: 0,
            note: String::new(),
            changed: true,
            painted: None,
            buffers: None,
            failed: false,
            page: 0,
            row: 0,
            device: Device::Keyboard,
            painter: hud::Painter::new("F1 menu painter"),
            overlay: trainer::Overlay::idle(),
            size: (1920, 1080),
        }
    }

    /// Whether the launcher's look is drawn (not asked off, and it can be).
    fn styled(&self) -> bool {
        !hud::classic() && !self.overlay.failed()
    }

    /// Whether line `row` is left out: a row of the console not picked ([`OUTPUT_ASPECT`] on Series S, as Darner's
    /// F1 hides its ASPECT RATIO there). The loader refuses that value on Series S anyway.
    fn hidden(&self, row: usize) -> bool {
        // Leonida: the Brightness rows are shown unless `LEONIDA_MENU_BRIGHTNESS=0` ([`brightness_rows`]).
        if !brightness_rows() && ITEMS.get(row).is_some_and(|i| BRIGHTNESS.contains(&i.var)) {
            return true;
        }
        let series_s = ITEMS.iter().position(|i| i.var == CONSOLE).is_some_and(|c| self.values[c] == "series-s");
        series_s && ITEMS.get(row).is_some_and(|i| i.var == OUTPUT_ASPECT)
    }

    /// The settings of page `page` shown: [`items_of`] without the [`hidden`](Self::hidden) ones.
    fn page_items(&self, page: Page) -> Vec<usize> {
        items_of(page).into_iter().filter(|&i| !self.hidden(i)).collect()
    }

    /// The lines of the classic look shown: the settings not hidden, then the actions (from `ITEMS.len()` on).
    fn rows(&self) -> Vec<usize> {
        (0..ITEMS.len() + ACTIONS.len()).filter(|&r| !self.hidden(r)).collect()
    }

    /// The classic look's Up (`down`: false) and Down, through the lines shown: a hidden one is stepped over.
    fn step_line(&mut self, down: bool) {
        let rows = self.rows();
        let (n, at) = (rows.len(), rows.iter().position(|&r| r == self.at).unwrap_or(0));
        self.at = rows[if down { (at + 1) % n } else { (at + n - 1) % n }];
    }

    /// Settings changed that wait for the next start (a hidden one is not used by it).
    fn waiting(&self) -> usize {
        ITEMS
            .iter()
            .enumerate()
            .filter(|(i, item)| self.values[*i] != self.started[*i] && !live(item) && !self.hidden(*i))
            .count()
    }

    /// The menu in the launcher's look, as `leonida_menu::settings` paints it.
    fn view(&self) -> MenuView {
        let page = PAGES[self.page.min(PAGES.len() - 1)].0;
        let items = self.page_items(page);
        let mut entries = Vec::new();
        let mut selected = None;
        let mut group = "";
        for (n, &i) in items.iter().enumerate() {
            let item = &ITEMS[i];
            if item.group != group {
                group = item.group;
                entries.push(Entry::Group(tr(group).to_owned()));
            }
            if n == self.row {
                selected = Some(entries.len());
            }
            entries.push(Entry::Setting(setting_card(item, &self.values[i], &self.started[i])));
        }
        if page == Page::Controls {
            entries.push(Entry::Group(tr("Keys and buttons").to_owned()));
            for (label, help, keys) in CONTROLS {
                entries.push(Entry::Setting(Setting {
                    label: tr(label).to_owned(),
                    help: tr(help).to_owned(),
                    values: Vec::new(),
                    chosen: None,
                    shown: tr(keys).to_owned(),
                    mark: Mark::Info,
                    changed: false,
                }));
            }
        }
        let mut lead = tr(PAGES[self.page.min(PAGES.len() - 1)].2).to_owned();
        match self.waiting() {
            0 => {}
            1 => lead.push_str(&format!(" \u{b7} {}", tr("1 change waiting"))),
            n => lead.push_str(&format!(" \u{b7} {}", trf("{n} changes waiting", &[("n", &n.to_string())]))),
        }
        MenuView {
            pages: PAGES.iter().map(|(_, name, _)| tr(name).to_owned()).collect(),
            page: self.page,
            lead,
            note: (!self.note.is_empty())
                .then(|| (tr(&self.note).to_owned(), self.note.starts_with("Saved") || self.note.starts_with("Reset"))),
            entries,
            selected,
            buttons: BUTTONS.iter().map(|(t, k)| (tr(t).to_owned(), *k)).collect(),
            button: self.row.checked_sub(items.len()),
            device: self.device,
            lang: leonida_menu::i18n::current(),
        }
    }

    /// A key of the launcher's look while the menu is open.
    fn styled_key(&mut self, vk: u16) {
        let items = self.page_items(PAGES[self.page].0);
        let n = items.len() + BUTTONS.len();
        let on_item = self.row < items.len();
        match vk {
            VK_UP => self.row = (self.row + n - 1) % n,
            VK_DOWN => self.row = (self.row + 1) % n,
            VK_LEFT if on_item => self.change(items[self.row], -1),
            VK_RIGHT | VK_RETURN if on_item => self.change(items[self.row], 1),
            VK_LEFT => self.row = items.len() + (self.row - items.len() + BUTTONS.len() - 1) % BUTTONS.len(),
            VK_RIGHT => self.row = items.len() + (self.row - items.len() + 1) % BUTTONS.len(),
            VK_RETURN => self.run(BUTTON_ACTIONS[self.row - items.len()]),
            VK_TAB => (self.page, self.row) = ((self.page + 1) % PAGES.len(), 0),
            PREVIOUS_PAGE => (self.page, self.row) = ((self.page + PAGES.len() - 1) % PAGES.len(), 0),
            _ => {}
        }
    }

    /// Runs a button or an action line.
    fn run(&mut self, action: Action) {
        match action {
            Action::SaveAndRestart => {
                if self.save() {
                    self.restart();
                }
            }
            Action::Save => {
                self.save();
            }
            Action::Reset => self.reset(),
            Action::Close => crate::SETTINGS_MENU_OPEN.store(false, Ordering::Relaxed),
        }
    }

    fn open() -> bool {
        crate::SETTINGS_MENU_OPEN.load(Ordering::Relaxed)
    }

    fn lines(&self) -> Vec<String> {
        let rows = self.rows();
        let total = rows.len();
        let at = rows.iter().position(|&r| r == self.at).unwrap_or(0);
        let first = at.saturating_sub(ROWS / 2).min(total.saturating_sub(ROWS));
        let mut out = vec![
            "SETTINGS                       F1 OR ESC CLOSES".to_owned(),
            "UP/DOWN PICK  LEFT/RIGHT CHANGE  ENTER DOES IT".to_owned(),
            String::new(),
        ];
        for &row in &rows[first..(first + ROWS).min(total)] {
            let cursor = if row == self.at { '>' } else { ' ' };
            let line = if let Some(item) = ITEMS.get(row) {
                let value = &self.values[row];
                let shown = index_of(item, value).map_or(value.to_ascii_uppercase(), |i| item.values[i].1.to_owned());
                let mark = if *value != self.started[row] { if live(item) { " *LIVE" } else { " *" } } else if live(item) { " LIVE" } else { "" };
                format!("{cursor} {:<27} < {shown} >{mark}", item.label)
            } else {
                format!("{cursor} {}", ACTIONS[row - ITEMS.len()])
            };
            out.push(line.chars().take(COLUMNS as usize).collect());
        }
        while out.len() < 3 + ROWS {
            out.push(String::new());
        }
        out.push(String::new());
        out.push(if self.note.is_empty() { "* = CHANGED: APPLIES AT THE NEXT START UNLESS LIVE".to_owned() } else { self.note.clone() });
        out
    }

    /// Changes item `i` by `step` (+1 / -1) through its values.
    fn change(&mut self, i: usize, step: isize) {
        let item = &ITEMS[i];
        let n = item.values.len() as isize;
        let now = index_of(item, &self.values[i]).map_or(-1, |x| x as isize);
        let next = if now < 0 { if step > 0 { 0 } else { n - 1 } } else { (now + step).rem_euclid(n) };
        self.values[i] = item.values[next as usize].0.to_owned();
        if live(item) {
            self.apply_live(i);
        }
        self.note.clear();
    }

    /// With a start that had frame generation on, its amount (and off) changes while running;
    /// from a start without it, turning it on needs the restart (Streamline's swap chain).
    fn apply_live(&self, i: usize) {
        let (var, value) = (ITEMS[i].var, &self.values[i]);
        // SAFETY: the variables changed here are read by this build with
        // std::env::var at each use; Windows' environment block is locked by
        // the process heap's routines, and std holds its own lock.
        unsafe {
            if value.is_empty() {
                std::env::remove_var(var);
            } else {
                std::env::set_var(var, value);
            }
        }
        if var == "LEONIDA_FPS_CAP" {
            crate::frame::set_cap(value);
        }
        if var == "LEONIDA_FPS_LINE" {
            fps_line_on().store(value != "0", Ordering::Relaxed);
            super::hud::show_pill(value != "0");
        }
        if var == "LEONIDA_PRESENT_SCALE" {
            crate::aspect::changed();
        }
        if var == "LEONIDA_PANEL" {
            super::hud::show_panel(!value.is_empty());
        }
        if var == "LEONIDA_EXPOSURE" {
            crate::compose::set_exposure(value);
        }
        if var == "LEONIDA_SHADOW_LIFT" {
            crate::compose::set_shadow_lift(value);
        }
    }

    /// Leonida: the settings that change while running are shown as they are
    /// now when the menu opens: F3 and the trainer menu (`super::trainer`)
    /// change the panel, the frame-rate cap and DLSS's sharpness too.
    fn refresh_live(&mut self) {
        for (i, item) in ITEMS.iter().enumerate() {
            if !item.live {
                continue;
            }
            self.values[i] = match item.var {
                "LEONIDA_PANEL" if super::hud::panel_shown() => "1".to_owned(),
                "LEONIDA_PANEL" => String::new(),
                "LEONIDA_FPS_LINE" if super::hud::classic() => get("LEONIDA_FPS_LINE"),
                "LEONIDA_FPS_LINE" if super::hud::level() == leonida_menu::hud::Level::Off => "0".to_owned(),
                "LEONIDA_FPS_LINE" => "1".to_owned(),
                var => get(var),
            };
        }
    }

    /// Writes the changed values over those in the settings file.
    fn save(&mut self) -> bool {
        let Some(path) = std::env::var_os("LEONIDA_MENU_FILE") else {
            self.note = "No settings file: start the game with play.ps1".to_owned();
            return false;
        };
        let mut kept: Vec<(String, String)> = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())))
            .filter(|(k, _)| k.starts_with("LEONIDA_"))
            .collect();
        for (i, item) in ITEMS.iter().enumerate() {
            if self.values[i] == self.started[i] {
                continue;
            }
            kept.retain(|(k, _)| k != item.var);
            kept.push((item.var.to_owned(), self.values[i].clone()));
        }
        let mut text = String::from("# Saved by the F1 menu; play.ps1 applies these after its own settings (an empty value: unset).\r\n");
        for (k, v) in &kept {
            text.push_str(&format!("{k}={v}\r\n"));
        }
        match std::fs::write(&path, text) {
            Ok(()) => {
                tracing::info!(path = %std::path::Path::new(&path).display(), "settings menu: saved");
                self.started = self.values.clone();
                self.note = "Saved. Applies at the next start".to_owned();
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "settings menu: not saved");
                self.note = "Could not save the settings file".to_owned();
                false
            }
        }
    }

    /// Starts play.ps1 again, a few seconds on, and ends this run: in a new console when this run
    /// shows one (started from a terminal), else in a console without a window, as the launcher
    /// started this one (a new console there opened a black window beside the game).
    fn restart(&mut self) {
        use std::os::windows::process::CommandExt;
        let Some(play) = std::env::var_os("LEONIDA_MENU_PLAY") else {
            self.note = "Saved. Restart play.ps1 yourself".to_owned();
            return;
        };
        let args = get("LEONIDA_MENU_ARGS");
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let flags = if console_shown() { CREATE_NEW_CONSOLE } else { CREATE_NO_WINDOW };
        let mut restart = restart_process(&play, &args);
        match restart.creation_flags(flags).spawn() {
            Ok(_) => {
                tracing::info!(?restart, "settings menu: restarting");
                // Ended at once: std::process::exit runs the DLLs' unloading, and with Streamline
                // loaded that never came back (11/26: a windowless leftover with one thread
                // and 27 GB, which also kept the new build from being put in place).
                // SAFETY: this process, with nothing of its own left to save.
                unsafe {
                    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
                    TerminateProcess(GetCurrentProcess(), 0);
                }
                std::process::exit(0);
            }
            Err(e) => {
                tracing::warn!(error = %e, "settings menu: restart failed");
                self.note = "Saved, but the restart failed".to_owned();
            }
        }
    }

    /// Empties the settings file: play.ps1's own settings at the next start.
    fn reset(&mut self) {
        if let Some(path) = std::env::var_os("LEONIDA_MENU_FILE") {
            let _ = std::fs::remove_file(path);
        }
        self.note = "Reset. Play defaults at the next start".to_owned();
    }

    /// A frame was presented: the keys pressed since the last one.
    pub(super) fn frame(&mut self) {
        let pressed = std::mem::take(&mut *keys().lock().unwrap_or_else(|e| e.into_inner()));
        if pressed.is_empty() {
            return;
        }
        let styled = self.styled();
        for Press { vk, pad } in pressed {
            if vk == VK_F3 {
                if !hud::classic() {
                    hud::cycle();
                }
                continue;
            }
            let device = if pad { Device::Pad } else { Device::Keyboard };
            if device != self.device {
                self.device = device;
                self.changed = true;
            }
            let open = Self::open();
            if vk == VK_F1 || (open && vk == VK_ESCAPE) {
                crate::SETTINGS_MENU_OPEN.store(!open && vk == VK_F1, Ordering::Relaxed);
                if !open && vk == VK_F1 {
                    self.refresh_live();
                }
                self.note.clear();
                self.changed = true;
                continue;
            }
            if !open {
                continue;
            }
            if styled {
                self.styled_key(vk);
                self.changed = true;
                continue;
            }
            match vk {
                VK_UP => self.step_line(false),
                VK_DOWN => self.step_line(true),
                VK_LEFT if self.at < ITEMS.len() => self.change(self.at, -1),
                VK_RIGHT if self.at < ITEMS.len() => self.change(self.at, 1),
                VK_RETURN if self.at < ITEMS.len() => self.change(self.at, 1),
                VK_RETURN => self.run(LINE_ACTIONS[self.at - ITEMS.len()]),
                _ => {}
            }
            self.changed = true;
        }
    }

    /// Records the copy of the box onto `back` (in the copy-destination state).
    pub(super) fn draw(&mut self, host: &Host, list: &HostList, back: &ID3D12Resource, (width, height): (u32, u32), format: DXGI_FORMAT) {
        if self.failed {
            return;
        }
        // Closed: the frame-rate line in the top left corner, if it is wanted and there is a rate.
        let open = Self::open();
        if self.styled() {
            self.size = (width, height);
            if !open {
                if self.painted.take().is_some() || self.changed {
                    self.painter.clear();
                    self.changed = true;
                }
                return;
            }
            if std::mem::take(&mut self.changed) || self.painted.is_none() {
                self.painted = Some(String::new());
                let view = self.view();
                self.painter.submit(Box::new(move |fonts| {
                    let s = leonida_menu::settings::scale(height);
                    leonida_menu::hud::layers(leonida_menu::settings::paint(&view, height, fonts), s)
                }));
            }
            if let Some((version, layers)) = self.painter.latest() {
                let at = leonida_menu::settings::origin(width, height, (layers.width, layers.height));
                #[cfg(feature = "diagnostics")]
                let _ours = crate::replay::record::unrecorded();
                self.overlay.draw_picture(host, list, back, (width, height), format, version, layers, at);
            }
            if !self.overlay.failed() {
                return;
            }
            // (Could not be drawn: the classic box from here on.)
            self.changed = true;
            self.painted = None;
        }
        let line = if open { None } else { fps_line() };
        if !open && line.is_none() {
            return;
        }
        // (The classic box is copied in the buffer's own format: not onto our overlays' layer, `super::ui_layer`.)
        // SAFETY: a live resource.
        if unsafe { back.GetDesc() }.Format != format {
            return;
        }
        // Our own copies are not part of a recorded frame (the recorder is in diagnostics builds).
        #[cfg(feature = "diagnostics")]
        let _ours = crate::replay::record::unrecorded();
        let scale = (height / 540).max(1);
        if self.buffers.as_ref().is_none_or(|b| (b.format, b.scale) != (format, scale)) {
            std::mem::forget(self.buffers.take());
            self.buffers = Buffers::new(host, format, scale);
            self.failed = self.buffers.is_none();
            self.changed = true;
        }
        if self.painted != line {
            self.painted = line.clone();
            self.changed = true;
        }
        let lines = if self.changed { Some(line.as_ref().map_or_else(|| self.lines(), |l| vec![l.clone()])) } else { None };
        let Some(buffers) = &mut self.buffers else { return };
        if let Some(lines) = lines {
            self.changed = false;
            buffers.write(&lines);
        }
        // The whole box in the middle, or of it the first line's part in the corner.
        let (w, h) = match &line {
            Some(l) => ((l.len() as u32 * CELL.0 + 2 * RIM) * scale, (CELL.1 + 2 * RIM) * scale),
            None => size(scale),
        };
        let (w, h) = (w.min(width), h.min(height));
        let (x, y) = if line.is_some() { (0, 0) } else { ((width - w) / 2, (height - h) / 2) };
        let list = &list.list;
        // SAFETY: an open list and live resources; the box lies within both.
        unsafe {
            if std::mem::take(&mut buffers.fresh) {
                if std::mem::replace(&mut buffers.used, true) {
                    list.ResourceBarrier(&[transition(&buffers.card, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST)]);
                }
                list.CopyResource(&buffers.card, &buffers.uploads[buffers.turn].0);
                list.ResourceBarrier(&[transition(&buffers.card, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            }
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&buffers.card),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: size(scale).0, Height: size(scale).1, Depth: 1, RowPitch: buffers.pitch },
                    },
                },
            };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(back),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let part = D3D12_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
            list.CopyTextureRegion(&to, x, y, 0, &from, Some(&part));
        }
    }
}

/// Whether `item`'s name is translated: the Advanced page's are the
/// renderer's switches, named as the code and the support know them.
fn label_translated(item: &Item) -> bool {
    item.page != Page::Advanced
}

/// The card of `item` set to `value` (`started`: at the start), in this run's language (`leonida_menu::i18n`).
fn setting_card(item: &Item, value: &str, started: &str) -> Setting {
    setting_card_with(item, value, started, if item.var == RAY_RECONSTRUCTION { rr_unavailable() } else { None })
}

/// Why the Ray Reconstruction row is greyed (`crate::rr`): `None` where it can run, as far as is known.
fn rr_unavailable() -> Option<&'static str> {
    crate::rr::menu_reason()
}

/// [`setting_card`], greyed with `unavailable` (the reason, in the menu's table) where that is given.
fn setting_card_with(item: &Item, value: &str, started: &str, unavailable: Option<&'static str>) -> Setting {
    let chosen = index_of(item, value);
    Setting {
        label: if label_translated(item) { tr(item.label) } else { item.label }.to_owned(),
        help: if let Some(why) = unavailable {
            tr(why).to_owned()
        } else if item.var == "LEONIDA_HDR" && super::hdr::state_shown() {
            hdr_help(super::hdr::status())
        } else {
            tr(item.help).to_owned()
        },
        values: item.values.iter().map(|(_, name)| tr(name).to_owned()).collect(),
        chosen,
        shown: chosen.map_or_else(
            || if value.is_empty() { tr("Default").to_owned() } else { value.to_owned() },
            |i| tr(item.values[i].1).to_owned(),
        ),
        mark: if unavailable.is_some() {
            Mark::Unavailable
        } else if live(item) {
            Mark::Live
        } else {
            Mark::Restart
        },
        changed: value != started,
    }
}

/// Leonida: the rows of the Brightness group (`crate::compose`'s exposure and shadow lift).
const BRIGHTNESS: [&str; 2] = ["LEONIDA_EXPOSURE", "LEONIDA_SHADOW_LIFT"];

/// Leonida: whether F1 shows the Brightness rows (`LEONIDA_MENU_BRIGHTNESS`, on unless `0`: on the beta a new feature
/// is shown by default; their values start neutral, so the picture changes only when a player moves them). Hidden, the
/// values from the switches or the settings file still apply. Read once.
fn brightness_rows() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| shown_unless_zero(std::env::var("LEONIDA_MENU_BRIGHTNESS").ok().as_deref()))
}

/// A switch that is on unless set to `0`.
fn shown_unless_zero(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// Leonida: the HDR10 row's help line: whether HDR is shown now, or why not (`super::hdr::status`), in this run's
/// language. After TrustNo1/Darner's `about_hdr` (GPL-3.0-or-later).
fn hdr_help(status: super::hdr::Status) -> String {
    match super::hdr::status_line(status) {
        (line, Some(n)) => trf(line, &[("n", &n.to_string())]),
        (line, None) => tr(line).to_owned(),
    }
}

/// Whether this process has a console window on screen (none under the launcher, which starts
/// the play script with CREATE_NO_WINDOW; hidden when leonida.exe hid the one made for it).
fn console_shown() -> bool {
    unsafe extern "system" {
        fn GetConsoleWindow() -> isize;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsWindowVisible(window: isize) -> i32;
    }
    // SAFETY: plain queries; a null window is not asked about.
    unsafe {
        let window = GetConsoleWindow();
        window != 0 && IsWindowVisible(window) != 0
    }
}

fn restart_process(play: &std::ffi::OsStr, args: &str) -> std::process::Command {
    // PowerShell reads several typographic apostrophes as quotes in source text.
    // The call operator takes the exact script path from the child environment.
    let command = format!("Start-Sleep 3; & $env:LEONIDA_MENU_PLAY {args}");
    let mut restart = std::process::Command::new("powershell.exe");
    restart
        .env("LEONIDA_MENU_PLAY", play)
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &command]);
    restart
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_fits_and_every_character_has_a_picture() {
        let menu = Menu::with_values(ITEMS.iter().map(|_| String::new()).collect());
        let mut menu = menu;
        for at in 0..ITEMS.len() + ACTIONS.len() {
            menu.at = at;
            for line in menu.lines() {
                assert!(line.len() <= COLUMNS as usize, "{line}");
                for c in line.bytes() {
                    assert_ne!(glyph(c.to_ascii_uppercase()), glyph(b'#'), "{line}: {}", c as char);
                }
            }
        }
    }

    #[test]
    fn values_cycle_both_ways() {
        let mut menu = Menu::with_values(ITEMS.iter().map(|i| i.values[0].0.to_owned()).collect());
        let n = ITEMS[0].values.len();
        for _ in 0..n {
            menu.change(0, 1);
        }
        assert_eq!(menu.values[0], ITEMS[0].values[0].0);
        menu.change(0, -1);
        assert_eq!(menu.values[0], ITEMS[0].values[n - 1].0);
    }

    #[test]
    fn every_setting_has_one_page_and_every_page_but_controls_has_settings() {
        for item in ITEMS {
            assert_eq!(PAGES.iter().filter(|(p, ..)| *p == item.page).count(), 1, "{}", item.var);
        }
        let total: usize = PAGES.iter().map(|(p, ..)| items_of(*p).len()).sum();
        assert_eq!(total, ITEMS.len(), "each setting on exactly one page");
        for (page, name, _) in PAGES {
            assert_eq!(items_of(page).is_empty(), page == Page::Controls, "{name}");
        }
        // The variables are told apart: no setting twice.
        for (i, a) in ITEMS.iter().enumerate() {
            assert!(ITEMS[i + 1..].iter().all(|b| b.var != a.var), "{}", a.var);
        }
    }

    #[test]
    fn a_pages_settings_stay_together_by_group() {
        // The cards of a group follow one another, so each group has one heading.
        for (page, ..) in PAGES {
            let groups: Vec<&str> = items_of(page).iter().map(|&i| ITEMS[i].group).collect();
            for (i, g) in groups.iter().enumerate() {
                assert!(!groups[..i].contains(g) || groups[i - 1] == *g, "{page:?}: {g} split");
            }
        }
    }

    #[test]
    fn cards_are_marked_live_or_restart_as_the_menu_applies_them() {
        let by_var = |var: &str| ITEMS.iter().find(|i| i.var == var).unwrap();
        let cap = setting_card(by_var("LEONIDA_FPS_CAP"), "30", "");
        assert_eq!((cap.mark, cap.chosen, cap.changed), (Mark::Live, Some(1), true));
        let shape = setting_card(by_var("LEONIDA_ASPECT"), "", "");
        assert_eq!((shape.mark, shape.chosen, shape.shown.as_str()), (Mark::Restart, Some(0), "16:9"));
        assert_eq!(shape.label, tr("Window shape"), "in this run's language");
        // A value the menu does not list is shown as it is.
        let odd = setting_card(by_var("LEONIDA_RENDER_SCALE"), "0.42", "0.42");
        assert_eq!((odd.chosen, odd.shown.as_str(), odd.changed), (None, "0.42", false));
        for item in ITEMS.iter().filter(|i| i.live) {
            assert_eq!(setting_card(item, "", "").mark, Mark::Live, "{}", item.var);
        }
    }

    #[test]
    fn the_ray_reconstruction_row_is_greyed_with_its_reason() {
        let item = ITEMS.iter().find(|i| i.var == RAY_RECONSTRUCTION).unwrap();
        // Under the upscaler, in its group.
        let upscaler = ITEMS.iter().position(|i| i.var == "LEONIDA_UPSCALE").unwrap();
        assert_eq!(ITEMS[upscaler + 1].var, RAY_RECONSTRUCTION);
        assert_eq!((item.page, item.group), (Page::Picture, "Upscaling"));
        let why = crate::rr::Unavailable::NoHardwareRt.menu();
        let card = setting_card_with(item, "1", "", Some(why));
        assert_eq!((card.mark, card.help.as_str(), card.chosen), (Mark::Unavailable, tr(why), Some(1)));
        let card = setting_card_with(item, "", "", None);
        assert_eq!((card.mark, card.help.as_str()), (Mark::Restart, tr(item.help)));
    }

    #[test]
    fn every_text_of_the_menu_is_translated() {
        use leonida_menu::i18n::known;
        // What has letters to translate (not `2x`, `0.25`, `16:9`); the Advanced page's names are the switches'.
        let words = |s: &str| s.chars().filter(|c| c.is_alphabetic()).count() > 1;
        let mut texts: Vec<&str> = Vec::new();
        for item in ITEMS {
            if label_translated(item) {
                texts.push(item.label);
            }
            texts.push(item.help);
            texts.push(item.group);
            texts.extend(item.values.iter().map(|(_, name)| *name));
        }
        for (_, name, lead) in PAGES {
            texts.extend([name, lead]);
        }
        for (label, help, keys) in CONTROLS {
            texts.extend([label, help, keys]);
        }
        texts.extend(BUTTONS.iter().map(|(t, _)| *t));
        texts.extend(["Keys and buttons", "Default", "1 change waiting", "{n} changes waiting", "Unavailable"]);
        // The HDR10 row's help line in each state (`hdr_help`).
        use super::super::hdr::{Status, status_line};
        for status in [
            Status::SwitchOff,
            Status::On(1000),
            Status::Waiting(1000),
            Status::Refused,
            Status::OnSinceStart,
            Status::WindowsOff,
            Status::Unable,
            Status::Unknown,
        ] {
            texts.push(status_line(status).0);
        }
        texts.extend([
            "No settings file: start the game with play.ps1",
            "Saved. Applies at the next start",
            "Could not save the settings file",
            "Saved. Restart play.ps1 yourself",
            "Saved, but the restart failed",
            "Reset. Play defaults at the next start",
        ]);
        // Names that stay as they are in every language.
        const TOKENS: [&str; 4] = ["DLSS", "Series S", "Series X", "Alt+Enter"];
        let missing: Vec<&&str> = texts.iter().filter(|t| words(t) && !TOKENS.contains(t) && !known(t)).collect();
        assert!(missing.is_empty(), "not in leonida_menu's i18n table: {missing:?}");
    }

    #[test]
    fn keys_move_through_settings_buttons_and_pages() {
        let mut menu = Menu::with_values(ITEMS.iter().map(|i| i.values[0].0.to_owned()).collect());
        // (The settings shown: on Series S, the first console value, without the Series X rows.)
        let first = menu.page_items(PAGES[0].0);
        menu.styled_key(VK_UP);
        assert_eq!(menu.row, first.len() + BUTTONS.len() - 1, "up from the top: the last button");
        assert_eq!(menu.view().button, Some(BUTTONS.len() - 1));
        menu.styled_key(VK_LEFT);
        assert_eq!(menu.view().button, Some(BUTTONS.len() - 2), "left and right go between buttons");
        menu.styled_key(VK_DOWN);
        menu.styled_key(VK_DOWN);
        assert_eq!(menu.row, 0, "down from the last button: the first setting");
        let before = menu.values[first[0]].clone();
        menu.styled_key(VK_RIGHT);
        assert_ne!(menu.values[first[0]], before, "right changes the setting picked");
        assert_eq!(menu.view().selected, Some(1), "the first card, after its group's heading");
        menu.styled_key(VK_TAB);
        assert_eq!((menu.page, menu.row), (1, 0));
        menu.styled_key(PREVIOUS_PAGE);
        menu.styled_key(PREVIOUS_PAGE);
        assert_eq!(menu.page, PAGES.len() - 1, "pages wrap around");
        assert_eq!(menu.view().pages.len(), PAGES.len());
    }

    #[test]
    fn changes_waiting_for_a_restart_are_counted_in_the_lead() {
        let mut menu = Menu::with_values(ITEMS.iter().map(|i| i.values[0].0.to_owned()).collect());
        assert_eq!(menu.waiting(), 0);
        let upscale = ITEMS.iter().position(|i| i.var == "LEONIDA_UPSCALE").unwrap();
        menu.values[upscale] = "stretch".into();
        assert_eq!(menu.waiting(), 1);
        assert!(menu.view().lead.ends_with(tr("1 change waiting")), "{}", menu.view().lead);
    }

    #[test]
    fn the_aspect_ratio_is_a_series_x_choice() {
        let row = |var: &str| ITEMS.iter().position(|i| i.var == var).unwrap();
        let (console, aspect, card) = (row(CONSOLE), row(OUTPUT_ASPECT), row("LEONIDA_ADAPTER"));
        // The values the loader takes (`leonida_loader::output_aspect::for_aspect`); unset: the game's own output.
        let values: Vec<&str> = ITEMS[aspect].values.iter().map(|(v, _)| *v).collect();
        assert_eq!(values, ["", "16:10", "21:9", "32:9", "4:3"]);
        assert_eq!((ITEMS[aspect].page, ITEMS[aspect].group, ITEMS[aspect].live), (Page::Picture, "Console", false));
        let mut start: Vec<String> = ITEMS.iter().map(|_| String::new()).collect();
        start[console] = "series-x".into();
        start[aspect] = "21:9".into();
        let mut menu = Menu::with_values(start);
        // Series X: shown in both looks, and a change of it waits for the next start.
        assert!(menu.page_items(Page::Picture).contains(&aspect) && menu.rows().contains(&aspect));
        menu.values[aspect] = "32:9".into();
        assert_eq!(menu.waiting(), 1);
        // Series S: left out of both looks, the arrows step over it, and its value waits for nothing.
        menu.values[console] = "series-s".into();
        assert!(!menu.page_items(Page::Picture).contains(&aspect) && !menu.rows().contains(&aspect));
        assert_eq!(menu.waiting(), 1, "the console's change only");
        menu.at = console;
        menu.step_line(true);
        assert_eq!(menu.at, card);
        menu.step_line(false);
        assert_eq!(menu.at, console);
        let on_page = menu.page_items(Page::Picture);
        menu.row = on_page.iter().position(|&i| i == console).unwrap();
        menu.styled_key(VK_DOWN);
        assert_eq!(on_page[menu.row], card);
        // Back on Series X, it is there again.
        menu.values[console] = "series-x".into();
        assert!(menu.page_items(Page::Picture).contains(&aspect));
    }

    /// Leonida: the exposure and the shadow lift change the picture at once, off (unset) is one of their values, and
    /// the HDR10 row's help says the state in this run's language.
    #[test]
    fn exposure_and_shadow_lift_are_live_rows_of_the_display_page() {
        for var in ["LEONIDA_EXPOSURE", "LEONIDA_SHADOW_LIFT"] {
            let item = ITEMS.iter().find(|i| i.var == var).unwrap();
            assert!(item.live, "{var}");
            assert_eq!((item.page, item.group), (Page::Display, "Brightness"), "{var}");
            assert_eq!(item.values[index_of(item, "").expect("off is a value")].1, "Off", "{var}");
            let card = setting_card(item, "", "");
            assert_eq!((card.mark, card.shown.as_str()), (Mark::Live, tr("Off")), "{var}");
        }
        use super::super::hdr::Status;
        assert_eq!(hdr_help(Status::On(1000)), trf("HDR on: peak {n} nits", &[("n", "1000")]));
        assert!(!hdr_help(Status::Waiting(600)).contains("{n}"));
        assert_eq!(hdr_help(Status::WindowsOff), tr("Not active: Windows HDR is off for this display"));
        // Shown by default (the beta's rule); `0` alone hides them.
        for (value, shown) in [(None, true), (Some(""), true), (Some("1"), true), (Some(" 0 "), false), (Some("0"), false)] {
            assert_eq!(shown_unless_zero(value), shown, "{value:?}");
        }
        if std::env::var_os("LEONIDA_MENU_BRIGHTNESS").is_none() {
            let menu = Menu::with_values(ITEMS.iter().map(|_| String::new()).collect());
            let shown = menu.page_items(Page::Display);
            assert!(BRIGHTNESS.iter().all(|v| shown.iter().any(|&i| ITEMS[i].var == *v)), "shown by default");
        }
    }

    #[test]
    fn arrows_repeat_while_held_and_other_keys_do_not() {
        let mut p = Presses::default();
        let t = Instant::now();
        assert_eq!(p.step(&[VK_DOWN, VK_RETURN], t), [VK_DOWN, VK_RETURN]);
        assert!(p.step(&[VK_DOWN, VK_RETURN], t + Duration::from_millis(100)).is_empty());
        assert_eq!(p.step(&[VK_DOWN, VK_RETURN], t + REPEAT_DELAY), [VK_DOWN]);
        assert!(p.step(&[VK_DOWN], t + REPEAT_DELAY + Duration::from_millis(10)).is_empty());
        assert_eq!(p.step(&[VK_DOWN], t + REPEAT_DELAY + REPEAT_RATE), [VK_DOWN]);
        assert!(p.step(&[], t + Duration::from_secs(2)).is_empty());
        assert_eq!(p.step(&[VK_RETURN], t + Duration::from_secs(3)), [VK_RETURN], "pressed again");
    }

    #[test]
    fn restart_passes_the_launcher_path_through_the_environment() {
        use std::ffi::OsStr;

        let path = OsStr::new("C:\\Mandy’s checkout\\play-nvidia.ps1");
        let restart = restart_process(path, "-MenuRestart -NoDlss");
        assert!(restart
            .get_envs()
            .any(|(name, value)| name == "LEONIDA_MENU_PLAY" && value == Some(path)));
        assert_eq!(
            restart.get_args().last(),
            Some(OsStr::new("Start-Sleep 3; & $env:LEONIDA_MENU_PLAY -MenuRestart -NoDlss")),
        );
    }

    #[test]
    fn restart_runs_the_launcher_script_from_a_quoted_directory() {
        let directory = tempfile::tempdir().unwrap();
        let checkout = directory.path().join("Mandy’s checkout");
        std::fs::create_dir(&checkout).unwrap();
        let script = checkout.join("play nvidia.ps1");
        let result = directory.path().join("restart-result.txt");
        std::fs::write(
            &script,
            r#"param([switch]$MenuRestart, [switch]$NoDlss)
if (-not ($MenuRestart -and $NoDlss)) { exit 19 }
[IO.File]::WriteAllText($env:RESTART_TEST_RESULT, $PSCommandPath)
"#,
        )
        .unwrap();

        let output = match restart_process(script.as_os_str(), "-MenuRestart -NoDlss")
            .env("RESTART_TEST_RESULT", &result)
            .output()
        {
            Ok(output) => output,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("Windows PowerShell is unavailable; restart execution was skipped");
                return;
            }
            Err(error) => panic!("could not start PowerShell: {error}"),
        };
        assert!(
            output.status.success(),
            "PowerShell: {}\nstdout: {}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        let ran = std::fs::read_to_string(result).expect("the launcher recorded its own path");
        assert_eq!(std::fs::canonicalize(ran).unwrap(), std::fs::canonicalize(script).unwrap());
    }
}
