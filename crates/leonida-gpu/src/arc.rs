//! Which Intel card runs the title: its generation by its PCI device id. What a default asks of it is asked of
//! [`on_windows`], which has nothing to say of a card of another maker, nor of an Intel card under Wine or Proton (another
//! driver): an NVIDIA or AMD card never takes a path chosen here.
//!
//! The defaults are those with which a player's Arc B580 ran for over 40 minutes where its driver stopped it within
//! minutes before (`DXGI_ERROR_DEVICE_HUNG`, reads of the driver's own command memory). Some of them only cost time on
//! an Arc of the A series, measured on an A580 and an A750 that ran without them: those ask [`Card::careful`]. Each has a
//! switch of its own, which goes before the card.
// Adapted: see docs/credits.md.

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_BACKGROUND_PROCESSING_MODE_DISABLE_BACKGROUND_WORK, D3D12_MEASUREMENTS_ACTION_KEEP_ALL, ID3D12Device,
    ID3D12Device6,
};
use windows::core::Interface;

/// Intel's PCI vendor id.
pub(crate) const INTEL: u32 = 0x8086;

/// The generation of an Intel chip's graphics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Xe {
    /// The A series (A310 to A770), and the Arc graphics of a Core Ultra 100 or 200H processor, on the same driver.
    One,
    /// The B series (B570, B580), and the Arc 130V and 140V of a Core Ultra 200V.
    Two,
}

/// An Intel card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    /// Its PCI device id.
    device: u32,
    /// `None` for an id the table does not know: graphics from before Arc, or after this version.
    generation: Option<Xe>,
}

impl Card {
    /// The Intel card of PCI device id `device`.
    fn of(device: u32) -> Card {
        let generation = match device & 0xFF00 {
            0x5600 | 0x7D00 => Some(Xe::One),
            0xE200 | 0x6400 => Some(Xe::Two),
            _ => None,
        };
        Card { device, generation }
    }

    /// Whether it takes the defaults that cost time and that the A series ran without: any card but one of those, so
    /// that a card not known here is as safe as can be.
    pub(crate) fn careful(self) -> bool {
        self.generation != Some(Xe::One)
    }

    /// Whether it is of the B series or its processors' graphics.
    pub(crate) fn second(self) -> bool {
        self.generation == Some(Xe::Two)
    }
}

/// The Intel card of PCI `vendor` and `device` ids, none for another maker's.
pub(crate) fn of_ids(vendor: u32, device: u32) -> Option<Card> {
    (vendor == INTEL).then(|| Card::of(device))
}

/// The host's card where it is Intel's and its Direct3D 12 driver is Intel's own: not under Wine or Proton. None for
/// another maker's card, and before there is a host.
pub(crate) fn on_windows() -> Option<Card> {
    static CARD: OnceLock<Option<Card>> = OnceLock::new();
    if let Some(&card) = CARD.get() {
        return card;
    }
    let host = crate::host::host_if_initialized()?;
    *CARD.get_or_init(|| of_ids(host.adapter_vendor_id()?, host.device_id()?).filter(|_| !crate::host::on_wine()))
}

/// The host's device was made on the card of these ids: said where it is an Intel one on Windows, and the runtime's
/// background work is asked off where [`background_off`] says so.
pub(crate) fn device_made(device: &ID3D12Device, vendor: u32, id: u32) {
    let card = of_ids(vendor, id).filter(|_| !crate::host::on_wine());
    // Before any program is translated, and before the translation cache's key is made.
    leonida_shader::emit::set_host_intel(card.is_some());
    if let Some(card) = card {
        let line = line(card);
        tracing::info!("{line}");
        leonida_core::runinfo::set("arc", line);
    }
    if background_off(std::env::var("LEONIDA_D3D12_BACKGROUND").ok().as_deref(), card) {
        match set_background_off(device) {
            Ok(()) => {
                BACKGROUND_OFF.store(true, std::sync::atomic::Ordering::Relaxed);
                tracing::info!("D3D12: the runtime's background shader work is off (LEONIDA_D3D12_BACKGROUND=1: on)");
            }
            Err(e) => tracing::warn!("{}", background_kept(&e)),
        }
    }
}

