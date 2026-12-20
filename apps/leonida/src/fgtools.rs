//! Frame generation tools the player installed next to `leonida.exe`: MFG
//! Unlocker and OptiScaler (docs/frame-generation.md). Neither ships with
//! leonida; this module finds them, decides what to do about them and says so.
//! `mods` acts on the decision.
//!
//! - A file counts as one of the tools only by its version resource
//!   ([`identify`]: `ProductName` / `OriginalFilename`), never by its file
//!   name: `winmm.dll` and `dxgi.dll` are proxy names many mods use.
//! - `OptiScaler.ini` says what OptiScaler does with frame generation
//!   ([`parse_ini`], [`Route`]). With `FGInput=dlssg` (or `nukems`) it stands
//!   in for DLSS-G behind NVIDIA Streamline, so leonida's DLSS frame
//!   generation must go through the Streamline backend: on the ngx path
//!   OptiScaler never sees it.
//! - MFG Unlocker found without being asked for is used on RTX 20/30 only
//!   ([`unlocker_choice`]): RTX 40 has DLSS-G 2x of its own and RTX 50 multi
//!   frame generation, so there it is reported and left alone, as the
//!   launcher's default does.
//! - [`plan`] turns all of that into plain data (backend pick, log lines, the
//!   menu's status sentence) and [`summary`] / [`report_json`] say it in one
//!   line and for the launcher (`leonida fg-tools --json`).
//!
//! Nothing here loads a library. A folder without either tool finds nothing
//! and changes nothing.

use std::path::{Path, PathBuf};

use leonida_hle::mfg::Arch;

/// A frame generation tool, as its version resource names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// MFG Unlocker (`MFGUnlocker.dll`, often installed as `winmm.dll`).
    MfgUnlocker,
    /// OptiScaler (`OptiScaler.dll`, installed under a proxy name).
    OptiScaler,
}

/// A file known as a [`Tool`], with the version its resource gives
/// (`ProductVersion`, else `FileVersion`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identified {
    pub tool: Tool,
    pub version: Option<String>,
}

/// The file names OptiScaler is installed under next to a program (the names
/// its installer offers, and its own two).
const OPTISCALER_NAMES: [&str; 9] = [
    "dxgi.dll",
    "winmm.dll",
    "version.dll",
    "dbghelp.dll",
    "d3d12.dll",
    "wininet.dll",
    "winhttp.dll",
    "OptiScaler.dll",
    "OptiScaler.asi",
];

/// At most this much of a `.rsrc` section is read (MFG Unlocker 1.7.x keeps
/// several MiB of data in its resources).
const RSRC_LIMIT: u64 = 48 << 20;

fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    let b = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// File offset and size of a PE image's `.rsrc` section, from its first
/// bytes (`headers`).
fn rsrc_range(headers: &[u8]) -> Option<(u64, u64)> {
    if le16(headers, 0)? != 0x5A4D {
        return None;
    }
    let nt = le32(headers, 0x3C)? as usize;
    if le32(headers, nt)? != 0x0000_4550 {
        return None;
    }
    let count = usize::from(le16(headers, nt.checked_add(6)?)?);
    let optional = usize::from(le16(headers, nt.checked_add(20)?)?);
    let table = nt.checked_add(24)?.checked_add(optional)?;
    (0..count).find_map(|n| {
        let at = table.checked_add(n.checked_mul(40)?)?;
        if headers.get(at..at.checked_add(8)?)? != b".rsrc\0\0\0" {
            return None;
        }
        let size = le32(headers, at + 16)?;
        let offset = le32(headers, at + 20)?;
        (size != 0 && offset != 0).then_some((u64::from(offset), u64::from(size)))
    })
}

/// The value of `key` in a version resource's string table, searched for in
/// the bytes of a `.rsrc` section: the key in UTF-16 with its NUL, at most
/// one NUL word of padding, then the value up to its NUL. The last match
/// wins. Only `.rsrc` is searched, because elsewhere in an image the same
/// words can be program data (MFG Unlocker names OptiScaler's product to
/// recognise it).
fn rsrc_string(rsrc: &[u8], key: &str) -> Option<String> {
    let needle: Vec<u8> = key
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut found = None;
    let mut from = 0;
    while let Some(at) = rsrc
        .get(from..)
        .and_then(|rest| rest.windows(needle.len()).position(|w| w == needle))
    {
        let mut start = from + at + needle.len();
        from = start;
        if le16(rsrc, start) == Some(0) {
            start += 2;
        }
        let value: Vec<u16> = (0..128)
            .map_while(|n| le16(rsrc, start + n * 2).filter(|&c| c != 0))
            .collect();
        if !value.is_empty() {
            found = Some(String::from_utf16_lossy(&value));
        }
    }
    found
}

/// The tool named by `ProductName` (`product`) or `OriginalFilename`
/// (`original`), compared whole and without regard to case.
fn tool_named(product: Option<&str>, original: Option<&str>) -> Option<Tool> {
    let is = |value: Option<&str>, name: &str| {
        value.is_some_and(|v| v.trim().eq_ignore_ascii_case(name))
    };
    if is(product, "MFG Unlocker") || is(original, "MFGUnlocker.dll") {
        Some(Tool::MfgUnlocker)
    } else if is(product, "OptiScaler") || is(original, "OptiScaler.dll") {
        Some(Tool::OptiScaler)
    } else {
        None
    }
}

/// What the `.rsrc` section `rsrc` says the file is.
fn identify_rsrc(rsrc: &[u8]) -> Option<Identified> {
    let tool = tool_named(
        rsrc_string(rsrc, "ProductName").as_deref(),
        rsrc_string(rsrc, "OriginalFilename").as_deref(),
    )?;
    let version = rsrc_string(rsrc, "ProductVersion")
        .or_else(|| rsrc_string(rsrc, "FileVersion"))
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    Some(Identified { tool, version })
}

/// What the file at `path` is, by its version resource; `None` for any other
/// file and for one that cannot be read. Only the headers and the `.rsrc`
/// section are read; nothing is loaded or run.
pub fn identify(path: &Path) -> Option<Identified> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let mut headers = Vec::new();
    file.by_ref().take(8192).read_to_end(&mut headers).ok()?;
    let (offset, size) = rsrc_range(&headers)?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut rsrc = Vec::new();
    file.take(size.min(RSRC_LIMIT))
        .read_to_end(&mut rsrc)
        .ok()?;
    identify_rsrc(&rsrc)
}

/// The frame generation keys of `OptiScaler.ini`; `None` where a key is
/// missing or left at `auto`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptiIni {
    /// `[FrameGen] Enabled`.
    pub enabled: Option<bool>,
    /// `[FrameGen] FGInput`, lowercase (`dlssg`, `nukems`, `fsrfg`, `upscaler`, `nofg`, ...).
    pub input: Option<String>,
    /// `[FrameGen] FGOutput`, lowercase (`xefg`, `fsrfg`, `nukems`, `nofg`).
    pub output: Option<String>,
    /// `[XeFG] InterpolationCount`: frames XeFG generates for each real one.
    pub interpolation: Option<u32>,
    /// `[DLSS] RenderPresetForAll` when `RenderPresetOverride=true` and the
    /// preset is not 0 (default): DLSS then runs with OptiScaler's preset.
    pub dlss_preset: Option<u32>,
}

