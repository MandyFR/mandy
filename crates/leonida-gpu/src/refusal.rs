//! The end of a run on a PC whose graphics card, or its driver, cannot run the game.
//!
//! Said in one line for the player, `Error: ...`, which the launcher keeps, with what is missing, the cards of the PC and
//! their drivers; then the exit code the launcher knows ([`EXIT`]). Two such ends were not: without a device the game
//! went on, every submission dropped, in front of a black screen; and the launcher had one sentence for the code, that
//! the card has no ray tracing, whatever it was that it had not.

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
};
use windows::core::Interface;
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

use crate::radeon::{self, Card};

/// The process's exit code for a card or a driver that cannot run the game (not 3: that is `abort()`'s on Windows and
/// under Wine).
pub const EXIT: i32 = 78;

/// The run is the title's ([`title_runs`]).
static TITLE: AtomicBool = AtomicBool::new(false);
/// Why there is no host device, in words for the player ([`no_device`]).
static NO_DEVICE: Mutex<Option<String>> = Mutex::new(None);

/// Why Windows' own Direct3D 12 runtime was taken in place of the one beside the program ([`windows_own_runtime`]).
static OWN_RUNTIME: OnceLock<&'static str> = OnceLock::new();

/// Windows' own runtime is the one asked for, for `why`. Enhanced barriers missing then may come from that runtime or
/// from the graphics driver: which one is not known here.
pub fn windows_own_runtime(why: &'static str) {
    let _ = OWN_RUNTIME.set(why);
}

/// How [`missing`]'s words begin when the game's runtime was not used ([`advice_for`] goes by it).
const NO_RUNTIME: &str = "the game's own Direct3D 12 runtime was not used";

/// What a player is told to do then.
const RESTORE: &str = "First reinstall or repair the game so that D3D12\\D3D12Core.dll is beside leonida.exe, see that the \
                       antivirus has not removed it, and take out LEONIDA_AGILITY=0 if it is set. If the game still \
                       refuses to start, update the graphics driver.";

/// The host device could not be made: the title's run ends here; what else asks for one is told that there is none
/// (`crate::host::host`).
pub(crate) fn no_device(error: &windows::core::Error) {
    let why = missing(error.code().0 as u32, &error.message());
    *NO_DEVICE.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
    if TITLE.load(Ordering::SeqCst) {
        end();
    }
}

/// The title makes its device: from here on a PC without one of the host's ends the run, when it is asked for (it is not
/// made here), or now if it was asked for before.
pub fn title_runs() {
    TITLE.store(true, Ordering::SeqCst);
    if crate::host::host_cell().get().is_some_and(Option::is_none) {
        end();
    }
}

/// Ends the process if there is no host device, which is made for it.
pub fn require_device() {
    if crate::host::host().is_none() {
        end();
    }
}

/// From now on this process has no host device and none is made: for tests that go through a precompile without a card. Whether none was made yet.
pub fn without_device() -> bool {
    crate::host::host_cell().set(None).is_ok()
}

fn end() -> ! {
    let why = NO_DEVICE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    stop(&why.unwrap_or_else(|| missing(0, "")))
}

/// Media Foundation's libraries, which the title asks Windows for. An N edition of Windows has neither, nor a Server
/// without the feature: the run ended in `abort()` at the first call, and the launcher spoke of memory.
const MEDIA: [&str; 2] = ["mfplat.dll", "mfreadwrite.dll"];

/// The line for the player if one of [`MEDIA`] does not load.
fn no_media(loads: impl Fn(&str) -> bool) -> Option<String> {
    let dll = MEDIA.into_iter().find(|dll| !loads(dll))?;
    Some(format!(
        "Windows Media Foundation is missing on this PC ({dll}), and the game needs it. Install \"Media Feature Pack\" \
         (Windows Settings, Optional features; on Windows Server, add the Media Foundation feature), then restart the PC."
    ))
}

/// Ends the process, as for a card ([`EXIT`]), if Media Foundation is not there. Asked of the system's folder.
pub fn require_media() {
    let loads = |dll: &str| {
        let wide: Vec<u16> = dll.encode_utf16().chain([0]).collect();
        // SAFETY: a name with its end; the library is one of Windows' own, and is let go at once.
        unsafe {
            let library = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            !library.is_null() && {
                FreeLibrary(library);
                true
            }
        }
    };
    if let Some(line) = no_media(loads) {
        tracing::error!("{line}");
        leave(&line);
    }
}

/// What a card that gave no device lacks, by the error `code` and its `message`.
fn missing(code: u32, message: &str) -> String {
    missing_with(code, message, OWN_RUNTIME.get().copied())
}

