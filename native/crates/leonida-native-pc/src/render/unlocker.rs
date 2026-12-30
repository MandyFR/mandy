//! The option "MFG Unlocker" beside what Streamline does with the player's own library ([`super::streamline`]): the one `leonida.exe` found, and an
//! RTX 40, which needs none, for what it takes is built in ([`crate::classic::mfg`], the usual engine's).
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Foundation::LUID;

use crate::classic::mfg;

/// The card all of this is about.
pub(super) fn card_is(card: LUID) {
    mfg::set_device_adapter(card);
}

/// The library `leonida.exe` found in its folders, known by what its file says it is. On an RTX 20 or 30 it goes in without being asked for, as in the
/// usual engine, unless the player said off.
pub(super) fn found() -> Option<PathBuf> {
    if cfg!(test) || mfg::explicitly_off() {
        return None;
    }
    std::env::var_os("LEONIDA_NATIVE_MFG_UNLOCKER_FOUND").map(PathBuf::from).filter(|file| file.is_file())
}

/// The library is loaded.
pub(super) fn is_in() {
    mfg::set_external_loaded(true);
}

/// It is turned on in this start, and there: whether it went in, the lines about Streamline say.
static MEANT: AtomicBool = AtomicBool::new(false);

pub(super) fn is_meant(is: bool) {
    MEANT.store(is, Relaxed);
}

pub(super) fn meant() -> bool {
    MEANT.load(Relaxed)
}

/// On an RTX 40 with the option on and no library: what NVIDIA's model gives as the most is raised before anybody reads it.
pub(super) fn raise(folders: &[PathBuf]) {
    if !cfg!(test) {
        mfg::raise_streamline_most(folders);
    }
}

/// The most pictures to a frame, where NVIDIA's part says `said`.
pub(super) fn most(said: u32) -> u32 {
    mfg::effective_max_generated(said)
}
