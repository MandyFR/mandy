//! The title's graphics settings the layer offers the player (the
//! settings file and the menu over the game, `leonida_hle::settings`):
//! where each lies in the title's settings block, its type, the values
//! offered, and when a change reaches the picture.
//!
//! The block (0x6F8 bytes) is the one `frame_settings_mgr_apply` takes
//! and makes current: a profile part at +0x10 and the system part at
//! +0x450, whose graphics part is at +0x460, its advanced graphics part
//! at +0x4E0 and its video part at +0x628. Offsets here are of the
//! block, as read in the title's code.

/// The size of a settings block.
pub const BLOCK_SIZE: usize = 0x6F8;

/// How a field is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One byte, 0 or 1.
    Bool,
    U32,
    I32,
    F32,
}

/// What a strength of neural rendering is of ([`Target::NeuralStrength`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Neural {
    /// All of its change.
    Intensity,
    /// Light and colour.
    Tone,
    /// Surfaces and fine detail.
    Structure,
    Skin,
}

/// Which of the colour filters on the finished picture an option sets
/// ([`Target::Color`], `leonida_gpu::color`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    /// 0 (black and white) to 1.5, 1 unchanged.
    Saturation,
    /// 0.5 to 1.5, 1 unchanged.
    Contrast,
    /// -1 (cool) to 1 (warm), 0 unchanged.
    Warmth,
    /// The tint's hue in degrees.
    TintHue,
    /// 0 (off) to 1.
    TintStrength,
    /// The cinema look's strength, 0 (off) to 1.
    Cine,
    /// The early colour film's strength, 0 (off) to 1.
    TwoStrip,
    /// The local contrast's strength, 0 (off) to 1.
    Clarity,
    /// The fine sharpening's strength, 0 (off) to 1.
    Sharpness,
    /// The shadows' hue in degrees.
    ShadowHue,
    /// The lights' hue in degrees.
    LightHue,
    /// How much of the two hues, 0 (off) to 1.
    Split,
    /// How much of the pink goes out of the greys, 0 (off) to 1.
    NeutralGreys,
    /// The film grain's strength, 0 (off) to 1.
    Grain,
    /// The vignette's strength, 0 (off) to 1.
    Vignette,
}

impl Color {
    /// Whether it is a colour (a hue in degrees) rather than an amount.
    pub const fn is_hue(self) -> bool {
        matches!(self, Color::TintHue | Color::ShadowHue | Color::LightHue)
    }

    /// Whether it is a strength, 0 being off.
    pub const fn is_strength(self) -> bool {
        !self.is_hue() && !matches!(self, Color::Saturation | Color::Contrast | Color::Warmth)
    }
}

/// What an option sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A field of the title's settings block, at this offset.
    Field { at: usize, kind: Kind },
    /// The render size while an upscaler of ours answers the title's, as
    /// a part of the output size (`apps/leonida` `fsr_render_size`).
    UpscalerScale,
    /// The driver's low latency mode (`leonida_gpu::reflex`): 0 off, 1 on,
    /// 2 on with boost.
    Reflex,
    /// The pacer that shows frames slower than the cap at even intervals
    /// (`leonida_gpu::frame::ask_pacer`): 0 off, 1 on.
    FramePacer,
    /// What answers the title's upscaler (`leonida_gpu::dlss`): 0 the
    /// title's own, 1 DLSS, 2 FSR.
    Upscaler,
    /// The upscaled picture's sharpening (`leonida_gpu::sharpen`): 0 off
    /// to 1.
    Sharpening,
    /// DLSS Neural Rendering over DLSS's picture (`leonida_gpu::dlssnr`):
    /// 0 off, 1 on.
    NeuralRendering,
    /// How strongly it changes one part of the picture, 0 to 1.
    NeuralStrength(Neural),
    /// Which of NVIDIA's looks it gives, 0 to 2.
    NeuralStyle,
    /// Passes of its network a frame, 1 to 3 (`leonida_gpu::dlssnr::ask_level`).
    NeuralLevel,
    /// The size its network works at, a part of each side of the output's
    /// (`leonida_gpu::dlssnr::ask_scale`).
    NeuralScale,
    /// Its local contrast's strength, 0 to 1; below 0: that of light and
    /// colour.
    NeuralLocalTone,
    /// Whether it tells people and what stands in front apart by itself: 0
    /// off, 1 on.
    NeuralAutoMask,
    /// DLSS 5: what is bright keeps its brightness.
    NeuralKeepLights,
    /// DLSS 5 stays on when the card's memory is short.
    NeuralForce,
    /// NVIDIA Reflex 2 Frame Warp (`leonida_gpu::framewarp`): 0 off, 1 on.
    FrameWarp,
    /// The most Frame Warp turns a frame, in degrees
    /// (`leonida_gpu::framewarp::ask_reach`).
    FrameWarpReach,
    /// DLSS Ray Reconstruction in place of DLSS Super Resolution
    /// (`leonida_gpu::rr`): 0 off, 1 on.
    RayReconstruction,
    /// AMD FSR Ray Regeneration ahead of FSR, on Radeon RX 9000 cards (`leonida_gpu::regeneration`): 0 off, 1 on.
    RayRegeneration,
    /// The title's reflections given to it as their rays gave them (`leonida_gpu::rr::raw`): 0 off, 1 on.
    RawReflections,
    /// Live exposure brightness offset in EV (`leonida_gpu::planes`): -2.0 to +2.0.
    Exposure,
    /// One of the colour filters on the finished picture
    /// (`leonida_gpu::color`), live; all off by default.
    Color(Color),
    HudPlacement,
    HudScale,
    /// The pictures frame generation makes to each of the title's frames
    /// (`leonida_gpu::dlssfg`): 0 none, 1 to 5.
    FrameGeneration,
    /// What generates them (`leonida_gpu::dlssfg`): 1 DLSS, 2 FSR.
    FrameGenerator,
    /// The levels below the title's choice every streamed texture is asked
    /// for (`leonida_gpu::cardmem` `ask_texture_drop`): 0 to 2.
    TextureDetail,
    /// Opt-in NVAPI CPU-Visible VRAM (CVV) for NVIDIA GPUs with Resizable BAR /
    /// expanded BAR1 (> 256 MiB) when D3D12 `GPU_UPLOAD` is unavailable: 0 off, 1 on.
    NvapiCvv,
    /// The values of [`PS5_PRO`] under the options left at `default`: 0 none
    /// of them, 1 all of them (`leonida_hle::settings`).
    PicturePreset,
    /// The title's first-person view (`leonida_hle::firstperson`): 0 off,
    /// 1 on.
    FirstPerson,
    /// HDR10 output (`leonida_gpu::hdr::ask_hdr`): 0 off, 1 on.
    Hdr,
    /// How bright the interface and the menus are on an HDR10 output, in nits
    /// (`leonida_gpu::hdr::ask_paper_white`).
    HdrPaperWhite,
    /// How wide the first-person view sees (`apps/leonida` `first_person_fov.rs`): degrees across a
    /// 16:9 picture; at default the title's own.
    FirstPersonFov,
    /// The dark corners the title adds while aiming and at speed
    /// (`apps/leonida` `hooks.rs` `no_vignette`): 0 kept, 1 left out.
    /// Asked at each frame.
    NoVignette,
    /// The vignettes the title's effects ask for, with [`Target::NoVignette`] on (`apps/leonida` `dark_edges.rs`):
    /// 0 left out with the others, 1 kept. Applied once, before the title runs.
    EffectVignettes,
    /// The black bars of the title's cutscenes (`apps/leonida` `hooks.rs` `no_letterbox`): 0 kept,
    /// 1 left out. Asked at each frame.
    NoLetterbox,
    /// The ray-traced reflections on the full grid at every quality level, as the title's Ultra has them
    /// (`apps/leonida` `gi_levels.rs`): 0 the level's own, 1 the full grid. Applied at the title's frame reset.
    FullReflections,
    /// The points that flash in reflections bounded by what the pixel had before, ahead of DLSS
    /// (`leonida_gpu::ask_reflection_sparkles`): 0 as they come, 1 bounded.
    ReflectionSparkles,
    /// The title's depth of field (`leonida_shader::emit::postfx`): 0 left out, 1 kept. Applied once, before
    /// the first translation.
    DepthOfField,
    /// Its shimmer of the air in the heat, likewise.
    HeatHaze,
    /// How many people the streets have, a factor on the title's own number (`leonida_hle::population`).
    CrowdDensity,
    /// How many cars, driving and parked, likewise.
    TrafficDensity,
    /// When a performance problem, or what holds the frame rate, is said on the picture
    /// (`leonida_gpu::overlay::advisor`): 0 never, 1 a problem that lasts, 2 at all times.
    PerfAlerts,
    /// Whether the picture says that Windows is almost out of commit (`leonida_gpu` `low_commit.rs`): 0 never, 1 yes.
    MemoryWarning,
    /// Whether the game is silent while another window is in front (`leonida_hle` `quiet.rs`): 0 never, 1 yes.
    QuietBehind,
    /// The title's limit on how fine a texture is loaded while the player drives fast (`apps/leonida`
    /// `stream_speed.rs`): 0 kept, 1 let go while the card has room, 2 let go. Asked for each texture.
    SharpAtSpeed,
    /// The title's bias for its upscaler, which makes its textures as fine as the picture calls for
    /// (`leonida_gpu::ask_texture_sharpness`): 0 left out, 1 softened, 2 whole. Its samplers are made again as it changes.
    TextureSharpness,
    /// The title's anisotropic samplers at 16 to 1 (`leonida_gpu::ask_aniso_16`): 0 its own ratio, 1 16. As
    /// [`Target::TextureSharpness`].
    Anisotropic16,
    /// The trainer menu (`leonida-menu`, F4): 0 off, 1 on. Off, F4 opens
    /// nothing and the menu keeps no key from the title; the Lua mods run
    /// either way.
    Trainer,
    /// The Ultimate Edition's add-on and the Vintage Vice City Pack answered as owned (`leonida_hle` `modules/xstore.rs`): 0 not owned,
    /// 1 owned.
    UltimateEdition,
    /// Display language for the layer's menu, overlay and advisor
    /// (`leonida_core::i18n`): index into `LANGUAGE_TAGS`, or `None` for auto.
    Language,
    /// A size, two u32 fields of the title's settings block: the width at
    /// `width_at`, the height at `height_at`. Its choices' values are
    /// [`size`]'s.
    OutputSize { width_at: usize, height_at: usize },
}

impl Target {
    /// The text of what the layer does with one of its own options left
    /// at default; `None` for a field of the title's, whose default is the
    /// title's value.
    pub const fn layer_default(self) -> Option<&'static str> {
        match self {
            Target::Field { .. } | Target::OutputSize { .. } => None,
            Target::Upscaler => Some("DLSS where the card has it, else FSR"),
            Target::UpscalerScale => Some("quality"),
            Target::Sharpening => Some("off"),
            Target::NeuralRendering => Some("off"),
            Target::NeuralStrength(Neural::Intensity) => Some("1"),
            Target::NeuralStrength(_) => Some("0.5"),
            Target::NeuralStyle => Some("the DLL's own"),
            Target::NeuralLevel => Some("x1"),
            Target::NeuralScale => Some("100%"),
            Target::NeuralLocalTone => Some("auto"),
            Target::NeuralAutoMask | Target::NeuralKeepLights | Target::NeuralForce => Some("off"),
            Target::FrameWarp => Some("off"),
            Target::FrameWarpReach => Some("1.9"),
            Target::RayReconstruction | Target::RayRegeneration | Target::RawReflections => Some("off"),
            Target::Exposure => Some("0.0 EV"),
            Target::Color(Color::Saturation | Color::Contrast) => Some("1.0"),
            Target::Color(Color::Warmth) => Some("0.0"),
            Target::Color(Color::TintHue | Color::LightHue) => Some("orange"),
            Target::Color(Color::ShadowHue) => Some("teal"),
            Target::Color(
                Color::TintStrength
                | Color::Cine
                | Color::TwoStrip
                | Color::Clarity
                | Color::Sharpness
                | Color::Split
                | Color::NeutralGreys
                | Color::Grain
                | Color::Vignette,
            ) => Some("off"),
            Target::HudPlacement => Some("auto"),
            Target::HudScale => Some("100%"),
            Target::Reflex => Some("on"),
            Target::FramePacer => Some("on"),
            Target::FrameGeneration => Some("off"),
            Target::FrameGenerator => Some("DLSS where the card has it, else FSR"),
            Target::TextureDetail => Some("full"),
            Target::NvapiCvv | Target::PicturePreset | Target::Hdr => Some("off"),
            Target::HdrPaperWhite => Some("150"),
            Target::Language => Some("auto"),
            Target::FirstPerson => Some("off"),
            Target::FirstPersonFov => Some("the game's own"),
            Target::NoVignette | Target::EffectVignettes | Target::NoLetterbox => Some("off"),
            Target::FullReflections | Target::ReflectionSparkles => Some("off"),
            Target::DepthOfField | Target::HeatHaze | Target::MemoryWarning => Some("on"),
            Target::PerfAlerts | Target::SharpAtSpeed | Target::QuietBehind => Some("off"),
            Target::CrowdDensity | Target::TrafficDensity => Some("100%"),
            Target::TextureSharpness => Some("full"),
            Target::Anisotropic16 => Some("on"),
            Target::Trainer => Some("off"),
            Target::UltimateEdition => Some("off"),
        }
    }

    /// Whether it sets fields of the title's settings block (else it is one
    /// of the layer's own options).
    pub const fn in_block(self) -> bool {
        match self {
            Target::Field { .. } | Target::OutputSize { .. } => true,
            Target::UpscalerScale
            | Target::Reflex
            | Target::FramePacer
            | Target::Upscaler
            | Target::Sharpening
            | Target::NeuralRendering
            | Target::NeuralStrength(_)
            | Target::NeuralStyle
            | Target::NeuralLevel
            | Target::NeuralScale
            | Target::NeuralLocalTone
            | Target::NeuralAutoMask
            | Target::NeuralKeepLights
            | Target::NeuralForce
            | Target::FrameWarp
            | Target::FrameWarpReach
            | Target::RayReconstruction
            | Target::RayRegeneration
            | Target::RawReflections
            | Target::HudPlacement
            | Target::HudScale
            | Target::Exposure
            | Target::Color(_)
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::NvapiCvv
            | Target::PicturePreset
            | Target::Hdr
            | Target::HdrPaperWhite
            | Target::FirstPerson
            | Target::FirstPersonFov
            | Target::NoVignette
            | Target::EffectVignettes
            | Target::NoLetterbox
            | Target::FullReflections
            | Target::ReflectionSparkles
            | Target::DepthOfField
            | Target::HeatHaze
            | Target::CrowdDensity
            | Target::TrafficDensity
            | Target::PerfAlerts
            | Target::MemoryWarning
            | Target::QuietBehind
            | Target::SharpAtSpeed
            | Target::TextureSharpness
            | Target::Anisotropic16
            | Target::Trainer
            | Target::UltimateEdition
            | Target::Language => false,
        }
    }
}

