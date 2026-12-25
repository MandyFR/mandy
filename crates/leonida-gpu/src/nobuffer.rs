//! The buffers the host would not make, said once a kind and then counted.
//!
//! A caller that is refused one asks again at the next draw or the next frame,
//! so a refusal that lasts wrote a line each time: 71 of the 402 lines of a
//! player's report were one message, in the half second after the card was
//! lost, and what the run began with was pushed out of the report by them.
//!
//! What a refusal means for the player goes by its error:
//! - the device is lost ([`lost`]): nothing of it is seen, the game ends in the
//!   same second. The refusal is what comes of the loss and never its cause, so
//!   one line says so for every kind together;
//! - else Windows or the card is out of memory: the bytes that were to go up
//!   did not, and what they are for is missing from the picture or stays as it
//!   was. A buffer's go up at a later try that has room; a texture's copy is
//!   not tried again. Each kind is said at its first refusal and at the 10th,
//!   the 100th and so on, with how many and how much by then.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DRIVER_INTERNAL_ERROR,
};

/// Whether `error` is of a device that is lost.
fn lost(error: windows::core::HRESULT) -> bool {
    [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DRIVER_INTERNAL_ERROR]
        .contains(&error)
}

/// What was refused of one kind so far.
struct Kind {
    what: &'static str,
    times: u64,
    bytes: u64,
}

/// One more refusal of `what`, `size` bytes, among `kinds`: how many there are
/// by now and their bytes, where that is to be said.
fn one_more(kinds: &mut Vec<Kind>, what: &'static str, size: u64) -> Option<(u64, u64)> {
    let at = kinds.iter().position(|k| k.what == what).unwrap_or_else(|| {
        kinds.push(Kind { what, times: 0, bytes: 0 });
        kinds.len() - 1
    });
    let kind = &mut kinds[at];
    kind.times += 1;
    kind.bytes = kind.bytes.saturating_add(size);
    let mut round = kind.times;
    while round.is_multiple_of(10) {
        round /= 10;
    }
    (round == 1).then_some((kind.times, kind.bytes))
}

/// The host made no buffer of `size` bytes, for `error`: `what` says which, as
/// `no upload buffer`.
pub(crate) fn said(what: &'static str, error: &windows::core::Error, size: u64) {
    static KINDS: Mutex<Vec<Kind>> = Mutex::new(Vec::new());
    static LOST: AtomicBool = AtomicBool::new(false);
    if lost(error.code()) {
        if !LOST.swap(true, Relaxed) {
            tracing::warn!(
                %error,
                size,
                "host buffers: {what}: the device is lost, so none is made any more; this comes of the loss and does not \
                 say why (said once, whatever is asked for next)"
            );
        }
        return;
    }
    let by_now = one_more(&mut KINDS.lock().unwrap_or_else(|e| e.into_inner()), what, size);
    match by_now {
        None => {}
        Some((1, _)) => tracing::warn!(%error, size, "host buffers: {what}"),
        Some((times, bytes)) => tracing::warn!(
            %error,
            size,
            times,
            mb = bytes >> 20,
            "host buffers: {what}: refused again, what it is for may be missing from the picture"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_is_said_at_its_first_refusal_and_at_the_powers_of_ten() {
        let mut kinds = Vec::new();
        let told: Vec<u64> =
            (0..1_234).filter_map(|_| one_more(&mut kinds, "no upload buffer", 32 << 20)).map(|(times, _)| times).collect();
        assert_eq!(told, [1, 10, 100, 1_000]);
        // Another kind has a count of its own.
        assert_eq!(one_more(&mut kinds, "no read-back buffer", 5), Some((1, 5)));
        assert_eq!(one_more(&mut kinds, "no read-back buffer", 5), None);
        assert_eq!((kinds[0].times, kinds[0].bytes), (1_234, 1_234 * (32 << 20)));
    }

    #[test]
    fn a_lost_device_is_told_from_a_full_memory() {
        use windows::Win32::Foundation::E_OUTOFMEMORY;
        // The four Windows names, the player's report's among them (0x887A0005).
        let codes = [0x887A_0005u32, 0x887A_0006, 0x887A_0007, 0x887A_0020];
        assert!(codes.iter().all(|&code| lost(windows::core::HRESULT(code as i32))));
        assert!(!lost(E_OUTOFMEMORY));
        assert!(!lost(windows::Win32::Graphics::Dxgi::DXGI_ERROR_INVALID_CALL));
    }
}
