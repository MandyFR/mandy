//! Two places where the title counts on 30 frames a second, or on a slow producer, put right in its own code
//! ([`buffer_deadline`], [`audio_cmd_ring`]). Every change compares the bytes it replaces first; where they are others, or
//! the build is another, the title's own code stays.

mod audio_cmd_ring;
mod buffer_deadline;
mod image;
mod patch_pair;

/// Whether a change that is on by itself is: unless its variable says otherwise.
fn enabled(name: &str) -> bool {
    std::env::var_os(name).is_none() || leonida_core::switch::on(name)
}

/// Places both. `Err`: a change could not be taken back, and the title must not start.
///
/// # Safety
/// The title's image is mapped at `base`, its hash is `hash`, and no thread of it has started.
pub unsafe fn install(hash: &str, base: usize) -> Result<(), String> {
    // SAFETY: by contract.
    unsafe {
        audio_cmd_ring::start(hash, base)?;
        buffer_deadline::install(hash, base)
    }
}