/// A size as one number, a [`Choice`]'s value for [`Target::OutputSize`]:
/// width x 65536 + height. Both sides are below 65536, so the number is
/// below 2^32 and an f64 holds it exactly; [`size_of`] gives the two back.
pub const fn size(width: u32, height: u32) -> f64 {
    (width as u64 * 65536 + height as u64) as f64
}

/// The width and the height of a number made by [`size`].
pub fn size_of(v: f64) -> (u32, u32) {
    let n = v as u64;
    ((n >> 16) as u32, (n & 0xFFFF) as u32)
}

/// The output sizes in the title's own fixed mode list (all 16:9). Any
/// other size of the `resolution` option is one the title is changed for
/// (`leonida-ultrawide`), or has its interface kept in the middle of
/// ([`CENTRED_SIZES`]).
pub const TITLE_SIZES: [(u32, u32); 5] = [(3840, 2160), (2560, 1440), (1920, 1080), (1664, 936), (1280, 720)];

/// The wide sizes whose whole interface can be kept in the middle, 16:9
/// (`apps/leonida` hooks' `ultrawide_output`).
pub const CENTRED_SIZES: [(u32, u32); 2] = [(5120, 1440), (3440, 1440)];

/// Whether the title lists the size itself ([`TITLE_SIZES`]).
pub fn title_lists(width: u32, height: u32) -> bool {
    TITLE_SIZES.contains(&(width, height))
}

/// The sizes made for the screens of MacBooks, which are 16:10 below their
/// camera. (They are in the list with the feature `mac-sizes` and in a program
/// for macOS alone.)
const MACBOOKS: [(u32, u32); 4] = [(3456, 2160), (3024, 1890), (2304, 1440), (1728, 1080)];

/// Whether a size is one of those: PCs are not offered it.
pub fn for_macs(width: u32, height: u32) -> bool {
    MACBOOKS.contains(&(width, height))
}

/// Whether a size suits a Mac's screen of `screen` pixels: any that is 16:10. The Mac's own
/// is no wider than 16:10, with or without a camera in its upper edge; one
/// beside it is wider, and the other sizes are for that.
pub fn suits_a_macs_own_screen((width, height): (u32, u32), screen: (u32, u32)) -> bool {
    width * 10 == height * 16 && screen.0 * 10 <= screen.1 * 16 && width <= screen.0
}

/// The size for a Mac's own screen of `screen` pixels where none is chosen:
/// the one recommended there (docs/macos.md), else the next one down, which is
/// also the one for a Mac with little memory (`small`). `None`: it is none of
/// a Mac's own, or too small.
pub fn macs_own_size(screen: (u32, u32), small: bool) -> Option<(u32, u32)> {
    [(2304, 1440), (1728, 1080)].into_iter().skip(small.into()).find(|&size| suits_a_macs_own_screen(size, screen))
}

/// The largest of the title's own sizes inside `width` x `height` (the
/// smallest of them when none fits).
pub fn listed_within(width: u32, height: u32) -> (u32, u32) {
    TITLE_SIZES
        .into_iter()
        .filter(|&(w, h)| w <= width && h <= height)
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))
        .unwrap_or((1280, 720))
}

/// The most pixels the automatic output size gives the Series S console:
/// 1920x1080's, the console's own output. The Series S profile is the one for
/// small cards, where a larger output costs frames (a 4K output gives 2 to 12
/// frames a second, `recommend.rs`, four player reports); an explicit
/// `resolution` (the launcher's or F1's) is not held to it.
pub const SERIES_S_AUTO_PIXELS: u64 = 1920 * 1080;

/// The output size `resolution` left at `default` takes on a `monitor` of
/// that many pixels: the monitor's own size when it is one of
/// [`TITLE_SIZES`] or [`CENTRED_SIZES`], else the largest of them (by its
/// pixels, then its width) that fits inside the monitor along both axes and
/// has at most `max_pixels`, shown with bars around it.
/// `None` when no such size fits (a monitor below 1280x720): the title's
/// own size, as before. A wide monitor is asked of
/// `leonida_ultrawide::automatic` first.
pub fn auto_output_size(monitor: (u32, u32), max_pixels: Option<u64>) -> Option<(u32, u32)> {
    let (mw, mh) = monitor;
    let pixels = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
    TITLE_SIZES
        .into_iter()
        .chain(CENTRED_SIZES)
        .filter(|&(w, h)| w <= mw && h <= mh)
        .filter(|&s| max_pixels.is_none_or(|m| pixels(s) <= m))
        .max_by_key(|&s| (pixels(s), s.0))
}

/// When a changed value reaches the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// While it runs: the title does not list the field among those
    /// whose change needs a restart (`frame_settings_needs_restart_cmp`),
    /// and the change goes the way the title's own changes go (its
    /// settings manager's set, then its commit at the manager's update).
    Now,
    /// While it runs, by the title's frame reset: the title lists the
    /// field among those whose change it keeps apart
    /// (`frame_settings_needs_restart_cmp`). Its settings manager's set
    /// puts such a change into its restart-pending block and asks for a
    /// frame reset; at the next frame boundary the render thread commits
    /// the block, gives the alias pool back, runs the 48 callbacks that
    /// make the targets, pools and passes again from the current
    /// settings, and builds the pool anew (the frame reset).
    /// The change goes to the same set as one that takes
    /// effect at once.
    Reset,
    /// At the next start, for the reason given: the field's only reader
    /// runs once.
    Start(&'static str),
}

/// The page of the menu and the section of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Fields whose effect was read in the title's code, and the layer's
    /// own option.
    Picture,
    /// Fields the title reads whose effect on this host is not known.
    Untested,
}

/// One value offered: its text in the file and the menu, and the number
/// stored (as the field's kind; for one of the layer's own options, as its
/// [`Target`] says).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub text: &'static str,
    pub value: f64,
}

/// One option of the file and the menu.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// The file's key (ours, not the title's).
    pub key: &'static str,
    pub page: Page,
    pub label: &'static str,
    /// What it does, in one line.
    pub about: &'static str,
    pub target: Target,
    pub choices: &'static [Choice],
    pub when: When,
    /// An environment variable that sets the same thing and wins over
    /// the file.
    pub env: Option<&'static str>,
}

impl Setting {
    /// Whether the launcher gives the option at the launch, by its environment variable, instead of writing it
    /// into `settings.ini`: the output size, when it has a variable.
    pub const fn at_launch(&self) -> bool {
        matches!(self.target, Target::OutputSize { .. }) && self.env.is_some()
    }
}

const fn c(text: &'static str, value: f64) -> Choice {
    Choice { text, value }
}

macro_rules! numbers {
    ($($number:literal),+ $(,)?) => {
        &[$(c(stringify!($number), $number as f64)),+]
    };
}

const SWITCH: &[Choice] = &[c("off", 0.0), c("on", 1.0)];
/// How many people or cars the streets have, of the title's own number.
const DENSITY_SCALE: &[Choice] = &[
    c("0%", 0.0),
    c("10%", 0.10),
    c("25%", 0.25),
    c("40%", 0.40),
    c("50%", 0.50),
    c("65%", 0.65),
    c("75%", 0.75),
    c("85%", 0.85),
    c("100%", 1.0),
    c("125%", 1.25),
    c("150%", 1.50),
];
/// The nits the title's HDR highlights are offered at.
const HDR_PEAKS: &[Choice] = numbers![
    400, 500, 600, 700, 800, 900, 1000, 1100, 1200, 1300, 1400, 1500, 1600, 1700, 1800, 1900, 2000,
    2500, 3000, 4000,
];
/// The title's 0 to 100 HDR sliders, in steps of 5.
const HDR_LEVELS: &[Choice] = numbers![
    0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95, 100,
];
/// Nits for the interface's white on an HDR10 output (BT.2408 puts it at 203).
const HDR_PAPER_WHITES: &[Choice] = numbers![80, 100, 120, 150, 180, 203, 250, 300, 400, 500];
const TEXTURE_SHARPNESS: &[Choice] = &[c("off", 0.0), c("soft", 1.0), c("full", 2.0)];
/// The colour filters' contrast.
const COLOR_SCALE: &[Choice] = &[
    c("0.5", 0.5),
    c("0.6", 0.6),
    c("0.7", 0.7),
    c("0.8", 0.8),
    c("0.9", 0.9),
    c("1.0", 1.0),
    c("1.1", 1.1),
    c("1.2", 1.2),
    c("1.3", 1.3),
    c("1.4", 1.4),
    c("1.5", 1.5),
];
/// The saturation: [`COLOR_SCALE`], and down to black and white.
const SATURATION: &[Choice] = &[
    c("0", 0.0),
    c("0.1", 0.1),
    c("0.2", 0.2),
    c("0.3", 0.3),
    c("0.4", 0.4),
    c("0.5", 0.5),
    c("0.6", 0.6),
    c("0.7", 0.7),
    c("0.8", 0.8),
    c("0.9", 0.9),
    c("1.0", 1.0),
    c("1.1", 1.1),
    c("1.2", 1.2),
    c("1.3", 1.3),
    c("1.4", 1.4),
    c("1.5", 1.5),
];
/// The strengths the finishing filters are offered at.
const STRENGTH: &[Choice] = &[
    c("off", 0.0),
    c("0.1", 0.1),
    c("0.2", 0.2),
    c("0.3", 0.3),
    c("0.4", 0.4),
    c("0.5", 0.5),
    c("0.6", 0.6),
    c("0.7", 0.7),
    c("0.8", 0.8),
    c("0.9", 0.9),
    c("1", 1.0),
];
/// The tint colours, by their hue in degrees.
pub const TINT_COLOURS: &[Choice] = &[
    c("red", 0.0),
    c("orange", 30.0),
    c("gold", 50.0),
    c("green", 120.0),
    c("teal", 180.0),
    c("blue", 215.0),
    c("violet", 275.0),
    c("rose", 330.0),
];
/// A ready-made look of the finished picture: a name for a set of the colour
/// options' values, which are then the player's to change. An option it does
/// not name is at its default. The brightness (`exposure`) is none of them:
/// it is set for the player's screen.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    /// What its texts are kept under (`look.style.<key>.label`).
    pub key: &'static str,
    /// Options of [`SETTINGS`] by their keys, and their values' texts.
    pub values: &'static [(&'static str, &'static str)],
}

/// The looks offered, in the menu's order.
pub const LOOKS: &[Look] = &[
    Look {
        key: "clean",
        values: &[("color_saturation", "1.1"), ("color_clarity", "0.4"), ("color_sharpness", "0.3")],
    },
    Look {
        key: "early_cinema",
        values: &[
            ("color_two_strip", "0.8"),
            ("color_cine", "0.25"),
            ("color_saturation", "1.3"),
            ("color_contrast", "1.1"),
            ("color_tint", "gold"),
            ("color_tint_strength", "0.1"),
        ],
    },
    Look {
        key: "golden_film",
        values: &[
            ("color_cine", "0.25"),
            ("color_warmth", "+0.8"),
            ("color_contrast", "1.1"),
            ("color_light_tint", "gold"),
            ("color_split", "0.3"),
            ("color_grain", "0.3"),
        ],
    },
    Look {
        key: "eighties_sun",
        values: &[
            ("color_saturation", "0.9"),
            ("color_contrast", "0.8"),
            ("color_warmth", "+0.6"),
            ("color_shadow_tint", "rose"),
            ("color_light_tint", "gold"),
            ("color_split", "0.4"),
            ("color_grain", "0.3"),
        ],
    },
    Look {
        key: "neon",
        values: &[
            ("color_cine", "0.5"),
            ("color_saturation", "1.3"),
            ("color_contrast", "1.1"),
            ("color_shadow_tint", "blue"),
            ("color_light_tint", "rose"),
            ("color_split", "0.3"),
            ("color_neutral_greys", "0.5"),
            ("color_clarity", "0.3"),
        ],
    },
    Look {
        key: "cold_night",
        values: &[
            ("color_saturation", "0.7"),
            ("color_contrast", "1.2"),
            ("color_warmth", "-0.8"),
            ("color_shadow_tint", "blue"),
            ("color_light_tint", "teal"),
            ("color_split", "0.4"),
            ("color_vignette", "0.2"),
        ],
    },
    Look {
        key: "black_and_white",
        values: &[
            ("color_saturation", "0"),
            ("color_contrast", "1.2"),
            ("color_clarity", "0.3"),
            ("color_grain", "0.4"),
        ],
    },
];

