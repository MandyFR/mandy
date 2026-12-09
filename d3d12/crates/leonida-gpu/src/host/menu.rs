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
//! Leonida: in the launcher's look (`leonida_menu::settings`) by default, a
//! window in the middle of the picture (70 % of its width, 75 % of its
//! height at most) over the game blurred and darkened (`super::menu_blur`,
//! `LEONIDA_MENU_BLUR`): pages as tabs along its top (Q and E, Tab and
//! Shift+Tab, LB and RB, or a click turn them), the settings as cards with
//! their choices side by side, a panel on the right that says what the
//! picked one does and how it stands this run (applies at the next start,
//! set by the launcher's switches, what runs now), the keys or the pad's
//! buttons along the bottom. The pad: RB with d-pad Right opens and closes
//! it, the d-pad picks and changes, A confirms, B closes. The mouse: while
//! it is open the cursor is free (leonida-hle's gameinput gives the mouse
//! back and takes it again when it closes) and the title gets none of it;
//! a pointed card or tab is lit, a click picks, takes a choice, steps an
//! arrow, turns a page or runs a button, the wheel scrolls the list.
//! Painted on a thread of its own (`super::hud::Painter`) and laid over the
//! picture as the trainer menu is. With `LEONIDA_PANEL_STYLE=classic` (or when it
//! cannot be drawn) as before: white dot letters on a black box, copied onto
//! the swap chain's buffer in the middle of the picture, the keyboard alone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_DOWN, VK_ESCAPE, VK_F1, VK_F3, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId};

use leonida_menu::input::settings_pad::{self, DEFAULT_VALUE, PREVIOUS_PAGE, RECOMMENDED};
use leonida_menu::input::{PAD_RB, PAD_RIGHT};
use leonida_menu::i18n::{tr, trf};
use leonida_menu::settings::{Detail, Device, Entry, Hit, Impact, Layout, Mark, MenuView, Setting, Spot, Tone};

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
/// own default), whether a change applies at once, the page and group
/// it stands in (the launcher's look) and what it costs in frames a second
/// (none: no badge, a row where it means nothing).
struct Item {
    var: &'static str,
    label: &'static str,
    help: &'static str,
    values: &'static [(&'static str, &'static str)],
    live: bool,
    page: Page,
    group: &'static str,
    impact: Option<Impact>,
}

/// The pages of the menu in the launcher's look, in the tabs' order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    /// The preset ([`PRESETS`]) and the rows it sets ([`KEY_ROWS`]).
    Quick,
    Picture,
    /// The fps counter, the F3 panel and the keys ([`CONTROLS`]).
    Interface,
    /// Hidden behind a card until asked for ([`Menu::leads`]).
    Advanced,
}

// The pages, the settings' names, help lines and choices in players' words (leonida-notes PROPOSITION_LIBELLES, 06/12):
// no internal name in a label (the variable is in the detail panel for support), one word per idea in F1 and the
// launcher. Four pages since 07/12 (leonida-notes f1_ergonomie_idees.md): Quick, Picture, Interface, Advanced.
const PAGES: [(Page, &str, &str); 4] = [
    (Page::Quick, "Quick", "The preset sets the rows below. Change one by hand and it becomes Custom."),
    (Page::Picture, "Picture", "Image, window and brightness. Rows marked Live change the picture now."),
    (Page::Interface, "Interface", "F3 cycles: nothing, fps counter, full panel. The keys and buttons are below."),
    (Page::Advanced, "Advanced", "Renderer internals, for testing. Leave them as they are unless asked. If in doubt, reset this page."),
];

/// The console the game believes it runs on (`series-s`, `series-x`; play.ps1 sets it at every start).
const CONSOLE: &str = "LEONIDA_MENU_CONSOLE";
/// One choice for frame generation (`FRAMEGEN_CHOICES`): the menu shows it as one row and writes the three settings
/// it stands for (`framegen_vars`), since DLSS's, FSR's and the driver's Smooth Motion never run together.
const FRAMEGEN: &str = "LEONIDA_MENU_FRAMEGEN";
/// The Series X output's shape (`leonida_loader::output_aspect::ENV`): a Series X row, hidden on Series S.
const OUTPUT_ASPECT: &str = "LEONIDA_OUTPUT_ASPECT";
/// The title's output size (`leonida_loader::resolution::ENV`): `WIDTHxHEIGHT`, `native` for the console's own, or
/// unset for the screen's ([`auto_size`]).
const RESOLUTION: &str = "LEONIDA_RESOLUTION";
/// Set by leonida.exe at the start (`leonida_loader::resolution::AUTO_ENV`): what [`RESOLUTION`]'s Auto comes to on
/// this PC, `WIDTHxHEIGHT`.
const RESOLUTION_AUTO: &str = "LEONIDA_RESOLUTION_AUTO";

/// The ray-traced shadows' quality (`leonida_loader::title_settings::RT_QUALITY_ENV`; play-nvidia.ps1 resolves its
/// `auto`), the launcher's Ray tracing choice.
const RT_QUALITY: &str = "LEONIDA_RT_QUALITY";

const OFF_ON: &[(&str, &str)] = &[("0", "Off"), ("1", "On")];
const UNSET_ON: &[(&str, &str)] = &[("", "Off"), ("1", "On")];
const INDIRECT: &str = "How indirect draws are clamped. For testing.";

#[rustfmt::skip]
const ITEMS: &[Item] = &[
    Item { var: CONSOLE, label: "Console profile", help: "Series S: lighter, for 8 GB cards. Series X: sharper, more memory.", values: &[("series-s", "Series S"), ("series-x", "Series X")], live: false, page: Page::Quick, group: "", impact: Some(Impact::High) },
    // Series S: the game's own is FSR, slow here. Series X: its own temporal upscaler; with DLSS (or the stretch) the
    // launcher makes the title upscale through FidelityFX there (LEONIDA_FSR_UPSCALER), where DLSS takes over.
    // `fsr4`: AMD's PC FSR 4 (`crate::fsr4`) on AMD RX 6000 and newer; unset: the title's own FidelityFX FSR 3.1.
    // What this card cannot run is greyed (`upscale_avail`).
    Item { var: "LEONIDA_UPSCALE", label: "Upscaling", help: "Who enlarges the picture. Greyed choices do not run on this card. FSR 3.1 is slow on Series S.", values: &[("dlss", "DLSS"), ("fsr4", "FSR 4 (AMD)"), ("", "FSR 3.1 (game's own)"), ("stretch", "Simple resize")], live: false, page: Page::Quick, group: "", impact: Some(Impact::High) },
    // DLSS's mode is its render height: of the output's lines 2/3 (quality), 0.6 (balanced), 1/2 (performance), 1/3
    // (ultra performance). Unset: Series S renders its own 2/3; the launcher gives Series X 2/3 with DLSS.
    // 1 is what -Resolution makes at the output's own height (1440 on Series X). On Series S it ended the title at
    // its own breakpoint on the loading screen (2026-12-01, RTX 3060), hence the note.
    Item { var: "LEONIDA_RENDER_SCALE", label: "Render resolution", help: "Share of the screen's lines the game draws; lower is faster.", values: &[("", "Game's choice"), ("0.6667", "Quality (67 %)"), ("0.6", "Balanced (60 %)"), ("0.5", "Performance (50 %)"), ("0.3333", "Ultra performance (33 %)"), ("0.75", "75 %"), ("1", "DLAA, native (100 %, Series X)")], live: false, page: Page::Quick, group: "", impact: Some(Impact::High) },
    // Frame generation, one at a time: DLSS's (2x to 6x; on Series X the launcher turns DLSS on with it), AMD's FSR
    // (`4`: FSR 4 where the card is offered it, RDNA 4; auto: FSR 4 on AMD cards) or NVIDIA's driver Smooth Motion.
    // Grouped by maker (NVIDIA's, then AMD's); what this card cannot run is greyed (`framegen_avail`).
    Item { var: FRAMEGEN, label: "Frame generation", help: "One at a time, NVIDIA's or AMD's. Greyed choices do not run on this card.", values: &[("", "Off"), ("dlss2", "NVIDIA \u{b7} DLSS 2x"), ("dlss3", "NVIDIA \u{b7} DLSS 3x"), ("dlss4", "NVIDIA \u{b7} DLSS 4x"), ("dlss5", "NVIDIA \u{b7} DLSS 5x"), ("dlss6", "NVIDIA \u{b7} DLSS 6x"), ("smooth", "NVIDIA \u{b7} Smooth Motion"), ("fsr3", "AMD \u{b7} FSR 3"), ("fsr4", "AMD \u{b7} FSR 4"), ("fsrauto", "AMD \u{b7} FSR auto")], live: false, page: Page::Quick, group: "", impact: Some(Impact::High) },
    // The title's output size on either console (`leonida_loader::resolution`): unset, Auto, the screen's size as the
    // closest the loader writes (its label names it: `auto_label`); `native`, the console's own (Series S 1920x1080,
    // Series X 3840x2160). Not greyed: the loader writes any of them. The detail panel names the screen's size and
    // marks the choice that matches it (`screen_choice`). A restart: the title makes its window and buffers once.
    Item { var: RESOLUTION, label: "Output resolution", help: "The size of the picture the game makes for the screen. Auto: your screen's size. Native: the console's own. The render resolution is a part of it. Applies at the next start: the game makes its window once.", values: &[("", "Auto (your screen)"), ("native", "Native (console)"), ("3840x2160", "3840x2160"), ("3440x1440", "3440x1440"), ("2560x1440", "2560x1440"), ("1920x1080", "1920x1080"), ("1664x936", "1664x936"), ("1280x720", "1280x720")], live: false, page: Page::Quick, group: "", impact: Some(Impact::High) },
    // Frame generation runs with it when asked for (play-nvidia.ps1, `settings_rules`), not on Series X under 20 GB.
    Item { var: "LEONIDA_HW_RT", label: "Ray tracing", help: "The game's rays on the card's ray-tracing cores. The one to use.", values: &[("", "Off"), ("1", "On")], live: false, page: Page::Quick, group: "", impact: Some(Impact::High) },
    // Leonida: the title's ray-traced shadows at a quality (the play script's [`RT_QUALITY`]; leonida-loader
    // title_settings.rs writes them at each settings apply, the sun's and the lamps' never below Medium). Auto: off on
    // cards of 8 GB or less, Medium above; Low to Ultra turn the rays on (the card's ray-tracing cores), as Ray tracing
    // On does. A restart: the script turns the rays on at the start and the loader takes the quality when it places its
    // detour, so no choice applies while running. The launcher's Ray tracing choice is the same setting.
    Item { var: RT_QUALITY, label: "Ray tracing quality", help: "Auto: off on cards with 8 GB or less, Medium above. Sun shadows never below Medium. Applies at the next start.", values: &[("", "Off"), ("auto", "Auto (recommended)"), ("low", "Low"), ("medium", "Medium"), ("high", "High"), ("ultra", "Ultra")], live: false, page: Page::Picture, group: "Ray tracing", impact: Some(Impact::High) },
    // DLSS's model by its version: K is DLSS 4.0, M and L DLSS 4.5. Greyed unless the upscale is DLSS (`Avail::Needs`).
    Item { var: "LEONIDA_DLSS_PRESET", label: "DLSS version", help: "Which DLSS model draws the picture. NVIDIA's advice is below.", values: &[("", "4.0 (K, default)"), ("K", "4.0 (K)"), ("M", "4.5 (M)"), ("L", "4.5 (L)"), ("J", "J (older)")], live: false, page: Page::Picture, group: "Image", impact: Some(Impact::Medium) },
    // The picture's sharpening (`crate::compose`, LEONIDA_SHARPEN): DLSS 2.5.1 and later ignore their own sharpness, so
    // this pass is what sharpens, for every upscaler. Read at the start (the pass is built with it), hence not live.
    Item { var: "LEONIDA_SHARPEN", label: "Sharpness", help: "Sharpness for any upscaler. 0.6 suits most; 0.2-0.4 if it shimmers (DLSS M or L); 0.8 only at low resolution.", values: &[("", "0.6 (default)"), ("0", "Off"), ("0.2", "0.2"), ("0.4", "0.4"), ("0.8", "0.8"), ("1", "1")], live: false, page: Page::Picture, group: "Image", impact: Some(Impact::Low) },
    // Leonida: the title's window borderless over its monitor from the start (leonida-hle's lifecycle.rs); Alt+Enter
    // switches while it runs either way.
    Item { var: "LEONIDA_FULLSCREEN", label: "Fullscreen (no border)", help: "Alt+Enter switches while the game runs", values: UNSET_ON, live: false, page: Page::Picture, group: "Window", impact: None },
    // The window's shape, and the game's 16:9 picture in a window of another shape (`crate::aspect`).
    Item { var: "LEONIDA_ASPECT", label: "Window shape", help: "Wider windows get bars or stretch, unless the game picture is wide.", values: &[("", "16:9"), ("21:9", "21:9"), ("32:9", "32:9"), ("auto", "Your screen's")], live: false, page: Page::Picture, group: "Window", impact: None },
    Item { var: "LEONIDA_PRESENT_SCALE", label: "Fill the window", help: "How a 16:9 picture fills a wider window.", values: &[("", "Auto"), ("fit", "Black bars"), ("stretch", "Stretch to fill")], live: true, page: Page::Picture, group: "Window", impact: None },
    // Series X only, hidden on Series S (`hidden`): the shape the title draws its output in at 1440 lines, read by
    // the loader (`leonida_loader::output_aspect`); unset, the game's own 16:9 output. After Darner (TrustNo1/Darner,
    // GPL-3.0-or-later) #143's ASPECT RATIO row.
    Item { var: OUTPUT_ASPECT, label: "Game picture shape", help: "Series X only: the game really draws wider. No bars, no stretch.", values: &[("", "16:9"), ("16:10", "16:10 (2304x1440)"), ("21:9", "21:9 (3440x1440)"), ("32:9", "32:9 (5120x1440)"), ("4:3", "4:3 (1920x1440)")], live: false, page: Page::Picture, group: "Window", impact: Some(Impact::Medium) },
    // Leonida: HDR10 output (`super::hdr`), only on a display Windows shows in HDR; else SDR as before.
    // Its help line says whether HDR is shown now, or why not (`hdr_help`).
    Item { var: "LEONIDA_HDR", label: "HDR10", help: "Needs Windows HDR on; applies at the next start", values: UNSET_ON, live: false, page: Page::Picture, group: "Window", impact: Some(Impact::Low) },
    // Leonida: the scene's exposure and shadow lift (`crate::compose`'s `Look`), the interface left as it is; live.
    // After TrustNo1/Darner's EXPOSURE and GRAY SHADOW LIFT rows (GPL-3.0-or-later).
    Item { var: "LEONIDA_EXPOSURE", label: "Brightness", help: "Brighter or darker picture, SDR and HDR. Menus stay the same.", values: &[("-1", "-1"), ("-0.5", "-0.5"), ("", "0 (normal)"), ("0.5", "+0.5"), ("1", "+1")], live: true, page: Page::Picture, group: "Brightness", impact: None },
    Item { var: "LEONIDA_SHADOW_LIFT", label: "Brighter shadows", help: "Lifts dark areas, SDR only. Highlights and menus stay.", values: &[("", "Off"), ("0.05", "0.05"), ("0.1", "0.1"), ("0.15", "0.15"), ("0.2", "0.2"), ("0.25", "0.25"), ("0.3", "0.3")], live: true, page: Page::Picture, group: "Brightness", impact: None },
    // The game patches after VI-Patch that have a switch (docs/vi_patch.md); the loader reads them when it maps the title.
    Item { var: "LEONIDA_VIPATCH_NO_VIGNETTE", label: "Remove dark corners", help: "Removes the darkening at the edges of the picture.", values: UNSET_ON, live: false, page: Page::Picture, group: "Look", impact: None },
    // A trial, off by default (`crate::hwrt`): the rays on the card's ray tracing cores, in place of the line above.
    Item { var: "LEONIDA_AMBIENT", label: "Fill light (no RT)", help: "Lights dark interiors when ray tracing is off.", values: OFF_ON, live: false, page: Page::Picture, group: "Look", impact: Some(Impact::Low) },
    // The title's own pace is 60 with the loader's frame-rate patch (`leonida-loader`'s `vipatch.rs`), which is always on.
    Item { var: "LEONIDA_FPS_CAP", label: "Game fps limit", help: "Frames the game draws per second. Frame generation multiplies them.", values: &[("", "60 (game)"), ("30", "30"), ("60", "60"), ("120", "120"), ("0", "None")], live: true, page: Page::Picture, group: "Frame rate", impact: None },
    Item { var: "LEONIDA_FPS_LINE", label: "Fps counter", help: "A small fps counter, top left. F3 shows or hides it.", values: &[("1", "On"), ("0", "Off")], live: true, page: Page::Interface, group: "On screen", impact: None },
    Item { var: "LEONIDA_PANEL", label: "Full stats panel", help: "Every measure of this session, for screenshots and support.", values: UNSET_ON, live: true, page: Page::Interface, group: "On screen", impact: Some(Impact::Low) },
    // `LEONIDA_PANEL_STYLE=classic`: the old dot letters for the panel, the frame-rate line and this menu (`super::hud`).
    Item { var: "LEONIDA_PANEL_STYLE", label: "Panel style", help: "Classic: the old dot letters, this menu too.", values: &[("", "Modern"), ("classic", "Classic (dots)")], live: false, page: Page::Interface, group: "Look", impact: None },
    // The lowest scale of the title's own dynamic resolution (-Lowest; the loader's hooks.rs): it picks the scale
    // above it by itself. The render resolution above wins over it when both are set.
    Item { var: "LEONIDA_RENDER_SCALE_MIN", label: "Dynamic resolution floor", help: "The game lowers its resolution down to this when frames run long.", values: &[("", "Game's choice"), ("0.75", "75 % (1080 of 1440)"), ("0.6667", "67 %"), ("0.5", "50 %")], live: false, page: Page::Advanced, group: "Upscaling", impact: Some(Impact::Medium) },
    Item { var: "LEONIDA_OWN_UPSCALER", label: "Game's upscaling (no DLSS)", help: "The game's own upscaling instead of FSR on Series S; DLSS is off.", values: UNSET_ON, live: false, page: Page::Advanced, group: "Upscaling", impact: Some(Impact::Medium) },
    Item { var: "LEONIDA_ADAPTER", label: "Graphics card", help: "For a PC with several cards. Default: Windows' choice.", values: &[("", "Windows default"), ("#0", "Card 0"), ("#1", "Card 1"), ("#2", "Card 2")], live: false, page: Page::Advanced, group: "Console", impact: None },
    Item { var: "LEONIDA_AMBIENT_AIR", label: "Fill light haze limit", help: "How hazy the fill light may make the air.", values: &[("1.5", "1.5"), ("1", "1"), ("2", "2"), ("", "None")], live: false, page: Page::Advanced, group: "Fill light", impact: None },
    Item { var: "LEONIDA_NULL_SAMPLER_LINEAR", label: "Smooth fallback filter", help: "Smooth filter for textures the game gave none. For testing.", values: UNSET_ON, live: false, page: Page::Advanced, group: "Fill light", impact: None },
    Item { var: "LEONIDA_CARD_BUFFERS_MB", label: "Video memory for game data", help: "Video memory kept for the game's data, in MB. 0 turns it off. Default: set by your card's memory.", values: &[("1536", "1536"), ("1024", "1024"), ("2048", "2048"), ("512", "512"), ("0", "0 off")], live: false, page: Page::Advanced, group: "Card", impact: None },
    Item { var: "LEONIDA_DYNAMIC_SLOTS", label: "Resource slots", help: "Room for textures in view at once. Raise if textures go missing.", values: &[("524288", "524288"), ("262144", "262144"), ("1000000", "1000000")], live: false, page: Page::Advanced, group: "Card", impact: None },
    Item { var: "LEONIDA_TEXTURE_NO_WAIT", label: "Don't wait for textures", help: "Fewer hitches; a texture may show late.", values: OFF_ON, live: false, page: Page::Advanced, group: "Textures", impact: Some(Impact::Low) },
    Item { var: "LEONIDA_HEAP_RECHECK_EVERY", label: "Texture recheck", help: "Looks again at loaded textures. Fixes some stale ones, costs time.", values: &[("", "Off"), ("60", "Every 60 frames"), ("15", "Every 15 frames")], live: false, page: Page::Advanced, group: "Textures", impact: Some(Impact::Medium) },
    Item { var: "LEONIDA_D3D12_DRED", label: "Diagnostic mode", help: "For crash reports: logs what the card did. Much slower.", values: &[("", "Off"), ("light", "On")], live: false, page: Page::Advanced, group: "When it crashes", impact: Some(Impact::High) },
    Item { var: "LEONIDA_NAN_SCRUB", label: "Fix black blotches", help: "Removes black blotches on faces and sky. Shaders rebuild (slow).", values: OFF_ON, live: false, page: Page::Advanced, group: "Checks", impact: Some(Impact::Medium) },
    Item { var: "LEONIDA_FETCH_CHECK", label: "Copy-back check", help: "Developer check of data read back from the card.", values: OFF_ON, live: false, page: Page::Advanced, group: "Checks", impact: Some(Impact::Medium) },
    Item { var: "LEONIDA_RELAY", label: "Send mode", help: "1 is the launcher's steady mode: fewer glitches, slower.", values: &[("2", "2 fast"), ("1", "1 steady"), ("0", "0 off")], live: false, page: Page::Advanced, group: "Submitting", impact: Some(Impact::Medium) },
    Item { var: "LEONIDA_RELAY_COPY", label: "Read back on copy queue", help: "Reads card data on the copy queue, not the drawing one.", values: OFF_ON, live: false, page: Page::Advanced, group: "Submitting", impact: None },
    Item { var: "LEONIDA_WIDE_BACK", label: "Parallel compare", help: "Compares what shaders wrote on several threads.", values: OFF_ON, live: false, page: Page::Advanced, group: "Submitting", impact: None },
    Item { var: "LEONIDA_CARD_STEPS", label: "Steps on the card", help: "Does some steps on the card instead of waiting on the CPU.", values: &[("2", "2"), ("1", "1"), ("0", "0 off")], live: false, page: Page::Advanced, group: "Submitting", impact: None },
    Item { var: "LEONIDA_THIN", label: "Light recording", help: "The game's draw calls are worked out on helper threads.", values: OFF_ON, live: false, page: Page::Advanced, group: "Submitting", impact: None },
    Item { var: "LEONIDA_JOIN_PARTS", label: "Group submissions", help: "How many pieces of work are sent together.", values: &[("8", "8"), ("4", "4"), ("16", "16"), ("1", "1")], live: false, page: Page::Advanced, group: "Submitting", impact: None },
    Item { var: "LEONIDA_JOIN_COPIES", label: "Merge copies", help: "Joins buffer copies that follow each other.", values: OFF_ON, live: false, page: Page::Advanced, group: "Submitting", impact: None },
    Item { var: "LEONIDA_UPLOAD_AHEAD", label: "Textures sent early", help: "Sends new textures early on their own queue.", values: OFF_ON, live: false, page: Page::Advanced, group: "Submitting", impact: None },
    Item { var: "LEONIDA_INDIRECT_WINDOW", label: "Indirect draws: window", help: INDIRECT, values: OFF_ON, live: false, page: Page::Advanced, group: "Indirect draws", impact: None },
    Item { var: "LEONIDA_INDIRECT_BATCH", label: "Indirect draws: by batch", help: INDIRECT, values: &[("2", "2"), ("1", "1"), ("0", "0 off")], live: false, page: Page::Advanced, group: "Indirect draws", impact: None },
    Item { var: "LEONIDA_CARD_REHASH_RUNS", label: "Check data in blocks", help: "Hashes changed data in runs, not range by range.", values: OFF_ON, live: false, page: Page::Advanced, group: "Threads and waits", impact: None },
    Item { var: "LEONIDA_MAP_THREADS", label: "Memory mapping threads", help: "How the card's memory pages are mapped.", values: OFF_ON, live: false, page: Page::Advanced, group: "Threads and waits", impact: None },
    Item { var: "LEONIDA_TITLE_PRIORITIES", label: "Game thread priorities", help: "Off: the game's own priorities.", values: OFF_ON, live: false, page: Page::Advanced, group: "Threads and waits", impact: None },
    Item { var: "LEONIDA_CARD_AWAKE", label: "Keep GPU clocks up", help: "Keeps the card's clocks up between frames. Uses more power.", values: OFF_ON, live: false, page: Page::Advanced, group: "Threads and waits", impact: Some(Impact::Low) },
    Item { var: "LEONIDA_SHOW_AFTER", label: "Show textures when loaded", help: "A new texture shows only once its upload is done.", values: OFF_ON, live: false, page: Page::Advanced, group: "Threads and waits", impact: None },
    Item { var: "LEONIDA_PIPELINE_WAIT_MS", label: "Shader wait (ms)", help: "0: objects without a ready shader are skipped for a moment.", values: &[("10000", "10000"), ("30000", "30000"), ("1000", "1000"), ("0", "0 (don't wait)")], live: false, page: Page::Advanced, group: "Threads and waits", impact: None },
];