/// Reads `OptiScaler.ini` ([`OptiIni`]): sections and keys in any case, `;`
/// and `#` lines are comments, `auto` and an empty value count as unset.
pub fn parse_ini(text: &str) -> OptiIni {
    let mut ini = OptiIni::default();
    let mut section = String::new();
    let mut preset_override = false;
    let mut preset = None;
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.split(']').next()) {
            section = name.trim().to_ascii_lowercase();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() || value == "auto" {
            continue;
        }
        let flag = match value.as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        };
        match (section.as_str(), key.as_str()) {
            ("framegen", "enabled") => ini.enabled = flag,
            ("framegen", "fginput") => ini.input = Some(value),
            ("framegen", "fgoutput") => ini.output = Some(value),
            ("xefg", "interpolationcount") => {
                ini.interpolation = value.parse().ok().filter(|n| (1..=8).contains(n))
            }
            ("dlss", "renderpresetoverride") => preset_override = flag == Some(true),
            ("dlss", "renderpresetforall") => {
                preset = value.parse::<u32>().ok().filter(|&n| n != 0)
            }
            _ => {}
        }
    }
    ini.dlss_preset = preset.filter(|_| preset_override);
    ini
}

/// What OptiScaler does with frame generation, by its ini.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Nothing: off, or no input or output named.
    Off,
    /// It stands in for DLSS-G behind Streamline (`FGInput=dlssg`/`nukems`)
    /// and makes the frames with its output: leonida's DLSS frame generation
    /// through the Streamline backend is what drives it.
    ThroughStreamline,
    /// It takes its inputs elsewhere (the upscaler, FSR frame generation) and
    /// presents the frames itself; leonida's frame generation is not involved.
    ItsOwn,
}

impl Route {
    /// The word `report_json` gives.
    pub fn word(self) -> &'static str {
        match self {
            Route::Off => "off",
            Route::ThroughStreamline => "through_streamline",
            Route::ItsOwn => "its_own",
        }
    }
}

impl OptiIni {
    pub fn route(&self) -> Route {
        let named = |v: &Option<String>| v.as_deref().filter(|v| *v != "nofg").map(str::to_owned);
        let (Some(input), Some(_)) = (named(&self.input), named(&self.output)) else {
            return Route::Off;
        };
        if self.enabled != Some(true) {
            return Route::Off;
        }
        if matches!(input.as_str(), "dlssg" | "nukems") {
            Route::ThroughStreamline
        } else {
            Route::ItsOwn
        }
    }

    /// The generator `FGOutput` names.
    fn generator(&self) -> &'static str {
        match self.output.as_deref() {
            Some("xefg") => "XeSS frame generation (XeFG)",
            Some("fsrfg") => "FSR frame generation",
            Some("nukems") => "FSR 3 frame generation (dlssg-to-fsr3)",
            _ => "its own generator",
        }
    }
}

/// OptiScaler found next to `leonida.exe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptiFound {
    pub dll: PathBuf,
    pub version: Option<String>,
    /// Its `OptiScaler.ini`, if there is one.
    pub ini: Option<OptiIni>,
}

/// MFG Unlocker found in leonida's own folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockerFound {
    pub dll: PathBuf,
    pub version: Option<String>,
}

/// The tools found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub unlocker: Option<UnlockerFound>,
    pub optiscaler: Option<OptiFound>,
}

/// Where an MFG Unlocker nobody asked for is looked for: leonida's own folders
/// only (`<bin>\mfg`, `<root>\mfg`, then `winmm.dll` next to `leonida.exe`).
/// The `%LOCALAPPDATA%` folders belong to other programs or older installs and
/// are searched only when the player asks for the unlocker.
fn unlocker_places(bin: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![bin.join("mfg")];
    if let Some(root) = bin.parent() {
        dirs.push(root.join("mfg"));
    }
    let mut places: Vec<PathBuf> = dirs
        .iter()
        .flat_map(|dir| [dir.join("winmm.dll"), dir.join("MFGUnlocker.dll")])
        .collect();
    places.push(bin.join("winmm.dll"));
    places
}

/// The tools in `bin` (the folder of `leonida.exe`), with `identify` telling
/// what a file is and `read` reading a text file.
pub fn find_in(
    bin: &Path,
    identify: &dyn Fn(&Path) -> Option<Identified>,
    read: &dyn Fn(&Path) -> Option<String>,
) -> Found {
    let unlocker = unlocker_places(bin).into_iter().find_map(|dll| {
        identify(&dll)
            .filter(|i| i.tool == Tool::MfgUnlocker)
            .map(|i| UnlockerFound {
                dll,
                version: i.version,
            })
    });
    let optiscaler = OPTISCALER_NAMES
        .iter()
        .map(|name| bin.join(name))
        .find_map(|dll| {
            let found = identify(&dll).filter(|i| i.tool == Tool::OptiScaler)?;
            let ini = read(&bin.join("OptiScaler.ini")).map(|text| parse_ini(&text));
            Some(OptiFound {
                dll,
                version: found.version,
                ini,
            })
        });
    Found {
        unlocker,
        optiscaler,
    }
}

/// The folder of this `leonida.exe`.
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

/// The tools next to this `leonida.exe`, looked for once.
pub fn found() -> &'static Found {
    static FOUND: std::sync::OnceLock<Found> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| {
        let Some(bin) = exe_dir() else {
            return Found::default();
        };
        find_in(
            &bin,
            &|p| p.is_file().then(|| identify(p)).flatten(),
            &|p| {
                std::fs::read(p)
                    .ok()
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            },
        )
    })
}

/// OptiScaler in `found` makes frames by itself ([`Route::ItsOwn`]): the
/// recommended settings then propose no frame generation of leonida's
/// (`leonida_hle::settings::recommend::propose`).
pub fn optiscaler_generates(found: &Found) -> bool {
    found
        .optiscaler
        .as_ref()
        .and_then(|o| o.ini.as_ref())
        .is_some_and(|ini| ini.route() == Route::ItsOwn)
}

/// What is done with MFG Unlocker at the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnlockerChoice {
    /// The player asked for it (`LEONIDA_MFG_UNLOCKER=1` or a DLL path, the
    /// menu, the launcher): the usual search, as before detection.
    Asked,
    /// The player said off (`LEONIDA_MFG_UNLOCKER=0`, the menu's Off).
    SaidOff,
    /// Found in leonida's folders on an RTX 20/30 card: used as if asked for.
    Auto,
    /// Found, but this card is not an RTX 20/30: left alone.
    NotForThisCard,
    /// Not asked for and not found.
    None,
}