static BACKGROUND_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The background work was switched off: a call that says how it goes on would switch it on again.
pub(crate) fn background_is_off() -> bool {
    BACKGROUND_OFF.load(std::sync::atomic::Ordering::Relaxed)
}

/// `LEONIDA_D3D12_BACKGROUND` (`asked`: `1` on, `0` off), else off on an Intel card on Windows (`card`): the runtime has
/// the driver compile shaders again for minutes after their pipelines were made, on threads of its own. On an A750
/// Intel's compiler grew the process by gigabytes a minute there and ended with an internal error, which removes the
/// device.
///
/// Asked for, and refused on almost every player's PC: Direct3D 12 takes this mode with Windows' Developer Mode on alone
/// (Microsoft's specification of background processing; the modes that need none only add work, and it has no other way,
/// for a pipeline or a process). So it protects who has that mode on, and the log says when it does not
/// ([`background_kept`]).
fn background_off(asked: Option<&str>, card: Option<Card>) -> bool {
    !leonida_shader::emit::amd::switch_word(asked).unwrap_or(card.is_none())
}

/// `DXGI_ERROR_SDK_COMPONENT_MISSING`: what a mode for developers gives without Windows' Developer Mode.
const DEVELOPER_MODE_ONLY: windows::core::HRESULT = windows::core::HRESULT(0x887A_002D_u32 as i32);

/// What the log says where the runtime kept its background work, for the error `e` of the call.
fn background_kept(e: &windows::core::Error) -> String {
    let why = if e.code() == DEVELOPER_MODE_ONLY {
        "Windows allows it with its Developer Mode on alone".to_owned()
    } else {
        e.to_string()
    };
    format!(
        "D3D12: the runtime's background shader work could not be switched off and goes on, as without \
         LEONIDA_D3D12_BACKGROUND: {why}"
    )
}

fn set_background_off(device: &ID3D12Device) -> windows::core::Result<()> {
    let device: ID3D12Device6 = device.cast()?;
    // SAFETY: a live device; no event and no answer asked for.
    unsafe {
        device.SetBackgroundProcessingMode(
            D3D12_BACKGROUND_PROCESSING_MODE_DISABLE_BACKGROUND_WORK,
            D3D12_MEASUREMENTS_ACTION_KEEP_ALL,
            None,
            None,
        )
    }
}

/// The card's line in the log.
fn line(card: Card) -> String {
    let what = match card.generation {
        Some(Xe::One) => "of the A series or its processors' graphics",
        Some(Xe::Two) => "of the B series or its processors' graphics",
        None => "of a generation this version does not know",
    };
    format!("Intel card: {what}, device {:#06x}", card.device)
}

/// A switch of one of these defaults: what the variable `name` says (`0` or `off`, `1` or `on`), else what `default` says
/// of the host's Intel card, and off with no such card.
pub(crate) fn switch(name: &str, default: fn(Card) -> bool) -> bool {
    switch_for(std::env::var(name).ok().as_deref(), default, on_windows())
}

/// [`switch`] with the variable saying `asked`, on `card`.
fn switch_for(asked: Option<&str>, default: fn(Card) -> bool, card: Option<Card>) -> bool {
    leonida_shader::emit::amd::switch_word(asked).unwrap_or(card.is_some_and(default))
}