/// The Controls page: what each key and button does (nothing to change).
const CONTROLS: [(&str, &str, &str); 7] = [
    ("Settings (this menu)", "Keyboard, or the pad", "F1 / RB + d-pad right"),
    ("Stats", "Off, the fps pill, the full panel", "F3"),
    ("Trainer menu", "Keyboard, or the pad", "F4 / RB + d-pad left"),
    ("Fullscreen", "Borderless over the screen, or a window", "Alt+Enter"),
    ("Mouse look", "Click the window; Esc gives the mouse back", "Click"),
    ("Pages of this menu", "Next and previous", "Q, E / Tab / LB, RB"),
    ("Mouse in this menu", "Point and click; the wheel scrolls", "Mouse"),
];

/// Leonida: the settings each switch of the play script makes (play-nvidia.ps1's `$switchSettings`, the switches
/// `LEONIDA_MENU_ARGS` replays): a setting one of them makes is the launcher's (or the command line's) at a start
/// that is not the menu's own restart, and the menu's choice for it is not used there.
const SWITCH_SETTINGS: &[(&str, &[&str])] = &[
    ("SeriesX", &[CONSOLE]),
    ("NoSmoothMotion", &[FRAMEGEN]),
    ("Resolution", &["LEONIDA_RENDER_SCALE", "LEONIDA_RENDER_SCALE_MIN", "LEONIDA_OWN_UPSCALER", "LEONIDA_UPSCALE"]),
    ("Lowest", &["LEONIDA_RENDER_SCALE", "LEONIDA_RENDER_SCALE_MIN", "LEONIDA_OWN_UPSCALER", "LEONIDA_UPSCALE"]),
    ("Dlss", &["LEONIDA_RENDER_SCALE", "LEONIDA_RENDER_SCALE_MIN", "LEONIDA_UPSCALE", "LEONIDA_OWN_UPSCALER"]),
    ("NoDlss", &["LEONIDA_UPSCALE"]),
    ("FrameGen", &[FRAMEGEN]),
    ("NoFrameGen", &[FRAMEGEN]),
    ("FsrFrameGen", &[FRAMEGEN]),
    ("Fullscreen", &["LEONIDA_FULLSCREEN"]),
    ("Aspect", &["LEONIDA_ASPECT"]),
    ("PresentScale", &["LEONIDA_PRESENT_SCALE"]),
    ("Adapter", &["LEONIDA_ADAPTER"]),
    ("RayTracing", &["LEONIDA_BVH_BUILDER", "LEONIDA_HW_RT", "LEONIDA_AMBIENT"]),
    ("HardwareRT", &["LEONIDA_HW_RT", "LEONIDA_BVH_BUILDER", "LEONIDA_AMBIENT"]),
    ("Quality", &["LEONIDA_RELAY", "LEONIDA_CARD_STEPS"]),
];

/// Where `var` is set at a start by the play script's arguments `args` (`LEONIDA_MENU_ARGS`), over the menu's file:
/// `-More`'s table (the launcher's advanced options), or a switch that makes it. `None`: the menu's choice is used.
fn set_by(var: &str, args: &str) -> Option<String> {
    if let Some(at) = args.find("-More @{") {
        let table = &args[at..];
        let table = &table[..table.find('}').map_or(table.len(), |e| e + 1)];
        let quoted = format!("'{var}'=");
        if table.contains(&quoted) {
            return Some(tr("the launcher's advanced options (-More)").to_owned());
        }
    }
    let words = args.split_whitespace().filter_map(|w| w.strip_prefix('-'));
    for word in words {
        if let Some((name, _)) = SWITCH_SETTINGS.iter().find(|(name, vars)| name.eq_ignore_ascii_case(word) && vars.contains(&var)) {
            return Some(trf("the launcher's {switch} option", &[("switch", &format!("-{name}"))]));
        }
    }
    None
}
/// The buttons along the bottom of the menu in the launcher's look, after the settings in the picking order.
const BUTTONS: [(&str, leonida_menu::settings::ButtonKind); 3] = [
    ("Reset", leonida_menu::settings::ButtonKind::Warn),
    ("Save for next start", leonida_menu::settings::ButtonKind::Ghost),
    ("Save and restart now", leonida_menu::settings::ButtonKind::Primary),
];

/// The lines after the settings.
const ACTIONS: [&str; 6] = [
    "SAVE AND RESTART NOW",
    "SAVE FOR NEXT START",
    "AUTO SETTINGS FOR THIS PC",
    "RESET ADVANCED SETTINGS",
    "RESET ALL TO PLAY DEFAULTS",
    "CLOSE",
];

/// Leonida: a row at the top of a page, before its settings ([`Menu::leads`]): the preset, or an action card (what it
/// runs, its label, its help line and what it shows on its right; Enter, the pad's A or a click runs it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lead {
    Preset,
    Action(Action, &'static str, &'static str, &'static str),
}

const AUTO_CARD: Lead = Lead::Action(
    Action::Auto,
    "Auto settings for this PC",
    "Console, upscaling and frame generation from this card's memory and the PC's RAM, as the launcher's Auto. Save to keep them.",
    "Auto",
);
const RESET_CARD: Lead = Lead::Action(
    Action::ResetPage,
    "Reset advanced settings",
    "Every setting of this page back to its default. Applies at the next start.",
    "Reset",
);
const SHOW_ADVANCED_CARD: Lead = Lead::Action(
    Action::ShowAdvanced,
    "Show advanced settings",
    "Renderer internals, for testing. Leave them as they are unless asked.",
    "Show",
);

/// Leonida: the global preset of the Quick page, in its order; [`CUSTOM`] is shown, never chosen.
const PRESETS: [&str; 5] = ["Auto", "Performance", "Balanced", "Quality", "Custom"];
const AUTO: usize = 0;
const PERFORMANCE: usize = 1;
const BALANCED: usize = 2;
const QUALITY: usize = 3;
const CUSTOM: usize = 4;
const PRESET_HELP: &str = "One choice sets the console, upscaling, frame generation, output and ray tracing for this card. Greyed choices are never picked.";
/// The preset card's own help line, one line so the Quick page's rows fit at 1080 lines.
const PRESET_CARD_HELP: &str = "One choice sets the rows below for this card.";

/// The rows a preset sets, the Quick page's settings. Changing one of them by hand shows [`CUSTOM`].
const KEY_ROWS: [&str; 6] = [CONSOLE, "LEONIDA_UPSCALE", "LEONIDA_RENDER_SCALE", FRAMEGEN, RESOLUTION, "LEONIDA_HW_RT"];

/// The index in [`ITEMS`] of the row of `var` (a row of the menu: a test checks each name used).
fn row_of(var: &str) -> usize {
    ITEMS.iter().position(|i| i.var == var).expect("a row of the menu")
}

/// The value of `var` among `values` (one per [`ITEMS`] row).
fn value_in<'a>(values: &'a [String], var: &str) -> &'a str {
    &values[row_of(var)]
}

/// The choice of `item` that is its default, marked with a dot and set back by D (the pad's Y): the one named
/// "default" or "normal", else the first, as the Advanced page's reset takes it.
fn default_index(item: &Item) -> usize {
    item.values
        .iter()
        .position(|(_, name)| {
            let low = name.to_ascii_lowercase();
            low.contains("default") || low.contains("normal")
        })
        .unwrap_or(0)
}

/// Leonida: what this PC is, for the Auto pick, the presets and the summary: the card's name ("": not read), its own
/// memory in bytes (0: not read), the RAM (none: not read) and the screen's size.
#[derive(Clone, Debug, Default, PartialEq)]
struct Pc {
    name: String,
    vram: u64,
    ram: Option<u64>,
    screen: Option<(u32, u32)>,
}

/// A size written `WIDTHxHEIGHT`.
fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.trim().split_once(['x', 'X'])?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// Leonida: what the Auto choice of [`RESOLUTION`] comes to on this PC: the size leonida.exe found for the screen at
/// the start ([`RESOLUTION_AUTO`], the loader's `resolution::for_screen`); none when the screen was not read (Auto is
/// then the console's own).
fn auto_size() -> Option<(u32, u32)> {
    std::env::var(RESOLUTION_AUTO).ok().as_deref().and_then(parse_size)
}

/// Leonida: the name of [`RESOLUTION`]'s Auto choice, with the size it comes to when known ([`auto_size`]), and the
/// card's memory when that size was capped for it (`LEONIDA_RESOLUTION_AUTO_CAP`, leonida-loader's
/// `resolution::for_screen_on`: 1440 lines at most on 8 GB or less).
fn auto_label() -> String {
    let cap = std::env::var("LEONIDA_RESOLUTION_AUTO_CAP").ok().filter(|v| !v.trim().is_empty());
    auto_name(auto_size(), cap.as_deref())
}

/// [`auto_label`] of the size `size` auto comes to, capped for a card of `cap_gb` GB.
fn auto_name(size: Option<(u32, u32)>, cap_gb: Option<&str>) -> String {
    match (size, cap_gb) {
        (Some((w, h)), Some(gb)) => {
            trf("Auto (your screen, capped at {size} for {gb} GB)", &[("size", &format!("{w}x{h}")), ("gb", gb.trim())])
        }
        (Some((w, h)), None) => trf("Auto (your screen: {size})", &[("size", &format!("{w}x{h}"))]),
        (None, _) => tr("Auto (your screen)").to_owned(),
    }
}

/// Leonida: the title's output size for the values chosen, as the loader takes them (`leonida_loader::resolution`):
/// [`RESOLUTION`] when it is one of its sizes; Auto (unset) the screen's ([`auto_size`]); else, or not read, the
/// console's own, 1920x1080 on Series S, 3840x2160 on Series X.
fn output_size(values: &[String]) -> (u32, u32) {
    let series_x = value_in(values, CONSOLE) == "series-x";
    let own = if series_x { (3840, 2160) } else { (1920, 1080) };
    match value_in(values, RESOLUTION) {
        "" => auto_size().unwrap_or(own),
        value => parse_size(value).unwrap_or(own),
    }
}

/// DLSS's scene scales, largest first (`leonida_loader::series_s_output::DLSS_SCALES`; leonida-gpu does not depend on
/// the loader).
const DLSS_SCALES: [f32; 4] = [2.0 / 3.0, 0.6, 0.5, 1.0 / 3.0];

/// The share of the output's lines the scene is drawn at for the values chosen, as the loader decides it:
/// - on Series S with DLSS above its own 1080 lines, held to a 1280x720 scene at most
///   (`leonida_loader::series_s_output::scene_scale`: the scale asked for when its scene fits, else the largest that
///   fits, else 1/3);
/// - otherwise the render resolution asked for; at 3440x1440 without one, 1.0 (the title's temporal scale set to 1.0);
///   else the title's own 2/3.
fn scene_scale(values: &[String]) -> f32 {
    let output = output_size(values);
    let asked = value_in(values, "LEONIDA_RENDER_SCALE").trim().parse::<f32>().ok().filter(|s| (0.2..=1.0).contains(s));
    let series_s = value_in(values, CONSOLE) != "series-x";
    let dlss = value_in(values, "LEONIDA_UPSCALE") == "dlss";
    if series_s && dlss && output.1 > 1080 {
        let fits = |s: f32| (output.0 as f32 * s).round() <= 1280.0 && (output.1 as f32 * s).round() <= 720.0;
        let asked = asked.and_then(|a| DLSS_SCALES.into_iter().find(|s| (s - a).abs() < 1e-3));
        return asked.filter(|&s| fits(s)).or_else(|| DLSS_SCALES.into_iter().find(|&s| fits(s))).unwrap_or(1.0 / 3.0);
    }
    asked.unwrap_or(if output == (3440, 1440) { 1.0 } else { 2.0 / 3.0 })
}

/// The scene's size for the values chosen ([`scene_scale`] of [`output_size`]).
fn render_size(values: &[String]) -> (u32, u32) {
    let (output, scale) = (output_size(values), scene_scale(values));
    ((output.0 as f32 * scale).round() as u32, (output.1 as f32 * scale).round() as u32)
}

/// The name of a scene scale: DLSS's modes by their usual names, else its share in percent.
fn scale_name(scale: f32) -> String {
    let near = |x: f32| (scale - x).abs() < 1e-3;
    let name = if near(2.0 / 3.0) {
        "Quality"
    } else if near(0.6) {
        "Balanced"
    } else if near(0.5) {
        "Performance"
    } else if near(1.0 / 3.0) {
        "Ultra performance"
    } else {
        return format!("{:.0} %", scale * 100.0);
    };
    tr(name).to_owned()
}

/// Leonida: a rough estimate of the video memory the values chosen take, in bytes; shown as "est." in the summary
/// strip, never used to decide anything. The model, from the memory advice's tiers ([`MEMORY_ADVICE`]) and the runs
/// noted there (Series S at 3840x2160 with DLSS peaked at 5.6 GB): the console's own budgets (Series S 4.6 GB,
/// Series X 7.2 GB), 160 bytes a scene pixel and 48 an output pixel for the targets, 0.25 GB for DLSS's or FSR 4's
/// models and history, 0.4 GB for DLSS's or FSR's frame generation, 1.2 GB for ray tracing.
fn vram_estimate(values: &[String]) -> u64 {
    const GB: f64 = GIB as f64;
    let series_s = value_in(values, CONSOLE) != "series-x";
    let (scene, output) = (render_size(values), output_size(values));
    let mut gb = if series_s { 4.6 } else { 7.2 };
    gb += (f64::from(scene.0) * f64::from(scene.1) * 160.0 + f64::from(output.0) * f64::from(output.1) * 48.0) / GB;
    if matches!(value_in(values, "LEONIDA_UPSCALE"), "dlss" | "fsr4") {
        gb += 0.25;
    }
    let fg = value_in(values, FRAMEGEN);
    if !fg.is_empty() && fg != "smooth" {
        gb += 0.4;
    }
    // Ray tracing On, or a quality that turns the rays on (Auto depends on the card: not counted).
    if !value_in(values, "LEONIDA_HW_RT").is_empty()
        || matches!(value_in(values, RT_QUALITY), "low" | "medium" | "high" | "ultra")
    {
        gb += 1.2;
    }
    (gb * GB) as u64
}

/// Leonida: the settings file's text `text` without the lines that set one of `vars` (every other line kept, comments
/// too), in the file's own line ending.
fn without_vars(text: &str, vars: &[&str]) -> String {
    text.lines()
        .filter(|line| line.split_once('=').is_none_or(|(k, _)| !vars.contains(&k.trim())))
        .map(|line| format!("{line}\r\n"))
        .collect()
}

/// Leonida: the launcher's Auto preset, ported from `auto_pick` and `auto_tier` in tools/leonida_launcher.py with
/// the same thresholds and outputs (`AUTO_TIER_LIMITS`, `AUTO_RAM_CAP`, `AUTO_DLSS_MODES`, the laptop cap, DLSS frame
/// generation on RTX 40 and later only and never at tier 0, 540 lines at tier 0 without DLSS).
#[derive(Clone, Debug, PartialEq, Eq)]
struct AutoPick {
    tier: usize,
    memory_tier: usize,
    /// What lowered the tier: "ram", "laptop" or "".
    cap: &'static str,
    series_s: bool,
    dlss: bool,
    /// "ultra", "performance", "quality" or "" (none given).
    dlss_mode: &'static str,
    /// "540" at tier 0 without DLSS, else "".
    resolution: &'static str,
    /// The launcher's `not no_frame_gen`: DLSS frame generation left to play-nvidia.ps1's 2x rule.
    frame_gen: bool,
}

/// Leonida: what [`Menu::auto_values`] did: the launcher's pick, the render scale and the output size it chose, and the
/// rows it set (a row whose choice this card cannot run is left out).
#[derive(Clone, Debug)]
struct AutoSet {
    pick: AutoPick,
    scale: &'static str,
    output: &'static str,
    set: Vec<&'static str>,
}

const GIB: u64 = 1 << 30;
/// `AUTO_TIER_LIMITS`: the first memory of tiers 1, 2, 3 and 4.
const AUTO_TIER_LIMITS: [u64; 4] = [GIB * 11 / 2, 9 * GIB, 14 * GIB, 20 * GIB];
/// `AUTO_RAM_CAP`: "16 GB" PCs show a little under 16 GiB.
const AUTO_RAM_CAP: u64 = 16 * GIB + GIB / 2;
/// `AUTO_DLSS_MODES`, by tier, with DLSS. Leonida (OreoFR, 2026-12-06): Quality on every tier, the lower modes
/// looked too soft as a default; a player picks Performance or Ultra performance by hand.
const AUTO_DLSS_MODES: [&str; 5] = ["quality"; 5];

/// The launcher's `auto_tier`: 0 under 5.5 GB up to 4 at 20 GB and more; 1 when the memory is unknown (0).
fn auto_tier(vram: u64) -> usize {
    if vram == 0 {
        return 1;
    }
    AUTO_TIER_LIMITS.iter().filter(|&&limit| vram >= limit).count()
}

/// The launcher's `card_vendor`: "nvidia", "amd" or "intel" from a card's name; "" for another maker.
fn auto_vendor(name: &str) -> &'static str {
    let low = name.to_lowercase();
    if low.contains("nvidia") {
        "nvidia"
    } else if low.contains("amd") || low.contains("radeon") {
        "amd"
    } else if low.contains("intel") {
        "intel"
    } else {
        ""
    }
}

/// The launcher's `RTX_SERIES` (`RTX\s*(\d\d)\d\d`, any case): RTX 2070 -> 20, RTX 5070 Ti -> 50.
fn auto_rtx_series(name: &str) -> Option<u32> {
    let low = name.to_ascii_lowercase();
    let b = low.as_bytes();
    let mut from = 0;
    while let Some(at) = low[from..].find("rtx").map(|x| x + from) {
        let mut k = at + 3;
        while k < b.len() && b[k].is_ascii_whitespace() {
            k += 1;
        }
        if b.len() >= k + 4 && b[k..k + 4].iter().all(u8::is_ascii_digit) {
            return Some(u32::from(b[k] - b'0') * 10 + u32::from(b[k + 1] - b'0'));
        }
        from = at + 3;
    }
    None
}

/// The launcher's `auto_pick` for a card with `vram` bytes of its own memory (0: unknown) named `name` ("": none read)
/// on a PC with `ram` bytes of RAM (none or 0: unknown).
fn auto_pick(vram: u64, ram: Option<u64>, name: &str) -> AutoPick {
    let memory_tier = auto_tier(vram);
    let (mut tier, mut cap) = (memory_tier, "");
    if ram.is_some_and(|r| r > 0 && r <= AUTO_RAM_CAP) && tier > 1 {
        (tier, cap) = (1, "ram");
    }
    if name.to_lowercase().contains("laptop") && tier > 2 {
        (tier, cap) = (2, "laptop");
    }
    let rtx = auto_vendor(name) == "nvidia" && name.to_lowercase().contains("rtx");
    // Nothing read: the script's own defaults, as the launcher assumes NVIDIA.
    let dlss = rtx || name.trim().is_empty();
    let series = if rtx { auto_rtx_series(name) } else { None };
    let frame_gen = dlss && tier > 0 && series.is_none_or(|s| s >= 40);
    AutoPick {
        tier,
        memory_tier,
        cap,
        series_s: tier <= 2,
        dlss,
        dlss_mode: if dlss { AUTO_DLSS_MODES[tier] } else { "" },
        resolution: if tier == 0 && !dlss { "540" } else { "" },
        frame_gen,
    }
}

/// Bytes as whole GB (GiB, as Windows counts them), as the launcher's `gb`.
fn whole_gb(bytes: u64) -> String {
    format!("{:.0}", bytes as f64 / GIB as f64)
}

/// Leonida: the advice by video memory on the "Video memory for game data" row, best first.
const MEMORY_ADVICE: [&str; 4] = [
    "16 GB or more: Series X, DLSS Quality, frame generation 2x to 4x",
    "12 GB: Series S (Series X possible), DLSS Quality or Balanced, frame generation 2x",
    "8 to 10 GB: Series S, DLSS Quality or Balanced, frame generation 2x",
    "6 GB: Series S, DLSS Performance",
];

/// The line of [`MEMORY_ADVICE`] for a card with `vram` bytes of its own memory (none or 0: not known), by its size
/// rounded to whole GB: 15 and more, 11 to 14, 7 to 10, under 7.
fn memory_advice_line(vram: Option<u64>) -> Option<usize> {
    let gb = (vram.filter(|&v| v > 0)? + GIB / 2) / GIB;
    Some(match gb {
        15.. => 0,
        11..=14 => 1,
        7..=10 => 2,
        _ => 3,
    })
}

/// Leonida: NVIDIA's advice for the DLSS version (its "Recommended" model per mode, in our words), best first.
const DLSS_ADVICE: [&str; 4] = [
    "NVIDIA's advice: 4.0 (K) for Quality, Balanced and DLAA",
    "4.5 (M) for Performance",
    "4.5 (L) for Ultra performance at 4K",
    "RTX 20 and 30: stay on 4.0 (K), 4.5 costs more there",
];

/// The line of [`DLSS_ADVICE`] that fits: an RTX 20 or 30 card (`card` names it) the last one, else by the render
/// scale chosen (`scale`, `LEONIDA_RENDER_SCALE`): 0.5 performance, 0.3333 ultra performance, anything else K's.
fn dlss_advice_line(card: &str, scale: &str) -> usize {
    let upper = card.to_ascii_uppercase();
    if ["RTX 20", "RTX 30"].iter().any(|s| upper.contains(s)) {
        return 3;
    }
    match scale.trim() {
        "0.5" => 1,
        "0.3333" => 2,
        _ => 0,
    }
}

/// [`DLSS_ADVICE`] as Info lines, the one that fits marked and in the Ok tone.
fn dlss_advice(card: &str, scale: &str) -> Vec<(String, Tone)> {
    let mine = dlss_advice_line(card, scale);
    DLSS_ADVICE
        .iter()
        .enumerate()
        .map(|(n, line)| if n == mine { (format!("\u{203a} {}", tr(line)), Tone::Ok) } else { (tr(line).to_owned(), Tone::Info) })
        .collect()
}

/// [`MEMORY_ADVICE`] as Info lines of the detail panel, the one for this card (`vram`) marked and in the Ok tone.
fn memory_advice(vram: Option<u64>) -> Vec<(String, Tone)> {
    let mine = memory_advice_line(vram);
    MEMORY_ADVICE
        .iter()
        .enumerate()
        .map(|(n, line)| if mine == Some(n) { (format!("\u{203a} {}", tr(line)), Tone::Ok) } else { (tr(line).to_owned(), Tone::Info) })
        .collect()
}

/// Leonida: the choice of the Output resolution row ([`RESOLUTION`]) that is the screen's own size `screen` (none:
/// not read, or a size the row does not offer, such as 5120x1440, which Auto makes 3440x1440: [`screen_output`]).
/// 1920x1080 is that size, not Native, which is the console's own output.
fn screen_choice(screen: Option<(u32, u32)>) -> Option<&'static str> {
    let (w, h) = screen?;
    let row = ITEMS.iter().find(|i| i.var == RESOLUTION)?;
    row.values.iter().map(|(v, _)| *v).find(|v| *v == format!("{w}x{h}"))
}

