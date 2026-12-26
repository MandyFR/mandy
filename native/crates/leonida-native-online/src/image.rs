//! The game's program as it is mapped, as the usual engine's loader has it.
use leonida_pe::ImageInfo;

pub struct LoadedImage {
    base: usize,
    info: ImageInfo,
}

impl LoadedImage {
    pub(crate) fn new(base: usize, info: ImageInfo) -> LoadedImage {
        LoadedImage { base, info }
    }

    pub fn base(&self) -> usize {
        self.base
    }

    pub fn info(&self) -> &ImageInfo {
        &self.info
    }
}