/// The strengths neural rendering is offered at.
const NEURAL_STRENGTH: &[Choice] = &[c("0", 0.0), c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0)];
/// [`NEURAL_STRENGTH`], and following another one.
const NEURAL_STRENGTH_OR_AUTO: &[Choice] =
    &[c("auto", -1.0), c("0", 0.0), c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0)];
/// The title's quality levels (its enum table 0x146D70D18 also has
/// Custom 4 and Special 5, which are not offered).
const QUALITY: &[Choice] = &[c("low", 0.0), c("medium", 1.0), c("high", 2.0), c("ultra", 3.0)];

const fn field(at: usize, kind: Kind) -> Target {
    Target::Field { at, kind }
}

/// Why three switches of the shadows wait for the next start: the pass that draws with them reads a texture made only at the
/// start and at a frame reset, which none of them asks for. Tinted see-through shadows turned on in play had it read through
/// nothing (`0xc0000005` at +0x7B5799), and long and particle shadows turned on one after the other did too.
const MADE_AT_THE_START: &str = "the game makes the texture these shadows are drawn with only while it starts";

/// Why the rays of distant lights wait too: turned on in play, the game went on without their pass (seen in the Native engine, six
/// seconds later); in a game that began with them on it runs once a frame.
const NOT_BEGUN_IN_PLAY: &str = "turned on in play, the game did not begin to trace them";

const fn untested(
    key: &'static str,
    label: &'static str,
    about: &'static str,
    at: usize,
    kind: Kind,
    choices: &'static [Choice],
    when: When,
) -> Setting {
    Setting { key, page: Page::Untested, label, about, target: field(at, kind), choices, when, env: None }
}

/// Keys of options renamed so that the file's key spells the menu's label
/// (old key, current key). A settings file with an old key still loads: the
/// line is read, and saved again, under the current key.
pub const RENAMED_KEYS: &[(&str, &str)] = &[
    ("lod_scale", "object_detail_distance"),
    ("tex_lod_scale_global", "texture_distance_all"),
    ("tex_lod_scale_mat_high", "texture_distance_high_mat"),
    ("tex_lod_scale_mat_med", "texture_distance_medium_mat"),
    ("tex_lod_scale_mat_low", "texture_distance_low_mat"),
    ("tex_lod_scale_buildings", "texture_distance_buildings"),
    ("tex_lod_scale_objects", "texture_distance_objects"),
    ("tex_lod_scale_hd", "texture_distance_hd_models"),
    ("tex_lod_scale_orphan_hd", "texture_distance_lone_hd"),
    ("tex_lod_scale_lod", "texture_distance_distant"),
    ("tex_lod_scale_slod1", "texture_distance_far_1"),
    ("tex_lod_scale_slod2", "texture_distance_far_2"),
    ("tex_lod_scale_slod3", "texture_distance_far_3"),
    ("tex_lod_scale_slod4", "texture_distance_far_4"),
    ("max_tex_upgrades_per_frame", "texture_upgrades_a_frame"),
    ("decoration_resolution_shift", "decoration_texture_shift"),
    ("manual_mip_bias", "texture_level_bias"),
    ("ped_max_texture_quality", "people_texture_limit"),
    ("ped_prop_max_texture_quality", "people_props_texture_limit"),
    ("vehicle_max_texture_quality", "vehicle_texture_limit"),
    ("weapon_max_texture_quality", "weapon_texture_limit"),
];

/// The key of the option that holds the title's world LOD scale (`leonida_hle::settings` `lod_scale_once`).
pub const OBJECT_DISTANCE: &str = "object_detail_distance";

/// The key of the picture preset ([`PS5_PRO`]) in the settings file.
pub const PICTURE_PRESET: &str = "picture_preset";

/// The picture preset "PS5 Pro": what each of these options has while it is
/// left at `default`, on the Series X console only. An option with a value of
/// the player's keeps it, and nothing of the preset is written into the
/// settings file, so without the preset everything is as it was.
///
/// The values are another project's preset of that name, all of them but one
/// (docs/credits.md): `volumetrics_raymarch_resolution_unclamped`, on there,
/// is left at the console's off, for sunlit fog and exhaust turned to noise
/// in motion with the preset (issue 3850; not reproduced here). The sun's
/// ray-traced shadows, the reflections and the textures of people are above
/// that preset since 2.2.7, as others have them now. They are not
/// read from a PS5 Pro nor from the title's data. Each takes the place of the
/// title's own, a higher one too
/// (`leonida_hle::settings::applying`): the Series X has 4 (its Custom level)
/// for water and volumetrics, and asynchronous compute on.
///
/// What that preset sets outside the title's settings (the upscaler, frame
/// generation, Reflex, the frame rate) and the reflections in full detail the launcher writes when it is chosen
/// there, as settings of the player's (`launcher/src/lib/settings/profile.ts`).
pub const PS5_PRO: &[(&str, &str)] = &[
    // Never checked in a run on this layer: this line alone takes it out.
    ("map_msaa", "on"),
    ("directional_shadow_quality", "high"),
    ("local_shadow_quality", "high"),
    ("shadow_alpha_shadow_quality", "high"),
    ("shadow_alpha_tinted_shadows", "on"),
    ("shadow_grass_shadows", "high"),
    ("shadow_long_shadows", "on"),
    ("shadow_particle_shadows", "on"),
    ("shadow_soft_shadows", "high"),
    // Reported to break the picture above the console's 0.
    ("directional_screen_space_shadow_quality", "2"),
    ("bvh_quality", "ultra"),
    ("rt_directional_shadows", "high"),
    ("rt_dynamic_shadows", "on"),
    ("rt_lod_light_shadows", "on"),
    ("global_illumination_quality", "high"),
    ("reflection_quality", "ultra"),
    ("mirror_quality", "high"),
    ("lighting_quality", "high"),
    ("volumetrics_quality", "medium"),
    ("volumetrics_lighting_quality", "medium"),
    ("subsurface_scatter_quality", "high"),
    ("particle_quality", "high"),
    ("pom_quality", "high"),
    ("tessellation", "high"),
    ("tree_tessellation_enabled", "off"),
    ("timecycle_quality", "medium"),
    ("water_quality", "high"),
    ("water_lighting_quality", "high"),
    ("water_simulation_quality", "high"),
    ("water_surface_wave_sim_quality", "high"),
    ("fur_display_quality", "high"),
    ("hair_gpu_memory_budget", "high"),
    ("hair_simulation_quality", "high"),
    ("decal_quality", "high"),
    ("deepsurface_quality", "high"),
    ("damage_models_enabled", "on"),
    ("decoration_texture_shift", "0"),
    // (No reader of it was found in the title.)
    ("texture_quality", "high"),
    ("texture_streaming_quality", "medium"),
    ("people_texture_limit", "ultra"),
    ("people_props_texture_limit", "ultra"),
    ("vehicle_texture_limit", "ultra"),
    ("vehicle_hd_count", "2"),
    ("weapon_texture_limit", "medium"),
    ("vrs_enabled", "on"),
    ("async_compute_enabled", "on"),
];

/// What a Radeon has in the place of [`PS5_PRO`]'s: three of them (RX 6800M, RX 6900 XT, RX 9070 XT) were lost in the programs of the sun's ray-traced
/// shadows, all with this preset and none before 2.2.7 raised that line. To go once the cause is found and mended.
pub const PS5_PRO_ON_RADEON: &[(&str, &str)] = &[("rt_directional_shadows", "low")];

/// What the preset has for the option `key`, on a Radeon or on another card.
pub fn of_ps5_pro(key: &str, radeon: bool) -> Option<&'static str> {
    let of = |table: &[(&'static str, &'static str)]| table.iter().find(|(k, _)| *k == key).map(|(_, text)| *text);
    of(PS5_PRO_ON_RADEON).filter(|_| radeon).or_else(|| of(PS5_PRO))
}

/// The options of [`PS5_PRO`] the title keeps in a settings file of its own
/// (`storage\settings\settings.xml`, its switches and numbers, not its
/// quality levels), where it may have saved the preset's value, with the
/// console's own value (read in that file, 1.0.2.1). The preset's other
/// switches and numbers have the console's own value.
pub const PS5_PRO_KEPT_BY_TITLE: &[(&str, &str)] = &[
    ("shadow_long_shadows", "off"),
    ("rt_lod_light_shadows", "off"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("directional_screen_space_shadow_quality", "0"),
    ("async_compute_enabled", "on"),
    ("map_msaa", "off"),
    ("vrs_enabled", "off"),
];

/// What a Mac has of an option (docs/macos.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnMac {
    All,
    /// These of its choices, by their texts.
    Only(&'static [&'static str]),
    /// None of it: it is not shown there.
    Nothing,
}

impl OnMac {
    /// Whether a Mac has the choice of that text. (An option can always be left at `default`.)
    pub fn has(self, text: &str) -> bool {
        match self {
            OnMac::All => true,
            OnMac::Only(texts) => text == "default" || texts.contains(&text),
            OnMac::Nothing => text == "default",
        }
    }
}

/// The options a Mac has not, or not all of: they need NVIDIA's driver, files
/// their makers have for Windows alone, or Windows itself. The menu (F1) and the
/// launcher leave them out there. "dlss" is Apple's MetalFX, which goes by that
/// name in D3DMetal, and `dlss_rr` its denoiser: both were seen at work.
pub const ON_A_MAC: &[(&str, OnMac)] = &[
    ("upscaler", OnMac::Only(&["off", "dlss"])),
    ("frame_warp", OnMac::Nothing),
    ("frame_warp_reach", OnMac::Nothing),
    ("neural_rendering", OnMac::Nothing),
    ("neural_intensity", OnMac::Nothing),
    ("neural_tone", OnMac::Nothing),
    ("neural_structure", OnMac::Nothing),
    ("neural_skin", OnMac::Nothing),
    ("neural_style", OnMac::Nothing),
    ("neural_level", OnMac::Nothing),
    ("neural_scale", OnMac::Nothing),
    ("neural_local_tone", OnMac::Nothing),
    ("neural_auto_mask", OnMac::Nothing),
    ("neural_keep_lights", OnMac::Nothing),
    ("neural_force", OnMac::Nothing),
    ("fsr_rr", OnMac::Nothing),
    ("frame_generator", OnMac::Only(&["dlss", "fsr", "mvfg"])),
    ("reflex", OnMac::Nothing),
    ("nvapi_cvv", OnMac::Nothing),
];

/// What a Mac has of the option of that key.
pub fn on_a_mac(key: &str) -> OnMac {
    ON_A_MAC.iter().find(|(of, _)| *of == key).map_or(OnMac::All, |&(_, has)| has)
}

/// The current key of a renamed option's old key; none for any other key.
pub fn renamed_key(key: &str) -> Option<&'static str> {
    RENAMED_KEYS.iter().find(|(old, _)| *old == key).map(|&(_, new)| new)
}