/// The Output resolution row's lines on the screen: its size (Info), then the choice that is that size, marked and in
/// the Ok tone; a line saying it was not read when it was not.
fn screen_lines(screen: Option<(u32, u32)>) -> Vec<(String, Tone)> {
    let Some((w, h)) = screen else {
        return vec![(tr("Your screen's size was not read").to_owned(), Tone::Info)];
    };
    let size = format!("{w}x{h}");
    let mut lines = vec![(trf("Your screen: {size}", &[("size", &size)]), Tone::Info)];
    if let Some(choice) = screen_choice(screen) {
        lines.push((format!("\u{203a} {}", trf("{size}: your screen's size", &[("size", choice)])), Tone::Ok));
    }
    lines
}

/// Leonida: the output the loader's auto picks for a screen of `screen` pixels on a card of `vram` bytes (0: not read)
/// (`leonida_loader::resolution::for_screen_on`, which leonida-gpu does not depend on): on 8 GB or less (whole GB), at
/// most 1440 lines; with the memory not read, uncapped.
fn screen_output_on(screen: (u32, u32), vram: u64) -> (u32, u32) {
    let full = screen_output(screen);
    if vram == 0 || (vram + GIB / 2) / GIB > 8 || full.1 <= 1440 {
        return full;
    }
    // At most 1440 lines; 3440x1440 only on a screen of its shape (the loader's `is_wide`).
    let wide = u64::from(screen.0) * 1440 * 101 >= 3440 * u64::from(screen.1) * 100;
    let row = ITEMS.iter().find(|i| i.var == RESOLUTION).expect("the Output resolution row");
    row.values
        .iter()
        .filter_map(|(v, _)| parse_size(v))
        .filter(|&(w, h)| h <= 1440 && w <= screen.0 && h <= screen.1 && ((w, h) != (3440, 1440) || wide))
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))
        .unwrap_or((1280, 720))
}

/// Leonida: the output the loader's auto picks for a screen of `screen` pixels (`leonida_loader::resolution::for_screen`,
/// which leonida-gpu does not depend on): the largest of the row's sizes that fits in the screen both ways, by area;
/// none fits: the smallest, 1280x720.
fn screen_output(screen: (u32, u32)) -> (u32, u32) {
    let row = ITEMS.iter().find(|i| i.var == RESOLUTION).expect("the Output resolution row");
    let sizes = || row.values.iter().filter_map(|(v, _)| parse_size(v));
    sizes()
        .filter(|&(w, h)| w <= screen.0 && h <= screen.1)
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))
        .or_else(|| sizes().min_by_key(|&(w, h)| u64::from(w) * u64::from(h)))
        .unwrap_or((1280, 720))
}

/// Leonida: the output size the Auto action picks ([`RESOLUTION`]'s value; `""`: Auto, the screen's size
/// ([`screen_output`]); `native`: the console's own).
/// - Series X: Auto (a 3840x2160 output on a smaller screen is drawn and then shrunk: 1-2 fps at 1440 lines).
/// - Series S, a screen whose size comes to 1080 lines or fewer, or a screen not read: Auto (at most its own output).
/// - Series S above 1080 lines: Auto with DLSS when the card has room for the screen's size: 3840x2160 only at the top
///   Series S tier of the launcher's rule (tier 2, 9 to 14 GB, not capped lower by the RAM or a laptop: never on 6 to
///   8 GB cards, and one run of it peaked at 5.6 GB), 2560x1440 from 8 GB (whole GB, as [`memory_advice_line`]
///   rounds). Otherwise Native, its own 1920x1080: without DLSS the scene is 2/3 of the output, above what Series S
///   holds; any other size (3440x1440 among them) was not run on Series S here.
fn auto_output(pick: &AutoPick, dlss: bool, vram: u64, screen: Option<(u32, u32)>) -> &'static str {
    let Some(size) = screen.map(|s| screen_output_on(s, vram)).filter(|_| pick.series_s) else {
        return "";
    };
    if size.1 <= 1080 {
        return "";
    }
    let gb = (vram + GIB / 2) / GIB;
    let room = match size {
        (3840, 2160) => pick.tier == 2,
        (2560, 1440) => gb >= 8,
        _ => false,
    };
    if dlss && room { "" } else { "native" }
}

/// Leonida: the size in pixels of the screen the game's window is on (its monitor's display mode, which DPI scaling
/// does not change), else of the primary screen; none when neither is read. Read at most every two seconds: the
/// detail panel asks at every paint.
fn screen_size() -> Option<(u32, u32)> {
    static LAST: Mutex<Option<(Instant, Option<(u32, u32)>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, size)) = *last
        && at.elapsed() < Duration::from_secs(2)
    {
        return size;
    }
    let size = read_screen_size();
    *last = Some((Instant::now(), size));
    size
}

fn read_screen_size() -> Option<(u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MONITORINFOEXW, MonitorFromWindow,
    };
    // The display mode of a device (none: the primary one): physical pixels whatever the process' DPI awareness, where
    // the monitor's rectangle and `GetSystemMetrics` are scaled for a process that is not DPI aware.
    let mode = |device: *const u16| {
        let mut dm = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        // SAFETY: `dm` is ours with its size set; `device` is null or a NUL-terminated name.
        let ok = unsafe { EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut dm) } != 0;
        (ok && dm.dmPelsWidth > 0 && dm.dmPelsHeight > 0).then_some((dm.dmPelsWidth, dm.dmPelsHeight))
    };
    let on_window = super::title_window().and_then(|window| {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: plain queries on our own window; `info` is ours with its size set.
        let ok = unsafe {
            let monitor = MonitorFromWindow(window.0, MONITOR_DEFAULTTONEAREST);
            !monitor.is_null() && GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) != 0
        };
        if ok { mode(info.szDevice.as_ptr()) } else { None }
    });
    on_window.or_else(|| mode(std::ptr::null()))
}

/// Leonida: the size the presented picture is shown at on screen: the game window's client area in physical pixels
/// (its monitor's display mode over the monitor's rectangle, as [`read_screen_size`] reads the monitor, for a process
/// that is not DPI aware); none when the window or its monitor is not read, or the window is minimised. Read at most
/// every second: asked at every present.
pub(super) fn shown_size() -> Option<(u32, u32)> {
    shown().map(|(size, _)| size)
}

/// The window's DPI (96 at 100 %, what the monitor's physical size against its own says) and its client area's
/// height in physical pixels: what the panel drawn at the system's text size is scaled by (`overlay::perf`).
#[cfg(feature = "hud")]
pub(super) fn shown_dpi() -> Option<(u32, u32)> {
    shown().map(|(size, dpi)| (dpi, size.1))
}

/// [`shown_size`] and the window's DPI, read once a second.
fn shown() -> Option<((u32, u32), u32)> {
    static LAST: Mutex<Option<(Instant, Option<((u32, u32), u32)>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, read)) = *last
        && at.elapsed() < Duration::from_secs(1)
    {
        return read;
    }
    let read = read_shown();
    *last = Some((Instant::now(), read));
    read
}

fn read_shown() -> Option<((u32, u32), u32)> {
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MONITORINFOEXW, MonitorFromWindow,
    };
    let window = super::title_window()?;
    let mut client = RECT::default();
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut dm = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: plain queries on our own window; the outputs are ours with their sizes set.
    let ok = unsafe {
        let monitor = MonitorFromWindow(window.0, MONITOR_DEFAULTTONEAREST);
        GetClientRect(window.0, &mut client) != 0
            && !monitor.is_null()
            && GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) != 0
            && EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) != 0
    };
    if !ok {
        return None;
    }
    let r = info.monitorInfo.rcMonitor;
    let monitor = (r.right - r.left, r.bottom - r.top);
    let size = shown_physical(
        (client.right - client.left, client.bottom - client.top),
        monitor,
        (dm.dmPelsWidth, dm.dmPelsHeight),
    )?;
    // The DPI the window is drawn at: the display mode's pixels against the size the window is told it has.
    let dpi = if monitor.1 > 0 {
        (i64::from(dm.dmPelsHeight) * 96 + i64::from(monitor.1) / 2) / i64::from(monitor.1)
    } else {
        96
    };
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a DPI between 96 and a few hundred")]
    Some((size, dpi.clamp(96, 768) as u32))
}

/// The client area `client` in physical pixels, the monitor being `monitor` in the window's coordinates and `mode` in
/// physical pixels (the two differ for a process that is not DPI aware on a scaled screen); none for an empty one.
fn shown_physical(client: (i32, i32), monitor: (i32, i32), mode: (u32, u32)) -> Option<(u32, u32)> {
    if client.0 <= 0 || client.1 <= 0 || monitor.0 <= 0 || monitor.1 <= 0 || mode.0 == 0 || mode.1 == 0 {
        return None;
    }
    let along = |c: i32, m: i32, p: u32| ((i64::from(c) * i64::from(p) + i64::from(m) / 2) / i64::from(m)) as u32;
    Some((along(client.0, monitor.0, mode.0), along(client.1, monitor.1, mode.1)))
}

/// The items of page `page`, as indices into [`ITEMS`].
fn items_of(page: Page) -> Vec<usize> {
    ITEMS.iter().enumerate().filter(|(_, i)| i.page == page).map(|(n, _)| n).collect()
}

fn get(var: &str) -> String {
    let value = std::env::var(var).unwrap_or_default();
    // The output size written `auto` by hand is the row's Auto, as unset.
    if var == RESOLUTION && value.trim().eq_ignore_ascii_case("auto") { String::new() } else { value }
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

/// The frame generation choice the three settings make now: DLSS's first, then FSR's, then the driver's Smooth Motion.
fn framegen_choice(get: impl Fn(&str) -> String) -> String {
    let dlss = get("LEONIDA_FRAME_GEN").trim().parse::<u32>().unwrap_or(0);
    if (2..=6).contains(&dlss) {
        return format!("dlss{dlss}");
    }
    match get("LEONIDA_FSR_FRAMEGEN").trim() {
        "1" => return "fsr3".to_owned(),
        "4" => return "fsr4".to_owned(),
        "auto" => return "fsrauto".to_owned(),
        _ => {}
    }
    if get("LEONIDA_MENU_SMOOTH_MOTION").trim() == "1" { "smooth".to_owned() } else { String::new() }
}

/// The three settings a frame generation `choice` writes: the chosen one on, the two others off.
fn framegen_vars(choice: &str) -> [(&'static str, String); 3] {
    let dlss = choice.strip_prefix("dlss").unwrap_or("").to_owned();
    let fsr = match choice {
        "fsr3" => "1",
        "fsr4" => "4",
        "fsrauto" => "auto",
        _ => "",
    };
    let smooth = if choice == "smooth" { "1" } else { "0" };
    [("LEONIDA_FRAME_GEN", dlss), ("LEONIDA_FSR_FRAMEGEN", fsr.to_owned()), ("LEONIDA_MENU_SMOOTH_MOTION", smooth.to_owned())]
}

/// Whether DLSS can run on this start: NVIDIA's DLSS files were found (`LEONIDA_DLSS_DIR`) and the card is an RTX.
fn dlss_possible() -> bool {
    let files = std::env::var_os("LEONIDA_DLSS_DIR").is_some_and(|d| !d.is_empty());
    let rtx = crate::host::host().and_then(|h| h.adapter_name()).is_some_and(|(name, _)| name.to_ascii_uppercase().contains("RTX"));
    files && rtx
}

/// The upscale a frame generation `choice` needs: DLSS's frame generation reads the depth and motion vectors of the
/// DLSS upscale (`crate::fg`), so a DLSS choice takes the DLSS upscale with it where DLSS can run (`possible`).
fn upscale_for(choice: &str, possible: bool) -> Option<&'static str> {
    (choice.starts_with("dlss") && possible).then_some("dlss")
}

/// Whether a frame generation choice can run on this card, and why not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Avail {
    Yes,
    /// Greyed: why (English: `tr` it).
    No(&'static str),
    /// Greyed by another setting, not by the card: why (English: `tr` it).
    Needs(&'static str),
}

impl Avail {
    fn greyed(self) -> bool {
        !matches!(self, Avail::Yes)
    }
}

const WHY_RTX40: &str = "DLSS 2x and Smooth Motion: RTX 40 and 50 cards";
const WHY_RTX50: &str = "DLSS 3x-6x: RTX 50 cards only";
const WHY_RDNA4: &str = "FSR 4: AMD RX 9000 cards; elsewhere FSR 3.1 runs";
const WHY_MASK_DLSS: &str = "DLSS frame generation: turned off by the launcher for this card";
const WHY_MASK_SMOOTH: &str = "Smooth Motion: turned off by the launcher for this card";
const WHY_DLSS: &str = "DLSS: NVIDIA RTX cards";
const WHY_MASK_UPSCALE: &str = "DLSS: turned off by the launcher for this card";
const WHY_FSR4_UPSCALE: &str = "FSR 4: AMD RX 6000 and newer";
const WHY_ONLY_DLSS: &str = "Only with DLSS";

/// The names `-CardMask` gives in the play script's arguments `args` (`LEONIDA_MENU_ARGS`): what the launcher found
/// this card cannot run (`NoDlss`, `NoFrameGen`, `SmoothMotion`), written `-CardMask 'NoDlss','NoFrameGen'`.
fn card_mask(args: &str) -> Vec<String> {
    let mut words = args.split_whitespace();
    let mut out = Vec::new();
    while let Some(w) = words.next() {
        if !w.eq_ignore_ascii_case("-CardMask") {
            continue;
        }
        for w in words.by_ref() {
            if w.starts_with('-') {
                break;
            }
            out.extend(w.split(',').map(|n| n.trim_matches(|c: char| c == '\'' || c == '"' || c.is_whitespace()).to_owned()).filter(|n| !n.is_empty()));
        }
        break;
    }
    out
}

/// The RTX generation of an adapter `name` (40 for "NVIDIA GeForce RTX 4070 Laptop GPU", 50 for "RTX 5090"), from
/// the four digits after "RTX"; an Ada or Blackwell workstation card by its name. `None`: no RTX of a known number.
fn rtx_series(name: &str) -> Option<u32> {
    let clean: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { ' ' }).collect();
    let words: Vec<&str> = clean.split_whitespace().collect();
    if !words.contains(&"RTX") {
        return None;
    }
    if words.contains(&"BLACKWELL") {
        return Some(50);
    }
    if words.contains(&"ADA") {
        return Some(40);
    }
    words.windows(2).find_map(|p| (p[0] == "RTX" && p[1].len() == 4 && p[1].bytes().all(|b| b.is_ascii_digit())).then(|| p[1][..2].parse().ok()).flatten())
}

/// Whether an adapter `name` is an AMD RDNA 4 card ("AMD Radeon RX 9070 XT", "RX 9060"): "RX" and four digits from 9.
fn rdna4(name: &str) -> bool {
    let clean: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { ' ' }).collect();
    let words: Vec<&str> = clean.split_whitespace().collect();
    words.windows(2).any(|p| p[0] == "RX" && p[1].len() == 4 && p[1].starts_with('9') && p[1].bytes().all(|b| b.is_ascii_digit()))
}

/// Whether frame generation `choice` runs on the card named `card` (`None`: not known) with the launcher's
/// `-CardMask` names `mask`. DLSS 2x and Smooth Motion: an RTX 40 or 50; DLSS 3x to 6x: an RTX 50; FSR 4: an AMD
/// RDNA 4 card (the runtime runs FSR 4's generator where the card is offered it, RDNA 4, and FSR 3.1's elsewhere);
/// FSR 3 and FSR auto: every card. A card not known greys nothing by its name.
fn framegen_avail(choice: &str, card: Option<&str>, mask: &[String]) -> Avail {
    let masked = |n: &str| mask.iter().any(|m| m.eq_ignore_ascii_case(n));
    let series = card.map(rtx_series);
    match choice {
        "dlss2" | "dlss3" | "dlss4" | "dlss5" | "dlss6" => {
            let rtx50 = choice != "dlss2";
            match series {
                Some(s) if !rtx50 && !matches!(s, Some(40 | 50)) => Avail::No(WHY_RTX40),
                Some(s) if rtx50 && s != Some(50) => Avail::No(WHY_RTX50),
                _ if masked("NoFrameGen") || masked("NoDlss") => Avail::No(WHY_MASK_DLSS),
                _ => Avail::Yes,
            }
        }
        "smooth" => match series {
            Some(s) if !matches!(s, Some(40 | 50)) => Avail::No(WHY_RTX40),
            _ if masked("SmoothMotion") => Avail::No(WHY_MASK_SMOOTH),
            _ => Avail::Yes,
        },
        "fsr4" => match card {
            Some(name) if !rdna4(name) => Avail::No(WHY_RDNA4),
            _ => Avail::Yes,
        },
        _ => Avail::Yes,
    }
}

/// Whether an adapter `name` is an NVIDIA RTX card ("NVIDIA GeForce RTX 3080", "NVIDIA RTX A4000"): DLSS's cards.
fn rtx(name: &str) -> bool {
    name.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w.eq_ignore_ascii_case("RTX"))
}

/// Whether upscale `choice` (`LEONIDA_UPSCALE`) runs on the card named `card` (`None`: not known) with the
/// launcher's `-CardMask` names `mask`. DLSS: an NVIDIA RTX, not masked `NoDlss`; FSR 4: AMD RX 6000 and newer
/// (`crate::fsr4::fsr4_card`); the title's own and the stretch: every card. A card not known greys nothing by its name.
fn upscale_avail(choice: &str, card: Option<&str>, mask: &[String]) -> Avail {
    match choice {
        "dlss" => match card {
            Some(name) if !rtx(name) => Avail::No(WHY_DLSS),
            _ if mask.iter().any(|m| m.eq_ignore_ascii_case("NoDlss")) => Avail::No(WHY_MASK_UPSCALE),
            _ => Avail::Yes,
        },
        "fsr4" => match card {
            Some(name) if !crate::fsr4::fsr4_card(name) => Avail::No(WHY_FSR4_UPSCALE),
            _ => Avail::Yes,
        },
        _ => Avail::Yes,
    }
}

/// The detail panel's lines on what this card can run of a row whose choices are `avail`, `chosen` the one made:
/// the chosen one greyed (Warn), then why each greyed group is greyed (Info), each once. The reasons
/// show whenever the row is picked, since the arrows step over the greyed choices.
fn avail_lines(avail: &[Avail], chosen: Option<usize>) -> Vec<(String, Tone)> {
    let mut lines = Vec::new();
    let mut told: Vec<&str> = Vec::new();
    if let Some(Avail::No(why)) = chosen.and_then(|k| avail.get(k)) {
        lines.push((trf("Not on this card: {reason}", &[("reason", tr(why))]), Tone::Warn));
        told.push(why);
    }
    for a in avail {
        if let Avail::No(why) | Avail::Needs(why) = a
            && !told.contains(why)
        {
            told.push(why);
            lines.push((tr(why).to_owned(), Tone::Info));
        }
    }
    lines
}

/// Whether a change of `item` shows at once.
fn live(item: &Item) -> bool {
    item.live
        || (item.var == FRAMEGEN && (crate::fg::active() || crate::fsr::live_swap_chain()))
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
            // (R and D: the recommended and the default value of the row picked, as the pad's X and Y.)
            const WATCHED: [u16; 13] =
                [VK_F1, VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_RETURN, VK_ESCAPE, VK_TAB, VK_F3, KEY_Q, KEY_E, RECOMMENDED, DEFAULT_VALUE];
            let mut left_was = false;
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
                // Leonida: the mouse over the open menu, where it points in the window (from 0 to 1 across its
                // client area) and the left button's clicks.
                if ours && crate::SETTINGS_MENU_OPEN.load(Ordering::Relaxed) {
                    let at = pointer();
                    // SAFETY: a plain query.
                    let left = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) } < 0;
                    let mut m = mouse().lock().unwrap_or_else(|e| e.into_inner());
                    m.at = at;
                    if left && !left_was
                        && let Some(at) = at
                    {
                        m.clicks.push(at);
                    }
                    left_was = left;
                } else {
                    left_was = true;
                }
            }
        });
        Mutex::new(Vec::new())
    })
}

/// Q and E turn the pages (as Shift+Tab and Tab do).
const KEY_Q: u16 = 0x51;
const KEY_E: u16 = 0x45;

/// Leonida: the mouse over the open menu, sampled by the key thread: where it points in the window (0 to 1 across
/// its client area) and the clicks of the left button since the last frame.
#[derive(Default)]
struct Pointer {
    at: Option<(f32, f32)>,
    clicks: Vec<(f32, f32)>,
}

fn mouse() -> &'static Mutex<Pointer> {
    static MOUSE: OnceLock<Mutex<Pointer>> = OnceLock::new();
    MOUSE.get_or_init(|| Mutex::new(Pointer::default()))
}

/// Where the cursor is in the window in front (ours), from 0 to 1 across its client area; `None` outside it.
fn pointer() -> Option<(f32, f32)> {
    let (mut point, mut rect) = (POINT::default(), RECT::default());
    // SAFETY: plain queries; the outputs are local.
    let ok = unsafe {
        let window = GetForegroundWindow();
        GetCursorPos(&mut point) != 0 && ScreenToClient(window, &mut point) != 0 && GetClientRect(window, &mut rect) != 0
    };
    if !ok || rect.right <= 0 || rect.bottom <= 0 {
        return None;
    }
    let (x, y) = (point.x as f32 / rect.right as f32, point.y as f32 / rect.bottom as f32);
    ((0.0..1.0).contains(&x) && (0.0..1.0).contains(&y)).then_some((x, y))
}

/// The point of the menu (its own pixels) under the window's point `at` (0 to 1 across it), the menu standing at
/// `origin` on a picture of `size`.
fn menu_point(at: (f32, f32), origin: (i32, i32), size: (u32, u32)) -> (f32, f32) {
    (at.0 * size.0 as f32 - origin.0 as f32, at.1 * size.1 as f32 - origin.1 as f32)
}

/// The box's size in pixels.
const fn size(scale: u32) -> (u32, u32) {
    ((COLUMNS * CELL.0 + 2 * RIM) * scale, (LINES * CELL.1 + 2 * RIM) * scale)
}

/// Whether the classic look's dot letters have a picture for `c` (`#` stands for the missing ones).
fn drawn(c: char) -> bool {
    c == '#' || (c.is_ascii() && glyph((c as u8).to_ascii_uppercase()) != glyph(b'#'))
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
    /// Leonida: the Advanced page's settings back to their defaults ([`page_action`]).
    ResetPage,
    /// Leonida: the launcher's Auto preset for this PC ([`auto_pick`]).
    Auto,
    /// Leonida: the Advanced page's settings shown ([`Menu::leads`]).
    ShowAdvanced,
}

/// [`BUTTONS`]' actions, in their order.
const BUTTON_ACTIONS: [Action; 3] = [Action::Reset, Action::Save, Action::SaveAndRestart];
/// [`ACTIONS`]' actions, in their order.
const LINE_ACTIONS: [Action; 6] = [Action::SaveAndRestart, Action::Save, Action::Auto, Action::ResetPage, Action::Reset, Action::Close];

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
    /// Leonida: the size the picture was shown at when last painted (`shown_size`).
    shown: Option<(u32, u32)>,
    /// Leonida: the mouse: what it is over, the first entry shown when the wheel moved the list, where the parts of
    /// the newest picture stand (the painter's thread writes it), and where that picture stands on the picture.
    hover: Option<Spot>,
    first: Option<usize>,
    layout: Arc<Mutex<Layout>>,
    origin: (i32, i32),
    /// Leonida: the game's picture blurred and darkened behind the open menu (`super::menu_blur`).
    backdrop: super::menu_blur::Backdrop,
    /// The card's name and the play script's arguments as the tests give them (none: this run's, [`Menu::card`]).
    card: Option<(Option<String>, String)>,
    /// The screen's size as the tests give it (none: this run's, [`screen_size`]).
    screen: Option<Option<(u32, u32)>>,
    /// Leonida: the note in [`Menu::note`] that is good news though it says neither "Saved" nor "Reset" (the page
    /// actions' notes, already in this run's language).
    good_note: Option<String>,
    /// Leonida: the Advanced page's settings shown (hidden behind a card until asked for).
    advanced: bool,
    /// Leonida: the preset chosen last ([`PRESETS`]): shown while the key rows still hold its values.
    preset: Option<usize>,
    /// The card's memory and the RAM as the tests give them (none: this run's, [`Menu::pc`]).
    memory: Option<(u64, Option<u64>)>,
}

