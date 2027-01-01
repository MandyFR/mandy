//! Why the graphics card was lost, from the game's own line about it: `leonida: host GPU failure: <what>; device removed:
//! <Windows' words> (0x887A0006); …`. The exit code is the same for all of them (0x887A0005); the code in there is the
//! reason. Only a whole code of DXGI in its place is taken: the words around it are Windows', in the player's language.
//!
//! Adapted from a GPL-3.0-or-later launcher (docs/credits.md).

/// The start of the game's line.
const LINE: &str = "leonida: host GPU failure: ";
const REASON: &str = "device removed: ";

/// Whether a line of the game says that the card was lost, or failed.
pub fn is_failure(line: &str) -> bool {
    line.trim_start().starts_with(LINE)
}

/// The part of the line with the reason, before any message of the debug layer.
fn field(line: &str) -> Option<&str> {
    let mut fields = line.trim().strip_prefix(LINE)?.split("; ").skip(1);
    fields
        .by_ref()
        .take_while(|field| !field.starts_with("debug layer:") && !field.starts_with("no debug layer messages"))
        .find_map(|field| field.strip_prefix(REASON))
}

/// The reason in `line`, or in it and the one after it (`next`): Windows' words can be on two lines. A second line is taken
/// only right after a reason that was not over, and never when it is another message.
pub fn reason(line: &str, next: Option<&str>) -> Option<String> {
    let first = field(line)?;
    if let Some(code) = code(first) {
        return Some(code);
    }
    let next = next?;
    let (text, rest) = next.split_once("; ").unwrap_or((next, ""));
    let over = line.trim().ends_with(first) && !first.trim().is_empty() && !first.contains("0x") && !first.contains("0X");
    let known = rest.is_empty() || ["no debug layer messages", "debug layer:", "page fault at", "no device-removed data"].iter().any(|start| rest.starts_with(start));
    (over && known && !text.contains(':')).then(|| code(text)).flatten()
}

/// `… (0x887A0006)`: the code at the end of Windows' words, with its name.
fn code(words: &str) -> Option<String> {
    let (said, code) = words.trim_end().rsplit_once(" (0x")?;
    if said.trim().is_empty() || said.contains("0x") || said.contains("0X") {
        return None;
    }
    let code = code.strip_suffix(')')?;
    if code.len() != 8 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let code = u32::from_str_radix(code, 16).ok()?;
    let name = match code {
        0x887A_0001 => "DXGI_ERROR_INVALID_CALL",
        // That it was removed: what is asked is why.
        0x887A_0005 => return None,
        0x887A_0006 => "DXGI_ERROR_DEVICE_HUNG",
        0x887A_0007 => "DXGI_ERROR_DEVICE_RESET",
        0x887A_0020 => "DXGI_ERROR_DRIVER_INTERNAL_ERROR",
        0x887A_002B => "DXGI_ERROR_ACCESS_DENIED",
        _ if code >> 16 == 0x887A => "HRESULT",
        _ => return None,
    };
    Some(format!("{name} (0x{code:08X})"))
}

/// What the game says of the card's clocks where they are raised (`crates/leonida-gpu/src/cardclock.rs`).
const RAISED: &str = "card clocks raised over the driver's default: ";

/// By how much, core and memory, where `line` says that a card's clocks are raised: "+250 / +1000 MHz", the same in every
/// language. Of several cards, the first with raised ones.
pub fn raised_clocks(line: &str) -> Option<String> {
    let (_, cards) = line.split_once(RAISED)?;
    let clock = |text: &str, name: &str| text.trim().strip_prefix(name)?.strip_suffix(" MHz")?.trim().parse::<i32>().ok();
    cards.split(". ").next()?.split(';').find_map(|card| {
        let (core, memory) = card.split_once(',')?;
        let (core, memory) = (clock(core, "core")?, clock(memory, "memory")?);
        (core > 0 || memory > 0).then(|| format!("{core:+} / {memory:+} MHz"))
    })
}

/// Places in the driver 621.47 where its own shader compiler, at work in the background, crashed on several PCs, with and
/// without frame generation. Another version has other code there.
const NVIDIA_COMPILER: [u64; 5] = [0x46_0b97, 0xfd_8ab9, 0xb1_722c, 0xb1_7200, 0x52_8d58];

/// Whether the crash at `module`+`offset` is one of the driver's shader compiler.
pub fn in_nvidia_compiler(module: &str, offset: u64) -> bool {
    module.eq_ignore_ascii_case("nvwgf2umx.dll") && NVIDIA_COMPILER.contains(&offset)
}

/// Whether NVIDIA's Smooth Motion, the frame generation of its driver, is among `calls` (`#3  <module>+<offset>`): it shows the pictures then, of the game
/// and of the game's own frame generation.
pub fn smooth_motion_among(calls: &[String]) -> bool {
    calls.iter().any(|call| call.to_ascii_lowercase().contains("nvpresent64.dll+"))
}