/// Every option, in the order of the file and the menu. Left out of the
/// title's graphics, advanced graphics and video parts: what the layer's
/// presentation decides on this host (adapter and output, the other
/// resolutions, refresh rate, the window, triple buffering).
pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "language",
        page: Page::Picture,
        label: "Language",
        about: "Display language for the menu, performance overlay and advisor. Takes effect immediately.",
        target: Target::Language,
        choices: &[
            c("en", 0.0),
            c("de", 1.0),
            c("fr", 2.0),
            c("pl", 3.0),
            c("tr", 4.0),
            c("zh-CN", 5.0),
            c("zh-TW", 6.0),
            c("es", 7.0),
            c("pt-BR", 8.0),
            c("ru", 9.0),
            c("it", 10.0),
        ],
        when: When::Now,
        env: Some("LEONIDA_LANGUAGE"),
    },
    Setting {
        key: "resolution",
        page: Page::Picture,
        label: "Resolution",
        about: "Output size the title renders at: its window, its back buffers and the targets sized from the output (the render size is a part of it).",
        // video.resolutionFullscreen: frame_settings_fill_device_cfg copies
        // it into the device config and takes the mode of that size from
        // the title's own fixed list ([`TITLE_SIZES`]; one not in it
        // becomes a listed one there, while the frame resets take the
        // setting as it is). rdev_init makes the window and the back
        // buffers at the config's size, once; nothing makes the back
        // buffers again for a changed size. For the wide sizes the title is
        // changed first (`apps/leonida` wide.rs).
        target: Target::OutputSize { width_at: 0x654, height_at: 0x658 },
        choices: &[
            c("5120x2160", size(5120, 2160)),
            c("3840x2400", size(3840, 2400)),
            c("3840x2160", size(3840, 2160)),
            #[cfg(any(feature = "mac-sizes", target_os = "macos"))]
            c("3456x2160", size(3456, 2160)),
            c("5120x1440", size(5120, 1440)),
            c("3840x1600", size(3840, 1600)),
            #[cfg(any(feature = "mac-sizes", target_os = "macos"))]
            c("3024x1890", size(3024, 1890)),
            c("3440x1440", size(3440, 1440)),
            c("3840x1080", size(3840, 1080)),
            c("2560x1600", size(2560, 1600)),
            c("2560x1440", size(2560, 1440)),
            #[cfg(any(feature = "mac-sizes", target_os = "macos"))]
            c("2304x1440", size(2304, 1440)),
            c("2560x1080", size(2560, 1080)),
            c("1920x1200", size(1920, 1200)),
            c("1920x1080", size(1920, 1080)),
            #[cfg(any(feature = "mac-sizes", target_os = "macos"))]
            c("1728x1080", size(1728, 1080)),
            c("1680x1050", size(1680, 1050)),
            c("1664x936", size(1664, 936)),
            c("1280x800", size(1280, 800)),
            c("1280x720", size(1280, 720)),
        ],
        when: When::Start("the title makes its window and back buffers at this size once, at start"),
        env: Some("LEONIDA_RESOLUTION"),
    },
    Setting {
        key: "frame_rate",
        page: Page::Picture,
        label: "Frame-rate cap",
        about: "Frames a second the title aims for: the frame interval it asks for and the least step of its game clock.",
        // video.frameRateLimit: frame_settings_apply_display_q makes the
        // target interval and the game timer's least step from it at
        // every apply.
        target: field(0x660, Kind::U32),
        // (Unlimited: 1 ms to the title; the layer's frame clock paces by 240 at most, `leonida_gpu::frame::MAX_CAP`.)
        choices: &[c("30", 30.0), c("40", 40.0), c("60", 60.0), c("unlimited", 1000.0)],
        when: When::Now,
        env: Some("LEONIDA_FRAME_RATE"),
    },
    Setting {
        key: "frame_pacer",
        page: Page::Picture,
        label: "Even frame intervals",
        about: "Below the frame-rate cap, holds back a frame that is ready early, so that frames follow one another at even intervals instead of short and long ones. It does not raise the frame rate, and adds a few milliseconds of input delay. Paused during frame generation.",
        target: Target::FramePacer,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_FRAME_PACER"),
    },
    Setting {
        key: "upscaler",
        page: Page::Picture,
        label: "Upscaler",
        about: "What upscales the picture: NVIDIA DLSS, AMD FSR (FSR 4 on the AMD cards that have it, else FSR 3.1), DittoSR (its folder dittosr beside leonida.exe, or LEONIDA_DITTOSR_PATH) or Intel XeSS (made for Intel Arc, runs on every card; its libxess.dll in a xess folder beside leonida.exe, or LEONIDA_XESS_PATH), in place of the title's own, which renders at two thirds of the output size (off).",
        target: Target::Upscaler,
        choices: &[c("off", 0.0), c("dlss", 1.0), c("fsr", 2.0), c("dittosr", 3.0), c("xess", 4.0)],
        when: When::Reset,
        env: Some("LEONIDA_UPSCALER"),
    },
    Setting {
        key: "upscaler_mode",
        page: Page::Picture,
        label: "Upscaler mode",
        about: "Render size while DLSS, FSR, DittoSR or XeSS upscales, each side as a part of the output's: native 1 (anti-aliasing alone), ultra quality 0.77, quality 0.667, balanced 0.58, performance 0.5, ultra performance 0.333, to the nearest multiple of 16 pixels.",
        target: Target::UpscalerScale,
        choices: &[
            c("native", 1.0),
            c("ultra quality", 0.77),
            c("quality", 2.0 / 3.0),
            c("balanced", 0.58),
            c("performance", 0.5),
            c("ultra performance", 1.0 / 3.0),
        ],
        when: When::Reset,
        env: Some("LEONIDA_UPSCALER_SCALE"),
    },
    Setting {
        key: "upscaler_sharpening",
        page: Page::Picture,
        label: "Upscaler sharpening",
        about: "Sharpening of the upscaled picture: FSR's own under FSR, NVIDIA Image Scaling's under DLSS and XeSS, none with the title's own upscaler. DittoSR sharpens by its own dittosr.ini (sharpness). The title's own sharpening never runs with an upscaler.",
        target: Target::Sharpening,
        choices: &[
            c("off", 0.0),
            c("0.05", 0.05),
            c("0.1", 0.1),
            c("0.2", 0.2),
            c("0.3", 0.3),
            c("0.4", 0.4),
            c("0.5", 0.5),
            c("0.6", 0.6),
            c("0.7", 0.7),
            c("0.8", 0.8),
            c("0.9", 0.9),
            c("1", 1.0),
        ],
        when: When::Now,
        env: Some("LEONIDA_SHARPENING"),
    },
    Setting {
        key: "dlss_rr",
        page: Page::Picture,
        label: "DLSS Ray Reconstruction",
        about: "NVIDIA DLSS Ray Reconstruction in place of DLSS's upscaling: one network upscales and cleans the ray-traced light, for less grain and fewer black dots in reflections and at night. Experimental. NVIDIA RTX cards with DLSS as the upscaler, and NVIDIA's nvngx_dlssd.dll beside nvngx_dlss.dll, which the game does not include; without it DLSS upscales as usual. Costs frame rate.",
        target: Target::RayReconstruction,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_DLSS_RR"),
    },
    Setting {
        key: "fsr_rr",
        page: Page::Picture,
        label: "FSR Ray Regeneration",
        about: "AMD FSR Ray Regeneration ahead of FSR's upscaling: AMD's network takes grain out of the ray-traced light. Experimental, and not yet seen on such a card by who wrote it: look for blur or trails in shadows and reflections. AMD Radeon RX 9000 cards only, with FSR as the upscaler, ray tracing on, Windows 11 and AMD's amd_fidelityfx_denoiser_dx12.dll beside its FSR files, which the game does not include; without one of these FSR upscales as usual. Costs frame rate and some hundred MB of the card's memory.",
        target: Target::RayRegeneration,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_FSR_RR"),
    },
    Setting {
        key: "raw_reflections",
        page: Page::Picture,
        label: "Raw reflections",
        about: "While DLSS Ray Reconstruction runs, the game sends a ray for every pixel that shows a reflection, leaves its own filters out, and Ray Reconstruction alone cleans the reflections: sharper ones on water, glass, wet ground and paint. Experimental. Does nothing without Ray Reconstruction. Costs frames a second and some of the card's memory. The game makes its reflections again when it changes: the picture stops for about a second. Game build 1.0.2.1 only.",
        target: Target::RawReflections,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_RR_RAW_REFLECTIONS"),
    },
    Setting {
        key: "frame_warp",
        page: Page::Picture,
        label: "Frame Warp (Reflex 2)",
        about: "Turns the last picture to follow your latest camera move just before it is shown, so turning feels quicker. Experimental: screen edges and close objects may look stretched while turning. Needs an NVIDIA RTX card with DLSS and NVIDIA's nvngx_latewarp.dll, which the game does not include.",
        target: Target::FrameWarp,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_FRAME_WARP"),
    },
    Setting {
        key: "neural_rendering",
        page: Page::Picture,
        label: "Neural rendering (DLSS 5)",
        about: "NVIDIA DLSS Neural Rendering over the picture DLSS upscaled: it redraws light, surfaces and skin. GeForce RTX 50 cards with DLSS only, and NVIDIA's nvngx_dlssnr.dll is needed. It costs frame rate and about 1 GB of the card's memory.",
        target: Target::NeuralRendering,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR"),
    },
    Setting {
        key: "neural_intensity",
        page: Page::Picture,
        label: "Neural rendering: overall",
        about: "How much of neural rendering's change reaches the picture.",
        target: Target::NeuralStrength(Neural::Intensity),
        choices: NEURAL_STRENGTH,
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_INTENSITY"),
    },
    Setting {
        key: "neural_tone",
        page: Page::Picture,
        label: "Neural rendering: light and colour",
        about: "How strongly neural rendering changes light and colour.",
        target: Target::NeuralStrength(Neural::Tone),
        choices: NEURAL_STRENGTH,
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_TONE"),
    },
    Setting {
        key: "neural_structure",
        page: Page::Picture,
        label: "Neural rendering: surfaces",
        about: "How strongly neural rendering changes surfaces and fine detail.",
        target: Target::NeuralStrength(Neural::Structure),
        choices: NEURAL_STRENGTH,
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_STRUCTURE"),
    },
    Setting {
        key: "neural_skin",
        page: Page::Picture,
        label: "Neural rendering: skin",
        about: "How strongly neural rendering changes skin; auto as strongly as surfaces.",
        target: Target::NeuralStrength(Neural::Skin),
        choices: NEURAL_STRENGTH_OR_AUTO,
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_SKIN"),
    },
    Setting {
        key: "neural_style",
        page: Page::Picture,
        label: "Neural rendering: style",
        about: "Which of NVIDIA's three looks neural rendering gives the picture; default leaves the DLL's own.",
        target: Target::NeuralStyle,
        choices: &[c("style 1", 0.0), c("style 2", 1.0), c("style 3", 2.0)],
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_STYLE"),
    },
    Setting {
        key: "neural_level",
        page: Page::Picture,
        label: "Neural rendering: level",
        about: "How many times a frame neural rendering reworks the picture, each time over the last: x1 once, as before; x2 and x3 give a stronger look and cost about as much frame rate and card memory again each. Cards with 8 GB or less stay at x1.",
        target: Target::NeuralLevel,
        choices: &[c("x1", 1.0), c("x2", 2.0), c("x3", 3.0)],
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_LEVEL"),
    },
    Setting {
        key: "frame_warp_reach",
        page: Page::Picture,
        label: "Frame Warp: reach",
        about: "The most Frame Warp turns a frame, in degrees (less in third person, at the wheel and at low frame rates). Above 1.9 the edges of the screen look more stretched.",
        target: Target::FrameWarpReach,
        choices: &[c("1.0", 1.0), c("1.5", 1.5), c("1.9", 1.9), c("2.5", 2.5), c("3.0", 3.0), c("4.0", 4.0)],
        when: When::Now,
        env: Some("LEONIDA_FRAME_WARP_MAX_DEG"),
    },
    Setting {
        key: "neural_scale",
        page: Page::Picture,
        label: "Neural rendering: resolution",
        about: "Size of the picture neural rendering works on, each side as a part of the output's. Smaller costs less frame rate and card memory, for less fine detail in what it changes; the picture keeps its own.",
        target: Target::NeuralScale,
        choices: &[c("25%", 0.25), c("50%", 0.5), c("75%", 0.75), c("100%", 1.0)],
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_SCALE"),
    },
    Setting {
        key: "neural_local_tone",
        page: Page::Picture,
        label: "Neural rendering: local contrast",
        about: "How strongly neural rendering changes the contrast from place to place; auto as strongly as light and colour.",
        target: Target::NeuralLocalTone,
        choices: NEURAL_STRENGTH_OR_AUTO,
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_LOCAL_TONE"),
    },
    Setting {
        key: "neural_auto_mask",
        page: Page::Picture,
        label: "Neural rendering: automatic mask",
        about: "Lets neural rendering tell people and what stands in front apart from the rest by itself.",
        target: Target::NeuralAutoMask,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_AUTO_MASK"),
    },
    Setting {
        key: "neural_keep_lights",
        page: Page::Picture,
        label: "Neural rendering: keep lights",
        about: "What is bright, as lamps, signs and highlights, keeps at least 95% of its brightness and its color.",
        target: Target::NeuralKeepLights,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_KEEP_LIGHTS"),
    },
    Setting {
        key: "neural_force",
        page: Page::Picture,
        label: "Neural rendering: force on",
        about: "Neural rendering stays on when the card's memory is short, instead of making way by itself. The game can then stutter or slow down a lot.",
        target: Target::NeuralForce,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_DLSS_NR_FORCE"),
    },
    Setting {
        key: "hdr",
        page: Page::Picture,
        label: "HDR",
        about: "HDR10 output. HDR has to be on for the display in Windows; without it the picture stays SDR.",
        target: Target::Hdr,
        choices: SWITCH,
        when: When::Start("the title asks for HDR once, at the start"),
        env: Some("LEONIDA_HDR"),
    },
    // The title's HDR fields, in its graphics part beside gamma: the
    // hdrPeakBrightness, hdrBlackLevels and hdrIntensity of its
    // settings.xml. Written into a live block they change nothing; the
    // title takes them at its settings manager's apply. Their effect was
    // measured elsewhere on HDR10 captures (scRGB in nits) of one scene,
    // switching a few seconds apart, as below (docs/credits.md).
    Setting {
        key: "hdr_brightness",
        page: Page::Picture,
        label: "HDR: picture brightness",
        about: "Overall brightness of the picture in HDR. Highlights stay under the peak brightness. The title's default is 50.",
        // graphics.hdrIntensity: the median went to about 9, 55 and 91
        // nits at 0, 50 and 100; the brightest pixel stayed under the
        // peak brightness (about 1020 nits at 100 with a 1000 peak).
        target: field(0x474, Kind::U32),
        choices: HDR_LEVELS,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "hdr_peak_brightness",
        page: Page::Picture,
        label: "HDR: peak brightness",
        about: "Brightest highlights in HDR, in nits: the display's peak brightness. At default the title's 1000, or the peak Windows gives for the display where that is less.",
        // graphics.hdrPeakBrightness (the title's default,
        // hdrPeakBrightnessGameDefaultNits, is 1000): the brightest pixel
        // went to about 450, 1050 and 1950 nits at 400, 1000 and 2000,
        // the 99th percentile to 240, 370 and 480, while the median
        // stayed near 50.
        target: field(0x484, Kind::U32),
        choices: HDR_PEAKS,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "hdr_black_level",
        page: Page::Picture,
        label: "HDR: black level",
        about: "How dark the shadows get in HDR. Lower gives deeper blacks. The title's default is 50.",
        // graphics.hdrBlackLevels: the darkest pixel went to about 0.21,
        // 0.34 and 1.1 nits at 0, 50 and 100, the 0.1th percentile to
        // 0.59, 0.75 and 1.37; the brighter pixels stayed.
        target: field(0x488, Kind::U32),
        choices: HDR_LEVELS,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "hdr_paper_white",
        page: Page::Picture,
        label: "HDR: interface brightness",
        about: "Brightness of the interface, the title's menus and the layer's own in HDR, in nits. The default is 150.",
        target: Target::HdrPaperWhite,
        choices: HDR_PAPER_WHITES,
        when: When::Now,
        env: Some("LEONIDA_HDR_PAPER_WHITE"),
    },
    Setting {
        key: "hud_placement",
        page: Page::Picture,
        label: "HUD placement",
        about: "On an ultrawide screen: the HUD, the menus and the HUD of the mini-games in its 16:9 middle or at its edges. The map, backgrounds and fades fill the screen either way. Left alone: at the edges up to 21:9, in the middle beyond.",
        target: Target::HudPlacement,
        choices: &[c("centered", 0.0), c("screen edges", 1.0)],
        when: When::Now,
        env: Some("LEONIDA_HUD_PLACEMENT"),
    },
    Setting {
        key: "hud_scale",
        page: Page::Picture,
        label: "HUD scale",
        about: "On an ultrawide screen: the size of the interface (80% at least).",
        target: Target::HudScale,
        choices: &[c("50%", 0.5), c("75%", 0.75), c("100%", 1.0), c("125%", 1.25), c("150%", 1.5)],
        when: When::Now,
        env: Some("LEONIDA_HUD_SCALE"),
    },
    Setting {
        key: "exposure",
        page: Page::Picture,
        label: "Exposure (EV)",
        about: "Live brightness offset in EV for the finished picture (-2.0 to +2.0 EV). Works immediately without restarting.",
        target: Target::Exposure,
        choices: &[
            c("-2.0", -2.0),
            c("-1.5", -1.5),
            c("-1.0", -1.0),
            c("-0.75", -0.75),
            c("-0.5", -0.5),
            c("-0.25", -0.25),
            c("0.0", 0.0),
            c("+0.25", 0.25),
            c("+0.5", 0.5),
            c("+0.75", 0.75),
            c("+1.0", 1.0),
            c("+1.5", 1.5),
            c("+2.0", 2.0),
        ],
        when: When::Now,
        env: Some("LEONIDA_EXPOSURE"),
    },
    Setting {
        key: "color_cine",
        page: Page::Picture,
        label: "Cinema look",
        about: "A vivid three-strip film look of our own: the red, green and blue pulled apart, a little more contrast and a warmer light. Adds to the other colour settings. Live; off by default.",
        target: Target::Color(Color::Cine),
        choices: &[c("off", 0.0), c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0)],
        when: When::Now,
        env: Some("LEONIDA_COLOR_CINE"),
    },
    Setting {
        key: "color_saturation",
        page: Page::Picture,
        label: "Saturation",
        about: "How strong the colours are on the finished picture: below 1 paler, above 1 more vivid, 0 a black and white picture. 1 leaves them as they are. Live.",
        target: Target::Color(Color::Saturation),
        choices: SATURATION,
        when: When::Now,
        env: Some("LEONIDA_COLOR_SATURATION"),
    },
    Setting {
        key: "color_contrast",
        page: Page::Picture,
        label: "Contrast",
        about: "Above 1 darker darks and brighter lights, below 1 a flatter picture, around the middle grey; black and white stay where they are, and HDR highlights are not cut. 1 leaves the picture as it is. Live.",
        target: Target::Color(Color::Contrast),
        choices: COLOR_SCALE,
        when: When::Now,
        env: Some("LEONIDA_COLOR_CONTRAST"),
    },
    Setting {
        key: "color_warmth",
        page: Page::Picture,
        label: "Warm / cool",
        about: "Moves the white towards warm (above 0, amber) or cool (below 0, blue) at the same brightness. 0 leaves it as it is. Live.",
        target: Target::Color(Color::Warmth),
        choices: &[
            c("-1.0", -1.0),
            c("-0.8", -0.8),
            c("-0.6", -0.6),
            c("-0.4", -0.4),
            c("-0.2", -0.2),
            c("0.0", 0.0),
            c("+0.2", 0.2),
            c("+0.4", 0.4),
            c("+0.6", 0.6),
            c("+0.8", 0.8),
            c("+1.0", 1.0),
        ],
        when: When::Now,
        env: Some("LEONIDA_COLOR_WARMTH"),
    },
    Setting {
        key: "color_tint",
        page: Page::Picture,
        label: "Tint colour",
        about: "The colour the tint gives the picture, once Tint strength is above off. Live.",
        target: Target::Color(Color::TintHue),
        choices: TINT_COLOURS,
        when: When::Now,
        env: Some("LEONIDA_COLOR_TINT"),
    },
    Setting {
        key: "color_tint_strength",
        page: Page::Picture,
        label: "Tint strength",
        about: "How much of the tint colour goes into the picture at the same brightness: off none, 1 a picture in shades of that colour alone. Live.",
        target: Target::Color(Color::TintStrength),
        choices: &[
            c("off", 0.0),
            c("0.1", 0.1),
            c("0.2", 0.2),
            c("0.3", 0.3),
            c("0.4", 0.4),
            c("0.5", 0.5),
            c("0.6", 0.6),
            c("0.8", 0.8),
            c("1", 1.0),
        ],
        when: When::Now,
        env: Some("LEONIDA_COLOR_TINT_STRENGTH"),
    },
    Setting {
        key: "color_two_strip",
        page: Page::Picture,
        label: "Early colour film",
        about: "The look of the first colour films, printed in two inks: skins and reds go to orange-red, skies and trees to blue-green, greys stay grey. Live; off by default.",
        target: Target::Color(Color::TwoStrip),
        choices: STRENGTH,
        when: When::Now,
        env: Some("LEONIDA_COLOR_TWO_STRIP"),
    },
    Setting {
        key: "color_shadow_tint",
        page: Page::Picture,
        label: "Shadows' colour",
        about: "The colour the dark parts of the picture take, once Shadows and lights is above off. Live.",
        target: Target::Color(Color::ShadowHue),
        choices: TINT_COLOURS,
        when: When::Now,
        env: Some("LEONIDA_COLOR_SHADOW_TINT"),
    },
    Setting {
        key: "color_light_tint",
        page: Page::Picture,
        label: "Lights' colour",
        about: "The colour the bright parts of the picture take, once Shadows and lights is above off. Live.",
        target: Target::Color(Color::LightHue),
        choices: TINT_COLOURS,
        when: When::Now,
        env: Some("LEONIDA_COLOR_LIGHT_TINT"),
    },
    Setting {
        key: "color_split",
        page: Page::Picture,
        label: "Shadows and lights",
        about: "How much of the two colours above goes into the picture: one in the shadows, the other in the lights, at the same brightness. Live; off by default.",
        target: Target::Color(Color::Split),
        choices: STRENGTH,
        when: When::Now,
        env: Some("LEONIDA_COLOR_SPLIT"),
    },
    Setting {
        key: "color_neutral_greys",
        page: Page::Picture,
        label: "Greys without pink",
        about: "Takes the pink out of roads, pavements and light walls, which a vivid look brings out, and leaves the other colours alone. Live; off by default.",
        target: Target::Color(Color::NeutralGreys),
        choices: STRENGTH,
        when: When::Now,
        env: Some("LEONIDA_COLOR_NEUTRAL_GREYS"),
    },
    Setting {
        key: "color_clarity",
        page: Page::Picture,
        label: "Clarity",
        about: "Brings out the relief: walls, foliage, faces, without lines around things. A little of the card's time. Live; off by default.",
        target: Target::Color(Color::Clarity),
        choices: STRENGTH,
        when: When::Now,
        env: Some("LEONIDA_COLOR_CLARITY"),
    },
    Setting {
        key: "color_sharpness",
        page: Page::Picture,
        label: "Final sharpness",
        about: "Sharpens the finished picture, whatever the upscaler. It adds to the upscaler's own sharpening (upscaler_sharpening): one of the two is enough. Live; off by default.",
        target: Target::Color(Color::Sharpness),
        choices: STRENGTH,
        when: When::Now,
        env: Some("LEONIDA_COLOR_SHARPNESS"),
    },
    Setting {
        key: "color_grain",
        page: Page::Picture,
        label: "Film grain",
        about: "A fine grain over the picture, as on film: none in black nor in white. Live; off by default.",
        target: Target::Color(Color::Grain),
        choices: STRENGTH,
        when: When::Now,
        env: Some("LEONIDA_COLOR_GRAIN"),
    },
    Setting {
        key: "color_vignette",
        page: Page::Picture,
        label: "Darker corners",
        about: "Darkens the picture towards its corners, as a camera's lens does. The game's own can be taken away (no_vignette). Live; off by default.",
        target: Target::Color(Color::Vignette),
        choices: STRENGTH,
        when: When::Now,
        env: Some("LEONIDA_COLOR_VIGNETTE"),
    },
    Setting {
        key: "no_vignette",
        page: Page::Picture,
        label: "No vignette",
        // `apps/leonida` `hooks.rs` `no_vignette`: two of the title's exposure
        // profiles not blended in, and the shades' values made to do nothing as
        // it makes its settings from them (`dark_edges.rs`), asked each frame;
        // where that cannot be placed, the composite's vignette is left out of its
        // translation (`leonida-shader` `emit/vignette.rs`), at the next start then.
        about: "Takes away the dark edges of the picture: the faint vignette always there, the darker top, bottom and sides of some hours, and what the game adds while you aim and when you go fast (the brightness no longer shifts then either; all but the first need game build 1.0.2.1).",
        target: Target::NoVignette,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_NO_VIGNETTE"),
    },
    Setting {
        key: "effect_vignettes",
        page: Page::Picture,
        label: "Keep the vignettes of effects",
        // `apps/leonida` `dark_edges.rs`: the entries of the title's two tables of vignettes asked for, which its
        // screen effects fill, are left alone; asked each frame.
        about: "With No vignette on, leaves the dark edges the game's own passing screen effects ask for. Off, the default: they go with the others. Game build 1.0.2.1 only.",
        target: Target::EffectVignettes,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_EFFECT_VIGNETTES"),
    },
    Setting {
        key: "no_letterbox",
        page: Page::Picture,
        label: "Cutscenes without black bars",
        about: "Leaves out the black bars the game draws above and below its cutscenes. They were framed with the bars: things meant to stay unseen can show at the edges. Off by default. Game build 1.0.2.1 only.",
        target: Target::NoLetterbox,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_NO_LETTERBOX"),
    },
    Setting {
        key: "full_reflections",
        page: Page::Picture,
        label: "Reflections in full detail",
        about: "Ray-traced reflections on water, glass, wet ground and paint are traced on the full grid at every quality level of the global illumination, as the game does at Ultra alone. Costs frames a second. Off by default. Game build 1.0.2.1 only.",
        target: Target::FullReflections,
        choices: SWITCH,
        when: When::Reset,
        env: Some("LEONIDA_FULL_REFLECTIONS"),
    },
    Setting {
        key: "reflection_sparkles",
        page: Page::Picture,
        label: "Calmer reflections",
        // `leonida_gpu` `firefly/temporal.rs`.
        about: "Takes away most of the white points that flash in reflections on shiny floors with DLSS, which keeps them where the game's own upscaler does not. Costs a little frame rate and 15 to 50 MB of the card's memory. Live.",
        target: Target::ReflectionSparkles,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_UPSCALER_SPIKE_CLAMP"),
    },
    Setting {
        key: "depth_of_field",
        page: Page::Picture,
        label: "Depth of field",
        // `leonida-shader` `emit/postfx.rs`, as the next one.
        about: "The game blurs what is out of focus, when you aim and in cutscenes. Off: everything stays in focus. On by default. Takes effect at the next start: the few shaders it concerns are then made again.",
        target: Target::DepthOfField,
        choices: SWITCH,
        when: When::Start("the game's shaders are translated with it once, at the start"),
        env: Some("LEONIDA_DEPTH_OF_FIELD"),
    },
    Setting {
        key: "heat_haze",
        page: Page::Picture,
        label: "Heat haze",
        about: "The air that shimmers in the heat, far away and above hot ground. Off: it stays still, the sky and the haze of the distance as they are. On by default. Takes effect at the next start: the few shaders it concerns are then made again.",
        target: Target::HeatHaze,
        choices: SWITCH,
        when: When::Start("the game's shaders are translated with it once, at the start"),
        env: Some("LEONIDA_HEAT_HAZE"),
    },
    Setting {
        key: "crowd_density",
        page: Page::Picture,
        label: "People in the streets",
        about: "How many passers-by the game puts in its streets, of its own number (0% to 150%), at once. Fewer spares the processor and the draws of a dense place. In an online session the host's setting is everybody's. Game build 1.0.2.1 only.",
        target: Target::CrowdDensity,
        choices: DENSITY_SCALE,
        when: When::Now,
        env: Some("LEONIDA_CROWD_DENSITY"),
    },
    Setting {
        key: "traffic_density",
        page: Page::Picture,
        label: "Cars in the streets",
        about: "How many cars the game has driving and parked, of its own number (0% to 150%), at once. Fewer spares the processor and the draws of a dense place. In an online session the host's setting is everybody's. Game build 1.0.2.1 only.",
        target: Target::TrafficDensity,
        choices: DENSITY_SCALE,
        when: When::Now,
        env: Some("LEONIDA_TRAFFIC_DENSITY"),
    },
    Setting {
        key: "perf_alerts",
        page: Page::Picture,
        label: "Performance alerts",
        about: "Auto: a word on the screen when a problem you can do something about lasts (the card's memory full, the memory it shares with the PC nearly gone, many shaders being prepared). Always: also what holds the frame rate, at all times. F11 puts it away. Off by default. At once.",
        target: Target::PerfAlerts,
        choices: &[c("off", 0.0), c("auto", 1.0), c("always", 2.0)],
        when: When::Now,
        env: Some("LEONIDA_PERF_ALERTS"),
    },
    Setting {
        key: "memory_warning",
        page: Page::Picture,
        label: "Low memory warning",
        about: "A word on the screen when Windows has almost no memory left to give (the PC's own and the page file together): the game may then close. Off hides it, and frees no memory. On by default. At once.",
        target: Target::MemoryWarning,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_LOW_COMMIT_MB"),
    },
    Setting {
        key: "quiet_behind",
        page: Page::Picture,
        label: "Mute in background",
        about: "The game is silent while another window is in front. It goes on all the same. Off by default. At once.",
        target: Target::QuietBehind,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_QUIET_BEHIND"),
    },
    Setting {
        key: "sharp_at_speed",
        page: Page::Picture,
        label: "Sharp textures at high speed",
        about: "While you drive fast the game loads its textures coarser than it wants them. Auto: that is let go while the card's memory and the reads have room. Always: at all times. Off, the default: the game's own. Takes memory of the card: offered on a card of more than 8 GB alone, and left aside on another. Game build 1.0.2.1 only.",
        target: Target::SharpAtSpeed,
        choices: &[c("off", 0.0), c("auto", 1.0), c("always", 2.0)],
        when: When::Now,
        env: Some("LEONIDA_SHARP_AT_SPEED"),
    },
    Setting {
        key: "texture_sharpness",
        page: Page::Picture,
        label: "Texture sharpness",
        about: "How fine the game's textures are drawn while DLSS or FSR scales the picture up. Full, the default: as the game asks its own upscaler, which can make lit roads sparkle at night. Soft: one level less, as fine as the output calls for. Off: as fine as the smaller picture.",
        target: Target::TextureSharpness,
        choices: TEXTURE_SHARPNESS,
        when: When::Now,
        env: Some("LEONIDA_SECONDARY_MIP_BIAS"),
    },
    Setting {
        key: "anisotropic_16",
        page: Page::Picture,
        label: "16x anisotropic filtering",
        about: "Keeps roads, floors and walls sharp far away and at a low angle, for a little of the card's time. On by default. Takes full effect at the next start.",
        target: Target::Anisotropic16,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_ANISO_16"),
    },
    Setting {
        key: "frame_generation",
        page: Page::Picture,
        label: "Frame generation",
        about: "Pictures generated between the title's frames: one to five to each (2x to 6x; FSR and DittoSR make one). Needs DLSS, FSR, DittoSR or XeSS upscaling.",
        target: Target::FrameGeneration,
        choices: &[c("off", 0.0), c("2x", 1.0), c("3x", 2.0), c("4x", 3.0), c("5x", 4.0), c("6x", 5.0)],
        when: When::Now,
        env: Some("LEONIDA_FRAME_GENERATION"),
    },
    Setting {
        key: "frame_generator",
        page: Page::Picture,
        label: "Frame generator",
        about: "What generates the pictures between the title's frames: NVIDIA DLSS frame generation, AMD FSR's, MVFG, the layer's own (any card, up to 6x), DittoSR's (its ini's frame_gen=1), or XeFG, Intel XeSS frame generation (its DLLs in a xess folder beside leonida.exe; chosen at start; 2x on NVIDIA and AMD cards, up to 4x on Intel Arc). Each works with each upscaler.",
        target: Target::FrameGenerator,
        choices: &[c("dlss", 1.0), c("fsr", 2.0), c("mvfg", 3.0), c("ditto", 4.0), c("xefg", 5.0)],
        when: When::Now,
        env: Some("LEONIDA_FRAME_GENERATOR"),
    },
    Setting {
        key: "reflex",
        page: Page::Picture,
        label: "NVIDIA Reflex",
        about: "The driver starts each frame's game tick as late as the card can take the frame, so what the pad does shows sooner. Boost also holds the card at its highest clock. NVIDIA cards.",
        target: Target::Reflex,
        choices: &[c("off", 0.0), c("on", 1.0), c("boost", 2.0)],
        when: When::Now,
        env: Some("LEONIDA_REFLEX"),
    },
    Setting {
        key: "texture_detail",
        page: Page::Picture,
        label: "Texture detail",
        about: "Streamed textures one or two levels coarser than the title asks for, at every distance: each level down takes about three quarters off the nearest textures' memory on the card. For a card whose memory fills (the VRAM row of the panel, F3).",
        target: Target::TextureDetail,
        choices: &[c("full", 0.0), c("1 level down", 1.0), c("2 levels down", 2.0)],
        when: When::Now,
        env: Some("LEONIDA_TEXTURE_DETAIL"),
    },
    Setting {
        key: "picture_preset",
        page: Page::Picture,
        label: "Picture preset",
        about: "PS5 Pro: higher shadow, light, reflection, water and hair settings on top of Series X, for the options left at default. Chosen by hand: not measured on a PS5 Pro. The upscaler, frame generation and the output size are not changed.",
        target: Target::PicturePreset,
        choices: &[c("ps5-pro", 1.0)],
        when: When::Start("the game reads some of these settings only while it starts"),
        env: Some("LEONIDA_PICTURE_PRESET"),
    },
    Setting {
        key: "nvapi_cvv",
        page: Page::Picture,
        label: "NVAPI CPU-Visible VRAM (CVV)",
        about: "Opt-in NVIDIA NVAPI CPU-visible VRAM for NVIDIA GPUs with Resizable BAR / expanded BAR1 (> 256 MiB) when D3D12 GPU_UPLOAD is unavailable (e.g. RTX 20 Turing or Windows 10 / pre-24H2 RTX 30/40/50). Off by default; takes effect on next start.",
        target: Target::NvapiCvv,
        choices: &[c("off", 0.0), c("on", 1.0)],
        when: When::Start("host GPU upload buffers are chosen once at device startup"),
        env: Some("LEONIDA_CVV"),
    },
    Setting {
        key: "first_person",
        page: Page::Picture,
        label: "First-person view",
        about: "The view from the character's eyes, on foot and driving (the title has it, no control of its reaches it). F7 switches it too. Game build 1.0.2.1 only.",
        target: Target::FirstPerson,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_FIRST_PERSON"),
    },
    Setting {
        key: "first_person_fov",
        page: Page::Picture,
        label: "First-person field of view",
        about: "How wide the first-person view sees, in degrees across a 16:9 picture (a wider screen sees more at the sides). Aiming keeps its zoom. At default the game's own, about 84. Game build 1.0.2.1 only.",
        target: Target::FirstPersonFov,
        choices: &[
            c("70", 70.0),
            c("75", 75.0),
            c("80", 80.0),
            c("85", 85.0),
            c("90", 90.0),
            c("95", 95.0),
            c("100", 100.0),
            c("105", 105.0),
            c("110", 110.0),
            c("115", 115.0),
            c("120", 120.0),
        ],
        when: When::Now,
        env: Some("LEONIDA_FIRST_PERSON_FOV"),
    },
    Setting {
        key: "trainer",
        page: Page::Picture,
        label: "Trainer menu (F4)",
        // The menu follows the option at once (`leonida_menu::set_trainer`); its game actions hook the title before
        // it runs (`apps/leonida/src/game_actions.rs`, `install`), so only an option on at the start has them.
        about: "The trainer menu over the game (teleport, vehicles, the Lua mods' pages). Off by default: F4 opens nothing until it is on. The menu takes effect at once; its game actions (teleport, vehicles, weather...) start with the game: turned on while playing, they work from the next start. The Lua mods run either way.",
        target: Target::Trainer,
        choices: SWITCH,
        when: When::Now,
        env: Some("LEONIDA_MENU"),
    },
    Setting {
        key: "ultimate_edition",
        page: Page::Picture,
        label: "Ultimate Edition & Vintage Vice City Pack",
        about: "For owners of the Ultimate Edition (or its upgrade) and the Vintage Vice City Pack: the game is told that you own both, and gives you their content as the story reaches it. Off by default: without the store nothing here can tell what is yours. No other add-on is touched. Takes effect at the next start.",
        target: Target::UltimateEdition,
        choices: SWITCH,
        when: When::Start("the game asks which add-ons are owned while it starts"),
        env: Some("LEONIDA_ULTIMATE_EDITION"),
    },
    Setting {
        key: "scaling_mode",
        page: Page::Picture,
        label: "Render scale (title's)",
        about: "The title's own render size as a part of the output size; while DLSS or FSR upscales its size is used instead.",
        // advancedGraphics.scalingMode: frame_render_ratio_by_mode_q.
        target: field(0x594, Kind::I32),
        choices: &[
            c("1/1", 0.0),
            c("1/2", 1.0),
            c("2/3", 2.0),
            c("3/4", 3.0),
            c("4/5", 4.0),
            c("5/6", 5.0),
            c("7/8", 6.0),
            c("9/10", 7.0),
            c("11/12", 8.0),
            c("14/15", 9.0),
            c("29/30", 10.0),
        ],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "taa",
        page: Page::Picture,
        label: "Temporal anti-aliasing",
        about: "The title's temporal anti-aliasing: 0 turns it off, above 0 on. Under DLSS, FSR and DittoSR the title already runs its FidelityFX path instead of its own TAA2 pass, so leave it at default (the title's own value).",
        // graphics.taa: frame_settings_apply_sharpen_taa_fsr (> 0, == 1).
        target: field(0x4CC, Kind::I32),
        choices: &[c("0", 0.0), c("1", 1.0), c("2", 2.0)],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur",
        page: Page::Picture,
        label: "Motion blur",
        about: "The title's motion blur.",
        // advancedGraphics.motionBlur: frame_settings_apply_motion_blur.
        target: field(0x56C, Kind::Bool),
        choices: SWITCH,
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur_limit",
        page: Page::Picture,
        label: "Motion blur limit",
        about: "Longest blur, the limit of the motion blur's length (the title's default is 16).",
        // advancedGraphics.motionBlurLimit: read every frame by
        // frame_settings_apply_motion_blur.
        target: field(0x570, Kind::F32),
        choices: &[c("4", 4.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("24", 24.0), c("32", 32.0)],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "motion_blur_scale",
        page: Page::Picture,
        label: "Motion blur scale",
        about: "Strength of the motion blur, a factor on its length (the title's default is 1).",
        target: field(0x574, Kind::F32),
        choices: &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0)],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "gamma",
        page: Page::Picture,
        label: "Gamma",
        about: "The picture's gamma, 2.4 at the title's default of 15 (gamma x 0.0533 + 1.6).",
        // graphics.gamma: frame_render_settings_init_q at the renderer's
        // start, and frame_settings_listener_gamma_q, a listener of the
        // settings manager's, at every apply that changes it.
        target: field(0x490, Kind::U32),
        choices: &[
            c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("5", 5.0), c("6", 6.0), c("7", 7.0),
            c("8", 8.0), c("9", 9.0), c("10", 10.0), c("11", 11.0), c("12", 12.0), c("13", 13.0), c("14", 14.0),
            c("15", 15.0), c("16", 16.0), c("17", 17.0), c("18", 18.0), c("19", 19.0), c("20", 20.0), c("21", 21.0),
            c("22", 22.0), c("23", 23.0), c("24", 24.0), c("25", 25.0), c("26", 26.0), c("27", 27.0), c("28", 28.0),
            c("29", 29.0), c("30", 30.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "sync_interval",
        page: Page::Picture,
        label: "Sync interval",
        about: "Display refreshes a frame; it sets the frame rate only while the frame-rate cap is 0.",
        // video.vSync: frame_settings_target_fps.
        target: field(0x664, Kind::U32),
        choices: &[c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0)],
        when: When::Reset,
        env: None,
    },
    untested("desired_fps", "Desired frame rate", "A frame rate the title keeps beside the cap; no reader of it was found.", 0x49c, Kind::U32, &[c("30", 30.0), c("40", 40.0), c("60", 60.0)], When::Now),
    untested("directional_shadow_quality", "Sun shadow quality", "Quality of the sun's shadows.", 0x4a0, Kind::I32, QUALITY, When::Reset),
    untested("global_illumination_quality", "Global illumination quality", "Quality of the global illumination.", 0x4a8, Kind::I32, QUALITY, When::Reset),
    untested("graphics_quality_preset", "Graphics quality preset", "The title's graphics preset number; no reader of it was found.", 0x4ac, Kind::F32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Now),
    untested("lighting_quality", "Lighting quality", "Quality of the lighting.", 0x4b4, Kind::I32, QUALITY, When::Now),
    untested("local_shadow_quality", "Local shadow quality", "Quality of the shadows of local lights.", 0x4b8, Kind::I32, QUALITY, When::Reset),
    untested("mirror_quality", "Mirror quality", "Quality of mirror reflections.", 0x4bc, Kind::I32, QUALITY, When::Reset),
    untested("particle_quality", "Particle quality", "Quality of particles.", 0x4c0, Kind::I32, QUALITY, When::Now),
    untested("reflection_quality", "Reflection quality", "Quality of reflections.", 0x4c4, Kind::I32, QUALITY, When::Reset),
    untested("subsurface_scatter_quality", "Subsurface scattering", "Quality of subsurface scattering (skin and the like).", 0x4c8, Kind::I32, QUALITY, When::Reset),
    untested("tessellation", "Tessellation", "Tessellation level.", 0x4d0, Kind::I32, QUALITY, When::Now),
    untested("texture_quality", "Texture quality", "Texture quality; no reader of it was found.", 0x4d4, Kind::I32, QUALITY, When::Now),
    untested("volumetrics_quality", "Volumetrics quality", "Quality of volumetric effects (fog, light shafts).", 0x4d8, Kind::I32, QUALITY, When::Now),
    untested("water_quality", "Water quality", "Quality of water.", 0x4dc, Kind::I32, QUALITY, When::Now),
    untested("async_compute_enabled", "Asynchronous compute", "Lets the title run work on its asynchronous compute queue.", 0x4f0, Kind::Bool, SWITCH, When::Now),
    untested("alpha_transmission", "Light through thin surfaces", "Quality of light through thin surfaces (leaves, cloth).", 0x4f4, Kind::I32, QUALITY, When::Now),
    untested("bvh_quality", "Ray-tracing structure quality", "Quality of the ray-tracing structures.", 0x4f8, Kind::I32, QUALITY, When::Now),
    untested("damage_models_enabled", "Damage models", "Damage models of vehicles and objects.", 0x4fc, Kind::Bool, SWITCH, When::Now),
    untested("decal_quality", "Decal quality", "Quality of decals.", 0x500, Kind::I32, QUALITY, When::Now),
    untested("decoration_texture_shift", "Decoration texture shift", "Resolution of decoration textures, as a power-of-two shift down.", 0x504, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Reset),
    untested("deepsurface_quality", "Deep surface quality", "Quality of deep surfaces (snow, mud, sand that deforms).", 0x508, Kind::I32, QUALITY, When::Reset),
    untested("directional_screen_space_shadow_quality", "Sun screen-space shadows", "Quality of the sun's screen-space shadows.", 0x50c, Kind::F32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Now),
    untested("fur_display_quality", "Fur display quality", "Quality of fur.", 0x514, Kind::I32, QUALITY, When::Now),
    untested("grass_lod", "Grass detail distance", "Distance scale of grass detail.", 0x518, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("hair_gpu_memory_budget", "Hair memory budget", "Memory budget of hair on the card.", 0x51c, Kind::I32, QUALITY, When::Now),
    untested("hair_simulation_quality", "Hair simulation quality", "Quality of the hair simulation.", 0x520, Kind::I32, QUALITY, When::Now),
    untested(OBJECT_DISTANCE, "Object detail distance", "Distance scale of object detail.", 0x524, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("texture_distance_all", "Texture distance, all", "Texture detail distance scale, all textures.", 0x528, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("texture_distance_high_mat", "Texture distance, high mat.", "Texture detail distance scale, high-detail materials.", 0x52c, Kind::F32, &[c("0.0625", 0.0625), c("0.125", 0.125), c("0.1875", 0.1875), c("0.25", 0.25), c("0.375", 0.375), c("0.5", 0.5), c("1", 1.0)], When::Now),
    untested("texture_distance_medium_mat", "Texture distance, medium mat.", "Texture detail distance scale, medium-detail materials.", 0x530, Kind::F32, &[c("0.125", 0.125), c("0.25", 0.25), c("0.375", 0.375), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("2", 2.0)], When::Now),
    untested("texture_distance_low_mat", "Texture distance, low mat.", "Texture detail distance scale, low-detail materials.", 0x534, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("texture_distance_buildings", "Texture distance, buildings", "Texture detail distance scale, buildings.", 0x538, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("texture_distance_objects", "Texture distance, objects", "Texture detail distance scale, objects.", 0x53c, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("texture_distance_hd_models", "Texture distance, HD models", "Texture detail distance scale, high-detail models.", 0x540, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("texture_distance_lone_hd", "Texture distance, lone HD", "Texture detail distance scale, high-detail models without a parent.", 0x544, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("texture_distance_distant", "Texture distance, distant", "Texture detail distance scale, distant models.", 0x548, Kind::F32, &[c("0.5", 0.5), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("8", 8.0)], When::Now),
    untested("texture_distance_far_1", "Texture distance, far 1", "Texture detail distance scale, far models, level 1.", 0x54c, Kind::F32, &[c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("6", 6.0), c("8", 8.0), c("16", 16.0)], When::Now),
    untested("texture_distance_far_2", "Texture distance, far 2", "Texture detail distance scale, far models, level 2.", 0x550, Kind::F32, &[c("2", 2.0), c("4", 4.0), c("6", 6.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("32", 32.0)], When::Now),
    untested("texture_distance_far_3", "Texture distance, far 3", "Texture detail distance scale, far models, level 3.", 0x554, Kind::F32, &[c("4", 4.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("24", 24.0), c("32", 32.0), c("64", 64.0)], When::Now),
    untested("texture_distance_far_4", "Texture distance, far 4", "Texture detail distance scale, far models, level 4.", 0x558, Kind::F32, &[c("8", 8.0), c("16", 16.0), c("24", 24.0), c("32", 32.0), c("48", 48.0), c("64", 64.0), c("128", 128.0)], When::Now),
    untested("small_cull_threshold", "Small object cull size", "Size under which small objects are not drawn.", 0x55c, Kind::F32, &[c("0", 0.0), c("0.5", 0.5), c("1", 1.0), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("texture_upgrades_a_frame", "Texture upgrades a frame", "Texture detail upgrades the streamer makes a frame at most.", 0x560, Kind::I32, &[c("1", 1.0), c("2", 2.0), c("5", 5.0), c("10", 10.0), c("20", 20.0), c("40", 40.0)], When::Now),
    untested("texture_streaming_quality", "Texture streaming quality", "Quality of texture streaming.", 0x564, Kind::I32, QUALITY, When::Now),
    untested("lens_flares_screen_res_div_exponent", "Lens flare resolution shift", "Resolution of lens flares, as a power-of-two division of the screen.", 0x568, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0)], When::Now),
    untested("people_texture_limit", "People texture limit", "Highest texture quality of people.", 0x57c, Kind::I32, QUALITY, When::Now),
    untested("people_props_texture_limit", "People props texture limit", "Highest texture quality of people's props.", 0x580, Kind::I32, QUALITY, When::Now),
    untested("pom_quality", "Parallax occlusion quality", "Quality of parallax occlusion mapping.", 0x584, Kind::I32, QUALITY, When::Now),
    untested("rt_directional_shadows", "Ray-traced sun shadows", "Ray-traced shadows of the sun.", 0x588, Kind::I32, QUALITY, When::Now),
    untested("rt_local_shadows", "Ray-traced local shadows", "Ray-traced shadows of local lights.", 0x58c, Kind::I32, QUALITY, When::Now),
    untested("rt_lod_light_shadows", "Ray-traced distant lights", "Ray-traced shadows of distant lights.", 0x590, Kind::Bool, SWITCH, When::Start(NOT_BEGUN_IN_PLAY)),
    untested("rt_dynamic_shadows", "Ray-traced moving shadows", "Ray-traced shadows of moving objects.", 0x591, Kind::Bool, SWITCH, When::Now),
    untested("shadow_alpha_shadow_quality", "See-through shadow quality", "Quality of shadows of see-through surfaces.", 0x59c, Kind::I32, QUALITY, When::Now),
    untested("shadow_alpha_tinted_shadows", "Tinted see-through shadows", "Tinted shadows of see-through surfaces.", 0x5a0, Kind::Bool, SWITCH, When::Start(MADE_AT_THE_START)),
    untested("shadow_grass_shadows", "Grass shadows", "Quality of grass shadows.", 0x5a4, Kind::I32, QUALITY, When::Now),
    untested("shadow_long_shadows", "Long shadows", "Long shadows.", 0x5a8, Kind::Bool, SWITCH, When::Start(MADE_AT_THE_START)),
    untested("shadow_particle_shadows", "Particle shadows", "Shadows of particles.", 0x5a9, Kind::Bool, SWITCH, When::Start(MADE_AT_THE_START)),
    untested("shadow_soft_shadows", "Soft shadows", "Soft shadows.", 0x5ac, Kind::I32, QUALITY, When::Reset),
    untested("sharpen_intensity", "Sharpening strength (adv.)", "A second sharpening strength, of the advanced part; no reader of it was found.", 0x5b4, Kind::F32, &[c("0", 0.0), c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.25", 1.25), c("1.5", 1.5), c("2", 2.0)], When::Now),
    untested("ssro_sample_count", "Screen-space samples", "Samples of the screen-space reflection and occlusion.", 0x5b8, Kind::I32, &[c("1", 1.0), c("2", 2.0), c("4", 4.0), c("8", 8.0)], When::Now),
    untested("transfer_queues_enabled", "Transfer queues", "Lets the title use its transfer queues.", 0x5c4, Kind::Bool, SWITCH, When::Now),
    untested("tree_quality", "Tree quality", "Quality of trees.", 0x5c8, Kind::I32, QUALITY, When::Now),
    untested("tree_tessellation_enabled", "Tree tessellation", "Tessellation of trees.", 0x5cc, Kind::Bool, SWITCH, When::Now),
    untested("imposter_quality", "Imposter quality", "Quality of imposters (flat stand-ins for distant objects).", 0x5d0, Kind::I32, QUALITY, When::Now),
    untested("vehicle_lod_bias", "Vehicle detail bias", "Detail bias of vehicles.", 0x5d4, Kind::F32, &[c("-1", -1.0), c("-0.5", -0.5), c("0", 0.0), c("0.5", 0.5), c("1", 1.0)], When::Now),
    untested("vehicle_texture_limit", "Vehicle texture limit", "Highest texture quality of vehicles.", 0x5d8, Kind::I32, QUALITY, When::Now),
    untested("vehicle_hd_count", "High-detail vehicles", "Vehicles in high detail at once.", 0x5dc, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("6", 6.0), c("8", 8.0)], When::Now),
    untested("volumetrics_lighting_quality", "Volumetric lighting quality", "Quality of the lighting of volumetric effects.", 0x5e0, Kind::I32, QUALITY, When::Reset),
    untested("volumetrics_raymarch_resolution_unclamped", "Volumetric full resolution", "Ray marching of volumetric effects at an unclamped resolution.", 0x5e8, Kind::Bool, SWITCH, When::Reset),
    untested("water_lighting_quality", "Water lighting quality", "Quality of the lighting of water.", 0x5ec, Kind::I32, QUALITY, When::Reset),
    untested("water_reflection_res_x", "Water reflection width", "Width of the water reflection.", 0x5f0, Kind::I32, &[c("256", 256.0), c("512", 512.0), c("1024", 1024.0), c("2048", 2048.0)], When::Now),
    untested("water_reflection_res_y", "Water reflection height", "Height of the water reflection.", 0x5f4, Kind::I32, &[c("128", 128.0), c("256", 256.0), c("512", 512.0), c("1024", 1024.0)], When::Now),
    untested("water_reflection_ssr", "Water screen-space reflection", "Screen-space reflections on water.", 0x5f8, Kind::Bool, SWITCH, When::Now),
    untested("water_simulation_quality", "Water simulation quality", "Quality of the water simulation.", 0x604, Kind::I32, QUALITY, When::Reset),
    untested("water_surface_wave_sim_quality", "Water wave simulation", "Quality of the water surface wave simulation.", 0x608, Kind::I32, QUALITY, When::Now),
    untested("water_tessellation_quality", "Water tessellation", "Tessellation of water.", 0x60c, Kind::I32, QUALITY, When::Now),
    untested("weapon_texture_limit", "Weapon texture limit", "Highest texture quality of weapons.", 0x610, Kind::I32, QUALITY, When::Now),
    untested("world_height_shadow_quality", "Height-map shadow quality", "Quality of the world height-map shadows.", 0x614, Kind::F32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Now),
    untested("map_msaa", "Map multisampling", "Multisampling of the map.", 0x618, Kind::Bool, SWITCH, When::Now),
    untested("vrs_enabled", "Variable-rate shading", "Variable-rate shading.", 0x619, Kind::Bool, SWITCH, When::Now),
    untested("timecycle_quality", "Time-of-day quality", "Quality of the time-of-day effects.", 0x61c, Kind::I32, QUALITY, When::Now),
    untested("texture_level_bias", "Texture level bias", "Texture level bias added by hand (below 0 sharper, above 0 blurrier).", 0x620, Kind::F32, &[c("-2", -2.0), c("-1", -1.0), c("-0.5", -0.5), c("0", 0.0), c("0.5", 0.5), c("1", 1.0)], When::Now),
];

#[cfg(test)]
mod auto_output_tests {
    use super::{SERIES_S_AUTO_PIXELS, auto_output_size};

    #[test]
    fn a_listed_monitor_size_is_taken_else_the_largest_listed_one_inside_it() {
        for (monitor, auto) in [
            ((2560, 1600), (2560, 1440)),
            ((1920, 1080), (1920, 1080)),
            ((3840, 2160), (3840, 2160)),
            ((3440, 1440), (3440, 1440)),
            ((1366, 768), (1280, 720)),
            ((2560, 1080), (1920, 1080)),
            ((5120, 1440), (5120, 1440)),
            ((1920, 1200), (1920, 1080)),
            ((7680, 4320), (3840, 2160)),
        ] {
            assert_eq!(auto_output_size(monitor, None), Some(auto), "{monitor:?}");
        }
    }

    #[test]
    fn every_size_offered_is_the_titles_a_wide_or_a_16_10_one() {
        use super::{SETTINGS, TITLE_SIZES, listed_within, size_of, title_lists};
        let choices = SETTINGS.iter().find(|s| s.key == "resolution").unwrap().choices;
        let sizes: Vec<(u32, u32)> = choices.iter().map(|c| size_of(c.value)).collect();
        assert!(sizes.windows(2).all(|two| two[0].0 * two[0].1 > two[1].0 * two[1].1), "the largest first");
        assert!(TITLE_SIZES.iter().all(|s| sizes.contains(s)));
        for (c, (w, h)) in choices.iter().zip(sizes) {
            assert_eq!(c.text, format!("{w}x{h}"));
            // (16:10: the native engine's, a MacBook's own among them; this one gives the title the largest of its own that fits, between bars.)
            assert!(title_lists(w, h) || w * 9 > h * 16 || w * 10 == h * 16, "{}", c.text);
            assert!(title_lists(listed_within(w, h).0, listed_within(w, h).1));
        }
        assert_eq!(listed_within(3440, 1440), (2560, 1440));
        assert_eq!(listed_within(2560, 1080), (1920, 1080));
        assert_eq!([(3840, 2400), (2560, 1600), (1920, 1200), (1280, 800)].map(|(w, h)| listed_within(w, h)), [(3840, 2160), (2560, 1440), (1920, 1080), (1280, 720)]);
        assert_eq!(listed_within(640, 480), (1280, 720));
    }

    #[test]
    fn a_monitor_below_every_listed_size_keeps_the_title_s_own() {
        assert_eq!(auto_output_size((1024, 768), None), None);
        assert_eq!(auto_output_size((1080, 1920), None), None);
        assert_eq!(auto_output_size((0, 0), None), None);
    }

    #[test]
    fn series_s_takes_at_most_1080p_s_pixels() {
        let s = Some(SERIES_S_AUTO_PIXELS);
        assert_eq!(auto_output_size((3840, 2160), s), Some((1920, 1080)));
        assert_eq!(auto_output_size((2560, 1600), s), Some((1920, 1080)));
        assert_eq!(auto_output_size((3440, 1440), s), Some((1920, 1080)));
        assert_eq!(auto_output_size((2560, 1440), s), Some((1920, 1080)));
        assert_eq!(auto_output_size((1920, 1080), s), Some((1920, 1080)));
        assert_eq!(auto_output_size((1366, 768), s), Some((1280, 720)));
    }
}

#[cfg(test)]
mod ps5_pro_tests {
    use super::*;

    /// The number of `text` among the choices of the option `key`.
    fn value(key: &str, text: &str) -> f64 {
        let s = SETTINGS.iter().find(|s| s.key == key).unwrap_or_else(|| panic!("{key} is no option"));
        s.choices.iter().find(|c| c.text == text).unwrap_or_else(|| panic!("{key} has no {text}")).value
    }

    /// Every key is an option of the title's own with that value, once, by its
    /// current name.
    #[test]
    fn every_key_and_value_of_the_preset_is_in_the_table() {
        for (n, &(key, text)) in PS5_PRO.iter().enumerate() {
            value(key, text);
            assert!(PS5_PRO[..n].iter().all(|(k, _)| *k != key), "{key} twice");
            assert_eq!(renamed_key(key), None, "{key} is an old name");
            let s = SETTINGS.iter().find(|s| s.key == key).unwrap();
            assert!(matches!(s.target, Target::Field { .. }), "{key} is not the title's");
        }
    }

    #[test]
    fn the_presets_own_option_has_its_key() {
        let s = SETTINGS.iter().find(|s| s.target == Target::PicturePreset).expect("the option");
        assert_eq!(s.key, PICTURE_PRESET);
        assert!(PS5_PRO.iter().all(|(k, _)| *k != PICTURE_PRESET));
        for &(key, text) in PS5_PRO_ON_RADEON {
            let def = SETTINGS.iter().find(|d| d.key == key).unwrap_or_else(|| panic!("{key} is no option"));
            assert!(def.choices.iter().any(|c| c.text == text), "{key} is never {text}");
            assert!(PS5_PRO_KEPT_BY_TITLE.iter().all(|(k, _)| *k != key), "{key} would stay behind in the title's file");
            assert_eq!(of_ps5_pro(key, true), Some(text));
            assert_ne!(of_ps5_pro(key, false), Some(text), "{key} has no need of a line here");
        }
        assert_eq!([true, false].map(|radeon| of_ps5_pro("mirror_quality", radeon)), [Some("high"); 2]);
        assert_eq!(of_ps5_pro("no_option", true), None);
    }

    /// What the player picks for himself is the launcher's to write, and what
    /// the preset leaves at default stays out.
    #[test]
    fn the_preset_leaves_the_players_choices_and_the_defaults() {
        for key in [
            "resolution", "frame_rate", "upscaler", "upscaler_mode", "upscaler_sharpening", "frame_generation",
            "frame_generator", "reflex", "texture_detail", "rt_local_shadows", "tree_quality", "imposter_quality",
            "alpha_transmission",
        ] {
            assert!(SETTINGS.iter().any(|s| s.key == key), "{key} is no option");
            assert!(PS5_PRO.iter().all(|(k, _)| *k != key), "{key} is in the preset");
        }
    }

    /// A switch or number of the preset that is not the console's own has the
    /// console's beside it, for the title may have saved it.
    #[test]
    fn what_the_title_saves_of_the_preset_has_its_own_value() {
        for &(key, text) in PS5_PRO_KEPT_BY_TITLE {
            let own = value(key, text);
            // (Not in the preset: one taken out of it since, which an earlier run may have saved.)
            // (Asynchronous compute: the console's own in the preset since 2.1.2, kept for a file an
            // earlier preset, which had it off, may have saved.)
            if let Some(ours) = PS5_PRO.iter().find(|(k, _)| *k == key && *k != "async_compute_enabled") {
                assert_ne!(own, value(key, ours.1), "{key}");
            }
        }
        // Fog and exhaust: the console's own ray marching, put back where an earlier preset had it on.
        let fog = "volumetrics_raymarch_resolution_unclamped";
        assert!(PS5_PRO.iter().all(|(k, _)| *k != fog));
        assert!(PS5_PRO_KEPT_BY_TITLE.contains(&(fog, "off")));
        // The console's own already (read in the title's file).
        let same = [
            "shadow_alpha_tinted_shadows", "shadow_particle_shadows", "rt_dynamic_shadows", "tree_tessellation_enabled",
            "damage_models_enabled", "motion_blur",
        ];
        for &(key, _) in PS5_PRO {
            let s = SETTINGS.iter().find(|s| s.key == key).unwrap();
            let saved = matches!(s.target, Target::Field { kind: Kind::Bool | Kind::F32 | Kind::U32, .. });
            let kept = PS5_PRO_KEPT_BY_TITLE.iter().any(|(k, _)| *k == key);
            assert_eq!(saved, kept || same.contains(&key), "{key}");
        }
    }
}

#[cfg(test)]
mod mac_tests {
    use super::*;

    #[test]
    fn what_a_mac_has_names_options_and_choices_that_are_there_once() {
        for (n, &(key, has)) in ON_A_MAC.iter().enumerate() {
            let s = SETTINGS.iter().find(|s| s.key == key).unwrap_or_else(|| panic!("{key} is no option"));
            assert!(ON_A_MAC[..n].iter().all(|(k, _)| *k != key), "{key} twice");
            if let OnMac::Only(texts) = has {
                assert!(!texts.is_empty() && texts.len() < s.choices.len(), "{key}");
                assert!(texts.iter().all(|text| s.choices.iter().any(|c| c.text == *text)), "{key}: {texts:?}");
            }
            assert_ne!(has, OnMac::All, "{key}: said of every option that is not here");
        }
    }

    #[test]
    fn what_needs_a_card_of_nvidias_is_not_for_a_mac() {
        for key in ["reflex", "frame_warp", "neural_rendering", "neural_style", "nvapi_cvv"] {
            assert_eq!(on_a_mac(key), OnMac::Nothing, "{key}");
            assert!(!on_a_mac(key).has("on"));
        }
        for s in SETTINGS.iter().filter(|s| s.key.starts_with("neural_")) {
            assert_eq!(on_a_mac(s.key), OnMac::Nothing, "{}", s.key);
        }
        assert_eq!(on_a_mac("fsr_rr"), OnMac::Nothing, "AMD's own cards alone have it");
        assert!(on_a_mac("upscaler").has("dlss"), "MetalFX goes by that name");
        assert!(on_a_mac("dlss_rr").has("on"), "MetalFX takes the grain out of traced light too");
        assert!(!on_a_mac("upscaler").has("xess"));
        assert!(["fsr", "mvfg"].iter().all(|made_by| on_a_mac("frame_generator").has(made_by)) && !on_a_mac("frame_generator").has("xefg"));
        assert!(on_a_mac("color_saturation").has("0.5") && on_a_mac("no such option").has("on"));
        // Whatever a Mac has not of it, an option can be left alone.
        assert!(["upscaler", "reflex"].iter().all(|key| on_a_mac(key).has("default")));
    }
}

#[cfg(test)]
mod renamed_tests {
    use super::{RENAMED_KEYS, SETTINGS, renamed_key};

    #[test]
    fn a_renamed_key_leads_to_an_option_and_its_old_key_is_no_option() {
        for &(old, new) in RENAMED_KEYS {
            assert!(SETTINGS.iter().any(|s| s.key == new), "{new} is no option");
            assert!(SETTINGS.iter().all(|s| s.key != old), "{old} is still an option");
            assert_eq!(renamed_key(old), Some(new));
        }
        assert_eq!(renamed_key("texture_distance_all"), None);
    }

    #[test]
    fn a_texture_distance_key_spells_its_label() {
        // "Texture distance, high mat." is texture_distance_high_mat.
        for s in SETTINGS.iter().filter(|s| s.label.starts_with("Texture distance, ")) {
            let tail: String = s.label["Texture distance, ".len()..]
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
                .collect();
            let tail = tail.trim_matches('_');
            assert_eq!(s.key, format!("texture_distance_{tail}"), "{}", s.label);
        }
    }
}

#[cfg(test)]
mod look_tests {
    use super::*;

    fn option(key: &str) -> &'static Setting {
        SETTINGS.iter().find(|s| s.key == key).unwrap_or_else(|| panic!("{key} is no option"))
    }

    #[test]
    fn a_look_names_colour_options_once_and_values_they_have() {
        for look in LOOKS {
            let mut seen: Vec<&str> = Vec::new();
            for &(key, text) in look.values {
                let def = option(key);
                assert!(matches!(def.target, Target::Color(_)), "{}: {key} is no colour option", look.key);
                assert!(def.choices.iter().any(|c| c.text == text), "{}: {key} has no value {text}", look.key);
                assert_ne!(def.target.layer_default(), Some(text), "{}: {key} is at its default", look.key);
                assert!(!seen.contains(&key), "{}: {key} twice", look.key);
                seen.push(key);
            }
            assert!(!seen.is_empty(), "{} changes nothing", look.key);
            // A colour goes with its strength, and the other way round.
            for (colour, strength) in [
                ("color_tint", "color_tint_strength"),
                ("color_shadow_tint", "color_split"),
                ("color_light_tint", "color_split"),
            ] {
                assert!(!seen.contains(&colour) || seen.contains(&strength), "{}: {colour} shows nothing", look.key);
            }
        }
        for (i, look) in LOOKS.iter().enumerate() {
            assert!(LOOKS[..i].iter().all(|other| other.key != look.key), "{} twice", look.key);
        }
    }
}

#[cfg(test)]
mod neural_tests {
    use super::*;

    #[test]
    fn frame_warp_s_reach_is_live_and_1_9_degrees_where_nothing_is_said() {
        let reach = SETTINGS.iter().find(|s| s.key == "frame_warp_reach").unwrap();
        assert_eq!((reach.page, reach.when), (Page::Picture, When::Now));
        assert_eq!(reach.target.layer_default(), Some("1.9"));
        assert_eq!(reach.env, Some("LEONIDA_FRAME_WARP_MAX_DEG"));
        assert!(!reach.target.in_block() && !reach.at_launch());
        let values: Vec<f64> = reach.choices.iter().map(|c| c.value).collect();
        assert_eq!(values, [1.0, 1.5, 1.9, 2.5, 3.0, 4.0]);
        assert!(reach.choices.iter().all(|c| c.text.parse::<f64>() == Ok(c.value)));
    }

    /// What a player who touches nothing has is what there was before these three rows: the network at the output's
    /// size, the local contrast with light and colour, no mask.
    #[test]
    fn neural_rendering_controls_are_live_and_default_to_what_there_was() {
        for (key, default) in [("neural_scale", "100%"), ("neural_local_tone", "auto"), ("neural_auto_mask", "off"), ("neural_keep_lights", "off"), ("neural_force", "off"), ("neural_skin", "0.5")] {
            let def = SETTINGS.iter().find(|s| s.key == key).unwrap();
            assert_eq!((def.page, def.when), (Page::Picture, When::Now), "{key}");
            assert_eq!(def.target.layer_default(), Some(default), "{key}");
            assert!(def.choices.iter().any(|c| c.text == default), "{key}");
            assert!(!def.target.in_block() && !def.at_launch(), "{key}");
            assert!(def.env.is_some_and(|e| e.starts_with("LEONIDA_DLSS_NR_")), "{key}");
        }
    }
}

#[cfg(test)]
mod hdr_tests {
    use super::*;

    #[test]
    fn hdr_picture_settings_are_live_and_in_order() {
        for (key, offset, first, last) in [
            ("hdr_brightness", Some(0x474), 0.0, 100.0),
            ("hdr_peak_brightness", Some(0x484), 400.0, 4000.0),
            ("hdr_black_level", Some(0x488), 0.0, 100.0),
            ("hdr_paper_white", None, 80.0, 500.0),
        ] {
            let def = SETTINGS.iter().find(|s| s.key == key).expect(key);
            assert_eq!((def.page, def.when), (Page::Picture, When::Now), "{key}");
            match offset {
                Some(at) => assert_eq!(def.target, field(at, Kind::U32), "{key}"),
                None => {
                    assert_eq!(def.target, Target::HdrPaperWhite);
                    assert!(!def.target.in_block());
                    assert_eq!(def.env, Some("LEONIDA_HDR_PAPER_WHITE"));
                }
            }
            assert_eq!(def.choices.first().map(|c| c.value), Some(first), "{key}");
            assert_eq!(def.choices.last().map(|c| c.value), Some(last), "{key}");
            assert!(def.choices.windows(2).all(|w| w[0].value < w[1].value), "{key}");
        }
        let hdr = SETTINGS.iter().position(|s| s.key == "hdr").unwrap();
        assert_eq!(SETTINGS[hdr].target.layer_default(), Some("off"));
        assert_eq!(Target::HdrPaperWhite.layer_default(), Some("150"));
        assert!(SETTINGS[hdr + 1..hdr + 5].iter().all(|s| s.key.starts_with("hdr_")));
    }
}
