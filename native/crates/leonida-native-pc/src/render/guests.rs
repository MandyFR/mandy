//! Who draws over the picture besides us, as a mod's menu does, and the queue the window's buffers belong to.
//!
//! Such a one puts itself before the window's `Present`, and sends a list that draws into the buffer about to be shown: by the queue it saw the engine's
//! lists go to. Only the queue a window's buffers were made on may write them: a list of another's removes the device (`DXGI_ERROR_ACCESS_DENIED`,
//! 0x887A002B). While we make pictures the window has a queue of its own (`screen.rs`, `Front`), so the game ended when the menu came up.
//!
//! On the engine's queue the buffers take such a list, but generated pictures come out less evenly, as they wait behind what the engine drew. Most who
//! draw over the picture do it in another way and never lose the card by it, so only who lost it so has them there: from the next start on
//! (`settings::window_by_engine`).
//!
//! `LEONIDA_NATIVE_WINDOW_QUEUE=1`: a queue of its own whatever happened. `=0`: never one.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Graphics::Dxgi::DXGI_ERROR_ACCESS_DENIED;
use windows::core::HRESULT;

const NAME: &str = "LEONIDA_NATIVE_WINDOW_QUEUE";

/// The card was lost so once, here.
static LOST_SO: AtomicBool = AtomicBool::new(false);

/// Said at the start, before there is a window of ours.
pub(crate) fn lost_so_before() {
    LOST_SO.store(true, Relaxed);
}

/// Whether the card went because a list of one queue's wrote what belongs to another's.
pub(super) fn is_so(why: HRESULT) -> bool {
    why == DXGI_ERROR_ACCESS_DENIED
}

/// Whether the window's buffers have to be on the engine's queue.
pub(super) fn draw() -> bool {
    static SAID: OnceLock<Option<bool>> = OnceLock::new();
    SAID.get_or_init(|| said(std::env::var(NAME).ok().as_deref())).map_or_else(|| LOST_SO.load(Relaxed), |own| !own)
}

fn said(value: Option<&str>) -> Option<bool> {
    match value?.trim() {
        "0" | "off" => Some(false),
        "1" | "on" => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_has_the_last_word() {
        assert_eq!([Some("0"), Some(" 1 "), Some("x"), None].map(said), [Some(false), Some(true), None, None]);
    }

    #[test]
    fn a_card_that_hung_is_another_matter() {
        assert!(is_so(HRESULT(0x887a_002b_u32 as i32)));
        assert!(![0x887a_0005_u32, 0x887a_0006, 0x887a_0007].into_iter().any(|why| is_so(HRESULT(why as i32))));
    }
}