impl UnlockerChoice {
    /// The unlocker is to be loaded.
    pub fn wanted(self) -> bool {
        matches!(self, UnlockerChoice::Asked | UnlockerChoice::Auto)
    }

    /// The word `report_json` gives.
    pub fn word(self) -> &'static str {
        match self {
            UnlockerChoice::Asked => "asked",
            UnlockerChoice::SaidOff => "said_off",
            UnlockerChoice::Auto => "auto",
            UnlockerChoice::NotForThisCard => "not_for_this_card",
            UnlockerChoice::None => "none",
        }
    }
}

/// The rule for MFG Unlocker: the player's word first (`asked`, `said_off`),
/// then an unlocker `found` in leonida's folders is used on RTX 20/30 only.
/// RTX 40/50 are never switched to it by detection: they generate frames
/// with DLSS-G themselves and the launcher keeps the unlocker off there.
pub fn unlocker_choice(found: bool, said_off: bool, asked: bool, arch: Arch) -> UnlockerChoice {
    if asked {
        UnlockerChoice::Asked
    } else if said_off {
        UnlockerChoice::SaidOff
    } else if !found {
        UnlockerChoice::None
    } else if arch == Arch::AmpereTuring {
        UnlockerChoice::Auto
    } else {
        UnlockerChoice::NotForThisCard
    }
}

/// How a line of [`Plan`] is logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
}

/// What leonida does about OptiScaler and an unlocker on this card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The Streamline backend is picked (`leonida_hle::slfg::prefer`).
    pub streamline: bool,
    /// Log lines, in order.
    pub lines: Vec<(Level, String)>,
    /// The sentence for the menu's frame generation status
    /// (`leonida_hle::mfg::set_optiscaler`) when OptiScaler is there.
    pub note: Option<String>,
    /// leonida's frame generation is held off for the run
    /// (`leonida_gpu::dlssfg::hold_for_optiscaler`): OptiScaler generates
    /// frames by itself and the player did not ask for leonida's as well.
    pub hold_fg: bool,
}

/// What [`plan`] knows of the run.
#[derive(Debug, Clone, Copy)]
pub struct Run<'a> {
    /// An external MFG Unlocker is (or will be) loaded.
    pub unlocker: bool,
    /// The card (`leonida_hle::mfg::arch`).
    pub arch: Arch,
    /// `LEONIDA_FG_BACKEND` when a backend is named (environment or menu).
    pub backend: Option<&'a str>,
    /// Streamline's files: found, or the first one missing
    /// (`leonida_hle::slfg::find_runtime`).
    pub streamline: Result<(), &'a leonida_hle::slfg::MissingFile>,
    /// The player asked for leonida's frame generation for this start:
    /// `LEONIDA_FRAME_GENERATION` is set ([`fg_asked_by_env`]). A count in
    /// `settings.ini` is not that: the recommended settings write the same
    /// line as the player or the menu does, so it cannot say who chose it.
    pub fg_explicit: bool,
}

/// The variable that asks for leonida's frame generation at the start.
pub const FG_VAR: &str = "LEONIDA_FRAME_GENERATION";

/// [`FG_VAR`]'s value counts as the player's own choice: set and not empty
/// (an empty variable is unset, as for the menu).
pub fn fg_asked_by_env(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| !v.to_string_lossy().trim().is_empty())
}

const GUIDE: &str = "docs/frame-generation.md";

/// `backend` names something other than Streamline.
fn names_other_backend(backend: Option<&str>) -> bool {
    backend.is_some_and(|b| !matches!(b.trim().to_ascii_lowercase().as_str(), "streamline" | "sl"))
}

/// What leonida does about the tools found. `optiscaler` is `None` without
/// OptiScaler and `Some(None)` with OptiScaler but no `OptiScaler.ini`.
///
/// - OptiScaler standing in for DLSS-G (`Route::ThroughStreamline`): the
///   Streamline backend is picked unless a backend is named; a named `ngx`
///   backend or a missing Streamline file is warned of (OptiScaler then sees
///   no frame generation).
/// - OptiScaler generating by itself (`Route::ItsOwn`): leonida's frame
///   generation is held off for the run ([`Plan::hold_fg`]) unless the
///   player asked for it with [`FG_VAR`]; either way it is warned of.
/// - A DLSS preset forced in `OptiScaler.ini`: warned of, since it overrides
///   leonida's and is the first thing to undo if the picture shimmers.
/// - An external unlocker on RTX 20/30 without OptiScaler's DLSS-G route: its
///   own DLSS-G start can fail on these cards and its XeFG route needs
///   OptiScaler, so this is warned of with what to add.
pub fn plan(optiscaler: Option<Option<&OptiIni>>, run: Run) -> Plan {
    let mut plan = Plan::default();
    let mut say = |level, text: String| plan.lines.push((level, text));
    let route = optiscaler.flatten().map_or(Route::Off, OptiIni::route);
    match optiscaler {
        None => {}
        Some(None) => {
            say(
                Level::Info,
                format!(
                    "OptiScaler is next to leonida.exe without an OptiScaler.ini: no frames are generated until its menu (Insert) or that file turns it on ({GUIDE})"
                ),
            );
            plan.note = Some("OptiScaler: present, no OptiScaler.ini (frame generation as its Insert menu says).".to_owned());
        }
        Some(Some(ini)) => {
            let input = ini.input.as_deref().unwrap_or("auto");
            let output = ini.output.as_deref().unwrap_or("auto");
            match route {
                Route::Off => {
                    let enabled = ini.enabled.map_or("auto".to_owned(), |b| b.to_string());
                    say(
                        Level::Info,
                        format!(
                            "OptiScaler is next to leonida.exe with its frame generation off ([FrameGen] Enabled={enabled}, FGInput={input}, FGOutput={output}): frame generation is leonida's alone"
                        ),
                    );
                    plan.note = Some(
                        "OptiScaler: present, its frame generation off in OptiScaler.ini."
                            .to_owned(),
                    );
                }
                Route::ThroughStreamline => {
                    let generator = ini.generator();
                    let times = ini
                        .interpolation
                        .filter(|_| ini.output.as_deref() == Some("xefg"))
                        .map_or(String::new(), |n| {
                            format!(", {}x set in OptiScaler.ini", n + 1)
                        });
                    say(
                        Level::Info,
                        format!(
                            "OptiScaler stands in for DLSS frame generation (FGInput={input}) and makes the frames with {generator} (FGOutput={output}{times})"
                        ),
                    );
                    plan.note = Some(format!(
                        "OptiScaler: frames made by {generator} from DLSS-G's inputs{times} (Insert opens its menu)."
                    ));
                    if names_other_backend(run.backend) {
                        say(
                            Level::Warn,
                            format!(
                                "OptiScaler: LEONIDA_FG_BACKEND={} keeps frame generation on leonida's ngx path, where OptiScaler (FGInput={input}) sees none: unset it or choose Streamline ({GUIDE})",
                                run.backend.unwrap_or_default().trim()
                            ),
                        );
                    } else if let Err(missing) = run.streamline {
                        let searched: Vec<String> = missing
                            .searched
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect();
                        let searched = if searched.is_empty() {
                            "no folder".to_owned()
                        } else {
                            searched.join(", ")
                        };
                        say(
                            Level::Warn,
                            format!(
                                "OptiScaler: Streamline's {} was not found (looked in: {searched}), so frame generation stays on leonida's ngx path, where OptiScaler (FGInput={input}) sees none\n  put sl.interposer.dll, sl.common.dll, sl.dlss_g.dll, sl.reflex.dll and sl.pcl.dll in the streamline folder next to leonida.exe ({GUIDE})",
                                missing.file
                            ),
                        );
                    } else if run.backend.is_none() {
                        plan.streamline = true;
                        say(
                            Level::Info,
                            "frame generation: Streamline backend picked for OptiScaler (LEONIDA_FG_BACKEND not set); turn frame generation on with the DLSS generator in the menu".to_owned(),
                        );
                    }
                }
                Route::ItsOwn if run.fg_explicit => {
                    say(
                        Level::Warn,
                        format!(
                            "OptiScaler generates frames by itself (FGInput={input}, FGOutput={output}) and {FG_VAR} asks for leonida's as well: both generate, so frames come out of step; unset {FG_VAR} or turn OptiScaler's off ([FrameGen] Enabled=false) ({GUIDE})"
                        ),
                    );
                    plan.note = Some(format!(
                        "OptiScaler: generates frames by itself (FGInput={input}), and {FG_VAR} keeps this setting on too: both generate."
                    ));
                }
                Route::ItsOwn => {
                    plan.hold_fg = true;
                    say(
                        Level::Warn,
                        format!(
                            "OptiScaler generates frames by itself (FGInput={input}, FGOutput={output}): leonida's frame generation is paused for this session so that only one generates; to run both anyway, set {FG_VAR} (2x to 6x) or pick a count in F1 while playing ({GUIDE})"
                        ),
                    );
                    plan.note = Some(format!(
                        "OptiScaler: generates frames by itself (FGInput={input}), so this setting is paused for this session."
                    ));
                }
            }
            if let Some(preset) = ini.dlss_preset {
                let letter = char::from_u32(u32::from(b'A') + preset - 1)
                    .filter(char::is_ascii_uppercase)
                    .unwrap_or('?');
                say(
                    Level::Warn,
                    format!(
                        "OptiScaler.ini forces DLSS render preset {preset} ({letter}) for every quality mode ([DLSS] RenderPresetOverride=true), so DLSS uses OptiScaler's preset, not leonida's; if surfaces shimmer since OptiScaler was added, set RenderPresetOverride=auto first ({GUIDE})"
                    ),
                );
            }
        }
    }
    if run.unlocker && run.arch == Arch::AmpereTuring && route != Route::ThroughStreamline {
        say(
            Level::Warn,
            format!(
                "MFG Unlocker on an RTX 20/30 card without OptiScaler standing in for DLSS frame generation: the unlocker's own DLSS-G start can fail on these cards (\"DLSS frame generation could not start on this GPU\") and its XeFG route needs OptiScaler\n  add OptiScaler next to leonida.exe with [FrameGen] Enabled=true, FGInput=dlssg, FGOutput=xefg, or pick the FSR frame generator ({GUIDE})"
            ),
        );
    }
    plan
}