/// For a default that every Intel card takes ([`switch`]).
pub(crate) fn any(_: Card) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generation_by_the_device_id() {
        let of = |id| of_ids(INTEL, id).and_then(|c| c.generation);
        for (id, generation) in [
            (0x56A0, Xe::One), // Arc A770
            (0x56A1, Xe::One), // Arc A750
            (0x56A2, Xe::One), // Arc A580
            (0x56A5, Xe::One), // Arc A380
            (0x7D55, Xe::One), // Core Ultra 7 155H
            (0x7D51, Xe::One), // Core Ultra 9 285H
            (0xE20B, Xe::Two), // Arc B580
            (0xE20C, Xe::Two), // Arc B570
            (0x64A0, Xe::Two), // Core Ultra 7 258V
        ] {
            assert_eq!(of(id), Some(generation), "{id:#06x}");
        }
        // UHD and Iris Xe graphics, and a generation after this version's.
        for id in [0x9A49, 0x46A6, 0xA780, 0xB080, 0] {
            assert_eq!(of(id), None, "{id:#06x}");
        }
    }

    /// What the defaults of this module's callers stand on: no card of NVIDIA's or AMD's is ever taken for one, not even
    /// one whose device id is also an Arc's.
    #[test]
    fn no_card_of_another_maker_is_taken_for_an_arc() {
        for vendor in [0x10DE, 0x1002, 0x1414, 0x5143, 0] {
            for device in [0xE20B, 0x56A0, 0x7D55, 0x2820, 0x7550] {
                assert_eq!(of_ids(vendor, device), None, "{vendor:#06x}:{device:#06x}");
            }
        }
    }

    #[test]
    fn only_the_a_series_goes_without_the_costly_defaults() {
        for id in [0x56A0, 0x56A2, 0x7D55] {
            assert!(!Card::of(id).careful() && !Card::of(id).second(), "{id:#06x}");
        }
        for id in [0xE20B, 0x64A0] {
            assert!(Card::of(id).careful() && Card::of(id).second(), "{id:#06x}");
        }
        assert!(Card::of(0xB080).careful() && !Card::of(0xB080).second(), "a card not known here");
    }

    #[test]
    fn the_background_work_is_off_on_an_intel_card_alone() {
        for id in [0x56A1, 0xE20B, 0x7D55, 0xB080] {
            assert!(background_off(None, of_ids(INTEL, id)), "{id:#06x}");
            assert!(!background_off(Some("1"), of_ids(INTEL, id)), "{id:#06x}");
        }
        assert!(!background_off(None, None), "an NVIDIA or AMD card, or Wine");
        assert!(background_off(Some("0"), None));
    }

    #[test]
    fn the_log_says_that_the_background_work_goes_on_and_why() {
        let said = background_kept(&windows::core::Error::from_hresult(DEVELOPER_MODE_ONLY));
        assert!(said.contains("goes on") && said.contains("Developer Mode"), "{said}");
        let other = background_kept(&windows::core::Error::from_hresult(windows::core::HRESULT(0x8007_0057_u32 as i32)));
        assert!(other.contains("goes on") && other.contains("80070057") && !other.contains("Developer"), "{other}");
    }

    #[test]
    fn the_line_names_the_card() {
        assert_eq!(line(Card::of(0xE20B)), "Intel card: of the B series or its processors' graphics, device 0xe20b");
        assert_eq!(line(Card::of(0xB080)), "Intel card: of a generation this version does not know, device 0xb080");
    }

    #[test]
    fn a_switch_goes_before_the_card_and_no_card_is_off() {
        let (a580, b580) = (Some(Card::of(0x56A2)), Some(Card::of(0xE20B)));
        for card in [a580, b580] {
            assert!(switch_for(None, any, card));
            assert!(!switch_for(Some("0"), any, card) && !switch_for(Some(" off "), any, card));
            assert!(switch_for(Some("1"), |_| false, card));
        }
        assert!(switch_for(None, Card::careful, b580) && !switch_for(None, Card::careful, a580));
        assert!(!switch_for(None, any, None), "an NVIDIA or AMD card, or Wine");
        assert!(switch_for(Some("on"), any, None));
        assert!(switch_for(Some("?"), any, b580) && !switch_for(Some("?"), any, None), "a word that says nothing");
    }
}