/// [`missing`] with Windows' own runtime taken for `runtime`, if it was.
fn missing_with(code: u32, message: &str, runtime: Option<&str>) -> String {
    const UNSUPPORTED: u32 = 0x887A_0004;
    if message.contains("enhanced barriers") {
        if let Some(why) = runtime {
            return format!("{NO_RUNTIME} ({why}), and no D3D12 enhanced barriers were found");
        }
        return "its driver is too old for the game (no D3D12 enhanced barriers)".to_owned();
    }
    match code {
        UNSUPPORTED => "it has no DirectX 12 (feature level 12_0), or its driver is not installed".to_owned(),
        0 => "it gave no DirectX 12 device".to_owned(),
        _ => format!("it gave no DirectX 12 device ({message}, {code:#010x})"),
    }
}

/// What a player is told to do about it.
const UPDATE: &str = "Update the graphics driver first: an old one hides what a card can do. The game needs an NVIDIA \
                      RTX 20, an AMD RX 6000, an Intel Arc B or a newer card.";

/// The same on an ASRock BC-250, which a newer driver does not help (by Mesa's source, main of 30 December 2026).
const BC_250: &str = "An ASRock BC-250 needs a Vulkan driver changed for it, a RADV with DirectMesh: Mesa's own RADV had no \
                      mesh shaders and no barycentrics for this chip in December 2026. On Linux Mandy's launcher installs \
                      that driver from PC Setup, and nobody of the project has tried the game on this board.";

/// What the player of a PC with these cards is told to do.
fn advice(cards: &[Option<Card>]) -> &'static str {
    if cards.iter().flatten().any(Card::is_bc_250) { BC_250 } else { UPDATE }
}

/// The advice that goes with `what`.
fn advice_for(what: &str, cards: &[Option<Card>]) -> &'static str {
    if what.starts_with(NO_RUNTIME) { RESTORE } else { advice(cards) }
}

/// Ends the run: `what` the card lacks (`it has no ...`).
pub(crate) fn stop(what: &str) -> ! {
    let (names, radeons): (Vec<_>, Vec<_>) = cards().into_iter().unzip();
    let line = line(what, advice_for(what, &radeons), &names);
    tracing::error!("host device: {line}");
    leave(&line)
}

/// Says `line` to the player and ends the process with [`EXIT`].
fn leave(line: &str) -> ! {
    // As `main` ends a run that failed: the launcher keeps the last line that begins so.
    eprintln!("Error: {line}");
    // A test on such a PC fails instead of leaving.
    if cfg!(test) {
        panic!("{line}");
    }
    std::process::exit(EXIT);
}

fn line(what: &str, advice: &str, cards: &[String]) -> String {
    let cards = match cards {
        [] => "no graphics card was found".to_owned(),
        cards => cards.join("; "),
    };
    format!("the graphics card of this PC cannot run the game: {what}. {advice} This PC: {cards}.")
}

/// The cards of the PC with their drivers, and which of AMD's each is, the software one left out.
fn cards() -> Vec<(String, Option<Card>)> {
    // SAFETY: plain queries.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Vec::new() };
    (0..).map_while(|n| unsafe { factory.EnumAdapters1(n) }.ok()).filter_map(|adapter| card(&adapter)).collect()
}

fn card(adapter: &IDXGIAdapter1) -> Option<(String, Option<Card>)> {
    // SAFETY: plain queries of a live adapter.
    let (desc, driver) = unsafe { (adapter.GetDesc1().ok()?, adapter.CheckInterfaceSupport(&IDXGIDevice::IID)) };
    if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
        return None;
    }
    let name = String::from_utf16_lossy(&desc.Description);
    let named = named(name.trim_end_matches('\0').trim(), desc.VendorId, driver.ok().map(|v| v as u64));
    Some((named, radeon::of_ids(desc.VendorId, desc.DeviceId)))
}