/// The card family as said in the log and the report.
pub fn card_family(arch: Arch) -> &'static str {
    match arch {
        Arch::Blackwell => "RTX 50",
        Arch::Ada => "RTX 40",
        Arch::AmpereTuring => "RTX 20/30",
        Arch::Other => "other",
    }
}

/// The word `report_json` gives for the card.
fn card_word(arch: Arch) -> &'static str {
    match arch {
        Arch::Blackwell => "rtx50",
        Arch::Ada => "rtx40",
        Arch::AmpereTuring => "rtx20_30",
        Arch::Other => "other",
    }
}

/// Where the backend comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendChoice {
    /// Named by the player (`LEONIDA_FG_BACKEND`, the menu).
    Named,
    /// Streamline, picked for OptiScaler.
    ForOptiScaler,
    /// Streamline, picked for MFG Unlocker (`mods::fg_choice`).
    ForUnlocker,
    /// Streamline, the default of an RTX 40/50 that has its files
    /// (`leonida_hle::slfg::pick`).
    ForCard,
    /// Leonida's own ngx path.
    Default,
}

/// The backend's name and why, for [`summary`] and [`report_json`].
fn backend_said(choice: BackendChoice, named: Option<&str>) -> (String, &'static str) {
    match choice {
        BackendChoice::Named => {
            let name = named.unwrap_or_default().trim().to_ascii_lowercase();
            let name = if name == "sl" {
                "streamline".to_owned()
            } else {
                name
            };
            (name, "named")
        }
        BackendChoice::ForOptiScaler => ("streamline".to_owned(), "optiscaler"),
        BackendChoice::ForUnlocker => ("streamline".to_owned(), "mfg_unlocker"),
        BackendChoice::ForCard => ("streamline".to_owned(), "rtx_40_50"),
        BackendChoice::Default => ("ngx".to_owned(), "default"),
    }
}

fn versioned(name: &str, version: Option<&str>) -> String {
    version.map_or(name.to_owned(), |v| format!("{name} {v}"))
}

/// The one line that says what was found and what was chosen.
pub fn summary(
    found: &Found,
    arch: Arch,
    unlocker: UnlockerChoice,
    backend: BackendChoice,
    named: Option<&str>,
) -> String {
    let card = card_family(arch);
    let unlocker_said = match (&found.unlocker, unlocker) {
        (_, UnlockerChoice::Asked) => "MFG Unlocker: on (asked for)".to_owned(),
        (Some(u), choice) => {
            let what = versioned("MFG Unlocker", u.version.as_deref());
            let why = match choice {
                UnlockerChoice::Auto => "on (found, RTX 20/30)".to_owned(),
                UnlockerChoice::SaidOff => "off (LEONIDA_MFG_UNLOCKER=0)".to_owned(),
                _ => format!("off (found, not used on {card}; LEONIDA_MFG_UNLOCKER=1 to use it)"),
            };
            format!("{what} at {}: {why}", u.dll.display())
        }
        (None, UnlockerChoice::SaidOff) => "MFG Unlocker: off (LEONIDA_MFG_UNLOCKER=0)".to_owned(),
        (None, _) => "MFG Unlocker: not found".to_owned(),
    };
    let opti_said = match &found.optiscaler {
        None => "OptiScaler: not found".to_owned(),
        Some(o) => {
            let what = versioned("OptiScaler", o.version.as_deref());
            let ini = match &o.ini {
                None => "no OptiScaler.ini".to_owned(),
                Some(ini) => format!(
                    "FGInput={}, FGOutput={}, route {}",
                    ini.input.as_deref().unwrap_or("auto"),
                    ini.output.as_deref().unwrap_or("auto"),
                    ini.route().word()
                ),
            };
            format!("{what} at {} ({ini})", o.dll.display())
        }
    };
    let (name, why) = backend_said(backend, named);
    format!(
        "frame generation tools: card {card}; {unlocker_said}; {opti_said}; backend {name} ({why})"
    )
}

