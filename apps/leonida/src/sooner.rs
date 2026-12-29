//! Functions of the title's that ours are in the place of, for they come to
//! the same sooner (`leonida-sooner`, which the native engine has too).
//!
//! Each group has a switch, on by default: `LEONIDA_SOONER_CURVES`,
//! `_HIDDEN`, `_WAITS`, `_BALLS`, `_KEYS`, `_STAGES`, `_MARKS`, `_BOXES`,
//! `_SEEN`, `_LINES`, `_GRIDS` and `_SLOTS`. With `0` the title's own run. So
//! they do on a processor without AVX2, and where the code is another than the
//! one ours were compared with. With `LEONIDA_OCCLUSION_STATS=1` the one that
//! it times stays the title's.

use leonida_core::switch;

/// # Safety
/// The title is mapped at `base` and none of its code runs yet.
pub unsafe fn install(base: usize) {
    let timed = switch::on("LEONIDA_OCCLUSION_STATS");
    let wanted = |group: &leonida_sooner::Group| {
        !(timed && group.switch == "SOONER_HIDDEN")
            && switch::on_by_default(&format!("LEONIDA_{}", group.switch))
    };
    // SAFETY: by contract; the bytes are compared.
    let replace = |put: leonida_sooner::Put, at, there: &[u8]| unsafe {
        match (put, there.try_into()) {
            (leonida_sooner::Put::Jump(ours), _) => leonida_loader::replace(at, there, ours),
            (leonida_sooner::Put::Call(ours), Ok(call)) => leonida_loader::call_site(at, call, ours),
            (leonida_sooner::Put::Call(_), Err(_)) => unreachable!("a call is five bytes"),
            (leonida_sooner::Put::Code(code), _) => leonida_loader::patch(at, there, code),
        }
        .map_err(|e| e.to_string())
    };
    // SAFETY: by contract.
    for (group, done) in unsafe { leonida_sooner::place(base, wanted, replace) } {
        match done {
            Ok(()) => tracing::info!("{} by ours, sooner (LEONIDA_{})", group.name, group.switch),
            Err(why) => tracing::warn!("{} by the title's own: {why}", group.name),
        }
    }
}
