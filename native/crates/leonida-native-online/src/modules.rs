//! What the session asks of the usual engine's system: the player's keys, the saves, and what a test's script does.
pub(crate) mod xgamesave {
    use std::path::Path;

    /// None of them is written meanwhile.
    pub(crate) fn copy_saves(to: &Path) -> std::io::Result<usize> {
        crate::host().map_or(Ok(0), |host| (host.copy_saves)(to))
    }
}

pub mod gameinput {
    pub(crate) use crate::keys as mouse;

    pub fn set_scripted_look(_x: f32, _y: f32) {}
}

pub mod lifecycle {
    pub fn end_run(why: &str) {
        tracing::info!("the trainer: {why}: not with this engine");
    }
}