/// `text` as a JSON string.
fn json_str(text: &str) -> String {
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

fn json_opt(value: Option<&str>) -> String {
    value.map_or("null".to_owned(), json_str)
}

/// The report `leonida fg-tools --json` prints, on one line: the card, each
/// tool found (path, version, OptiScaler's ini), what is chosen and why, and
/// the lines [`plan`] logs. The launcher reads it (docs/frame-generation.md).
pub fn report_json(
    found: &Found,
    arch: Arch,
    unlocker: UnlockerChoice,
    backend: BackendChoice,
    named: Option<&str>,
    plan: &Plan,
) -> String {
    let unlocker_found = found.unlocker.as_ref().map_or("null".to_owned(), |u| {
        format!(
            "{{\"path\":{},\"version\":{}}}",
            json_str(&u.dll.display().to_string()),
            json_opt(u.version.as_deref())
        )
    });
    let opti_found = found.optiscaler.as_ref().map_or("null".to_owned(), |o| {
        let ini = o.ini.as_ref().map_or("null".to_owned(), |ini| {
            format!(
                "{{\"enabled\":{},\"fg_input\":{},\"fg_output\":{},\"interpolation\":{},\"dlss_preset\":{},\"route\":{}}}",
                ini.enabled.map_or("null".to_owned(), |b| b.to_string()),
                json_opt(ini.input.as_deref()),
                json_opt(ini.output.as_deref()),
                ini.interpolation.map_or("null".to_owned(), |n| n.to_string()),
                ini.dlss_preset.map_or("null".to_owned(), |n| n.to_string()),
                json_str(ini.route().word())
            )
        });
        format!(
            "{{\"path\":{},\"version\":{},\"ini\":{}}}",
            json_str(&o.dll.display().to_string()),
            json_opt(o.version.as_deref()),
            ini
        )
    });
    let (backend_name, backend_why) = backend_said(backend, named);
    let lines: Vec<String> = plan
        .lines
        .iter()
        .map(|(level, text)| {
            let level = if *level == Level::Warn {
                "warn"
            } else {
                "info"
            };
            format!("{{\"level\":\"{level}\",\"text\":{}}}", json_str(text))
        })
        .collect();
    format!(
        "{{\"card\":\"{}\",\"mfg_unlocker\":{unlocker_found},\"optiscaler\":{opti_found},\"chosen\":{{\"mfg_unlocker\":{},\"mfg_unlocker_why\":\"{}\",\"backend\":{},\"backend_why\":\"{backend_why}\",\"frame_generation_held\":{}}},\"note\":{},\"lines\":[{}],\"summary\":{}}}",
        card_word(arch),
        unlocker.wanted(),
        unlocker.word(),
        json_str(&backend_name),
        plan.hold_fg,
        json_opt(plan.note.as_deref()),
        lines.join(","),
        json_str(&summary(found, arch, unlocker, backend, named))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `.rsrc` string table as the resource compiler lays it out: for each
    /// pair a header, the key and the value in UTF-16 with a NUL, each padded
    /// to 32 bits.
    fn string_table(pairs: &[(&str, &str)]) -> Vec<u8> {
        let mut out = vec![0u8; 6];
        for (key, value) in pairs {
            while out.len() % 4 != 2 {
                out.push(0);
            }
            out.extend([0u8; 6]);
            for text in [key, value] {
                out.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
                while !out.len().is_multiple_of(4) {
                    out.push(0);
                }
            }
        }
        out
    }

    /// A PE file with one section, `.rsrc`, holding `rsrc`.
    fn pe_with_rsrc(rsrc: &[u8]) -> Vec<u8> {
        let mut pe = vec![0u8; 0x400];
        pe[0..2].copy_from_slice(&0x5A4Du16.to_le_bytes());
        pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(&0x4550u32.to_le_bytes());
        pe[0x86..0x88].copy_from_slice(&1u16.to_le_bytes());
        pe[0x94..0x96].copy_from_slice(&0xF0u16.to_le_bytes());
        let table = 0x80 + 24 + 0xF0;
        pe[table..table + 8].copy_from_slice(b".rsrc\0\0\0");
        pe[table + 16..table + 20].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
        pe[table + 20..table + 24].copy_from_slice(&0x400u32.to_le_bytes());
        pe.extend_from_slice(rsrc);
        pe
    }

    fn unlocker_rsrc() -> Vec<u8> {
        string_table(&[
            ("CompanyName", "someone"),
            ("OriginalFilename", "MFGUnlocker.dll"),
            ("ProductName", "MFG Unlocker"),
            ("ProductVersion", "1.7.3"),
        ])
    }

    #[test]
    fn the_tools_are_known_by_their_version_resource_with_their_version() {
        let unlocker = unlocker_rsrc();
        assert_eq!(
            rsrc_string(&unlocker, "ProductName").as_deref(),
            Some("MFG Unlocker")
        );
        assert_eq!(
            rsrc_string(&unlocker, "OriginalFilename").as_deref(),
            Some("MFGUnlocker.dll")
        );
        assert_eq!(
            identify_rsrc(&unlocker),
            Some(Identified {
                tool: Tool::MfgUnlocker,
                version: Some("1.7.3".into())
            })
        );
        let opti = string_table(&[
            ("FileVersion", "0.9.5.0"),
            ("OriginalFilename", "OptiScaler.dll"),
            ("ProductName", "OptiScaler"),
        ]);
        assert_eq!(
            identify_rsrc(&opti),
            Some(Identified {
                tool: Tool::OptiScaler,
                version: Some("0.9.5.0".into())
            })
        );
        // Keys and values of odd length pad differently: both read.
        let odd = string_table(&[
            ("ProductName", "OptiScaler"),
            ("OriginalFilename", "dxgi.dll"),
        ]);
        assert_eq!(identify_rsrc(&odd).map(|i| i.tool), Some(Tool::OptiScaler));
        assert_eq!(identify_rsrc(&odd).and_then(|i| i.version), None);
    }

    #[test]
    fn other_libraries_under_a_proxy_name_are_not_tools() {
        let windows = string_table(&[
            ("ProductName", "Microsoft Windows Operating System"),
            ("OriginalFilename", "WINMM.DLL"),
        ]);
        assert_eq!(identify_rsrc(&windows), None);
        let shader_mod =
            string_table(&[("ProductName", "ReShade"), ("OriginalFilename", "dxgi.dll")]);
        assert_eq!(identify_rsrc(&shader_mod), None);
        assert_eq!(identify_rsrc(&[]), None);
        assert_eq!(identify_rsrc(&string_table(&[("ProductName", "")])), None);
        assert_eq!(
            tool_named(Some("OptiScaler Helper"), None),
            None,
            "a name that only mentions it"
        );
        assert_eq!(
            tool_named(Some(" optiscaler "), None),
            Some(Tool::OptiScaler)
        );
        assert_eq!(
            tool_named(None, Some("mfgunlocker.dll")),
            Some(Tool::MfgUnlocker)
        );
    }

    #[test]
    fn only_the_resource_section_of_the_file_is_read() {
        let rsrc = unlocker_rsrc();
        let pe = pe_with_rsrc(&rsrc);
        assert_eq!(rsrc_range(&pe), Some((0x400, rsrc.len() as u64)));
        assert_eq!(rsrc_range(b"MZ"), None);
        assert_eq!(rsrc_range(&[0u8; 0x400]), None);
        let dir = std::env::temp_dir().join(format!("leonida-fgtools-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("winmm.dll");
        std::fs::write(&file, &pe).unwrap();
        assert_eq!(
            identify(&file).map(|i| (i.tool, i.version)),
            Some((Tool::MfgUnlocker, Some("1.7.3".into())))
        );
        // The same words outside `.rsrc` are data, not the file's own name.
        let mut data = vec![0u8; 0x400];
        data[..2].copy_from_slice(b"MZ");
        data.extend_from_slice(&rsrc);
        std::fs::write(&file, &data).unwrap();
        assert_eq!(identify(&file), None);
        assert_eq!(identify(&dir.join("absent.dll")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The frame generation keys of a common RTX 20/30 setup: DLSS-G in,
    /// XeFG out, 4 interpolated frames, DLSS preset forced.
    const SETUP_INI: &str = "; OptiScaler\r\n[Upscalers]\r\nDx12Upscaler = dlss\r\n\r\n[FrameGen]\r\nEnabled = true\r\nFGInput = DLSSG\r\nFGOutput = XeFG\r\nFTInput = auto\r\n\r\n[XeFG]\r\nInterpolationCount = 4\r\n\r\n[DLSS]\r\nEnabled = auto\r\nRenderPresetOverride = true\r\nRenderPresetForAll = 1\r\n";

    #[test]
    fn the_setup_ini_is_dlssg_in_xefg_out_with_a_preset_forced() {
        let ini = parse_ini(SETUP_INI);
        assert_eq!(
            ini,
            OptiIni {
                enabled: Some(true),
                input: Some("dlssg".into()),
                output: Some("xefg".into()),
                interpolation: Some(4),
                dlss_preset: Some(1),
            }
        );
        assert_eq!(ini.route(), Route::ThroughStreamline);
    }

    #[test]
    fn auto_and_off_route_nothing_and_other_inputs_are_its_own() {
        assert_eq!(parse_ini("").route(), Route::Off);
        let stock = parse_ini(
            "[FrameGen]\nEnabled = auto\nFGInput = auto\nFGOutput = auto\n[DLSS]\nRenderPresetOverride = auto\nRenderPresetForAll = 5\n",
        );
        assert_eq!(stock, OptiIni::default());
        assert_eq!(
            parse_ini("[FrameGen]\nEnabled=false\nFGInput=dlssg\nFGOutput=xefg\n").route(),
            Route::Off
        );
        assert_eq!(
            parse_ini("[FrameGen]\nEnabled=true\nFGInput=dlssg\nFGOutput=nofg\n").route(),
            Route::Off
        );
        assert_eq!(
            parse_ini("[framegen]\nenabled=TRUE\nfginput=Nukems\nfgoutput=nukems\n").route(),
            Route::ThroughStreamline
        );
        assert_eq!(
            parse_ini("[FrameGen]\nEnabled=true\nFGInput=upscaler\nFGOutput=fsrfg\n").route(),
            Route::ItsOwn
        );
        let other = parse_ini(
            "[FSRFG]\nEnabled=true\n;[FrameGen]\n;FGInput=dlssg\n[DLSS]\nRenderPresetOverride=true\nRenderPresetForAll=0\n",
        );
        assert_eq!(other, OptiIni::default());
    }

    /// `Game/<name>`, split at `/`.
    fn at(name: &str) -> PathBuf {
        name.split('/')
            .fold(PathBuf::from("Game"), |path, part| path.join(part))
    }

    fn tools(files: &[(&str, Tool)], ini: Option<&str>) -> Found {
        let files: Vec<(PathBuf, Tool)> =
            files.iter().map(|(name, tool)| (at(name), *tool)).collect();
        find_in(
            &at("bin"),
            &|p| {
                files
                    .iter()
                    .find(|(f, _)| f == p)
                    .map(|(_, tool)| Identified {
                        tool: *tool,
                        version: Some("9.9".into()),
                    })
            },
            &|p| {
                ini.filter(|_| p.ends_with("OptiScaler.ini"))
                    .map(str::to_owned)
            },
        )
    }

    #[test]
    fn a_full_setup_in_bin_is_found() {
        let found = tools(
            &[
                ("bin/winmm.dll", Tool::MfgUnlocker),
                ("bin/dxgi.dll", Tool::OptiScaler),
            ],
            Some(SETUP_INI),
        );
        assert_eq!(
            found.unlocker,
            Some(UnlockerFound {
                dll: at("bin/winmm.dll"),
                version: Some("9.9".into())
            })
        );
        let opti = found.optiscaler.expect("OptiScaler");
        assert_eq!(opti.dll, at("bin/dxgi.dll"));
        assert_eq!(opti.ini.map(|i| i.route()), Some(Route::ThroughStreamline));
    }

    #[test]
    fn the_launchers_mfg_folder_is_found() {
        let found = tools(&[("mfg/MFGUnlocker.dll", Tool::MfgUnlocker)], None);
        assert_eq!(
            found.unlocker.map(|u| u.dll),
            Some(at("mfg/MFGUnlocker.dll"))
        );
        let found = tools(&[("bin/mfg/winmm.dll", Tool::MfgUnlocker)], None);
        assert_eq!(found.unlocker.map(|u| u.dll), Some(at("bin/mfg/winmm.dll")));
    }

    #[test]
    fn a_stock_folder_or_the_wrong_product_finds_nothing() {
        assert_eq!(tools(&[], None), Found::default());
        // OptiScaler as winmm.dll is no unlocker, and the mfg folders come
        // before a winmm.dll next to leonida.exe.
        let found = tools(
            &[
                ("bin/winmm.dll", Tool::OptiScaler),
                ("mfg/MFGUnlocker.dll", Tool::MfgUnlocker),
            ],
            None,
        );
        assert_eq!(
            found.unlocker.map(|u| u.dll),
            Some(at("mfg/MFGUnlocker.dll"))
        );
        assert_eq!(
            found.optiscaler.map(|o| (o.dll, o.ini)),
            Some((at("bin/winmm.dll"), None))
        );
        assert_eq!(
            tools(&[("bin/dxgi.dll", Tool::MfgUnlocker)], None),
            Found::default()
        );
    }

    #[test]
    fn detection_turns_the_unlocker_on_for_rtx_20_30_only() {
        use UnlockerChoice::*;
        assert_eq!(
            unlocker_choice(true, false, false, Arch::AmpereTuring),
            Auto
        );
        for arch in [Arch::Ada, Arch::Blackwell, Arch::Other] {
            assert_eq!(
                unlocker_choice(true, false, false, arch),
                NotForThisCard,
                "{arch:?}"
            );
            assert!(!NotForThisCard.wanted());
        }
        // The player's word wins over detection, both ways.
        for arch in [Arch::Ada, Arch::Blackwell, Arch::AmpereTuring, Arch::Other] {
            assert_eq!(
                unlocker_choice(true, true, false, arch),
                SaidOff,
                "{arch:?}"
            );
            assert_eq!(unlocker_choice(false, false, true, arch), Asked, "{arch:?}");
            assert_eq!(unlocker_choice(true, false, true, arch), Asked, "{arch:?}");
            assert_eq!(unlocker_choice(false, false, false, arch), None, "{arch:?}");
        }
        assert!(Auto.wanted() && Asked.wanted() && !SaidOff.wanted() && !None.wanted());
    }

    fn run(unlocker: bool, arch: Arch) -> Run<'static> {
        Run {
            unlocker,
            arch,
            backend: Option::None,
            streamline: Ok(()),
            fg_explicit: false,
        }
    }

    fn warnings(plan: &Plan) -> Vec<&str> {
        plan.lines
            .iter()
            .filter(|(l, _)| *l == Level::Warn)
            .map(|(_, t)| t.as_str())
            .collect()
    }

    #[test]
    fn without_the_tools_nothing_is_planned() {
        for arch in [Arch::Blackwell, Arch::Ada, Arch::AmpereTuring, Arch::Other] {
            assert_eq!(
                plan(Option::None, run(false, arch)),
                Plan::default(),
                "{arch:?}"
            );
        }
        assert_eq!(plan(Option::None, run(true, Arch::Ada)), Plan::default());
    }

    #[test]
    fn the_setup_picks_streamline_and_says_whose_frames_they_are() {
        let ini = parse_ini(SETUP_INI);
        let plan = plan(Some(Some(&ini)), run(true, Arch::AmpereTuring));
        assert!(plan.streamline);
        let note = plan.note.as_deref().unwrap_or_default();
        assert!(note.contains("XeFG") && note.contains("5x"), "{note}");
        let warned = warnings(&plan);
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(
            warned[0].contains("render preset 1 (A)")
                && warned[0].contains("RenderPresetOverride=auto"),
            "{warned:?}"
        );
    }

    #[test]
    fn a_backend_the_player_named_stands_and_ngx_is_warned_of() {
        let ini = parse_ini(SETUP_INI);
        let named = |backend| {
            plan(
                Some(Some(&ini)),
                Run {
                    backend: Some(backend),
                    ..run(false, Arch::Ada)
                },
            )
        };
        let ngx = named("ngx");
        assert!(!ngx.streamline);
        assert!(
            warnings(&ngx)
                .iter()
                .any(|w| w.contains("LEONIDA_FG_BACKEND=ngx")),
            "{:?}",
            ngx.lines
        );
        let sl = named(" Streamline");
        assert!(!sl.streamline, "already named: nothing to pick");
        assert!(
            !warnings(&sl)
                .iter()
                .any(|w| w.contains("LEONIDA_FG_BACKEND")),
            "{:?}",
            sl.lines
        );
    }

    #[test]
    fn missing_streamline_files_are_named_with_their_folders() {
        let ini = parse_ini(SETUP_INI);
        let missing = leonida_hle::slfg::MissingFile {
            file: "sl.dlss_g.dll",
            searched: vec![PathBuf::from(r"C:\Game\bin\streamline")],
        };
        let plan = plan(
            Some(Some(&ini)),
            Run {
                streamline: Err(&missing),
                ..run(false, Arch::Ada)
            },
        );
        assert!(!plan.streamline);
        assert!(
            warnings(&plan)
                .iter()
                .any(|w| w.contains("Streamline's sl.dlss_g.dll was not found")
                    && w.contains(r"C:\Game\bin\streamline")),
            "{:?}",
            plan.lines
        );
    }

    #[test]
    fn an_unlocker_on_rtx_20_30_without_the_dlssg_route_is_warned_of() {
        let said = |plan: &Plan| {
            warnings(plan)
                .iter()
                .any(|w| w.contains("could not start") && w.contains("FGOutput=xefg"))
        };
        assert!(said(&plan(Option::None, run(true, Arch::AmpereTuring))));
        let off = parse_ini("[FrameGen]\nEnabled=false\nFGInput=dlssg\nFGOutput=xefg\n");
        let with_off = plan(Some(Some(&off)), run(true, Arch::AmpereTuring));
        assert!(said(&with_off) && !with_off.streamline);
        assert!(said(&plan(
            Some(Option::None),
            run(true, Arch::AmpereTuring)
        )));
        assert!(!said(&plan(Option::None, run(false, Arch::AmpereTuring))));
        assert!(!said(&plan(Option::None, run(true, Arch::Ada))));
        assert!(!said(&plan(Option::None, run(true, Arch::Blackwell))));
    }

    #[test]
    fn optiscaler_generating_by_itself_leaves_the_backend() {
        let ini = parse_ini("[FrameGen]\nEnabled=true\nFGInput=upscaler\nFGOutput=fsrfg\n");
        let plan = plan(Some(Some(&ini)), run(false, Arch::Other));
        assert!(!plan.streamline);
        assert!(
            plan.note
                .as_deref()
                .is_some_and(|n| n.contains("by itself")),
            "{:?}",
            plan.note
        );
    }

    /// Only OptiScaler generating by itself counts for the recommended
    /// settings: not OptiScaler behind Streamline, off, without an ini, nor
    /// none at all.
    #[test]
    fn only_optiscaler_generating_by_itself_drops_the_recommended_frame_generation() {
        let with = |ini: Option<&str>| Found {
            unlocker: None,
            optiscaler: Some(OptiFound {
                dll: PathBuf::from("dxgi.dll"),
                version: None,
                ini: ini.map(parse_ini),
            }),
        };
        assert!(optiscaler_generates(&with(Some("[FrameGen]\nEnabled=true\nFGInput=fsrfg\nFGOutput=xefg\n"))));
        assert!(optiscaler_generates(&with(Some("[FrameGen]\nEnabled=true\nFGInput=upscaler\nFGOutput=fsrfg\n"))));
        assert!(!optiscaler_generates(&with(Some("[FrameGen]\nEnabled=true\nFGInput=dlssg\nFGOutput=xefg\n"))));
        assert!(!optiscaler_generates(&with(Some("[FrameGen]\nEnabled=false\nFGInput=fsrfg\nFGOutput=xefg\n"))));
        assert!(!optiscaler_generates(&with(Some(""))));
        assert!(!optiscaler_generates(&with(None)));
        assert!(!optiscaler_generates(&Found::default()));
    }

    /// OptiScaler generating by itself, and leonida's frame generation not
    /// asked for by the variable (a count in settings.ini, the recommended
    /// settings' 2x, or none): held off for the run, with a warning that says
    /// how to have it anyway.
    #[test]
    fn optiscaler_generating_by_itself_holds_leonidas_unless_asked_for() {
        let ini = parse_ini("[FrameGen]\nEnabled=true\nFGInput=fsrfg\nFGOutput=xefg\n[XeFG]\nInterpolationCount=3\n");
        assert_eq!(ini.route(), Route::ItsOwn);
        for arch in [Arch::Blackwell, Arch::Ada, Arch::AmpereTuring, Arch::Other] {
            let held = plan(Some(Some(&ini)), run(false, arch));
            assert!(held.hold_fg && !held.streamline, "{arch:?}");
            let warned = warnings(&held);
            assert!(
                warned.iter().any(|w| w.contains("paused for this session")
                    && w.contains(FG_VAR)
                    && w.contains("F1")),
                "{warned:?}"
            );
            assert!(held.note.as_deref().is_some_and(|n| n.contains("paused")), "{:?}", held.note);

            let asked = plan(
                Some(Some(&ini)),
                Run {
                    fg_explicit: true,
                    ..run(false, arch)
                },
            );
            assert!(!asked.hold_fg && !asked.streamline, "{arch:?}");
            assert!(
                warnings(&asked).iter().any(|w| w.contains("both generate") && w.contains(FG_VAR)),
                "{:?}",
                asked.lines
            );
        }
    }

    /// Every other case is as before: nothing is held, whatever the variable.
    #[test]
    fn only_optiscalers_own_route_holds_frame_generation() {
        let through = parse_ini(SETUP_INI);
        let off = parse_ini("[FrameGen]\nEnabled=false\nFGInput=fsrfg\nFGOutput=xefg\n");
        let inis: [Option<Option<&OptiIni>>; 4] =
            [Option::None, Some(Option::None), Some(Some(&through)), Some(Some(&off))];
        for optiscaler in inis {
            for fg_explicit in [false, true] {
                for arch in [Arch::Ada, Arch::AmpereTuring] {
                    let p = plan(optiscaler, Run { fg_explicit, ..run(false, arch) });
                    assert!(!p.hold_fg, "{optiscaler:?} {fg_explicit} {arch:?}");
                    assert!(
                        !p.lines.iter().any(|(_, l)| l.contains("paused") || l.contains(FG_VAR)),
                        "{:?}",
                        p.lines
                    );
                }
            }
        }
    }

    #[test]
    fn only_a_set_variable_asks_for_frame_generation() {
        use std::ffi::OsStr;
        assert!(fg_asked_by_env(Some(OsStr::new("2x"))));
        assert!(fg_asked_by_env(Some(OsStr::new("0"))));
        assert!(!fg_asked_by_env(Some(OsStr::new(""))));
        assert!(!fg_asked_by_env(Some(OsStr::new("  "))));
        assert!(!fg_asked_by_env(Option::None));
    }

    #[test]
    fn the_summary_says_what_was_found_and_chosen() {
        let found = tools(&[("mfg/MFGUnlocker.dll", Tool::MfgUnlocker)], None);
        let line = summary(
            &found,
            Arch::Ada,
            UnlockerChoice::NotForThisCard,
            BackendChoice::Default,
            Option::None,
        );
        assert!(
            line.starts_with("frame generation tools: card RTX 40;"),
            "{line}"
        );
        assert!(
            line.contains("MFG Unlocker 9.9 at") && line.contains("off (found, not used on RTX 40"),
            "{line}"
        );
        assert!(
            line.contains("OptiScaler: not found") && line.ends_with("backend ngx (default)"),
            "{line}"
        );
        let line = summary(
            &found,
            Arch::AmpereTuring,
            UnlockerChoice::Auto,
            BackendChoice::ForUnlocker,
            Option::None,
        );
        assert!(
            line.contains("on (found, RTX 20/30)")
                && line.ends_with("backend streamline (mfg_unlocker)"),
            "{line}"
        );
        let line = summary(
            &Found::default(),
            Arch::Blackwell,
            UnlockerChoice::None,
            BackendChoice::Named,
            Some("SL"),
        );
        assert!(
            line.contains("MFG Unlocker: not found")
                && line.ends_with("backend streamline (named)"),
            "{line}"
        );
    }

    #[test]
    fn the_report_is_one_line_of_json_with_every_field() {
        let found = tools(
            &[
                ("mfg/MFGUnlocker.dll", Tool::MfgUnlocker),
                ("bin/dxgi.dll", Tool::OptiScaler),
            ],
            Some(SETUP_INI),
        );
        let ini = found.optiscaler.as_ref().and_then(|o| o.ini.clone());
        let p = plan(Some(ini.as_ref()), run(true, Arch::AmpereTuring));
        let json = report_json(
            &found,
            Arch::AmpereTuring,
            UnlockerChoice::Auto,
            BackendChoice::ForOptiScaler,
            Option::None,
            &p,
        );
        assert!(!json.contains('\n'), "{json}");
        for part in [
            "{\"card\":\"rtx20_30\",\"mfg_unlocker\":{\"path\":",
            "\"version\":\"9.9\"",
            "\"ini\":{\"enabled\":true,\"fg_input\":\"dlssg\",\"fg_output\":\"xefg\",\"interpolation\":4,\"dlss_preset\":1,\"route\":\"through_streamline\"}",
            "\"chosen\":{\"mfg_unlocker\":true,\"mfg_unlocker_why\":\"auto\",\"backend\":\"streamline\",\"backend_why\":\"optiscaler\",\"frame_generation_held\":false}",
            "\"lines\":[{\"level\":\"info\",\"text\":\"OptiScaler stands in",
            "\"summary\":\"frame generation tools: card RTX 20/30;",
        ] {
            assert!(json.contains(part), "{part}\n{json}");
        }
        // A Windows path's backslashes are escaped.
        assert!(
            json.contains("Game\\\\mfg\\\\MFGUnlocker.dll") || !cfg!(windows),
            "{json}"
        );
        let empty = report_json(
            &Found::default(),
            Arch::Ada,
            UnlockerChoice::None,
            BackendChoice::Default,
            Option::None,
            &Plan::default(),
        );
        assert_eq!(
            empty,
            "{\"card\":\"rtx40\",\"mfg_unlocker\":null,\"optiscaler\":null,\"chosen\":{\"mfg_unlocker\":false,\"mfg_unlocker_why\":\"none\",\"backend\":\"ngx\",\"backend_why\":\"default\",\"frame_generation_held\":false},\"note\":null,\"lines\":[],\"summary\":\"frame generation tools: card RTX 40; MFG Unlocker: not found; OptiScaler: not found; backend ngx (default)\"}"
        );
        assert_eq!(json_str("a\"b\\c\nd\u{1}"), "\"a\\\"b\\\\c\\nd\\u0001\"");
    }
}
