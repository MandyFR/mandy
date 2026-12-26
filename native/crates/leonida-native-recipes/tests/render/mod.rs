//! The engine's own reader of its lists, from the source of its renderer: what is written here is read by the very code that reads it in the game,
//! and a change of its format does not go unnoticed. That code expects a few things beside it, which stand here in short.
#![allow(dead_code)]

#[path = "../../../leonida-native-pc/src/render/created.rs"]
pub mod created;
#[path = "../../../leonida-native-pc/src/render/desc.rs"]
pub mod desc;

pub mod ahead {
    use super::desc::{Graphics, Pipeline};

    /// All a pipeline's description says: two that differ in anything are two to the renderer.
    pub fn name_of(of: &Pipeline, quad: bool) -> String {
        let Pipeline { compute, mesh, vertex, pixel, graphics } = of;
        let state = graphics.as_ref().map(|g| {
            let Graphics { blend, sample_mask, rasterizer, depth, inputs, strip_cut, topology, targets, depth_format, samples } = g;
            format!("{blend:?} {sample_mask} {rasterizer:?} {depth:?} {inputs:?} {strip_cut:?} {topology} {targets:?} {depth_format:?} {samples:?}")
        });
        format!("{compute:?} {mesh:?} {vertex:?} {pixel:?} {quad} {state:?}")
    }
}

pub mod compiled {
    pub mod tests {
        /// A folder of a test's own, empty.
        pub fn folder(name: &str) -> std::path::PathBuf {
            let at = std::env::temp_dir().join(format!("leonida-native-recipes-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&at);
            at
        }
    }
}

/// Every pipeline of a list; that nothing stands behind the last one.
pub fn read(list: &[u8]) -> Result<Vec<desc::Pipeline>, String> {
    let (all, whole) = created::list(list)?;
    assert_eq!(whole, list.len(), "a list with something behind its last pipeline");
    Ok(all)
}
