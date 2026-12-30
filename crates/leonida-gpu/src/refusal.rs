//! The end of a run on a PC whose graphics card, or its driver, cannot run the game.
//!
//! Said in one line for the player, `Error: ...`, which the launcher keeps, with what is missing, the cards of the PC and
//! their drivers; then the exit code the launcher knows ([`EXIT`]). Two such ends were not: without a device the game
//! went on, every submission dropped, in front of a black screen; and the launcher had one sentence for the code, that
//! the card has no ray tracing, whatever it was that it had not.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
};
use windows::core::Interface;

/// The process's exit code for a card or a driver that cannot run the game (not 3: that is `abort()`'s on Windows and
/// under Wine).
pub const EXIT: i32 = 78;

/// The run is the title's ([`title_runs`]).
static TITLE: AtomicBool = AtomicBool::new(false);
/// Why there is no host device, in words for the player ([`no_device`]).
static NO_DEVICE: Mutex<Option<String>> = Mutex::new(None);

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

/// What a card that gave no device lacks, by the error `code` and its `message`.
fn missing(code: u32, message: &str) -> String {
    const UNSUPPORTED: u32 = 0x887A_0004;
    if message.contains("enhanced barriers") {
        return "its driver is too old for the game (no D3D12 enhanced barriers)".to_owned();
    }
    match code {
        UNSUPPORTED => "it has no DirectX 12 (feature level 12_0), or its driver is not installed".to_owned(),
        0 => "it gave no DirectX 12 device".to_owned(),
        _ => format!("it gave no DirectX 12 device ({message}, {code:#010x})"),
    }
}

/// Ends the run: `what` the card lacks (`it has no ...`).
pub(crate) fn stop(what: &str) -> ! {
    let line = line(what, &cards());
    tracing::error!("host device: {line}");
    // As `main` ends a run that failed: the launcher keeps the last line that begins so.
    eprintln!("Error: {line}");
    // A test on such a PC fails instead of leaving.
    if cfg!(test) {
        panic!("{line}");
    }
    std::process::exit(EXIT);
}

fn line(what: &str, cards: &[String]) -> String {
    let cards = match cards {
        [] => "no graphics card was found".to_owned(),
        cards => cards.join("; "),
    };
    format!(
        "the graphics card of this PC cannot run the game: {what}. Update the graphics driver first: an old one hides \
         what a card can do. The game needs an NVIDIA RTX 20, an AMD RX 6000, an Intel Arc or a newer card. This PC: \
         {cards}."
    )
}

/// The cards of the PC with their drivers, the software one left out.
fn cards() -> Vec<String> {
    // SAFETY: plain queries.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Vec::new() };
    (0..).map_while(|n| unsafe { factory.EnumAdapters1(n) }.ok()).filter_map(|adapter| card(&adapter)).collect()
}

fn card(adapter: &IDXGIAdapter1) -> Option<String> {
    // SAFETY: plain queries of a live adapter.
    let (desc, driver) = unsafe { (adapter.GetDesc1().ok()?, adapter.CheckInterfaceSupport(&IDXGIDevice::IID)) };
    if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
        return None;
    }
    let name = String::from_utf16_lossy(&desc.Description);
    Some(named(name.trim_end_matches('\0').trim(), desc.VendorId, driver.ok().map(|v| v as u64)))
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
    fn the_line_names_what_is_missing_the_cards_and_their_drivers() {
        let cards = [
            named("NVIDIA GeForce RTX 3060", 0x10de, Some(0x001f_0000_000f_0bb8)),
            named("Intel(R) UHD Graphics 630", 0x8086, Some(0x001b_0014_0064_2571)),
            named("A card", 0x1002, None),
        ];
        let said = line("it has no mesh shaders (SM 6.6)", &cards);
        for part in [
            "cannot run the game: it has no mesh shaders (SM 6.6).",
            "Update the graphics driver",
            "This PC: NVIDIA GeForce RTX 3060, driver 530.00; Intel(R) UHD Graphics 630, driver 27.20.100.9585; A card, \
             driver not known.",
        ] {
            assert!(said.contains(part), "{part} in {said}");
        }
        assert!(!said.contains("ray tracing"), "{said}");
        assert!(line("it gave no DirectX 12 device", &[]).ends_with("This PC: no graphics card was found."));
    }
}
