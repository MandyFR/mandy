//! The trainer (F4) with this engine: the usual engine's menu (`leonida-menu`, which has a thread of its own) and its actions, whose source is taken as it
//! stands (`build.rs`). They call the game's own functions on the game's own thread, from the place where it runs its cheats: nothing this engine has
//! taken the place of (`docs/PC_SYSTEM.md`, "The trainer").
//!
//! The places in the game are found by the shape of their code, each once in the program, and nothing is changed unless all that is needed was found.
#![allow(dead_code, unused_imports, unexpected_cfgs, clippy::all, reason = "another program's source, some of which only that program calls")]

// (The actions' source names the usual engine's parts by that crate's name: here they are the few below.)
extern crate self as leonida_hle;

pub mod out;

include!(concat!(env!("OUT_DIR"), "/modules.rs"));

pub mod online {
    //! A session with other players: its turn is passed on, and nobody asks for one yet.
    pub use leonida_native_online::{step, wants_step};

    pub fn without_menu() -> bool {
        false
    }

    pub fn each_update() {}

    /// The game is still making this one.
    pub fn is_being_made(_entity: usize) -> bool {
        false
    }

    pub fn own_streets_away() -> bool {
        false
    }

    const NONE: &str = "no session with this engine yet";

    pub mod share {
        pub fn on() -> bool {
            false
        }

        pub fn own_vehicle(_entity: usize) {}

        pub fn makes_an_explosion(_at: [f32; 3]) {}

        pub fn asked(_what: &str) -> Result<String, String> {
            Err(super::NONE.into())
        }
    }

    pub mod together {
        pub fn asked(_what: &str) -> Result<String, String> {
            Err(super::NONE.into())
        }
    }

    pub mod creation {
        //! The people of a session, made one an update: the trainer's own share the turns.
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

        static TAKEN: AtomicU64 = AtomicU64::new(u64::MAX);

        pub struct Order {
            pub key: u64,
            pub model: u64,
            pub place: [f32; 3],
            pub heading: f32,
        }

        pub fn slot_free(frame: u64) -> bool {
            TAKEN.load(Relaxed) != frame
        }

        pub fn claim_slot(frame: u64) {
            TAKEN.store(frame, Relaxed);
        }

        pub fn waiting() -> bool {
            false
        }

        pub fn queued() -> bool {
            false
        }

        pub fn next() -> Option<Order> {
            None
        }

        pub fn asked(_key: u64, _id: i32) {}
        pub fn requeue(_key: u64) {}
        pub fn refuse(_key: u64) {}
        pub fn made(_id: i32, _entity: usize) {}
        pub fn ended(_id: i32) {}
    }
}

pub mod dlssfg {
    //! What a test compares of the usual engine's frame generation.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Compared {
        Separation(Option<f32>),
        Dilated(bool),
        Formats(bool),
    }

    impl Compared {
        pub fn separation(_metres: f32) -> Option<Compared> {
            None
        }
    }

    pub fn compare(_what: Compared) {}
}

pub mod settings {
    //! Commands of tests, which are for the usual engine.
    pub fn set_by_words(_key: &str, _value: &str) -> Result<String, String> {
        Err("not with this engine".into())
    }

    pub fn online_asked(_what: &str) -> Result<String, String> {
        Err("not with this engine".into())
    }
}

pub mod modules {
    pub mod lifecycle {
        pub fn end_run(why: &str) {
            tracing::info!("the trainer: {why}: not with this engine");
        }
    }

    pub mod gameinput {
        pub fn set_scripted_look(_x: f32, _y: f32) {}
    }
}

/// A piece of the game's program: where it begins, how long it is, and what Windows lets be done with it.
#[derive(Clone, Debug)]
pub struct Section {
    pub name: String,
    pub rva: u32,
    pub size: u32,
    pub characteristics: u32,
}

/// Puts the actions into the game where the player has the trainer on, and says so to its menu. Without it the game's code stays as it is, and the menu
/// opens all the same if it is turned on later: its actions say then that they need another start.
///
/// # Safety
/// `base` is the game's program of `size` bytes, mapped, with these sections; none of its code runs yet.
pub unsafe fn install(base: usize, size: u32, sections: &[Section]) {
    player::install(base, size as usize);
    let info = leonida_pe::ImageInfo {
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
            .map(|s| leonida_pe::SectionInfo { name: s.name.clone(), rva: s.rva, virtual_size: s.size, file_offset: s.rva, file_size: s.size, characteristics: s.characteristics })
            .collect(),
        imports: Vec::new(),
        delay_imports: Vec::new(),
        exports: Vec::new(),
        tls: None,
        has_relocations: false,
        has_exception_table: true,
        has_load_config: false,
        codeview: None,
    };
    // SAFETY: the caller's promise.
    let found = unsafe { game_actions::install(base, &info) };
    if let Some(sites) = found {
        tracing::info!("the trainer: {} places of the game's found", sites.count());
    }
}
