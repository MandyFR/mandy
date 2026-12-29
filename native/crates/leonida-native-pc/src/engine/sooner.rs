//! Functions of the engine's own that ours are in the place of, for they come to the same sooner (`leonida-sooner`, which the usual engine has too).
//!
//! Each group has a switch, `LEONIDA_NATIVE_SOONER_CURVES`, `_HIDDEN`, `_WAITS`, `_BALLS`, `_KEYS`, `_STAGES`, `_MARKS`, `_BOXES`, `_SEEN`, `_LINES`, `_GRIDS` and `_SLOTS`: with `0` the engine's own run, as they did. So they do on a
//! processor without AVX2, and where the code is another than the one ours were compared with.

use super::turns;

/// # Safety
/// The program is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) {
    let wanted = |group: &leonida_sooner::Group| super::enabled(&format!("LEONIDA_NATIVE_{}", group.switch));
    // SAFETY: by contract; the bytes are compared.
    // Those that go by turns: how long the function at a place is, or whether a call there is one of theirs.
    let by_turns = || leonida_sooner::GROUPS.iter().filter(|g| turns::wants(g.switch));
    let length = |at: usize| by_turns().flat_map(|g| g.functions).find(|f| base + f.rva == at).map(|f| f.len());
    let calls = |at: usize| by_turns().flat_map(|g| g.calls).any(|c| base + c.rva == at);
    let replace = |put: leonida_sooner::Put, at, there: &[u8]| unsafe {
        match (&put, there.try_into(), length(at)) {
            (leonida_sooner::Put::Jump(ours), _, Some(len)) => return turns::function(at, len, *ours),
            (leonida_sooner::Put::Call(ours), Ok(call), _) if calls(at) => return turns::call(at, call, *ours),
            _ => {}
        }
        match (put, there.try_into()) {
            (leonida_sooner::Put::Jump(ours), _) => leonida_native_loader::replace(at, there, ours),
            (leonida_sooner::Put::Call(ours), Ok(call)) => leonida_native_loader::call_site(at, call, ours),
            (leonida_sooner::Put::Call(_), Err(_)) => unreachable!("a call is five bytes"),
            (leonida_sooner::Put::Code(code), _) => leonida_native_loader::patch(at, there, code),
        }
        .map_err(|e| e.to_string())
    };
    // SAFETY: by contract.
    for (group, done) in unsafe { leonida_sooner::place(base, wanted, replace) } {
        match done {
            Ok(()) if turns::wants(group.switch) => tracing::info!("the engine: {} by ours and by its own, by turns (LEONIDA_NATIVE_TURNS)", group.name),
            Ok(()) => tracing::info!("the engine: {} by ours, sooner (LEONIDA_NATIVE_{})", group.name, group.switch),
            Err(why) => tracing::warn!("the engine: {} by its own: {why}", group.name),
        }
    }
}