// SAFETY: as `trainer::Overlay`: free-threaded objects, used under the presenter's lock.
unsafe impl Send for Menu {}

impl Menu {
    pub(super) fn new() -> Menu {
        // Start the key thread now: F1 must be seen while the menu is closed.
        let _ = keys();
        let values: Vec<String> = ITEMS.iter().map(|i| if i.var == FRAMEGEN { framegen_choice(get) } else { get(i.var) }).collect();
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
            shown: None,
            hover: None,
            first: None,
            layout: Arc::new(Mutex::new(Layout::default())),
            origin: (0, 0),
            backdrop: super::menu_blur::Backdrop::default(),
            card: None,
            screen: None,
            good_note: None,
            advanced: false,
            preset: None,
            memory: None,
        }
    }

    /// The card's adapter name (none: not known yet) and the play script's arguments (`LEONIDA_MENU_ARGS`).
    fn card(&self) -> (Option<String>, String) {
        self.card.clone().unwrap_or_else(|| (crate::host::host().and_then(|h| h.adapter_name()).map(|(n, _)| n), get("LEONIDA_MENU_ARGS")))
    }

    /// Leonida: this PC: the card's name, its memory, the RAM and the screen's size ([`Pc`]).
    fn pc(&self) -> Pc {
        let (vram, ram) = self.memory.unwrap_or_else(|| {
            let vram = crate::host::host().and_then(|h| h.adapter_name()).map_or(0, |(_, memory)| memory);
            (vram, super::facts::memory().map(|[total, ..]| total))
        });
        Pc { name: self.card().0.unwrap_or_default(), vram, ram, screen: self.screen.unwrap_or_else(screen_size) }
    }

    /// What this card can run of item `i`'s choices (empty: a row that greys nothing).
    fn avail(&self, i: usize) -> Vec<Avail> {
        self.avail_in(i, &self.values)
    }

    /// [`Menu::avail`] with the rows at `values` (the DLSS version follows the upscale chosen there).
    fn avail_in(&self, i: usize, values: &[String]) -> Vec<Avail> {
        let item = &ITEMS[i];
        if item.var == "LEONIDA_DLSS_PRESET" {
            // DLSS's model counts only with the DLSS upscale: greyed whole otherwise.
            let dlss = value_in(values, "LEONIDA_UPSCALE") == "dlss";
            return if dlss { Vec::new() } else { vec![Avail::Needs(WHY_ONLY_DLSS); item.values.len()] };
        }
        let pick: fn(&str, Option<&str>, &[String]) -> Avail = match item.var {
            FRAMEGEN => framegen_avail,
            "LEONIDA_UPSCALE" => upscale_avail,
            _ => return Vec::new(),
        };
        let (name, args) = self.card();
        let mask = card_mask(&args);
        item.values.iter().map(|(v, _)| pick(v, name.as_deref(), &mask)).collect()
    }

    /// Which of item `i`'s choices are greyed (empty: none).
    fn disabled(&self, i: usize) -> Vec<bool> {
        self.avail(i).iter().map(|a| a.greyed()).collect()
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

    /// The settings of page `page` shown: [`items_of`] without the [`hidden`](Self::hidden) ones; none on the Advanced
    /// page until it is asked for.
    fn page_items(&self, page: Page) -> Vec<usize> {
        if page == Page::Advanced && !self.advanced {
            return Vec::new();
        }
        items_of(page).into_iter().filter(|&i| !self.hidden(i)).collect()
    }

    /// Leonida: the rows of page `page` before its settings: the Quick page's preset; on the Advanced page the card
    /// that shows its settings, then (shown) the Auto and reset cards.
    fn leads(&self, page: Page) -> Vec<Lead> {
        match page {
            Page::Quick => vec![Lead::Preset],
            Page::Advanced if !self.advanced => vec![SHOW_ADVANCED_CARD],
            Page::Advanced => vec![AUTO_CARD, RESET_CARD],
            _ => Vec::new(),
        }
    }

    /// How many [`Menu::leads`] page `page` has.
    fn lead_rows(&self, page: Page) -> usize {
        self.leads(page).len()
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

    /// Settings changed since the start or the last save (a hidden one is not used by it), live ones too.
    fn changed_rows(&self) -> usize {
        (0..ITEMS.len()).filter(|&i| self.values[i] != self.started[i] && !self.hidden(i)).count()
    }

    /// Leonida: the line over the buttons: how many changes, how many of them wait for the next start (none: no change).
    fn pending(&self) -> Option<(String, bool)> {
        let (n, k) = (self.changed_rows(), self.waiting());
        let k_text = k.to_string();
        match n {
            0 => None,
            1 => Some((trf("1 change, {k} at the next start", &[("k", &k_text)]), k > 0)),
            n => Some((trf("{n} changes, {k} at the next start", &[("n", &n.to_string()), ("k", &k_text)]), k > 0)),
        }
    }

    /// Settings changed that wait for the next start (a hidden one is not used by it).
    fn waiting(&self) -> usize {
        ITEMS
            .iter()
            .enumerate()
            .filter(|(i, item)| self.values[*i] != self.started[*i] && !live(item) && !self.hidden(*i))
            .count()
    }

    /// The entries of page `page` as the launcher's look shows them: a group's heading before its first setting,
    /// each setting with its index in [`ITEMS`].
    fn page_entries(&self, page: Page) -> Vec<(Option<usize>, &'static str)> {
        let mut out = Vec::new();
        let mut group = "";
        for i in self.page_items(page) {
            let item = &ITEMS[i];
            if item.group != group {
                group = item.group;
                out.push((None, group));
            }
            out.push((Some(i), ""));
        }
        out
    }

    /// The row of the page shown (its action card, its settings, then [`BUTTONS`]) that entry `entry` of the view is.
    fn row_of_entry(&self, entry: usize) -> Option<usize> {
        let page = PAGES[self.page.min(PAGES.len() - 1)].0;
        let lead = self.lead_rows(page);
        if entry < lead {
            return Some(entry);
        }
        let entries = self.page_entries(page);
        let item = entries.get(entry - lead)?.0?;
        self.page_items(page).iter().position(|&i| i == item).map(|r| r + lead)
    }

    /// The setting at row `row` of page `page` (none: its action card or a button).
    fn item_at(&self, page: Page, row: usize) -> Option<usize> {
        self.page_items(page).get(row.checked_sub(self.lead_rows(page))?).copied()
    }

    /// The menu in the launcher's look, as `leonida_menu::settings` paints it.
    fn view(&self) -> MenuView {
        let page = PAGES[self.page.min(PAGES.len() - 1)].0;
        let pc = self.pc();
        let items = self.page_items(page);
        let leads = self.leads(page);
        let first_item = leads.len();
        let mut entries = Vec::new();
        let mut selected = None;
        let mut detail = None;
        for (row, lead) in leads.iter().enumerate() {
            let picked = self.row == row;
            if picked {
                selected = Some(entries.len());
            }
            match *lead {
                Lead::Preset => {
                    let (card, panel) = self.preset_card(&pc);
                    if picked {
                        detail = Some(panel);
                    }
                    entries.push(Entry::Setting(card));
                }
                Lead::Action(_, label, help, shown) => {
                    if picked {
                        detail = Some(Detail {
                            title: tr(label).to_owned(),
                            text: tr(help).to_owned(),
                            status: vec![(tr("Applied at the next start").to_owned(), Tone::Info)],
                            ..Detail::default()
                        });
                    }
                    entries.push(Entry::Setting(info_card(label, help, shown)));
                }
            }
        }
        for (item, group) in self.page_entries(page) {
            let Some(i) = item else {
                entries.push(Entry::Group(tr(group).to_owned()));
                continue;
            };
            if self.row.checked_sub(first_item).and_then(|r| items.get(r)) == Some(&i) {
                selected = Some(entries.len());
                detail = Some(self.detail_for(i, &pc));
            }
            let mut card = setting_card(&ITEMS[i], &self.values[i], &self.started[i]);
            card.disabled = self.disabled(i);
            entries.push(Entry::Setting(card));
        }
        if page == Page::Interface {
            entries.push(Entry::Group(tr("Keys and buttons").to_owned()));
            for (label, help, keys) in CONTROLS {
                entries.push(Entry::Setting(info_card(label, help, keys)));
            }
        }
        MenuView {
            pages: PAGES.iter().map(|(_, name, _)| tr(name).to_owned()).collect(),
            page: self.page,
            lead: tr(PAGES[self.page.min(PAGES.len() - 1)].2).to_owned(),
            note: (!self.note.is_empty()).then(|| {
                let good = self.note.starts_with("Saved")
                    || self.note.starts_with("Reset")
                    || self.good_note.as_deref() == Some(self.note.as_str());
                (tr(&self.note).to_owned(), good)
            }),
            entries,
            selected,
            buttons: BUTTONS.iter().map(|(t, k)| (tr(t).to_owned(), *k)).collect(),
            button: self.row.checked_sub(first_item + items.len()),
            device: self.device,
            lang: leonida_menu::i18n::current(),
            detail,
            hover: self.hover,
            first: self.first,
            summary: summary(&self.values, &pc),
            pending: self.pending(),
        }
    }

    /// Leonida: the values the rows would have with preset `preset` ([`PRESETS`]) taken now, for this PC `pc`.
    fn preset_values(&self, preset: usize, pc: &Pc) -> Vec<String> {
        let mut values = self.values.clone();
        match preset {
            AUTO => {
                self.auto_values(&mut values, pc);
            }
            PERFORMANCE | BALANCED | QUALITY => self.fixed_preset(&mut values, preset, pc),
            _ => {}
        }
        values
    }

    /// Leonida: the preset the rows stand at now: the one chosen last while the key rows ([`KEY_ROWS`]) still hold its
    /// values, else the first whose values they hold, else [`CUSTOM`] (a key row changed by hand).
    fn preset_now(&self, pc: &Pc) -> usize {
        let keys = |values: &[String]| KEY_ROWS.map(|var| value_in(values, var).to_owned());
        let now = keys(&self.values);
        let holds = |p: usize| keys(&self.preset_values(p, pc)) == now;
        if let Some(p) = self.preset.filter(|&p| p < CUSTOM && holds(p)) {
            return p;
        }
        (AUTO..CUSTOM).find(|&p| holds(p)).unwrap_or(CUSTOM)
    }

    /// Leonida: the preset's card and its detail panel: its choices ([`CUSTOM`] greyed, it is only shown), and what each
    /// preset sets on this PC, the one shown marked.
    fn preset_card(&self, pc: &Pc) -> (Setting, Detail) {
        let now = self.preset_now(pc);
        let values: Vec<String> = PRESETS.iter().map(|p| tr(p).to_owned()).collect();
        let disabled: Vec<bool> = (0..PRESETS.len()).map(|p| p == CUSTOM).collect();
        let started = KEY_ROWS.iter().any(|var| value_in(&self.values, var) != value_in(&self.started, var));
        let card = Setting {
            label: tr("Preset").to_owned(),
            help: tr(PRESET_CARD_HELP).to_owned(),
            values: values.clone(),
            chosen: Some(now),
            shown: tr(PRESETS[now]).to_owned(),
            mark: Mark::Restart,
            changed: started,
            disabled: disabled.clone(),
            impact: Some(Impact::High),
            default: None,
        };
        let mut status: Vec<(String, Tone)> = (AUTO..CUSTOM)
            .map(|p| {
                let line = trf("{preset}: {what}", &[("preset", tr(PRESETS[p])), ("what", &describe(&self.preset_values(p, pc)))]);
                if p == now { (format!("\u{203a} {line}"), Tone::Ok) } else { (line, Tone::Info) }
            })
            .collect();
        status.push((tr("Applied at the next start").to_owned(), if started { Tone::Warn } else { Tone::Info }));
        let detail = Detail {
            title: card.label.clone(),
            text: tr(PRESET_HELP).to_owned(),
            choices: values,
            chosen: Some(now),
            disabled,
            default: None,
            status,
        };
        (card, detail)
    }

    /// Leonida: takes preset `preset` ([`PRESETS`]; [`CUSTOM`] is not one to take): the key rows set as it sets them
    /// (never to a choice this card cannot run), waiting for a save, and a note saying so.
    fn apply_preset(&mut self, preset: usize) {
        if preset >= CUSTOM {
            return;
        }
        let pc = self.pc();
        if preset == AUTO {
            self.auto(&pc.name, pc.vram, pc.ram, pc.screen);
        } else {
            self.values = self.preset_values(preset, &pc);
            self.note = trf("Preset: {preset}. Save to keep it", &[("preset", tr(PRESETS[preset]))]);
            self.good_note = Some(self.note.clone());
        }
        self.preset = Some(preset);
        for var in KEY_ROWS {
            let i = row_of(var);
            if live(&ITEMS[i]) {
                self.apply_live(i);
            }
        }
    }

    /// Leonida: the preset after (`step` 1) or before (-1) the one shown, round the four that can be taken.
    fn step_preset(&mut self, step: isize) {
        let now = self.preset_now(&self.pc());
        let n = CUSTOM as isize;
        let next = if now == CUSTOM { if step > 0 { 0 } else { n - 1 } } else { (now as isize + step).rem_euclid(n) };
        self.apply_preset(next as usize);
    }

    /// Leonida: the fixed presets (the Auto one is [`Menu::auto_values`]), on this PC `pc`, never a choice this card
    /// cannot run ([`Menu::set_if_runs_in`]). From the launcher's Auto pick ([`auto_pick`]) and the memory advice:
    /// - Performance: Series S; DLSS (else FSR 4 on the AMD cards it runs on, else the simple resize) at half the
    ///   output's lines (DLSS Performance, 960x540 of 1920x1080); DLSS 2x frame generation where the Auto pick gives it;
    ///   the console's own output; ray tracing off.
    /// - Balanced: Series S; the same upscaler at Series S's own 2/3 (DLSS Quality, 1280x720); frame generation as
    ///   Performance; the output by the screen as the Auto action picks it ([`auto_output`], Series S's rule, a card of
    ///   14 GB and more counted at the top Series S tier); ray tracing off.
    /// - Quality: Series X where the Auto pick is Series X (14 GB and more, not capped by 16 GB of RAM or a laptop),
    ///   with DLSS Quality (2/3 of 2160 lines); else Balanced's Series S. Frame generation as Performance. Ray tracing
    ///   on from 9 GB on Series S, and on Series X from 20 GB (play-nvidia.ps1 turns frame generation off with ray
    ///   tracing on Series X under 20 GB).
    fn fixed_preset(&self, values: &mut [String], preset: usize, pc: &Pc) {
        let pick = auto_pick(pc.vram, pc.ram, &pc.name);
        let series_s = preset != QUALITY || pick.series_s;
        self.set_if_runs_in(values, CONSOLE, if series_s { "series-s" } else { "series-x" });
        let dlss = pick.dlss && self.set_if_runs_in(values, "LEONIDA_UPSCALE", "dlss");
        if !dlss && !(auto_vendor(&pc.name) == "amd" && self.set_if_runs_in(values, "LEONIDA_UPSCALE", "fsr4")) {
            self.set_if_runs_in(values, "LEONIDA_UPSCALE", if series_s { "stretch" } else { "" });
        }
        let scale = match preset {
            PERFORMANCE => "0.5",
            _ if !series_s && dlss => "0.6667",
            _ => "",
        };
        self.set_if_runs_in(values, "LEONIDA_RENDER_SCALE", scale);
        if !(pick.frame_gen && dlss && self.set_if_runs_in(values, FRAMEGEN, "dlss2")) {
            self.set_if_runs_in(values, FRAMEGEN, "");
        }
        // Performance on Series S: the no-DLSS rule (its own output above 1080 lines); Series X: the screen's.
        let as_console = AutoPick { series_s, tier: pick.tier.min(2), ..pick.clone() };
        let output = auto_output(&as_console, dlss && preset != PERFORMANCE, pc.vram, pc.screen);
        self.set_if_runs_in(values, RESOLUTION, output);
        let rays = preset == QUALITY && if series_s { pick.tier >= 2 } else { pick.tier >= 4 };
        self.set_if_runs_in(values, "LEONIDA_HW_RT", if rays { "1" } else { "" });
    }

    /// Leonida: the values the Auto pick recommends for this PC `pc`, by row (none: a row it does not set).
    fn recommended(&self, pc: &Pc) -> Vec<Option<String>> {
        let mut values = self.values.clone();
        let set = self.auto_values(&mut values, pc).set;
        (0..ITEMS.len()).map(|i| set.contains(&ITEMS[i].var).then(|| values[i].clone())).collect()
    }

    /// Leonida: R (the pad's X): row `i` set to the value recommended for this card, if the Auto pick sets it.
    fn recommend(&mut self, i: usize) {
        let pc = self.pc();
        let Some(value) = self.recommended(&pc).swap_remove(i) else {
            self.note = "No recommendation for this setting".to_owned();
            return;
        };
        if let Some(k) = index_of(&ITEMS[i], &value) {
            self.choose(i, k);
        }
    }

    /// Leonida: D (the pad's Y): row `i` back to its default ([`default_index`]), unless this card cannot run it.
    fn set_default(&mut self, i: usize) {
        self.choose(i, default_index(&ITEMS[i]));
    }

    /// The panel on the right for setting `i`: what it does, its choices, and how it stands this run.
    #[cfg(test)]
    fn detail(&self, i: usize) -> Detail {
        self.detail_for(i, &self.pc())
    }

    /// [`Menu::detail`] on this PC `pc`: with the value recommended for it, and the row's cost in frames a second.
    fn detail_for(&self, i: usize, pc: &Pc) -> Detail {
        let item = &ITEMS[i];
        let card = setting_card(item, &self.values[i], &self.started[i]);
        let shown_now = setting_card(item, &self.started[i], &self.started[i]).shown;
        let avail = self.avail(i);
        let mut lines = avail_lines(&avail, card.chosen);
        if (KEY_ROWS.contains(&item.var) || item.var == "LEONIDA_DLSS_PRESET")
            && let Some(value) = self.recommended(pc).swap_remove(i)
        {
            let name = index_of(item, &value).map_or(value.clone(), |k| tr(item.values[k].1).to_owned());
            let line = trf("Recommended for your card: {value}", &[("value", &name)]);
            lines.push(if value == self.values[i] {
                (format!("\u{203a} {line}"), Tone::Ok)
            } else {
                // Not chosen: the key that sets it, as the hints name it (R, the pad's X).
                let key = if self.device == Device::Pad { "X" } else { "R" };
                (format!("{line} \u{b7} {key}"), Tone::Info)
            });
        }
        if let Some(impact) = item.impact {
            lines.push((tr(impact.text()).to_owned(), Tone::Info));
        }
        lines.extend(status_lines(item, &self.values[i], &self.started[i], &shown_now, &self.card().1, live(item)));
        if item.var == "LEONIDA_DLSS_PRESET" {
            let scale = ITEMS.iter().position(|it| it.var == "LEONIDA_RENDER_SCALE").map(|k| self.values[k].clone()).unwrap_or_default();
            lines.extend(dlss_advice(&pc.name, &scale));
        }
        if item.var == RESOLUTION {
            lines.extend(screen_lines(pc.screen));
        }
        if item.var == "LEONIDA_CARD_BUFFERS_MB" {
            lines.extend(memory_advice(Some(pc.vram)));
        }
        let disabled = avail.iter().map(|a| a.greyed()).collect();
        Detail { title: card.label, text: card.help, choices: card.values, chosen: card.chosen, disabled, default: card.default, status: lines }
    }

    /// A key of the launcher's look while the menu is open.
    fn styled_key(&mut self, vk: u16) {
        let page = PAGES[self.page].0;
        let leads = self.leads(page);
        let items = self.page_items(page);
        // The rows: the page's leads (the preset, action cards), its settings, then the buttons.
        let first_button = leads.len() + items.len();
        let n = first_button + BUTTONS.len();
        let item = self.item_at(page, self.row);
        let button = self.row.checked_sub(first_button);
        match (vk, item, button) {
            (VK_UP, ..) => self.row = (self.row + n - 1) % n,
            (VK_DOWN, ..) => self.row = (self.row + 1) % n,
            (VK_LEFT, Some(i), _) => self.change(i, -1),
            (VK_RIGHT | VK_RETURN, Some(i), _) => self.change(i, 1),
            (RECOMMENDED, Some(i), _) => self.recommend(i),
            (DEFAULT_VALUE, Some(i), _) => self.set_default(i),
            (VK_LEFT, _, Some(b)) => self.row = first_button + (b + BUTTONS.len() - 1) % BUTTONS.len(),
            (VK_RIGHT, _, Some(b)) => self.row = first_button + (b + 1) % BUTTONS.len(),
            (VK_RETURN, _, Some(b)) => self.run(BUTTON_ACTIONS[b]),
            (VK_LEFT | VK_RIGHT | VK_RETURN | RECOMMENDED | DEFAULT_VALUE, None, None) => match (leads.get(self.row), vk) {
                (Some(Lead::Preset), VK_LEFT) => self.step_preset(-1),
                (Some(Lead::Preset), VK_RIGHT | VK_RETURN) => self.step_preset(1),
                // On the preset: R takes Auto (the recommended one), D the key rows' defaults.
                (Some(Lead::Preset), RECOMMENDED) => self.apply_preset(AUTO),
                (Some(Lead::Preset), _) => {
                    for var in KEY_ROWS {
                        self.set_default(row_of(var));
                    }
                }
                (Some(Lead::Action(action, ..)), VK_RETURN) => self.run(*action),
                _ => {}
            },
            (VK_TAB | KEY_E, ..) => self.turn_to((self.page + 1) % PAGES.len()),
            (PREVIOUS_PAGE | KEY_Q, ..) => self.turn_to((self.page + PAGES.len() - 1) % PAGES.len()),
            _ => {}
        }
        // The keys move the picked one: the list follows it again.
        self.first = None;
    }

    /// Shows page `page`, its first line picked.
    fn turn_to(&mut self, page: usize) {
        (self.page, self.row, self.first, self.hover) = (page.min(PAGES.len() - 1), 0, None, None);
    }

    /// Leonida: the mouse at the menu's point (`x`, `y`): what it is over lit, and on a click what is there done:
    /// a tab shows its page, a choice is taken, an arrow steps, a card is picked, a button runs. Whether the menu
    /// changed.
    fn pointed(&mut self, (x, y): (f32, f32), click: bool) -> bool {
        let layout = self.layout.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let hover = leonida_menu::settings::spot(&layout, x, y);
        let mut changed = std::mem::replace(&mut self.hover, hover) != hover;
        if !click {
            return changed;
        }
        let Some(hit) = leonida_menu::settings::hit(&layout, x, y) else { return changed };
        let page = PAGES[self.page].0;
        let leads = self.leads(page);
        let first_button = leads.len() + self.page_items(page).len();
        changed = true;
        match hit {
            Hit::Tab(page) => self.turn_to(page),
            Hit::Button(b) if b < BUTTONS.len() => {
                self.row = first_button + b;
                self.run(BUTTON_ACTIONS[b]);
            }
            Hit::Button(_) => {}
            Hit::Choice { entry, value } => {
                if let Some(row) = self.row_of_entry(entry) {
                    self.row = row;
                    if let Some(i) = self.item_at(page, row) {
                        self.choose(i, value);
                    } else if leads.get(row) == Some(&Lead::Preset) {
                        self.apply_preset(value);
                    }
                }
            }
            Hit::Step { entry, step } => {
                if let Some(row) = self.row_of_entry(entry) {
                    self.row = row;
                    if let Some(i) = self.item_at(page, row) {
                        self.change(i, step);
                    } else if leads.get(row) == Some(&Lead::Preset) {
                        self.step_preset(step);
                    }
                }
            }
            Hit::Entry(entry) => {
                if let Some(row) = self.row_of_entry(entry) {
                    self.row = row;
                    // An action card runs on a click, as a button.
                    if let Some(Lead::Action(action, ..)) = leads.get(row) {
                        self.run(*action);
                    }
                }
            }
        }
        changed
    }

    /// Leonida: the wheel turned `notches` (up: more than 0): the list moves by an entry a notch.
    fn wheel(&mut self, notches: i32) {
        let (first, last, total) = {
            let layout = self.layout.lock().unwrap_or_else(|e| e.into_inner());
            (layout.first, layout.last, self.view().entries.len())
        };
        let first = (first as i64 - i64::from(notches)).clamp(0, total.saturating_sub(1) as i64) as usize;
        // (Past the end: `leonida_menu::settings::window_from` keeps the last card at the bottom.)
        if last >= total && notches < 0 {
            return;
        }
        self.first = Some(first);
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
            Action::ResetPage => self.reset_page(Page::Advanced),
            Action::Auto => {
                let pc = self.pc();
                self.auto(&pc.name, pc.vram, pc.ram, pc.screen);
                self.preset = Some(AUTO);
            }
            Action::ShowAdvanced => {
                self.advanced = true;
                self.row = 0;
            }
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
            // (The dot letters have no apostrophe or percent sign: a character without a picture is left out.)
            out.push(line.chars().filter(|&c| drawn(c)).take(COLUMNS as usize).collect());
        }
        while out.len() < 3 + ROWS {
            out.push(String::new());
        }
        out.push(String::new());
        out.push(if self.note.is_empty() { "* = CHANGED: APPLIES AT THE NEXT START UNLESS LIVE".to_owned() } else { self.note.clone() });
        out
    }

    /// A frame generation choice that needs the DLSS upscale turns it on too (`upscale_for`).
    fn follow(&mut self, i: usize) {
        if ITEMS[i].var != FRAMEGEN {
            return;
        }
        if let Some(upscale) = upscale_for(&self.values[i], dlss_possible())
            && let Some(u) = ITEMS.iter().position(|it| it.var == "LEONIDA_UPSCALE")
        {
            self.values[u] = upscale.to_owned();
        }
    }

    /// Sets item `i` to its value number `value` (a click on a segmented control).
    fn choose(&mut self, i: usize, value: usize) {
        let item = &ITEMS[i];
        let Some((v, _)) = item.values.get(value) else { return };
        // A choice this card cannot run is not taken.
        if self.disabled(i).get(value).copied().unwrap_or(false) {
            return;
        }
        self.values[i] = (*v).to_owned();
        self.follow(i);
        if live(item) {
            self.apply_live(i);
        }
        self.note.clear();
    }

    /// Changes item `i` by `step` (+1 / -1) through its values.
    fn change(&mut self, i: usize, step: isize) {
        let item = &ITEMS[i];
        let n = item.values.len() as isize;
        let now = index_of(item, &self.values[i]).map_or(-1, |x| x as isize);
        // The choices this card cannot run are stepped over (a greyed value kept from before stays until moved).
        let off = self.disabled(i);
        let greyed = |k: isize| off.get(k as usize).copied().unwrap_or(false);
        let mut next = now;
        for _ in 0..n {
            next = if next < 0 { if step > 0 { 0 } else { n - 1 } } else { (next + step).rem_euclid(n) };
            if !greyed(next) {
                break;
            }
        }
        if next < 0 || greyed(next) || next == now {
            return;
        }
        self.values[i] = item.values[next as usize].0.to_owned();
        self.follow(i);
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
            if item.var == FRAMEGEN {
                // One row, three settings: the chosen generator on, the others off.
                for (k, v) in framegen_vars(&self.values[i]) {
                    kept.retain(|(kk, _)| kk != k);
                    kept.push((k.to_owned(), v));
                }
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

    /// Leonida: the settings of page `page` back to their first (default) value: their lines taken out of the settings
    /// file (every other line kept), the menu's values set to that default and kept as this start's, so a later save
    /// does not write them back. Live ones apply at once.
    fn reset_page(&mut self, page: Page) {
        let vars: Vec<&str> = items_of(page).iter().map(|&i| ITEMS[i].var).collect();
        if let Some(path) = std::env::var_os("LEONIDA_MENU_FILE")
            && let Ok(text) = std::fs::read_to_string(&path)
            && let Err(e) = std::fs::write(&path, without_vars(&text, &vars))
        {
            tracing::warn!(error = %e, "settings menu: page not reset");
            self.note = "Could not save the settings file".to_owned();
            return;
        }
        for i in items_of(page) {
            self.values[i] = ITEMS[i].values[0].0.to_owned();
            self.started[i] = self.values[i].clone();
            if live(&ITEMS[i]) {
                self.apply_live(i);
            }
        }
        self.note = "Advanced settings reset. Applies at the next start".to_owned();
        self.good_note = Some(self.note.clone());
    }

    /// Sets the row of `var` among `values` to `value` if the row has it and this card can run it there
    /// (`Menu::avail_in`); whether it did.
    fn set_if_runs_in(&self, values: &mut [String], var: &str, value: &str) -> bool {
        let Some(i) = ITEMS.iter().position(|it| it.var == var) else { return false };
        let Some(k) = index_of(&ITEMS[i], value) else { return false };
        if self.avail_in(i, values).get(k).is_some_and(|a| a.greyed()) {
            return false;
        }
        values[i] = value.to_owned();
        true
    }

    /// Leonida: the launcher's Auto preset ([`auto_pick`]) for this PC `pc` set among `values`: the console, the
    /// upscale, the render resolution and frame generation as the launcher's switches make them in play-nvidia.ps1
    /// (never a choice this card cannot run), the output size by the screen ([`auto_output`]). What it picked and the
    /// rows it set ([`AutoSet`]). Ray tracing is left as it is, as the launcher's Auto leaves it.
    fn auto_values(&self, values: &mut [String], pc: &Pc) -> AutoSet {
        let mut set = Vec::new();
        let mut put = |values: &mut [String], var: &'static str, value: &str| {
            let done = self.set_if_runs_in(values, var, value);
            if done {
                set.push(var);
            }
            done
        };
        let pick = auto_pick(pc.vram, pc.ram, &pc.name);
        let series_s = pick.series_s;
        put(values, CONSOLE, if series_s { "series-s" } else { "series-x" });
        // DLSS as the script turns it on: on Series S, and on Series X with a mode (tier 3 keeps Series X's own
        // upscaler, the launcher passing no -Dlss there). Without it: the AMD cards FSR 4 runs on get it
        // (play-nvidia.ps1's beta rule), Series S otherwise the simple resize, Series X its own upscaler.
        let dlss = pick.dlss && (series_s || !pick.dlss_mode.is_empty()) && put(values, "LEONIDA_UPSCALE", "dlss");
        if !dlss && !(auto_vendor(&pc.name) == "amd" && put(values, "LEONIDA_UPSCALE", "fsr4")) {
            put(values, "LEONIDA_UPSCALE", if series_s { "stretch" } else { "" });
        }
        // -Dlss <mode> (play-nvidia.ps1's $dlssScale): Series S renders its own 2/3 for Quality; -Resolution 540 on
        // the Series S output of 1080 lines is half of them.
        let scale = match (dlss, pick.dlss_mode, pick.resolution) {
            (true, "quality", _) if series_s => "",
            (true, "quality", _) => "0.6667",
            (true, "performance", _) => "0.5",
            (true, "ultra", _) => "0.3333",
            (false, _, "540") if series_s => "0.5",
            _ => "",
        };
        put(values, "LEONIDA_RENDER_SCALE", scale);
        // The DLSS version: 4.0 (K), NVIDIA's model for Quality, for everyone.
        if dlss {
            put(values, "LEONIDA_DLSS_PRESET", "");
        }
        // Frame generation through its one row, so its three settings stay together (`framegen_vars`).
        if !(pick.frame_gen && dlss && put(values, FRAMEGEN, "dlss2")) {
            put(values, FRAMEGEN, "");
        }
        // The output size by the screen ([`auto_output`]).
        let output = auto_output(&pick, dlss, pc.vram, pc.screen);
        put(values, RESOLUTION, output);
        AutoSet { pick, scale, output, set }
    }

    /// Leonida: the launcher's Auto preset ([`Menu::auto_values`]) for the card `name` with `vram` bytes of its own
    /// memory (`""`, 0: not read) on a PC with `ram` bytes of RAM and the screen `screen`, set on the rows, waiting for
    /// a save, and a note saying what was chosen.
    fn auto(&mut self, name: &str, vram: u64, ram: Option<u64>, screen: Option<(u32, u32)>) {
        let pc = Pc { name: name.to_owned(), vram, ram, screen };
        let mut values = self.values.clone();
        let AutoSet { pick, scale, output, .. } = self.auto_values(&mut values, &pc);
        self.values = values;
        let shown = |var: &str| {
            let i = ITEMS.iter().position(|it| it.var == var).expect("a row of the menu");
            index_of(&ITEMS[i], &self.values[i]).map_or("", |k| ITEMS[i].values[k].1)
        };
        let mut what = vec![tr(shown(CONSOLE)).to_owned(), tr(shown("LEONIDA_UPSCALE")).to_owned()];
        if !scale.is_empty() {
            what.push(tr(shown("LEONIDA_RENDER_SCALE")).to_owned());
        }
        // The output: Auto with the size it comes to for this screen, else Native.
        what.push(match (output, screen) {
            ("", Some(screen)) => {
                let size = screen_output_on(screen, vram);
                let gb = (vram + GIB / 2) / GIB;
                let capped = (size != screen_output(screen)).then(|| gb.to_string());
                auto_name(Some(size), capped.as_deref())
            }
            ("", None) => tr("Auto (your screen)").to_owned(),
            _ => tr("Native (console)").to_owned(),
        });
        what.push(trf("frame generation: {choice}", &[("choice", tr(shown(FRAMEGEN)))]));
        let mut card = if vram > 0 { trf("{gb} GB card", &[("gb", &whole_gb(vram))]) } else { tr("card memory not read").to_owned() };
        if let Some(ram) = ram.filter(|&r| r > 0) {
            card.push_str(&format!(", {}", trf("{gb} GB of RAM", &[("gb", &whole_gb(ram))])));
        }
        tracing::info!(?pick, name, vram, ?ram, "settings menu: auto settings");
        self.note = trf("Auto: {what} ({card}). Save to keep it", &[("what", &what.join(", ")), ("card", &card)]);
        self.good_note = Some(self.note.clone());
    }

    /// A frame was presented: the keys pressed since the last one.
    pub(super) fn frame(&mut self) {
        self.mouse_frame();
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

    /// Leonida: the mouse since the last frame, while the menu is open in the launcher's look: where it points, its
    /// clicks and the wheel (`crate::MENU_WHEEL`, from the window procedures).
    fn mouse_frame(&mut self) {
        let wheel = crate::MENU_WHEEL.swap(0, Ordering::Relaxed);
        let (at, clicks) = {
            let mut m = mouse().lock().unwrap_or_else(|e| e.into_inner());
            (m.at, std::mem::take(&mut m.clicks))
        };
        if !Self::open() || !self.styled() || self.painted.is_none() {
            self.hover = None;
            return;
        }
        let (origin, size) = (self.origin, self.size);
        for click in clicks {
            if self.pointed(menu_point(click, origin, size), true) {
                self.changed = true;
            }
        }
        let point = at.map(|at| menu_point(at, origin, size));
        let moved = match point {
            Some(p) => self.pointed(p, false),
            None => std::mem::take(&mut self.hover).is_some(),
        };
        // A notch is 120.
        let notches = wheel / 120;
        if notches != 0 {
            self.wheel(notches);
        }
        if moved || notches != 0 {
            self.changed = true;
        }
    }

    /// Leonida: before the overlays, the game's picture in `back` (a swap chain buffer of `size` and `format` in the
    /// copy-destination state, left in it) blurred and darkened while the menu is open in the launcher's look
    /// (`LEONIDA_MENU_BLUR`, on; `0`: darkened only). Under frame generation this is the real frame: the menu itself
    /// goes on the overlays' layer after it.
    pub(super) fn backdrop(&mut self, host: &Host, list: &HostList, back: &ID3D12Resource, size: (u32, u32), format: DXGI_FORMAT) {
        if !Self::open() || !self.styled() {
            return;
        }
        #[cfg(feature = "diagnostics")]
        let _ours = crate::replay::record::unrecorded();
        self.backdrop.draw(host, list, back, size, format);
    }

    /// Records the copy of the box onto `back` (in the copy-destination state).
    pub(super) fn draw(&mut self, host: &Host, list: &HostList, back: &ID3D12Resource, (width, height): (u32, u32), format: DXGI_FORMAT) {
        if self.failed {
            return;
        }
        // Closed: the frame-rate line in the top left corner, if it is wanted and there is a rate.
        let open = Self::open();
        if self.styled() {
            // (Repainted when the window is shown at another size: the menu's scale follows it, `shown_size`.)
            let shown = leonida_menu::shown::get();
            if (self.size, self.shown) != ((width, height), shown) {
                self.changed = true;
            }
            (self.size, self.shown) = ((width, height), shown);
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
                let laid_out = Arc::clone(&self.layout);
                self.painter.submit(Box::new(move |fonts| {
                    // A window over the game, at most 70 % of its width and 75 % of its height, the same size on
                    // screen whatever the picture's (`shown_size`).
                    let s = leonida_menu::settings::scale_for_shown(width, height, shown);
                    let (canvas, _, layout) = leonida_menu::settings::paint_scaled(&view, s, fonts);
                    *laid_out.lock().unwrap_or_else(|e| e.into_inner()) = layout;
                    leonida_menu::hud::layers(canvas, s)
                }));
            }
            if let Some((version, layers)) = self.painter.latest() {
                let at = leonida_menu::settings::origin(width, height, (layers.width, layers.height));
                self.origin = at;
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


/// The card of `item` set to `value` (`started`: at the start), in this run's language (`leonida_menu::i18n`).
fn setting_card(item: &Item, value: &str, started: &str) -> Setting {
    let chosen = index_of(item, value);
    Setting {
        label: tr(item.label).to_owned(),
        help: if item.var == "LEONIDA_HDR" && super::hdr::state_shown() {
            hdr_help(super::hdr::status())
        } else {
            tr(item.help).to_owned()
        },
        values: item.values.iter().map(|(v, name)| choice_name(item, v, name)).collect(),
        chosen,
        shown: chosen.map_or_else(
            || if value.is_empty() { tr("Default").to_owned() } else { value.to_owned() },
            |i| choice_name(item, item.values[i].0, item.values[i].1),
        ),
        mark: if live(item) { Mark::Live } else { Mark::Restart },
        changed: value != started,
        // What this card cannot run is the menu's to say (`Menu::disabled`).
        disabled: Vec::new(),
        impact: item.impact,
        default: Some(default_index(item)),
    }
}

/// The name of the choice `value` (named `name`) of `item` in this run's language: the Output resolution row's Auto with
/// the size it comes to ([`auto_label`]).
fn choice_name(item: &Item, value: &str, name: &str) -> String {
    if item.var == RESOLUTION && value.is_empty() { auto_label() } else { tr(name).to_owned() }
}

/// Leonida: a card that only tells (an action card, a key of the Interface page): its label, help and what it shows on
/// its right, in this run's language.
fn info_card(label: &str, help: &str, shown: &str) -> Setting {
    Setting {
        label: tr(label).to_owned(),
        help: tr(help).to_owned(),
        values: Vec::new(),
        chosen: None,
        shown: tr(shown).to_owned(),
        mark: Mark::Info,
        changed: false,
        disabled: Vec::new(),
        impact: None,
        default: None,
    }
}

/// The name of the choice `values` hold for `var`, in this run's language (the value itself when the row does not
/// list it).
fn shown_in(values: &[String], var: &str) -> String {
    let item = &ITEMS[row_of(var)];
    let value = value_in(values, var);
    index_of(item, value).map_or_else(|| value.to_owned(), |k| tr(item.values[k].1).to_owned())
}

/// The upscaler's short name: its choice's name without what is in brackets ("FSR 3.1", not "FSR 3.1 (game's own)").
fn upscaler_name(values: &[String]) -> String {
    let name = shown_in(values, "LEONIDA_UPSCALE");
    name.split(" (").next().unwrap_or(&name).to_owned()
}

/// Frame generation's short name: its choice's name without its maker ("DLSS 2x", not "NVIDIA · DLSS 2x").
fn framegen_name(values: &[String]) -> String {
    let name = shown_in(values, FRAMEGEN);
    name.rsplit(" \u{b7} ").next().unwrap_or(&name).to_owned()
}

/// Leonida: the summary strip for the values chosen (saved or not) on this PC `pc`: the scene's size and the output's,
/// the upscaler and its mode, frame generation, and the video memory estimated ([`vram_estimate`]) against the card's,
/// in the Warn tone when it is more.
fn summary(values: &[String], pc: &Pc) -> Vec<(String, Tone)> {
    let size = |(w, h): (u32, u32)| format!("{w}\u{d7}{h}");
    let render = trf("Render {render} \u{2192} output {output}", &[("render", &size(render_size(values))), ("output", &size(output_size(values)))]);
    let upscaler = format!("{} {}", upscaler_name(values), scale_name(scene_scale(values)));
    let fg = trf("FG {choice}", &[("choice", &framegen_name(values))]);
    let used = vram_estimate(values);
    let used_gb = format!("{:.1}", used as f64 / GIB as f64);
    let vram = if pc.vram > 0 {
        let line = trf("VRAM est. {used} / {card} GB", &[("used", &used_gb), ("card", &whole_gb(pc.vram))]);
        (line, if used > pc.vram { Tone::Warn } else { Tone::Info })
    } else {
        (trf("VRAM est. {used} GB", &[("used", &used_gb)]), Tone::Info)
    };
    vec![(render, Tone::Info), (upscaler, Tone::Info), (fg, Tone::Info), vram]
}

/// Leonida: what the key rows ([`KEY_ROWS`]) hold in `values`, in a few words: the console, the upscaler and its mode,
/// frame generation, the output and ray tracing.
fn describe(values: &[String]) -> String {
    let (w, h) = output_size(values);
    [
        shown_in(values, CONSOLE),
        format!("{} {}", upscaler_name(values), scale_name(scene_scale(values))),
        trf("frame generation: {choice}", &[("choice", &framegen_name(values))]),
        format!("{w}x{h}"),
        trf("ray tracing: {choice}", &[("choice", &shown_in(values, "LEONIDA_HW_RT"))]),
    ]
    .join(", ")
}

/// Leonida: the status lines of the detail panel for `item` chosen `value` in the menu, `started` at this start
/// (shown as `shown_now`), the play script's arguments `args` (`LEONIDA_MENU_ARGS`) and whether a change shows at
/// once (`live`): set elsewhere (the menu's choice is not used), changes the picture now or applies at the next
/// start, what runs this run when the menu's choice differs, and for the Advanced page the variable support asks for.
fn status_lines(item: &Item, value: &str, started: &str, shown_now: &str, args: &str, live: bool) -> Vec<(String, Tone)> {
    let mut lines = Vec::new();
    if let Some(source) = set_by(item.var, args) {
        lines.push((trf("Set by {source}: the menu's choice is not used", &[("source", &source)]), Tone::Warn));
    }
    if live {
        lines.push((tr("Changes the picture now").to_owned(), Tone::Ok));
    } else {
        let waiting = value != started;
        lines.push((tr("Applied at the next start").to_owned(), if waiting { Tone::Warn } else { Tone::Info }));
        if waiting {
            lines.push((trf("This run: {value}", &[("value", shown_now)]), Tone::Info));
        }
    }
    if item.page == Page::Advanced {
        lines.push((trf("Variable for support: {name}", &[("name", item.var)]), Tone::Info));
    }
    lines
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
    fn the_window_is_read_in_physical_pixels() {
        // DPI aware, or a screen at 100 %: the client area as it is.
        assert_eq!(shown_physical((1920, 1080), (1920, 1080), (1920, 1080)), Some((1920, 1080)));
        // Not DPI aware on a 3840x2160 screen at 150 %: the 2560x1440 the window is told is 3840x2160.
        assert_eq!(shown_physical((2560, 1440), (2560, 1440), (3840, 2160)), Some((3840, 2160)));
        // A window over part of that screen.
        assert_eq!(shown_physical((1280, 720), (2560, 1440), (3840, 2160)), Some((1920, 1080)));
        // Minimised or nothing read: unknown.
        assert_eq!(shown_physical((0, 0), (1920, 1080), (1920, 1080)), None);
        assert_eq!(shown_physical((1920, 1080), (0, 0), (1920, 1080)), None);
        assert_eq!(shown_physical((1920, 1080), (1920, 1080), (0, 0)), None);
    }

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
        // A card not known: nothing greyed (this PC's own card would grey some upscalers).
        let mut menu = menu_on(None, "");
        let n = ITEMS[0].values.len();
        for _ in 0..n {
            menu.change(0, 1);
        }
        assert_eq!(menu.values[0], ITEMS[0].values[0].0);
        menu.change(0, -1);
        assert_eq!(menu.values[0], ITEMS[0].values[n - 1].0);
    }

    #[test]
    fn every_setting_has_one_page_and_every_page_has_settings() {
        for item in ITEMS {
            assert_eq!(PAGES.iter().filter(|(p, ..)| *p == item.page).count(), 1, "{}", item.var);
        }
        let total: usize = PAGES.iter().map(|(p, ..)| items_of(*p).len()).sum();
        assert_eq!(total, ITEMS.len(), "each setting on exactly one page");
        for (page, name, _) in PAGES {
            assert!(!items_of(page).is_empty(), "{name}");
        }
        // Four pages: the Quick page holds the preset's rows and nothing else, in their order.
        assert_eq!(PAGES.map(|(p, ..)| p), [Page::Quick, Page::Picture, Page::Interface, Page::Advanced]);
        assert_eq!(items_of(Page::Quick).iter().map(|&i| ITEMS[i].var).collect::<Vec<_>>(), KEY_ROWS);
        // The Picture page: DLSS version, sharpness, fill the window, fullscreen, window shape among others.
        for var in ["LEONIDA_DLSS_PRESET", "LEONIDA_SHARPEN", "LEONIDA_PRESENT_SCALE", "LEONIDA_FULLSCREEN", "LEONIDA_ASPECT"] {
            assert_eq!(ITEMS[row_of(var)].page, Page::Picture, "{var}");
        }
        // The Interface page: the old Stats page's rows (the keys are drawn after them).
        for var in ["LEONIDA_FPS_LINE", "LEONIDA_PANEL", "LEONIDA_PANEL_STYLE"] {
            assert_eq!(ITEMS[row_of(var)].page, Page::Interface, "{var}");
        }
        // The variables are told apart: no setting twice.
        for (i, a) in ITEMS.iter().enumerate() {
            assert!(ITEMS[i + 1..].iter().all(|b| b.var != a.var), "{}", a.var);
        }
    }

    #[test]
    fn dlss_frame_generation_takes_the_dlss_upscale_where_it_can_run() {
        assert_eq!(upscale_for("dlss2", true), Some("dlss"));
        assert_eq!(upscale_for("dlss4", true), Some("dlss"));
        assert_eq!(upscale_for("dlss2", false), None, "no RTX card or no DLSS files: nothing changed");
        assert_eq!(upscale_for("fsr3", true), None);
        assert_eq!(upscale_for("smooth", true), None);
        assert_eq!(upscale_for("", true), None);
    }

    #[test]
    fn the_dlss_version_shows_nvidias_advice_for_the_mode_and_the_card() {
        assert_eq!(dlss_advice_line("NVIDIA GeForce RTX 4070 Laptop GPU", "0.6667"), 0);
        assert_eq!(dlss_advice_line("NVIDIA GeForce RTX 4070 Laptop GPU", "1"), 0, "DLAA: K");
        assert_eq!(dlss_advice_line("NVIDIA GeForce RTX 5090", "0.5"), 1);
        assert_eq!(dlss_advice_line("NVIDIA GeForce RTX 5090", "0.3333"), 2);
        assert_eq!(dlss_advice_line("NVIDIA GeForce RTX 3080", "0.5"), 3, "RTX 30: K whatever the mode");
        assert_eq!(dlss_advice_line("", ""), 0);
        let lines = dlss_advice("NVIDIA GeForce RTX 3060", "");
        assert_eq!(lines.iter().filter(|(_, t)| *t == Tone::Ok).count(), 1);
    }

    #[test]
    fn frame_generation_is_one_choice_written_as_three_settings() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|(kk, _)| *kk == k).map_or(String::new(), |(_, v)| (*v).to_owned())
        };
        assert_eq!(framegen_choice(env(&[])), "");
        assert_eq!(framegen_choice(env(&[("LEONIDA_FRAME_GEN", "3"), ("LEONIDA_MENU_SMOOTH_MOTION", "1")])), "dlss3");
        assert_eq!(framegen_choice(env(&[("LEONIDA_FSR_FRAMEGEN", "auto")])), "fsrauto");
        assert_eq!(framegen_choice(env(&[("LEONIDA_MENU_SMOOTH_MOTION", "1")])), "smooth");
        let written = |c: &str| framegen_vars(c).map(|(k, v)| format!("{k}={v}")).join(" ");
        assert_eq!(written("dlss2"), "LEONIDA_FRAME_GEN=2 LEONIDA_FSR_FRAMEGEN= LEONIDA_MENU_SMOOTH_MOTION=0");
        assert_eq!(written("fsr4"), "LEONIDA_FRAME_GEN= LEONIDA_FSR_FRAMEGEN=4 LEONIDA_MENU_SMOOTH_MOTION=0");
        assert_eq!(written("smooth"), "LEONIDA_FRAME_GEN= LEONIDA_FSR_FRAMEGEN= LEONIDA_MENU_SMOOTH_MOTION=1");
        assert_eq!(written(""), "LEONIDA_FRAME_GEN= LEONIDA_FSR_FRAMEGEN= LEONIDA_MENU_SMOOTH_MOTION=0");
        // Every value of the row reads back as itself.
        let row = ITEMS.iter().find(|i| i.var == FRAMEGEN).unwrap();
        for (v, _) in row.values {
            let vars = framegen_vars(v);
            assert_eq!(framegen_choice(|k: &str| vars.iter().find(|(kk, _)| *kk == k).map_or(String::new(), |(_, x)| x.clone())), *v);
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
    fn every_text_of_the_menu_is_translated() {
        use leonida_menu::i18n::known;
        // What has letters to translate (not `2x`, `0.25`, `16:9`).
        let words = |s: &str| s.chars().filter(|c| c.is_alphabetic()).count() > 1;
        let mut texts: Vec<&str> = Vec::new();
        for item in ITEMS {
            texts.push(item.label);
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
        texts.extend(["Keys and buttons", "Default", "1 change waiting", "{n} changes waiting"]);
        // The detail panel's own words (`leonida_menu::settings`, `status_lines`, `set_by`).
        texts.extend([
            "Choices",
            "Changes the picture now",
            "Applied at the next start",
            "This run: {value}",
            "Set by {source}: the menu's choice is not used",
            "the launcher's advanced options (-More)",
            "the launcher's {switch} option",
            "Variable for support: {name}",
            // What this card cannot run (`framegen_avail`, `avail_lines`).
            "Not on this card: {reason}",
            WHY_RTX40,
            WHY_RTX50,
            WHY_RDNA4,
            WHY_MASK_DLSS,
            WHY_MASK_SMOOTH,
            WHY_DLSS,
            WHY_MASK_UPSCALE,
            WHY_FSR4_UPSCALE,
            WHY_ONLY_DLSS,
        ]);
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
            "Advanced settings reset. Applies at the next start",
            "Auto: {what} ({card}). Save to keep it",
            "frame generation: {choice}",
            "{gb} GB card",
            "card memory not read",
            "{gb} GB of RAM",
            // The Output resolution row's screen lines (`screen_lines`).
            "Your screen's size was not read",
            "Your screen: {size}",
            "{size}: your screen's size",
        ]);
        for card in [AUTO_CARD, RESET_CARD, SHOW_ADVANCED_CARD] {
            let Lead::Action(_, label, help, shown) = card else { unreachable!() };
            texts.extend([label, help, shown]);
        }
        // The preset, the summary strip, the line over the buttons, the recommended value and the fps impact.
        texts.extend(PRESETS);
        texts.extend([
            "Preset",
            PRESET_HELP,
            PRESET_CARD_HELP,
            "{preset}: {what}",
            "Preset: {preset}. Save to keep it",
            "Render {render} \u{2192} output {output}",
            "FG {choice}",
            "VRAM est. {used} / {card} GB",
            "VRAM est. {used} GB",
            "ray tracing: {choice}",
            "1 change, {k} at the next start",
            "{n} changes, {k} at the next start",
            "Recommended for your card: {value}",
            "No recommendation for this setting",
            "Quality",
            "Balanced",
            "Performance",
            "Ultra performance",
            "Recommended",
            "default",
        ]);
        texts.extend([Impact::Low, Impact::Medium, Impact::High].map(Impact::text));
        texts.extend(MEMORY_ADVICE);
        // Names that stay as they are in every language.
        const TOKENS: [&str; 4] = ["DLSS", "Series S", "Series X", "Alt+Enter"];
        let missing: Vec<&&str> = texts.iter().filter(|t| words(t) && !TOKENS.contains(t) && !known(t)).collect();
        assert!(missing.is_empty(), "not in leonida_menu's i18n table: {missing:?}");
    }

    #[test]
    fn the_detail_panel_says_when_a_setting_applies_and_who_sets_it() {
        let by_var = |var: &str| ITEMS.iter().find(|i| i.var == var).unwrap();
        let texts = |lines: &[(String, Tone)]| lines.iter().map(|(t, tone)| (t.clone(), *tone)).collect::<Vec<_>>();
        // A restart setting left as it is: applies at the next start, nothing else.
        let upscale = by_var("LEONIDA_UPSCALE");
        assert_eq!(texts(&status_lines(upscale, "dlss", "dlss", "DLSS", "", false)), [(tr("Applied at the next start").to_owned(), Tone::Info)]);
        // Changed: it waits, and this run still has the start's value.
        let lines = status_lines(upscale, "stretch", "dlss", "DLSS", "", false);
        assert_eq!(lines[0], (tr("Applied at the next start").to_owned(), Tone::Warn));
        assert_eq!(lines[1], (trf("This run: {value}", &[("value", "DLSS")]), Tone::Info));
        // Live: changes now, no "this run".
        let cap = by_var("LEONIDA_FPS_CAP");
        assert_eq!(texts(&status_lines(cap, "30", "", "60", "", true)), [(tr("Changes the picture now").to_owned(), Tone::Ok)]);
        // Set by the launcher: -More's table, or a switch that makes it.
        let args = "-Exe 'x.exe' -Build release -Dlss 'quality' -More @{'LEONIDA_FPS_CAP'='30'; 'LEONIDA_THIN'='1'} -MenuRestart";
        assert_eq!(set_by("LEONIDA_FPS_CAP", args).as_deref(), Some(tr("the launcher's advanced options (-More)")));
        assert_eq!(set_by("LEONIDA_RENDER_SCALE", args), Some(trf("the launcher's {switch} option", &[("switch", "-Dlss")])));
        assert_eq!(set_by("LEONIDA_PANEL", args), None, "not in the arguments: the menu's");
        assert_eq!(set_by("LEONIDA_FPS_CAP", ""), None);
        let lines = status_lines(cap, "60", "30", "30", args, true);
        assert_eq!(lines[0].1, Tone::Warn);
        assert!(lines[0].0.contains("-More"), "{lines:?}");
        // The Advanced page names its variable for support.
        let thin = by_var("LEONIDA_THIN");
        let lines = status_lines(thin, "1", "1", "On", "", false);
        assert_eq!(lines.last().unwrap(), &(trf("Variable for support: {name}", &[("name", "LEONIDA_THIN")]), Tone::Info));
        // In the view: the picked setting's panel (the Quick page's first setting, after the preset).
        let mut menu = menu_on(None, "");
        menu.row = 1;
        let detail = menu.view().detail.expect("a setting is picked");
        assert_eq!(detail.title, tr(ITEMS[menu.page_items(PAGES[0].0)[0]].label));
        assert_eq!(detail.chosen, Some(0));
        assert_eq!(detail.default, Some(0), "Series S, the console row's first value, is its default");
        assert!(detail.status.contains(&(tr(Impact::High.text()).to_owned(), Tone::Info)), "{:?}", detail.status);
    }

    #[test]
    fn a_click_picks_and_changes_what_it_is_on() {
        use leonida_menu::style::Rect;
        let mut menu = menu_on(None, "");
        // A layout as the painter would leave it: two tabs, the first setting's card with two choices, one button.
        // (The Quick page: the preset's card is entry 0, the first setting 1; no group heading there.)
        let first = menu.page_items(PAGES[0].0)[0];
        let layout = Layout {
            size: (100, 100),
            tabs: vec![Rect::new(0.0, 0.0, 10.0, 10.0), Rect::new(10.0, 0.0, 10.0, 10.0)],
            cards: vec![(1, Rect::new(0.0, 20.0, 100.0, 20.0))],
            choices: vec![(1, 1, Rect::new(60.0, 25.0, 10.0, 10.0))],
            steps: vec![(1, -1, Rect::new(40.0, 25.0, 10.0, 10.0))],
            buttons: vec![Rect::new(0.0, 0.0, 0.0, 0.0), Rect::new(0.0, 0.0, 0.0, 0.0), Rect::new(0.0, 0.0, 0.0, 0.0)],
            ..Default::default()
        };
        *menu.layout.lock().unwrap() = layout;
        // Hovering lights, a click on a choice takes it.
        assert!(menu.pointed((5.0, 30.0), false));
        assert_eq!(menu.hover, Some(Spot::Entry(1)));
        menu.pointed((65.0, 30.0), true);
        assert_eq!(menu.values[first], ITEMS[first].values[1].0);
        assert_eq!(menu.row, 1);
        // The arrow back steps.
        menu.pointed((45.0, 30.0), true);
        assert_eq!(menu.values[first], ITEMS[first].values[0].0);
        // A tab shows its page.
        menu.pointed((15.0, 5.0), true);
        assert_eq!((menu.page, menu.row), (1, 0));
        // Nothing there: nothing done.
        assert!(!menu.pointed((99.0, 99.0), true));
        // The window's point to the menu's: the menu at (10, 20) on a 200 by 100 picture.
        assert_eq!(menu_point((0.5, 0.5), (10, 20), (200, 100)), (90.0, 30.0));
    }

    #[test]
    fn q_and_e_turn_the_pages() {
        let mut menu = Menu::with_values(ITEMS.iter().map(|i| i.values[0].0.to_owned()).collect());
        menu.styled_key(KEY_E);
        assert_eq!(menu.page, 1);
        menu.styled_key(KEY_Q);
        menu.styled_key(KEY_Q);
        assert_eq!(menu.page, PAGES.len() - 1);
    }

    #[test]
    fn keys_move_through_settings_buttons_and_pages() {
        let mut menu = menu_on(None, "");
        // (The Quick page: the preset, then its settings.)
        let first = menu.page_items(PAGES[0].0);
        menu.styled_key(VK_UP);
        assert_eq!(menu.row, 1 + first.len() + BUTTONS.len() - 1, "up from the top: the last button");
        assert_eq!(menu.view().button, Some(BUTTONS.len() - 1));
        menu.styled_key(VK_LEFT);
        assert_eq!(menu.view().button, Some(BUTTONS.len() - 2), "left and right go between buttons");
        menu.styled_key(VK_DOWN);
        menu.styled_key(VK_DOWN);
        assert_eq!(menu.row, 0, "down from the last button: the preset");
        assert_eq!(menu.view().selected, Some(0));
        menu.styled_key(VK_DOWN);
        let before = menu.values[first[0]].clone();
        menu.styled_key(VK_RIGHT);
        assert_ne!(menu.values[first[0]], before, "right changes the setting picked");
        assert_eq!(menu.view().selected, Some(1), "the first setting, after the preset");
        menu.styled_key(VK_TAB);
        assert_eq!((menu.page, menu.row), (1, 0));
        menu.styled_key(PREVIOUS_PAGE);
        menu.styled_key(PREVIOUS_PAGE);
        assert_eq!(menu.page, PAGES.len() - 1, "pages wrap around");
        assert_eq!(menu.view().pages.len(), PAGES.len());
    }

    #[test]
    fn changes_and_those_waiting_for_a_restart_are_counted_over_the_buttons() {
        let mut menu = menu_on(None, "");
        assert_eq!(menu.waiting(), 0);
        assert_eq!(menu.view().pending, None, "nothing changed: no line");
        let upscale = ITEMS.iter().position(|i| i.var == "LEONIDA_UPSCALE").unwrap();
        menu.values[upscale] = "stretch".into();
        assert_eq!(menu.waiting(), 1);
        assert_eq!(menu.view().pending, Some((trf("1 change, {k} at the next start", &[("k", "1")]), true)));
        // A live row counts as a change, not as one that waits.
        let cap = row_of("LEONIDA_FPS_CAP");
        menu.values[cap] = "30".into();
        assert_eq!(menu.view().pending, Some((trf("{n} changes, {k} at the next start", &[("n", "2"), ("k", "1")]), true)));
        menu.values[upscale] = menu.started[upscale].clone();
        assert_eq!(menu.view().pending, Some((trf("1 change, {k} at the next start", &[("k", "0")]), false)));
    }

    #[test]
    fn the_aspect_ratio_is_a_series_x_choice() {
        let row = |var: &str| ITEMS.iter().position(|i| i.var == var).unwrap();
        // (On the Picture page the row after Fill the window's, the shape left out, is HDR10.)
        let (console, aspect, card) = (row(CONSOLE), row(OUTPUT_ASPECT), row("LEONIDA_HDR"));
        // The values the loader takes (`leonida_loader::output_aspect::for_aspect`); unset: the game's own output.
        let values: Vec<&str> = ITEMS[aspect].values.iter().map(|(v, _)| *v).collect();
        assert_eq!(values, ["", "16:10", "21:9", "32:9", "4:3"]);
        assert_eq!((ITEMS[aspect].page, ITEMS[aspect].group, ITEMS[aspect].live), (Page::Picture, "Window", false));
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
        let present = row("LEONIDA_PRESENT_SCALE");
        menu.at = present;
        menu.step_line(true);
        assert_eq!(menu.at, card);
        menu.step_line(false);
        assert_eq!(menu.at, present);
        let on_page = menu.page_items(Page::Picture);
        menu.page = PAGES.iter().position(|(p, ..)| *p == Page::Picture).unwrap();
        menu.row = menu.lead_rows(Page::Picture) + on_page.iter().position(|&i| i == present).unwrap();
        menu.styled_key(VK_DOWN);
        assert_eq!(menu.item_at(Page::Picture, menu.row), Some(card), "the shape stepped over on Series S");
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
            assert_eq!((item.page, item.group), (Page::Picture, "Brightness"), "{var}");
            let neutral = item.values[index_of(item, "").expect("unset is a value")].1;
            assert!(["Off", "0 (normal)"].contains(&neutral), "{var}");
            let card = setting_card(item, "", "");
            assert_eq!((card.mark, card.shown.as_str()), (Mark::Live, tr(neutral)), "{var}");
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
            let shown = menu.page_items(Page::Picture);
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

    /// A menu with every row at its first value, on the card `name` with the play script's arguments `args` (its
    /// memory, the RAM and the screen not read: the tests' PC is not this one).
    fn menu_on(name: Option<&str>, args: &str) -> Menu {
        let mut menu = Menu::with_values(ITEMS.iter().map(|i| i.values[0].0.to_owned()).collect());
        menu.card = Some((name.map(str::to_owned), args.to_owned()));
        menu.memory = Some((0, None));
        menu.screen = Some(None);
        menu
    }

    fn framegen_row() -> usize {
        ITEMS.iter().position(|i| i.var == FRAMEGEN).unwrap()
    }

    /// The frame generation choices greyed on the card `name` with the play script's arguments `args`.
    fn greyed(name: Option<&str>, args: &str) -> Vec<&'static str> {
        let menu = menu_on(name, args);
        let row = framegen_row();
        ITEMS[row].values.iter().zip(menu.disabled(row)).filter(|(_, off)| *off).map(|((v, _), _)| *v).collect()
    }

    fn upscale_row() -> usize {
        ITEMS.iter().position(|i| i.var == "LEONIDA_UPSCALE").unwrap()
    }

    fn dlss_row() -> usize {
        ITEMS.iter().position(|i| i.var == "LEONIDA_DLSS_PRESET").unwrap()
    }

    /// The upscale choices greyed on the card `name` with the play script's arguments `args`.
    fn upscale_greyed(name: Option<&str>, args: &str) -> Vec<&'static str> {
        let menu = menu_on(name, args);
        let row = upscale_row();
        ITEMS[row].values.iter().zip(menu.disabled(row)).filter(|(_, off)| *off).map(|((v, _), _)| *v).collect()
    }

    #[test]
    fn the_upscale_row_names_each_upscaler_with_the_stored_values_kept() {
        let row = &ITEMS[upscale_row()];
        assert_eq!((row.label, row.group), ("Upscaling", ""), "the Quick page has no heading: its lead says what its rows are");
        assert_eq!(row.values, [("dlss", "DLSS"), ("fsr4", "FSR 4 (AMD)"), ("", "FSR 3.1 (game's own)"), ("stretch", "Simple resize")]);
        let dlss = &ITEMS[dlss_row()];
        assert_eq!(dlss.label, "DLSS version");
        let values: Vec<&str> = dlss.values.iter().map(|(v, _)| *v).collect();
        assert_eq!(values, ["", "K", "M", "L", "J"]);
        // Fill the window: on the Display page, right after the window's shape.
        let shape = ITEMS.iter().position(|i| i.var == "LEONIDA_ASPECT").unwrap();
        assert_eq!((ITEMS[shape + 1].var, ITEMS[shape + 1].page, ITEMS[shape + 1].group), ("LEONIDA_PRESENT_SCALE", Page::Picture, "Window"));
    }

    #[test]
    fn what_each_card_can_run_of_the_upscalers() {
        // NVIDIA RTX: DLSS, not FSR 4.
        assert_eq!(upscale_greyed(Some("NVIDIA GeForce RTX 4070"), ""), ["fsr4"]);
        assert_eq!(upscale_greyed(Some("NVIDIA GeForce RTX 3080"), ""), ["fsr4"]);
        // GTX: neither.
        assert_eq!(upscale_greyed(Some("NVIDIA GeForce GTX 1660 SUPER"), ""), ["dlss", "fsr4"]);
        // AMD RX 6000 and newer: FSR 4, not DLSS.
        assert_eq!(upscale_greyed(Some("AMD Radeon RX 6750 XT"), ""), ["dlss"]);
        assert_eq!(upscale_greyed(Some("AMD Radeon RX 9070 XT"), ""), ["dlss"]);
        assert_eq!(upscale_greyed(Some("AMD Radeon RX 5700 XT"), ""), ["dlss", "fsr4"]);
        // Intel Arc: neither.
        assert_eq!(upscale_greyed(Some("Intel(R) Arc(TM) A770 Graphics"), ""), ["dlss", "fsr4"]);
        // Not known: nothing; the launcher's NoDlss greys DLSS, even on an RTX.
        assert!(upscale_greyed(None, "").is_empty());
        assert_eq!(upscale_greyed(None, "-CardMask 'NoDlss'"), ["dlss"]);
        assert_eq!(upscale_greyed(Some("NVIDIA GeForce RTX 4070"), "-CardMask 'NoDlss'"), ["dlss", "fsr4"]);
        assert!(rtx("NVIDIA RTX A4000") && rtx("Quadro RTX 5000") && !rtx("NVIDIA GeForce GTX 1080") && !rtx("RTXish"));
        // The reasons, each once.
        let gtx = menu_on(Some("NVIDIA GeForce GTX 1660"), "");
        let info = |t: &str| (tr(t).to_owned(), Tone::Info);
        assert_eq!(avail_lines(&gtx.avail(upscale_row()), Some(2)), [info(WHY_DLSS), info(WHY_FSR4_UPSCALE)]);
        // The arrows step over the greyed ones: on an RX 6750 XT from FSR 4 back to Simple resize, past DLSS.
        let mut amd = menu_on(Some("AMD Radeon RX 6750 XT"), "");
        let row = upscale_row();
        amd.values[row] = "fsr4".into();
        amd.change(row, -1);
        assert_eq!(amd.values[row], "stretch");
        amd.choose(row, 0);
        assert_eq!(amd.values[row], "stretch", "DLSS not taken");
    }

    #[test]
    fn the_dlss_version_is_greyed_unless_the_upscale_is_dlss() {
        let (up, dlss) = (upscale_row(), dlss_row());
        let mut menu = menu_on(Some("NVIDIA GeForce RTX 4070"), "");
        assert_eq!(menu.values[up], "dlss");
        assert!(menu.disabled(dlss).is_empty());
        menu.change(dlss, 1);
        assert_eq!(menu.values[dlss], "K");
        for other in ["", "stretch", "fsr4"] {
            menu.values[up] = other.into();
            assert_eq!(menu.disabled(dlss), vec![true; ITEMS[dlss].values.len()], "{other:?}");
        }
        // Greyed whole: the arrows change nothing, a click takes nothing; the kept value stays.
        menu.change(dlss, 1);
        menu.choose(dlss, 2);
        assert_eq!(menu.values[dlss], "K");
        // The reason once, as Info (not "not on this card"), the chosen one too.
        assert_eq!(avail_lines(&menu.avail(dlss), Some(1)), [(tr(WHY_ONLY_DLSS).to_owned(), Tone::Info)]);
        // A DLSS frame generation choice still turns the DLSS upscale on where DLSS can run.
        assert_eq!(upscale_for("dlss2", true), Some("dlss"));
        assert_eq!(upscale_for("fsr4", true), None);
    }

    #[test]
    fn frame_generation_is_grouped_by_maker_with_the_stored_values_kept() {
        let row = &ITEMS[framegen_row()];
        let values: Vec<&str> = row.values.iter().map(|(v, _)| *v).collect();
        assert_eq!(values, ["", "dlss2", "dlss3", "dlss4", "dlss5", "dlss6", "smooth", "fsr3", "fsr4", "fsrauto"]);
        for (v, label) in &row.values[1..] {
            let maker = if v.starts_with("dlss") || *v == "smooth" { "NVIDIA \u{b7} " } else { "AMD \u{b7} " };
            assert!(label.starts_with(maker), "{v}: {label}");
        }
    }

    #[test]
    fn what_each_card_can_run_of_frame_generation() {
        let mask = "-Exe 'x.exe' -CardMask 'NoDlss','NoFrameGen','SmoothMotion' -MenuRestart";
        assert_eq!(card_mask(mask), ["NoDlss", "NoFrameGen", "SmoothMotion"]);
        assert_eq!(card_mask("-CardMask NoFrameGen"), ["NoFrameGen"]);
        assert!(card_mask("-NoDlss -Exe 'x'").is_empty());
        let all_dlss = ["dlss2", "dlss3", "dlss4", "dlss5", "dlss6"];
        // RTX 40: DLSS 2x and Smooth Motion; not 3x and more, not FSR 4.
        assert_eq!(greyed(Some("NVIDIA GeForce RTX 4070 Laptop GPU"), ""), ["dlss3", "dlss4", "dlss5", "dlss6", "fsr4"]);
        // RTX 50: every NVIDIA choice.
        assert_eq!(greyed(Some("NVIDIA GeForce RTX 5090"), ""), ["fsr4"]);
        // RTX 30, GTX: no DLSS frame generation, no Smooth Motion.
        let older = [&all_dlss[..], &["smooth", "fsr4"]].concat();
        assert_eq!(greyed(Some("NVIDIA GeForce RTX 3080"), ""), older);
        assert_eq!(greyed(Some("NVIDIA GeForce GTX 1660 SUPER"), ""), older);
        // AMD: FSR 4 only on RX 9000 (RDNA 4); FSR 3 and auto everywhere.
        assert_eq!(greyed(Some("AMD Radeon RX 6750 XT"), mask), older);
        assert_eq!(greyed(Some("AMD Radeon RX 9070 XT"), mask), [&all_dlss[..], &["smooth"]].concat());
        assert_eq!(greyed(Some("Intel(R) Arc(TM) A770 Graphics"), mask), older);
        // Not known: nothing greyed; with the launcher's mask, what it names.
        assert!(greyed(None, "").is_empty());
        assert_eq!(greyed(None, mask), [&all_dlss[..], &["smooth"]].concat());
        assert_eq!(greyed(None, "-CardMask 'SmoothMotion'"), ["smooth"]);
        assert_eq!(greyed(Some("NVIDIA GeForce RTX 4090"), "-CardMask 'NoFrameGen'"), ["dlss2", "dlss3", "dlss4", "dlss5", "dlss6", "fsr4"]);
        // The names: generations from the number, workstation cards by their architecture.
        assert_eq!(rtx_series("NVIDIA RTX 2000 Ada Generation Laptop GPU"), Some(40));
        assert_eq!(rtx_series("NVIDIA RTX PRO 6000 Blackwell"), Some(50));
        assert_eq!(rtx_series("NVIDIA GeForce GTX 1660"), None);
        assert!(rdna4("AMD Radeon RX 9060 XT") && !rdna4("AMD Radeon RX 7900 XTX") && !rdna4("AMD Radeon 890M"));
        // The rows that grey nothing.
        let sharpen = ITEMS.iter().position(|i| i.var == "LEONIDA_SHARPEN").unwrap();
        assert!(menu_on(Some("NVIDIA GeForce GTX 1660"), "").disabled(sharpen).is_empty());
    }

    #[test]
    fn the_arrows_step_over_greyed_choices_and_a_click_on_one_does_nothing() {
        let row = framegen_row();
        let mut menu = menu_on(Some("NVIDIA GeForce RTX 4070"), "");
        let at = |m: &Menu| m.values[row].clone();
        menu.change(row, 1);
        assert_eq!(at(&menu), "dlss2");
        menu.change(row, 1);
        assert_eq!(at(&menu), "smooth", "3x to 6x stepped over");
        menu.change(row, 1);
        menu.change(row, 1);
        assert_eq!(at(&menu), "fsrauto", "FSR 4 stepped over");
        menu.change(row, 1);
        assert_eq!(at(&menu), "", "round to Off");
        menu.change(row, -1);
        assert_eq!(at(&menu), "fsrauto");
        menu.change(row, -1);
        assert_eq!(at(&menu), "fsr3", "back over FSR 4");
        // A click on a greyed choice: nothing taken, nothing noted.
        menu.note = "Saved. Applies at the next start".into();
        let dlss4 = ITEMS[row].values.iter().position(|(v, _)| *v == "dlss4").unwrap();
        menu.choose(row, dlss4);
        assert_eq!((at(&menu).as_str(), menu.note.as_str()), ("fsr3", "Saved. Applies at the next start"));
        // An enabled one is taken.
        menu.choose(row, 1);
        assert_eq!(at(&menu), "dlss2");
        // A greyed value saved before stays as it is until moved, and shows greyed.
        menu.values[row] = "dlss4".into();
        let view_card = {
            let page = Page::Quick;
            menu.page = PAGES.iter().position(|(p, ..)| *p == page).unwrap();
            menu.view().entries.into_iter().find_map(|e| match e {
                Entry::Setting(s) if s.label == tr("Frame generation") => Some(s),
                _ => None,
            })
        }
        .unwrap();
        assert_eq!(at(&menu), "dlss4");
        assert!(view_card.chosen.is_some_and(|k| view_card.is_disabled(k)));
        menu.change(row, 1);
        assert_eq!(at(&menu), "smooth", "moved: onto the next it can run");
    }

    #[test]
    fn the_detail_panel_says_why_choices_are_greyed_whatever_is_chosen() {
        let row = framegen_row();
        // RTX 4070, Off chosen: why 3x-6x and FSR 4 are greyed, as Info lines, each once.
        let mut menu = menu_on(Some("NVIDIA GeForce RTX 4070"), "");
        menu.page = PAGES.iter().position(|(p, ..)| *p == Page::Picture).unwrap();
        menu.page = PAGES.iter().position(|(p, ..)| *p == Page::Quick).unwrap();
        menu.row = menu.lead_rows(Page::Quick) + menu.page_items(Page::Quick).iter().position(|&i| i == row).unwrap();
        let detail = menu.view().detail.unwrap();
        let info = |t: &str| (tr(t).to_owned(), Tone::Info);
        assert_eq!(detail.status[..2], [info(WHY_RTX50), info(WHY_RDNA4)]);
        assert_eq!(detail.disabled.iter().filter(|d| **d).count(), 5);
        // A greyed value chosen: a Warn line first, its reason not told twice.
        menu.values[row] = "dlss3".into();
        let status = menu.view().detail.unwrap().status;
        assert_eq!(status[0], (trf("Not on this card: {reason}", &[("reason", tr(WHY_RTX50))]), Tone::Warn));
        assert_eq!(status[1], info(WHY_RDNA4));
        // A GTX card under the launcher's mask: the card's reasons (the mask adds none for what it already greys).
        let gtx = menu_on(Some("NVIDIA GeForce GTX 1660"), "-CardMask 'NoFrameGen','SmoothMotion'");
        let lines = avail_lines(&gtx.avail(row), Some(0));
        assert_eq!(lines, [info(WHY_RTX40), info(WHY_RTX50), info(WHY_RDNA4)]);
        // Nothing greyed: no such line.
        let free = menu_on(None, "");
        assert!(avail_lines(&free.avail(row), Some(0)).is_empty());
        assert!(avail_lines(&[], None).is_empty());
    }

    #[test]
    fn the_advanced_page_reset_keeps_the_other_lines_of_the_settings_file() {
        let advanced: Vec<&str> = items_of(Page::Advanced).iter().map(|&i| ITEMS[i].var).collect();
        let file = "# Saved by the F1 menu\r\nLEONIDA_UPSCALE=dlss\r\nLEONIDA_THIN=1\r\nLEONIDA_FPS_CAP=30\r\nLEONIDA_CARD_BUFFERS_MB=512\r\n LEONIDA_RELAY = 1\r\nLEONIDA_MENU_FRAMEGEN=dlss2\r\n";
        assert_eq!(
            without_vars(file, &advanced),
            "# Saved by the F1 menu\r\nLEONIDA_UPSCALE=dlss\r\nLEONIDA_FPS_CAP=30\r\nLEONIDA_MENU_FRAMEGEN=dlss2\r\n"
        );
        assert_eq!(without_vars("", &advanced), "");
        // Through the file the menu names: the page's rows back to their first value, nothing else touched.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("menu.txt");
        std::fs::write(&path, file).unwrap();
        let mut menu = menu_on(None, "");
        let (thin, upscale) = (ITEMS.iter().position(|i| i.var == "LEONIDA_THIN").unwrap(), upscale_row());
        menu.values[thin] = "1".into();
        menu.values[upscale] = "stretch".into();
        // SAFETY: a test's own variable, read back on this thread only.
        unsafe { std::env::set_var("LEONIDA_MENU_FILE", &path) };
        menu.page = PAGES.iter().position(|(p, ..)| *p == Page::Advanced).unwrap();
        // (The page shown, its reset card is the second, after the Auto card.)
        menu.advanced = true;
        menu.row = 1;
        menu.styled_key(VK_RETURN);
        unsafe { std::env::remove_var("LEONIDA_MENU_FILE") };
        assert_eq!(std::fs::read_to_string(&path).unwrap(), without_vars(file, &advanced));
        assert_eq!(menu.values[thin], ITEMS[thin].values[0].0);
        assert_eq!(menu.values[upscale], "stretch", "another page's row stays");
        assert_eq!(menu.note, "Advanced settings reset. Applies at the next start");
        assert!(menu.view().note.is_some_and(|(_, good)| good));
        assert_eq!(menu.waiting(), 1, "the reset rows wait for nothing; the other page's change still does");
    }

    #[test]
    fn the_page_action_cards_come_first_and_keys_and_clicks_reach_them() {
        use leonida_menu::style::Rect;
        let mut menu = menu_on(None, "");
        menu.page = PAGES.iter().position(|(p, ..)| *p == Page::Advanced).unwrap();
        menu.row = 0;
        // Hidden at first: one card that shows the page, no setting, no reset.
        assert!(menu.page_items(Page::Advanced).is_empty());
        let view = menu.view();
        assert_eq!((view.selected, view.entries.len()), (Some(0), 1));
        let Entry::Setting(card) = &view.entries[0] else { panic!("the card first") };
        assert_eq!(card.label, tr("Show advanced settings"));
        menu.styled_key(VK_RETURN);
        assert!(menu.advanced && !menu.page_items(Page::Advanced).is_empty());
        // Shown: the Auto card, then the reset card, then the settings.
        let view = menu.view();
        assert_eq!(view.selected, Some(0));
        let Entry::Setting(card) = &view.entries[1] else { panic!("the reset card second") };
        assert_eq!(card.label, tr("Reset advanced settings"));
        menu.row = 1;
        assert_eq!(menu.view().detail.unwrap().title, tr("Reset advanced settings"));
        // Down: the first setting; up from the first card: the last button.
        menu.styled_key(VK_DOWN);
        assert_eq!(menu.item_at(Page::Advanced, menu.row), Some(menu.page_items(Page::Advanced)[0]));
        assert_eq!(menu.view().selected, Some(3), "after the two cards and the first group's heading");
        menu.row = 0;
        menu.styled_key(VK_UP);
        assert_eq!(menu.view().button, Some(BUTTONS.len() - 1));
        // A click on the reset card runs it.
        menu.turn_to(menu.page);
        menu.row = 3;
        *menu.layout.lock().unwrap() = Layout { size: (100, 100), cards: vec![(1, Rect::new(0.0, 20.0, 100.0, 20.0))], ..Default::default() };
        menu.pointed((5.0, 30.0), true);
        assert_eq!((menu.row, menu.note.as_str()), (1, "Advanced settings reset. Applies at the next start"));
        // The leads of each page: the preset on the Quick page, none on Picture and Interface.
        assert_eq!(menu.leads(Page::Quick), [Lead::Preset]);
        assert!(menu.leads(Page::Picture).is_empty() && menu.leads(Page::Interface).is_empty());
        assert_eq!(menu.leads(Page::Advanced), [AUTO_CARD, RESET_CARD]);
    }

    #[test]
    fn the_memory_advice_marks_the_cards_line() {
        let g = |n: u64| Some(n * GIB);
        assert_eq!(memory_advice_line(g(6)), Some(3));
        assert_eq!(memory_advice_line(g(8)), Some(2));
        assert_eq!(memory_advice_line(g(10)), Some(2));
        assert_eq!(memory_advice_line(g(12)), Some(1));
        assert_eq!(memory_advice_line(g(16)), Some(0));
        assert_eq!(memory_advice_line(g(24)), Some(0));
        // What DXGI reports a little under the size sold: still its line.
        assert_eq!(memory_advice_line(Some(8011 * 1024 * 1024)), Some(2));
        assert_eq!(memory_advice_line(Some(12 * GIB - 300 * 1024 * 1024)), Some(1));
        assert_eq!(memory_advice_line(None), None);
        assert_eq!(memory_advice_line(Some(0)), None);
        let lines = memory_advice(g(8));
        assert_eq!(lines.len(), 4);
        assert_eq!(lines.iter().filter(|(_, t)| *t == Tone::Ok).count(), 1);
        assert_eq!(lines[2], (format!("\u{203a} {}", tr(MEMORY_ADVICE[2])), Tone::Ok));
        assert!(memory_advice(None).iter().all(|(_, t)| *t == Tone::Info), "unknown: nothing marked");
        let row = ITEMS.iter().find(|i| i.var == "LEONIDA_CARD_BUFFERS_MB").unwrap();
        assert!(row.help.ends_with("Default: set by your card's memory."));
        assert_eq!(row.values[0].0, "1536", "the row's values as they were");
    }

    /// The launcher's AutoPresetTests (tests/test_leonida_launcher.py), same inputs and expectations.
    #[test]
    fn auto_pick_matches_the_launchers() {
        let gb = |x: f64| (x * GIB as f64) as u64;
        let pick = |vram: f64, ram: Option<f64>, name: &str| auto_pick(gb(vram), ram.map(gb), name);
        let rtx4070 = "NVIDIA GeForce RTX 4070";
        // test_tier_edges
        for (vram, tier) in [(4.0, 0), (5.49, 0), (5.5, 1), (8.0, 1), (8.99, 1), (9.0, 2), (12.0, 2), (13.99, 2), (14.0, 3), (16.0, 3), (19.99, 3), (20.0, 4), (24.0, 4), (32.0, 4)] {
            assert_eq!(pick(vram, Some(64.0), rtx4070).tier, tier, "{vram}");
        }
        assert_eq!(auto_tier(0), 1);
        // test_picks_by_tier_on_an_rtx_40
        let p = pick(4.0, Some(32.0), "NVIDIA GeForce RTX 4050 Laptop GPU");
        assert_eq!((p.series_s, p.dlss, p.dlss_mode, p.frame_gen), (true, true, "quality", false));
        for (vram, mode) in [(5.5, "quality"), (8.0, "quality"), (9.0, "quality"), (12.0, "quality")] {
            let p = pick(vram, Some(32.0), rtx4070);
            assert_eq!((p.series_s, p.dlss, p.dlss_mode, p.resolution, p.frame_gen), (true, true, mode, "", true), "{vram}");
        }
        let p = pick(16.0, Some(32.0), "NVIDIA GeForce RTX 4060 Ti");
        assert_eq!((p.series_s, p.dlss_mode, p.frame_gen), (false, "quality", true));
        let p = pick(24.0, Some(32.0), "NVIDIA GeForce RTX 4090");
        assert_eq!((p.series_s, p.dlss_mode, p.frame_gen), (false, "quality", true));
        // test_16_gb_of_ram_caps_at_series_s
        for ram in [8.0, 15.8, 16.0, 16.4] {
            let p = pick(24.0, Some(ram), "NVIDIA GeForce RTX 4090");
            assert_eq!((p.tier, p.memory_tier, p.cap, p.series_s, p.dlss_mode), (1, 4, "ram", true, "quality"), "{ram}");
        }
        let p = pick(24.0, Some(31.8), "NVIDIA GeForce RTX 4090");
        assert_eq!((p.tier, p.cap, p.series_s), (4, "", false));
        assert_eq!(pick(16.0, None, rtx4070).tier, 3);
        assert_eq!(pick(4.0, Some(8.0), rtx4070).tier, 0);
        // test_laptop_cards_stay_on_series_s
        let p = pick(16.0, Some(64.0), "NVIDIA GeForce RTX 4090 Laptop GPU");
        assert_eq!((p.tier, p.cap, p.series_s, p.dlss_mode), (2, "laptop", true, "quality"));
        let p = pick(8.0, Some(64.0), "NVIDIA GeForce RTX 4070 Laptop GPU");
        assert_eq!((p.tier, p.cap, p.dlss_mode), (1, "", "quality"));
        let p = pick(16.0, Some(16.0), "NVIDIA GeForce RTX 4090 Laptop GPU");
        assert_eq!((p.tier, p.cap), (1, "ram"));
        // test_amd_and_intel_get_no_dlss_and_no_frame_generation
        for name in ["AMD Radeon RX 6800", "Intel(R) Arc(TM) A770 Graphics", "NVIDIA GeForce GTX 1660 SUPER"] {
            for vram in [4.0, 8.0, 16.0, 24.0] {
                let p = pick(vram, Some(32.0), name);
                assert_eq!((p.dlss, p.dlss_mode, p.frame_gen), (false, "", false), "{name}");
            }
            assert_eq!(pick(4.0, Some(32.0), name).resolution, "540");
            assert!(!pick(16.0, Some(32.0), name).series_s);
        }
        // test_rtx_20_30_keep_their_tier_without_dlss_frame_generation
        let p = pick(24.0, Some(64.0), "NVIDIA GeForce RTX 3090");
        assert_eq!((p.tier, p.series_s, p.dlss_mode, p.frame_gen), (4, false, "quality", false));
        let p = pick(8.0, Some(32.0), "NVIDIA GeForce RTX 2070 SUPER");
        assert_eq!((p.tier, p.dlss, p.dlss_mode, p.frame_gen), (1, true, "quality", false));
        let p = pick(16.0, Some(32.0), "NVIDIA GeForce RTX 3080 Ti");
        assert_eq!((p.tier, p.series_s, p.frame_gen), (3, false, false));
        assert!(pick(16.0, Some(32.0), "NVIDIA RTX A4000").frame_gen);
        assert!(pick(8.0, Some(32.0), "NVIDIA GeForce RTX 5070").frame_gen);
        // test_unknown_card
        let p = auto_pick(0, None, "");
        assert_eq!((p.tier, p.series_s, p.dlss, p.frame_gen), (1, true, true, true));
        let p = auto_pick(0, Some(32 * GIB), "AMD Radeon RX 7900 XTX");
        assert_eq!((p.tier, p.dlss), (1, false));
    }

    #[test]
    fn the_auto_action_sets_the_rows_and_never_a_greyed_choice() {
        let value = |m: &Menu, var: &str| m.values[ITEMS.iter().position(|i| i.var == var).unwrap()].clone();
        let cards: [(&str, u64, &str); 9] = [
            ("NVIDIA GeForce RTX 4070 Laptop GPU", 8, "-CardMask 'NoFrameGen'"),
            ("NVIDIA GeForce RTX 4070", 12, ""),
            ("NVIDIA GeForce RTX 4090", 24, ""),
            ("NVIDIA GeForce RTX 3080", 10, ""),
            ("NVIDIA GeForce GTX 1660 SUPER", 6, ""),
            ("AMD Radeon RX 6750 XT", 12, ""),
            ("AMD Radeon RX 5700 XT", 4, ""),
            ("Intel(R) Arc(TM) A770 Graphics", 16, ""),
            ("", 0, "-CardMask 'NoDlss'"),
        ];
        for (name, vram, args) in cards {
            let mut menu = menu_on((!name.is_empty()).then_some(name), args);
            menu.auto(name, vram * GIB, Some(32 * GIB), None);
            // The rows it sets (the DLSS version row, greyed whole without the DLSS upscale, keeps its value).
            for (i, item) in ITEMS.iter().enumerate().filter(|(_, it)| [CONSOLE, "LEONIDA_UPSCALE", "LEONIDA_RENDER_SCALE", FRAMEGEN].contains(&it.var)) {
                if let Some(k) = index_of(item, &menu.values[i]) {
                    assert!(!menu.disabled(i).get(k).copied().unwrap_or(false), "{name}: {} = {}", item.var, menu.values[i]);
                }
            }
            assert!(menu.note.starts_with(&trf("Auto: {what} ({card}). Save to keep it", &[("what", ""), ("card", "")])[..5]), "{name}: {}", menu.note);
            assert!(menu.view().note.is_some_and(|(_, good)| good), "{name}");
        }
        // An RTX 4070 with 12 GB: Series S, DLSS (its own 2/3), DLSS 2x, waiting for the save.
        let mut menu = menu_on(Some("NVIDIA GeForce RTX 4070"), "");
        menu.values[ITEMS.iter().position(|i| i.var == CONSOLE).unwrap()] = "series-x".into();
        menu.started = menu.values.clone();
        menu.auto("NVIDIA GeForce RTX 4070", 12 * GIB, Some(32 * GIB), None);
        assert_eq!((value(&menu, CONSOLE), value(&menu, "LEONIDA_UPSCALE"), value(&menu, "LEONIDA_RENDER_SCALE"), value(&menu, FRAMEGEN)), ("series-s".into(), "dlss".into(), "".into(), "dlss2".into()));
        assert!(menu.waiting() >= 1);
        assert_eq!(menu.note, trf("Auto: {what} ({card}). Save to keep it", &[("what", &format!("Series S, DLSS, {}, {}", tr("Auto (your screen)"), trf("frame generation: {choice}", &[("choice", tr("NVIDIA \u{b7} DLSS 2x"))]))), ("card", &format!("{}, {}", trf("{gb} GB card", &[("gb", "12")]), trf("{gb} GB of RAM", &[("gb", "32")])))]));
        // 8 GB: DLSS Quality too (Series S's own 2/3) and the DLSS version back on K; the launcher's NoFrameGen mask:
        // frame generation off.
        let mut menu = menu_on(Some("NVIDIA GeForce RTX 4070 Laptop GPU"), "-CardMask 'NoFrameGen'");
        menu.values[ITEMS.iter().position(|i| i.var == "LEONIDA_DLSS_PRESET").unwrap()] = "M".into();
        menu.auto("NVIDIA GeForce RTX 4070 Laptop GPU", 8 * GIB, Some(32 * GIB), None);
        assert_eq!((value(&menu, "LEONIDA_RENDER_SCALE"), value(&menu, FRAMEGEN), value(&menu, "LEONIDA_DLSS_PRESET")), ("".into(), "".into(), "".into()));
        // 24 GB RTX 4090: Series X, DLSS Quality, 2x; an RTX 3090: no frame generation.
        let mut menu = menu_on(Some("NVIDIA GeForce RTX 4090"), "");
        menu.auto("NVIDIA GeForce RTX 4090", 24 * GIB, Some(64 * GIB), None);
        assert_eq!((value(&menu, CONSOLE), value(&menu, "LEONIDA_UPSCALE"), value(&menu, "LEONIDA_RENDER_SCALE"), value(&menu, FRAMEGEN)), ("series-x".into(), "dlss".into(), "0.6667".into(), "dlss2".into()));
        // AMD RX 6750 XT: FSR 4, no frame generation; an RX 5700 XT 4 GB: the simple resize at 540 lines.
        let mut menu = menu_on(Some("AMD Radeon RX 6750 XT"), "");
        menu.auto("AMD Radeon RX 6750 XT", 12 * GIB, Some(32 * GIB), None);
        assert_eq!((value(&menu, CONSOLE), value(&menu, "LEONIDA_UPSCALE"), value(&menu, FRAMEGEN)), ("series-s".into(), "fsr4".into(), "".into()));
        let mut menu = menu_on(Some("AMD Radeon RX 5700 XT"), "");
        menu.auto("AMD Radeon RX 5700 XT", 4 * GIB, Some(32 * GIB), None);
        assert_eq!((value(&menu, "LEONIDA_UPSCALE"), value(&menu, "LEONIDA_RENDER_SCALE")), ("stretch".into(), "0.5".into()));
        // Nothing read, DLSS masked by the launcher: never the greyed DLSS.
        let mut menu = menu_on(None, "-CardMask 'NoDlss'");
        menu.auto("", 0, None, None);
        assert_eq!(value(&menu, "LEONIDA_UPSCALE"), "stretch");
        assert!(menu.note.contains(tr("card memory not read")));
    }

    fn resolution_row() -> usize {
        ITEMS.iter().position(|i| i.var == RESOLUTION).unwrap()
    }

    #[test]
    fn the_ray_tracing_quality_row_is_the_launchers_choice_and_waits_for_a_restart() {
        let row = row_of(RT_QUALITY);
        let item = &ITEMS[row];
        // The loader takes the quality when it places its detour, so not live.
        assert_eq!((item.label, item.page, item.group, item.live), ("Ray tracing quality", Page::Picture, "Ray tracing", false));
        let values: Vec<&str> = item.values.iter().map(|(v, _)| *v).collect();
        // The launcher's choices (tools/leonida_launcher.py RT_QUALITIES), Off unset.
        assert_eq!(values, ["", "auto", "low", "medium", "high", "ultra"]);
        assert_eq!(item.values[default_index(item)], ("", "Off"));
        // Not a row the preset sets: the Quick page's Ray tracing row stays as it was.
        assert!(!KEY_ROWS.contains(&item.var));
        // Changed, it waits for the next start.
        let card = setting_card(item, "medium", "");
        assert_eq!((card.chosen, card.changed), (Some(3), true));
        assert_ne!(card.mark, Mark::Live);
    }

    #[test]
    fn the_output_resolution_row_offers_every_size_greys_none_and_names_the_screen() {
        let row = resolution_row();
        let item = &ITEMS[row];
        assert_eq!((item.label, item.page, item.live), ("Output resolution", Page::Quick, false));
        let values: Vec<&str> = item.values.iter().map(|(v, _)| *v).collect();
        // Auto (the default), Native, then the loader's sizes (`leonida_loader::resolution::SIZES`; leonida-gpu does not
        // depend on it).
        assert_eq!(values, ["", "native", "3840x2160", "3440x1440", "2560x1440", "1920x1080", "1664x936", "1280x720"]);
        // Among the rows the preset sets, before ray tracing.
        assert_eq!(ITEMS[row + 1].var, "LEONIDA_HW_RT");
        // Never greyed, on either console and whatever the upscaler or the card.
        for (console, upscale, card) in [
            ("series-s", "stretch", Some("AMD Radeon RX 5700 XT")),
            ("series-x", "", None),
            ("series-s", "dlss", Some("NVIDIA GeForce RTX 4070")),
        ] {
            let mut menu = menu_on(card, "-CardMask 'NoDlss'");
            menu.values[ITEMS.iter().position(|i| i.var == CONSOLE).unwrap()] = console.into();
            menu.values[upscale_row()] = upscale.into();
            assert!(menu.disabled(row).iter().all(|d| !d), "{console} {upscale}");
        }
        // The screen's size and the choice that is it.
        assert_eq!(screen_choice(Some((1920, 1080))), Some("1920x1080"));
        assert_eq!(screen_choice(Some((2560, 1440))), Some("2560x1440"));
        assert_eq!(screen_choice(Some((3840, 2160))), Some("3840x2160"));
        assert_eq!(screen_choice(Some((3440, 1440))), Some("3440x1440"));
        assert_eq!(screen_choice(Some((5120, 1440))), None);
        assert_eq!(screen_choice(Some((2560, 1600))), None);
        assert_eq!(screen_choice(None), None);
        let mark = |size: &str| (format!("\u{203a} {}", trf("{size}: your screen's size", &[("size", size)])), Tone::Ok);
        let mut menu = menu_on(Some("NVIDIA GeForce RTX 4070"), "");
        menu.screen = Some(Some((3840, 2160)));
        let status = menu.detail(row).status;
        assert!(status.contains(&(trf("Your screen: {size}", &[("size", "3840x2160")]), Tone::Info)), "{status:?}");
        assert!(status.contains(&mark("3840x2160")), "{status:?}");
        menu.screen = Some(Some((5120, 1440)));
        let status = menu.detail(row).status;
        assert!(status.contains(&(trf("Your screen: {size}", &[("size", "5120x1440")]), Tone::Info)), "{status:?}");
        let screen_mark = trf("{size}: your screen's size", &[("size", "")]);
        assert!(!status.iter().any(|(t, _)| t.contains(screen_mark.trim())), "{status:?}");
        menu.screen = Some(None);
        assert!(menu.detail(row).status.contains(&(tr("Your screen's size was not read").to_owned(), Tone::Info)));
    }

    #[test]
    fn auto_output_follows_the_loaders_rule_for_the_screen() {
        // The loader's `resolution::for_screen` cases: the largest size that fits, else 1280x720.
        for (screen, size) in [
            ((3840, 2160), (3840, 2160)),
            ((2560, 1440), (2560, 1440)),
            ((2560, 1600), (2560, 1440)),
            ((3840, 1600), (3440, 1440)),
            ((5120, 1440), (3440, 1440)),
            ((1680, 1050), (1664, 936)),
            ((1366, 768), (1280, 720)),
            ((1024, 768), (1280, 720)),
        ] {
            assert_eq!(screen_output(screen), size, "{screen:?}");
        }
    }

    #[test]
    fn auto_is_capped_at_1440_lines_on_8_gb_and_says_so() {
        let s4k = (3840, 2160);
        assert_eq!(screen_output_on(s4k, 8 * GIB), (2560, 1440));
        assert_eq!(screen_output_on(s4k, 8 * GIB - 200 * (1 << 20)), (2560, 1440));
        assert_eq!(screen_output_on(s4k, 12 * GIB), (3840, 2160));
        assert_eq!(screen_output_on(s4k, 0), (3840, 2160), "memory not read: uncapped");
        assert_eq!(screen_output_on((5120, 2160), 8 * GIB), (3440, 1440));
        assert_eq!(screen_output_on((3840, 2400), 8 * GIB), (2560, 1440));
        assert_eq!(
            auto_name(Some((2560, 1440)), Some("8")),
            trf("Auto (your screen, capped at {size} for {gb} GB)", &[("size", "2560x1440"), ("gb", "8")])
        );
        assert_eq!(auto_name(Some((3840, 2160)), None), trf("Auto (your screen: {size})", &[("size", "3840x2160")]));
        // The Auto action on an 8 GB card and a 4K screen names the cap.
        let mut menu = menu_on(Some("NVIDIA GeForce RTX 4060"), "");
        menu.auto("NVIDIA GeForce RTX 4060", 8 * GIB, Some(32 * GIB), Some(s4k));
        assert!(menu.note.contains("2560x1440"), "{}", menu.note);
    }

    #[test]
    fn auto_picks_the_screen_on_series_x_and_on_series_s_with_dlss_from_the_right_memory() {
        let (s4k, s1440) = (Some((3840, 2160)), Some((2560, 1440)));
        let rtx = |name: &str, gb: u64, screen| auto_output(&auto_pick(gb * GIB, Some(32 * GIB), name), true, gb * GIB, screen);
        // 10 and 12 GB: the top Series S tier, 3840x2160 and 2560x1440 both: Auto, the screen's size.
        assert_eq!(rtx("NVIDIA GeForce RTX 3080", 10, s4k), "");
        assert_eq!(rtx("NVIDIA GeForce RTX 4070", 12, s1440), "");
        // 8 GB: 2560x1440 yes, 3840x2160 never (Native); 6 GB: neither.
        assert_eq!(rtx("NVIDIA GeForce RTX 4060", 8, s1440), "");
        // 8 GB and a 4K screen: auto is capped at 2560x1440, which has room.
        assert_eq!(rtx("NVIDIA GeForce RTX 4060", 8, s4k), "");
        assert_eq!(rtx("NVIDIA GeForce RTX 3060 Laptop GPU", 6, s1440), "native");
        // A 12 GB card on a 16 GB PC: the launcher caps it at tier 1, so no 3840x2160.
        let pick = auto_pick(12 * GIB, Some(16 * GIB), "NVIDIA GeForce RTX 4070");
        assert_eq!((auto_output(&pick, true, 12 * GIB, s4k), auto_output(&pick, true, 12 * GIB, s1440)), ("native", ""));
        // Series S on a 3440x1440 screen (not run here): Native; at or under 1080 lines, or not read: Auto.
        assert_eq!(rtx("NVIDIA GeForce RTX 4070", 12, Some((3440, 1440))), "native");
        assert_eq!(rtx("NVIDIA GeForce RTX 4070", 12, Some((1920, 1080))), "");
        assert_eq!(rtx("NVIDIA GeForce RTX 4070", 12, Some((1366, 768))), "");
        assert_eq!(rtx("NVIDIA GeForce RTX 4070", 12, None), "");
        // Series S without DLSS above 1080 lines: Native.
        let pick = auto_pick(12 * GIB, Some(32 * GIB), "NVIDIA GeForce RTX 4070");
        assert_eq!(auto_output(&pick, false, 12 * GIB, s1440), "native");
        // Series X (the 4090's pick): Auto, never the 3840x2160 drawn for a smaller screen.
        let pick = auto_pick(24 * GIB, Some(64 * GIB), "NVIDIA GeForce RTX 4090");
        assert!(!pick.series_s);
        assert_eq!((auto_output(&pick, true, 24 * GIB, s4k), auto_output(&pick, true, 24 * GIB, s1440)), ("", ""));
        // Through the action: the row set to Auto, a size chosen by hand replaced.
        let mut menu = menu_on(Some("NVIDIA GeForce RTX 4070"), "");
        menu.values[resolution_row()] = "1280x720".into();
        menu.auto("NVIDIA GeForce RTX 4070", 12 * GIB, Some(32 * GIB), s1440);
        assert_eq!(menu.values[resolution_row()], "");
        assert!(menu.note.contains("2560x1440"), "{}", menu.note);
        menu.auto("NVIDIA GeForce RTX 3060 Laptop GPU", 6 * GIB, Some(32 * GIB), s1440);
        assert_eq!(menu.values[resolution_row()], "native");
    }

    /// A menu on the card `name` with `vram_gb` of its own memory, `ram_gb` of RAM and the screen `screen`.
    fn menu_pc(name: &str, vram_gb: u64, ram_gb: u64, screen: Option<(u32, u32)>) -> Menu {
        let mut menu = menu_on(Some(name), "");
        menu.memory = Some((vram_gb * GIB, Some(ram_gb * GIB)));
        menu.screen = Some(screen);
        menu
    }

    /// The key rows' values ([`KEY_ROWS`]): console, upscale, render scale, frame generation, output, ray tracing.
    fn keys_of(menu: &Menu) -> [String; 6] {
        KEY_ROWS.map(|var| value_in(&menu.values, var).to_owned())
    }

    fn strings<const N: usize>(values: [&str; N]) -> [String; N] {
        values.map(str::to_owned)
    }

    #[test]
    fn the_presets_set_the_key_rows_by_the_card() {
        let s1440 = Some((2560, 1440));
        // An RTX 4070 with 12 GB on a 2560x1440 screen.
        let mut menu = menu_pc("NVIDIA GeForce RTX 4070", 12, 32, s1440);
        menu.apply_preset(PERFORMANCE);
        assert_eq!(keys_of(&menu), strings(["series-s", "dlss", "0.5", "dlss2", "native", ""]));
        assert_eq!(menu.preset_now(&menu.pc()), PERFORMANCE);
        assert!(menu.waiting() > 0, "waiting for a save");
        assert_eq!(menu.note, trf("Preset: {preset}. Save to keep it", &[("preset", tr("Performance"))]));
        menu.apply_preset(BALANCED);
        assert_eq!(keys_of(&menu), strings(["series-s", "dlss", "", "dlss2", "", ""]));
        // Quality at 12 GB: Series S still (the Auto pick's Series X starts at 14 GB), ray tracing on from 9 GB.
        menu.apply_preset(QUALITY);
        assert_eq!(keys_of(&menu), strings(["series-s", "dlss", "", "dlss2", "", "1"]));
        // Auto: the Auto action's rows, ray tracing left as it was.
        menu.apply_preset(AUTO);
        assert_eq!(keys_of(&menu), strings(["series-s", "dlss", "", "dlss2", "", "1"]));
        assert_eq!(menu.preset_now(&menu.pc()), AUTO, "the one chosen last wins when two hold the same values");
        // An RTX 4090 with 24 GB: Quality is Series X, DLSS Quality, ray tracing on; an RTX 4080 with 16 GB: no rays on
        // Series X (play-nvidia.ps1 drops frame generation with them under 20 GB).
        let mut big = menu_pc("NVIDIA GeForce RTX 4090", 24, 64, Some((3840, 2160)));
        big.apply_preset(QUALITY);
        assert_eq!(keys_of(&big), strings(["series-x", "dlss", "0.6667", "dlss2", "", "1"]));
        let mut mid = menu_pc("NVIDIA GeForce RTX 4080", 16, 32, Some((3840, 2160)));
        mid.apply_preset(QUALITY);
        assert_eq!(keys_of(&mid), strings(["series-x", "dlss", "0.6667", "dlss2", "", ""]));
        // Balanced on that 4080: Series S at the screen's 3840x2160, Auto (14 GB and more counts as the top Series S
        // tier); Performance there: Native, its own 1920x1080.
        mid.apply_preset(BALANCED);
        assert_eq!(keys_of(&mid), strings(["series-s", "dlss", "", "dlss2", "", ""]));
        mid.apply_preset(PERFORMANCE);
        assert_eq!(keys_of(&mid)[4], "native");
        // An AMD RX 6750 XT: FSR 4, no frame generation; a GTX: the simple resize.
        let mut amd = menu_pc("AMD Radeon RX 6750 XT", 12, 32, None);
        amd.apply_preset(PERFORMANCE);
        assert_eq!(keys_of(&amd), strings(["series-s", "fsr4", "0.5", "", "", ""]));
        let mut gtx = menu_pc("NVIDIA GeForce GTX 1660 SUPER", 6, 16, None);
        gtx.apply_preset(QUALITY);
        assert_eq!(keys_of(&gtx), strings(["series-s", "stretch", "", "", "", ""]));
    }

    #[test]
    fn a_preset_never_takes_a_greyed_choice() {
        let cards: [(&str, u64, &str); 8] = [
            ("NVIDIA GeForce RTX 4070 Laptop GPU", 8, "-CardMask 'NoFrameGen'"),
            ("NVIDIA GeForce RTX 4090", 24, ""),
            ("NVIDIA GeForce RTX 3080", 10, ""),
            ("NVIDIA GeForce GTX 1660 SUPER", 6, ""),
            ("AMD Radeon RX 9070 XT", 16, ""),
            ("AMD Radeon RX 5700 XT", 8, ""),
            ("Intel(R) Arc(TM) A770 Graphics", 16, ""),
            ("", 0, "-CardMask 'NoDlss'"),
        ];
        for (name, vram, args) in cards {
            for preset in AUTO..CUSTOM {
                let mut menu = menu_on((!name.is_empty()).then_some(name), args);
                menu.memory = Some((vram * GIB, Some(32 * GIB)));
                menu.apply_preset(preset);
                for var in KEY_ROWS {
                    let i = row_of(var);
                    if let Some(k) = index_of(&ITEMS[i], &menu.values[i]) {
                        assert!(!menu.disabled(i).get(k).copied().unwrap_or(false), "{name} {}: {var} = {}", PRESETS[preset], menu.values[i]);
                    }
                }
                assert_eq!(menu.preset_now(&menu.pc()), preset, "{name}: {} shown after taking it", PRESETS[preset]);
            }
        }
    }

    #[test]
    fn a_key_row_changed_by_hand_shows_custom_and_custom_is_never_taken() {
        let mut menu = menu_pc("NVIDIA GeForce RTX 4070", 12, 32, None);
        menu.apply_preset(BALANCED);
        let fg = row_of(FRAMEGEN);
        menu.change(fg, -1);
        assert_eq!(menu.preset_now(&menu.pc()), CUSTOM);
        let view = menu.view();
        let Entry::Setting(card) = &view.entries[0] else { panic!("the preset first") };
        assert_eq!((card.chosen, card.shown.as_str(), card.is_disabled(CUSTOM)), (Some(CUSTOM), tr("Custom"), true));
        // Custom is not one to take: a click on it does nothing; the arrows go round the four others.
        let before = menu.values.clone();
        menu.apply_preset(CUSTOM);
        assert_eq!(menu.values, before);
        menu.step_preset(1);
        assert_eq!(menu.preset_now(&menu.pc()), AUTO, "from Custom, right: the first");
        menu.step_preset(-1);
        assert_eq!(menu.preset_now(&menu.pc()), QUALITY, "left from Auto: round to Quality");
        menu.step_preset(1);
        assert_eq!(menu.preset_now(&menu.pc()), AUTO, "right from Quality: round to Auto, past Custom");
        // A row of another page changes nothing of the preset.
        menu.change(row_of("LEONIDA_SHARPEN"), 1);
        assert_eq!(menu.preset_now(&menu.pc()), AUTO);
        // On the Quick page the preset is row 0; Right and Left step it, R takes Auto.
        menu.turn_to(0);
        menu.apply_preset(BALANCED);
        menu.styled_key(VK_RIGHT);
        assert_eq!(menu.preset_now(&menu.pc()), QUALITY);
        menu.styled_key(VK_LEFT);
        assert_eq!(menu.preset_now(&menu.pc()), BALANCED);
        menu.styled_key(RECOMMENDED);
        assert_eq!(menu.preset_now(&menu.pc()), AUTO);
        // The detail panel says what each preset sets here, the one shown marked.
        let detail = menu.view().detail.unwrap();
        assert_eq!(detail.title, tr("Preset"));
        assert_eq!(detail.status.iter().filter(|(_, t)| *t == Tone::Ok).count(), 1);
        assert!(detail.status[0].0.starts_with('\u{203a}'), "{:?}", detail.status);
    }

    #[test]
    fn the_summary_strip_shows_what_the_values_chosen_come_to() {
        let pc = |vram: u64| Pc { name: "NVIDIA GeForce RTX 4070".into(), vram: vram * GIB, ram: None, screen: None };
        let mut values: Vec<String> = ITEMS.iter().map(|i| i.values[0].0.to_owned()).collect();
        let set = |values: &mut Vec<String>, var: &str, value: &str| values[row_of(var)] = value.to_owned();
        // Series S, DLSS, its own output: the title's 2/3.
        set(&mut values, CONSOLE, "series-s");
        set(&mut values, "LEONIDA_UPSCALE", "dlss");
        assert_eq!((render_size(&values), output_size(&values)), ((1280, 720), (1920, 1080)));
        // At 2560x1440 with DLSS on Series S the scene is held to 1280x720: DLSS Performance.
        set(&mut values, RESOLUTION, "2560x1440");
        assert_eq!((render_size(&values), output_size(&values)), ((1280, 720), (2560, 1440)));
        assert_eq!(scale_name(scene_scale(&values)), tr("Performance"));
        // Series X, its own 3840x2160, DLSS Quality.
        set(&mut values, CONSOLE, "series-x");
        set(&mut values, RESOLUTION, "native");
        set(&mut values, "LEONIDA_RENDER_SCALE", "0.6667");
        assert_eq!((render_size(&values), output_size(&values)), ((2560, 1440), (3840, 2160)));
        // 3440x1440 without a scale asked: the whole of it (the title's temporal scale set to 1.0).
        set(&mut values, "LEONIDA_RENDER_SCALE", "");
        set(&mut values, RESOLUTION, "3440x1440");
        assert_eq!(render_size(&values), (3440, 1440));
        // The strip's parts, the video memory against the card's: Info under it, Warn over it.
        set(&mut values, RESOLUTION, "native");
        set(&mut values, FRAMEGEN, "dlss2");
        let parts = summary(&values, &pc(16));
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0].0, trf("Render {render} \u{2192} output {output}", &[("render", "2560\u{d7}1440"), ("output", "3840\u{d7}2160")]));
        assert_eq!(parts[1].0, format!("DLSS {}", tr("Quality")));
        assert_eq!(parts[2].0, trf("FG {choice}", &[("choice", "DLSS 2x")]));
        assert_eq!(parts[3].1, Tone::Info, "{parts:?}");
        set(&mut values, "LEONIDA_HW_RT", "1");
        assert_eq!(summary(&values, &pc(6))[3].1, Tone::Warn, "Series X with rays over a 6 GB card");
        // Not read: no card to compare with.
        let unknown = summary(&values, &Pc::default());
        assert!(unknown[3].0.starts_with(&trf("VRAM est. {used} GB", &[("used", "")])[..4]), "{unknown:?}");
        assert_eq!(unknown[3].1, Tone::Info);
        // The estimate grows with what costs memory.
        let base = vram_estimate(&values);
        set(&mut values, "LEONIDA_HW_RT", "");
        assert!(vram_estimate(&values) < base);
        set(&mut values, CONSOLE, "series-s");
        assert!(vram_estimate(&values) < 6 * GIB, "Series S at 1080 lines with DLSS 2x stays under 6 GB");
        // Every page shows the strip.
        let mut menu = menu_on(None, "");
        for page in 0..PAGES.len() {
            menu.turn_to(page);
            assert_eq!(menu.view().summary.len(), 4, "page {page}");
        }
    }

    #[test]
    fn r_and_d_set_the_recommended_and_the_default_value() {
        let mut menu = menu_pc("NVIDIA GeForce RTX 4070", 12, 32, None);
        let (fg, rays) = (row_of(FRAMEGEN), row_of("LEONIDA_HW_RT"));
        menu.turn_to(0);
        menu.row = menu.lead_rows(Page::Quick) + menu.page_items(Page::Quick).iter().position(|&i| i == fg).unwrap();
        // The detail panel names the recommended value (not the one chosen: not marked, the key that sets it named).
        let line = trf("Recommended for your card: {value}", &[("value", tr("NVIDIA \u{b7} DLSS 2x"))]);
        assert!(menu.view().detail.unwrap().status.contains(&(format!("{line} \u{b7} R"), Tone::Info)));
        menu.device = Device::Pad;
        assert!(menu.view().detail.unwrap().status.contains(&(format!("{line} \u{b7} X"), Tone::Info)), "the pad's X");
        menu.device = Device::Keyboard;
        menu.styled_key(RECOMMENDED);
        assert_eq!(menu.values[fg], "dlss2");
        assert!(menu.view().detail.unwrap().status.contains(&(format!("\u{203a} {line}"), Tone::Ok)), "chosen now: marked");
        menu.styled_key(DEFAULT_VALUE);
        assert_eq!(menu.values[fg], "");
        // Ray tracing: the Auto pick leaves it, so no recommendation; D still sets it back.
        menu.values[rays] = "1".into();
        menu.row += 2;
        assert_eq!(menu.item_at(Page::Quick, menu.row), Some(rays));
        menu.styled_key(RECOMMENDED);
        assert_eq!((menu.values[rays].as_str(), menu.note.as_str()), ("1", "No recommendation for this setting"));
        menu.styled_key(DEFAULT_VALUE);
        assert_eq!(menu.values[rays], "");
        // D on a choice the card cannot run: nothing (the upscale's default, DLSS, on an AMD card).
        let mut amd = menu_pc("AMD Radeon RX 6750 XT", 12, 32, None);
        let up = row_of("LEONIDA_UPSCALE");
        amd.values[up] = "fsr4".into();
        amd.set_default(up);
        assert_eq!(amd.values[up], "fsr4");
        // The pad's X and Y are R and D.
        assert_eq!(settings_pad::held(leonida_menu::input::PAD_X), [RECOMMENDED]);
        assert_eq!(settings_pad::held(leonida_menu::input::PAD_Y), [DEFAULT_VALUE]);
    }

    #[test]
    fn defaults_are_marked_and_impact_badges_shown_where_they_mean_something() {
        // The default: the choice named so, else the first; the diagnostic mode's is Off, the brightness's 0.
        assert_eq!(ITEMS[row_of("LEONIDA_D3D12_DRED")].values[default_index(&ITEMS[row_of("LEONIDA_D3D12_DRED")])].0, "");
        assert_eq!(ITEMS[row_of("LEONIDA_EXPOSURE")].values[default_index(&ITEMS[row_of("LEONIDA_EXPOSURE")])].0, "");
        assert_eq!(default_index(&ITEMS[row_of(RESOLUTION)]), 0);
        assert_eq!(default_index(&ITEMS[row_of("LEONIDA_FPS_LINE")]), 0, "On, the first");
        // The rows the preset sets cost the most; rows that cost nothing have no badge.
        for var in KEY_ROWS {
            assert_eq!(ITEMS[row_of(var)].impact, Some(Impact::High), "{var}");
        }
        for var in ["LEONIDA_FPS_LINE", "LEONIDA_EXPOSURE", "LEONIDA_PRESENT_SCALE", "LEONIDA_ADAPTER"] {
            assert_eq!(ITEMS[row_of(var)].impact, None, "{var}");
        }
        let card = setting_card(&ITEMS[row_of("LEONIDA_SHARPEN")], "0.4", "");
        assert_eq!((card.impact, card.default), (Some(Impact::Low), Some(0)));
        // The cards drawn carry them; the action cards and the keys do not.
        let mut menu = menu_on(None, "");
        menu.turn_to(2);
        let view = menu.view();
        for entry in &view.entries {
            if let Entry::Setting(s) = entry
                && s.mark == Mark::Info
            {
                assert_eq!((s.impact, s.default), (None, None), "{}", s.label);
            }
        }
    }
}