fn named(name: &str, vendor: u32, driver: Option<u64>) -> String {
    let Some(v) = driver else { return format!("{name}, driver not known") };
    let part = |shift: u32| (v >> shift) & 0xffff;
    // NVIDIA's own number, the one its players know: the last five digits (32.0.15.9144 is 591.44).
    if vendor == 0x10de {
        let public = part(16) % 10 * 10_000 + part(0);
        return format!("{name}, driver {}.{:02}", public / 100, public % 100);
    }
    format!("{name}, driver {}.{}.{}.{}", part(48), part(32), part(16), part(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_missing_is_told_from_the_error() {
        let barriers = "the host device has no D3D12 enhanced barriers (D3D12_OPTIONS12.EnhancedBarriersSupported)";
        assert!(missing(0x887A_0004, barriers).contains("driver is too old"));
        assert!(missing(0x887A_0004, "").contains("no DirectX 12 (feature level 12_0)"));
        assert!(missing(0x8007_000E, "Not enough memory").contains("(Not enough memory, 0x8007000e)"));
        no_device(&windows::core::Error::new(windows::core::HRESULT(0x887A_0004_u32 as i32), barriers));
        assert!(NO_DEVICE.lock().unwrap().take().is_some_and(|why| why.contains("enhanced barriers")), "and no end: no title runs");
        // With the title's run begun the process ends there (a test panics in its place).
        let ends = std::panic::catch_unwind(|| {
            TITLE.store(true, Ordering::SeqCst);
            no_device(&windows::core::Error::new(windows::core::HRESULT(0x887A_0004_u32 as i32), barriers));
        });
        TITLE.store(false, Ordering::SeqCst);
        let said = *ends.unwrap_err().downcast::<String>().unwrap();
        assert!(said.contains("cannot run the game: its driver is too old") && said.contains("This PC: "), "{said}");
        NO_DEVICE.lock().unwrap().take();
    }

    #[test]
    fn a_runtime_that_is_not_there_is_not_called_an_old_driver() {
        let barriers = "the host device has no D3D12 enhanced barriers";
        let why = "no D3D12\\D3D12Core.dll beside leonida.exe";
        let what = missing_with(0x887A_0004, barriers, Some(why));
        assert!(what.contains(why) && !what.contains("driver is too old"), "{what}");
        // Nothing is said of Windows' runtime, which is not known to lack them; the file first, the driver after.
        assert!(!what.contains("Windows"), "{what}");
        assert_eq!(advice_for(&what, &[]), RESTORE);
        assert!(RESTORE.find("repair") < RESTORE.find("update the graphics driver"), "{RESTORE}");
        assert!(RESTORE.contains("update the graphics driver"), "{RESTORE}");
        // Another lack is told as before, whatever runtime was taken.
        let other = missing_with(0x887A_0004, "", Some(why));
        assert!(other.contains("feature level 12_0"), "{other}");
        assert_eq!(advice_for(&other, &[]), UPDATE);
        assert!(missing_with(0x887A_0004, barriers, None).contains("driver is too old"));
    }

    #[test]
    fn a_windows_without_media_foundation_is_told_the_remedy() {
        assert_eq!(no_media(|_| true), None);
        for gone in MEDIA {
            let said = no_media(|dll| dll != gone).expect("refused");
            let parts = [gone, "Optional features", "Media Feature Pack", "restart"];
            for part in parts {
                assert!(said.contains(part), "{part} in {said}");
            }
        }
    }

    #[test]
    fn the_line_names_what_is_missing_the_cards_and_their_drivers() {
        let cards = [
            named("NVIDIA GeForce RTX 3060", 0x10de, Some(0x001f_0000_000f_0bb8)),
            named("Intel(R) UHD Graphics 630", 0x8086, Some(0x001b_0014_0064_2571)),
            named("A card", 0x1002, None),
        ];
        let said = line("it has no mesh shaders (SM 6.6)", UPDATE, &cards);
        for part in [
            "cannot run the game: it has no mesh shaders (SM 6.6).",
            "Update the graphics driver",
            // (Each of them has all that is asked for. An Arc of the A series has not: no barycentrics.)
            "The game needs an NVIDIA RTX 20, an AMD RX 6000, an Intel Arc B or a newer card.",
            "This PC: NVIDIA GeForce RTX 3060, driver 530.00; Intel(R) UHD Graphics 630, driver 27.20.100.9585; A card, \
             driver not known.",
        ] {
            assert!(said.contains(part), "{part} in {said}");
        }
        assert!(!said.contains("ray tracing"), "{said}");
        assert!(line("it gave no DirectX 12 device", UPDATE, &[]).ends_with("This PC: no graphics card was found."));
    }

    /// Of every maker's cards and every other of AMD's the words are those they were.
    #[test]
    fn a_bc_250_is_told_the_driver_it_needs_and_no_other_card_is() {
        let of = |ids: &[(u32, u32)]| advice(&ids.iter().map(|&(vendor, id)| radeon::of_ids(vendor, id)).collect::<Vec<_>>());
        for id in [0x13FE, 0x143F] {
            let said = line("it has no mesh shaders (SM 6.6)", of(&[(0x1002, id)]), &["A card, driver not known".to_owned()]);
            for part in ["it has no mesh shaders (SM 6.6). An ASRock BC-250 needs", "DirectMesh", "Mandy's launcher installs that driver from PC Setup", "nobody of the project has tried", "This PC: A card"] {
                assert!(said.contains(part), "{part} in {said}");
            }
            assert!(!said.contains("Update the graphics driver") && !said.contains("http"), "{said}");
        }
        for ids in [&[(0x1002, 0x731F)][..], &[(0x1002, 0x73BF)], &[(0x1002, 0x163F)], &[(0x1002, 1)], &[(0x10DE, 0x13FE), (0x8086, 0x143F)], &[]] {
            assert_eq!(of(ids), UPDATE, "{ids:x?}");
        }
    }
}