/// Whether `module` is a part of a graphics card's driver under Windows: what draws, and what makes its programs.
pub fn is_driver(module: &str) -> bool {
    const PARTS: &[&str] = &[
        "nvwgf2um", "nvgpucomp", "nvldumd", "nvrtum", // NVIDIA
        "amdxc", "amdxx", "atidxx", "amdihk", // AMD
        "igd12", "igdgmm", "igdusc", "igc64", // Intel
    ];
    let module = module.to_ascii_lowercase();
    module.ends_with(".dll") && PARTS.iter().any(|part| module.starts_with(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raised_clocks_are_read_from_the_games_line() {
        let line = |cards: &str| {
            format!("2026-12-26T00:41:42.485532Z ERROR leonida_gpu::host::removal: {RAISED}{cards}. A card that runs other games so can stop in this one: try 0 first")
        };
        assert_eq!(raised_clocks(&line("core +250 MHz, memory +1000 MHz")).unwrap(), "+250 / +1000 MHz");
        assert_eq!(raised_clocks(&line("core -100 MHz, memory +500 MHz")).unwrap(), "-100 / +500 MHz");
        assert_eq!(raised_clocks(&line("core +0 MHz, memory +0 MHz; core +50 MHz, memory +0 MHz")).unwrap(), "+50 / +0 MHz");
        for other in ["", "card clocks at the driver's default", "card clocks lowered under the driver's default: core -100 MHz, memory +0 MHz"] {
            assert_eq!(raised_clocks(other), None, "{other}");
        }
        assert_eq!(raised_clocks(&line("core fast, memory +0 MHz")), None);
    }

    const HUNG: &str = "leonida: host GPU failure: queue 1 submission; device removed: Der Grafiktreiber antwortet nicht. \
                        (0x887A0006); page fault at 0x1f00; no debug layer messages (LEONIDA_D3D12_DEBUG=1)";

    #[test]
    fn the_reason_of_a_lost_card_is_read_in_any_language() {
        assert_eq!(reason(HUNG, None).unwrap(), "DXGI_ERROR_DEVICE_HUNG (0x887A0006)");
        assert!(is_failure(HUNG) && !is_failure("leonida: unhandled exception 0xc0000005 at a.dll+0x1"));
        for (code, name) in [
            ("0001", "DXGI_ERROR_INVALID_CALL"),
            ("0007", "DXGI_ERROR_DEVICE_RESET"),
            ("0020", "DXGI_ERROR_DRIVER_INTERNAL_ERROR"),
            ("002B", "DXGI_ERROR_ACCESS_DENIED"),
            ("0042", "HRESULT"),
        ] {
            let line = HUNG.replace("0x887A0006", &format!("0x887a{code}"));
            assert_eq!(reason(&line, None).unwrap(), format!("{name} (0x887A{code})"));
        }
        // Not a reason, not DXGI's, not a whole code, or none.
        for bad in ["0x887A0005", "0x80070005", "0x887A00060", "0x887A", "nothing"] {
            assert_eq!(reason(&HUNG.replace("0x887A0006", bad), None), None, "{bad}");
        }
        // The debug layer's words are no reason.
        assert_eq!(reason("leonida: host GPU failure: x; debug layer: device removed: y (0x887A0006)", None), None);
    }

    #[test]
    fn windows_words_on_two_lines_are_one_reason() {
        let first = "leonida: host GPU failure: relay fences; device removed: The application does not have the required access privileges.";
        let second = "Writing to a shared resource with read-only access. (0x887A002B); no debug layer messages";
        let denied = Some("DXGI_ERROR_ACCESS_DENIED (0x887A002B)".to_owned());
        assert_eq!(reason(first, Some(second)), denied);
        assert_eq!(reason(first, Some(second.split_once("; ").unwrap().0)), denied);
        assert_eq!(reason(first, None), None);
        for bad in [
            format!("  title said: {second}"),
            format!("debug layer: {second}"),
            "noise".to_owned(),
            String::new(),
            second.replace("002B", "002B0"),
            second.replace("887A002B", "80070005"),
            second.replace("; no debug", "; extra; no debug"),
        ] {
            assert_eq!(reason(first, Some(&bad)), None, "{bad}");
        }
        // A line that was over is not gone on with.
        assert_eq!(reason(&format!("{first}; debug layer: other"), Some(second)), None);
    }

    #[test]
    fn smooth_motion_is_known_by_its_file_among_the_calls() {
        let calls = |of: &[&str]| of.iter().enumerate().map(|(n, module)| format!("#{n}  {module}+0x1a2b")).collect::<Vec<_>>();
        assert!(smooth_motion_among(&calls(&["nvwgf2umx.dll", "dxgi.dll", "NvPresent64.dll"])));
        assert!(!smooth_motion_among(&calls(&["nvwgf2umx.dll", "dxgi.dll", "sl.dlss_g.dll"])) && !smooth_motion_among(&[]));
    }

    #[test]
    fn the_drivers_shader_compiler_is_known_by_its_places() {
        for at in NVIDIA_COMPILER {
            assert!(in_nvidia_compiler("nvwgf2umx.dll", at) && !in_nvidia_compiler("amdxc64.dll", at));
        }
        assert!(!in_nvidia_compiler("nvwgf2umx.dll", 0x46_0be7));
    }
}
