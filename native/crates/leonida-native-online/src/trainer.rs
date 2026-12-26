//! The trainer's actions in the game (F4), which the usual engine's source has: they call the game's own functions on the game's own thread, from the
//! place where it runs its cheats. The places are found by the shape of their code, each once in the program, and nothing is changed unless all that is
//! needed was found. A session has its turn there as well.
use leonida_pe::{ImageInfo, SectionInfo};

use crate::{game_actions, player};

/// A piece of the game's program: where it begins, how long it is, and what Windows lets be done with it.
#[derive(Clone, Debug)]
pub struct Section {
    pub name: String,
    pub rva: u32,
    pub size: u32,
    pub characteristics: u32,
}

/// The program as the usual engine's searches want it described.
pub(crate) fn info(base: usize, size: u32, sections: &[Section]) -> ImageInfo {
    ImageInfo {
        machine: 0x8664,
        characteristics: 0,
        timestamp: 0,
        subsystem: 0,
        dll_characteristics: 0,
        image_base: base as u64,
        size_of_image: size,
        entry_rva: 0,
        stack_reserve: 0,
        stack_commit: 0,
        sections: sections
            .iter()
            .map(|s| SectionInfo { name: s.name.clone(), rva: s.rva, virtual_size: s.size, file_offset: s.rva, file_size: s.size, characteristics: s.characteristics })
            .collect(),
        imports: Vec::new(),
        delay_imports: Vec::new(),
        exports: Vec::new(),
        tls: None,
        has_relocations: false,
        has_exception_table: true,
        has_load_config: false,
        codeview: None,
    }
}

/// Puts the actions into the game where the player has the trainer on, and says so to its menu. Without it the game's code stays as it is, and the menu
/// opens all the same if it is turned on later: its actions say then that they need another start.
///
/// # Safety
/// `base` is the game's program of `size` bytes, mapped, with these sections; none of its code runs yet.
pub unsafe fn install(base: usize, size: u32, sections: &[Section]) {
    player::install(base, size as usize);
    // SAFETY: the caller's promise.
    let found = unsafe { game_actions::install(base, &info(base, size, sections)) };
    if let Some(sites) = found {
        tracing::info!("the trainer: {} places of the game's found", sites.count());
    }
}
