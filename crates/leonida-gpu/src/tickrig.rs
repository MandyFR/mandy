//! For the measure of the title's tick of the textures' levels without the
//! game (`apps/leonida`, `mips/tick_tests.rs`): what a submission settles of
//! the mip handles' work, with no list recorded and nothing sent to the card.
//! Nothing of the game's run calls this.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// One op a submission would have found queued, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    /// Detiled levels into a texture: how many subresources.
    Upload(usize),
    /// Levels copied from the texture shown: how many subresources.
    Copy(usize),
    /// This handle shows another texture.
    Shows(u64),
}

/// What a submission's drain does with the handles' ops and the slots written
/// since the last one (`Host::mips_send`), but for the card's part: the
/// textures shown are the handles' entries from here on, their uploads and
/// the slots to make again are dropped. The ops, in order.
pub fn settle() -> Vec<Settled> {
    static NUMBER: AtomicU64 = AtomicU64::new(1);
    let number = NUMBER.fetch_add(1, Relaxed);
    let ops = crate::mips::take();
    let mut shows = Vec::new();
    let said = ops
        .iter()
        .map(|op| match op {
            crate::mips::Op::Upload { copies, .. } => Settled::Upload(copies.len()),
            crate::mips::Op::Copy { subresources, .. } => Settled::Copy(subresources.len()),
            crate::mips::Op::Shows { handle, hosted } => {
                shows.push((*handle, hosted.clone()));
                Settled::Shows(*handle)
            }
        })
        .collect();
    shows.iter().for_each(|(_, hosted)| hosted.set_sent(number));
    crate::texevents::handles_sent(&shows);
    drop(ops);
    drop(crate::texevents::take());
    said
}

/// What the layer holds of the mip handles: records, read buffers, the texture
/// registry's entries at a handle, and the staged views' at one. None once the
/// title gave every handle back.
pub fn held() -> [usize; 4] {
    let [records, buffers] = crate::mips::held();
    [records, buffers, crate::texevents::handles_held(), crate::descriptor::stage::handles_named()]
}

/// Whether there is a device that makes the handles' textures.
pub fn card() -> bool {
    crate::host::host().is_some()
}

/// The view of placed memory the record at the title slot `slot` names: its
/// resource's description and its own.
pub fn placed_view(slot: u64) -> Option<([u32; 14], [u32; 16])> {
    match crate::descriptor::view(slot)? {
        crate::descriptor::View::Placed(false, resource, desc) => Some((resource, desc)),
        _ => None,
    }
}
