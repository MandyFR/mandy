//! The world's indirect light stays through a frame reset of the title that does not concern it
//! (`leonida_game::hooks::WorldLight`, `LEONIDA_KEEP_WORLD_LIGHT`).
//!
//! The title keeps the light that bounces in the world in grids of probes around the camera, filled
//! over a second or two of play. A change of DLSS, FSR or XeSS mode makes it start its renderer
//! again, and that makes these grids anew, empty, though nothing they are made from has changed:
//! their sizes come from the quality level of the global illumination, not from the picture's. It
//! raises a flag to say so, which the next frame writes over before anything reads it, so the empty
//! grids pass for filled ones: what no lamp and no sun reaches is almost black, and comes back while
//! they fill. The parts of the indirect light that do follow the picture's size read theirs, and
//! start again as they should.
//!
//! The function that makes the grids is not run where they stand already as it would make them
//! ([`make_unless_kept`]): the same level, the same three figures of its row, the same length of the
//! list one buffer follows, and the grids still there. Everything else goes to the title: the first
//! time, another level, grids torn down in between.
//!
//! One thing the title does is kept in mind: it sizes the grids by their number *before* the call and
//! sets the new one last. What is made while that number changes is not what the next reset would
//! make, so it is not taken for it, and that next reset makes them again.
//!
//! On by default: it only leaves out a loss. `LEONIDA_KEEP_WORLD_LIGHT=0` (or `off`) leaves the
//! title's own reset. Nothing is placed unless the code the table names is there.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use leonida_game::hooks::{GiLevels, WorldLight};

/// The title's function that makes the grids, as it was.
static MAKE: AtomicUsize = AtomicUsize::new(0);
static PLACES: OnceLock<Places> = OnceLock::new();
/// What the grids that stand were made from, where the title would make the same again.
static STANDING: Mutex<Option<Asked>> = Mutex::new(None);

type Make = extern "system" fn(i32);

/// All the title makes the grids from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    level: usize,
    /// The texels of a probe, whether there is a volume, the number of grids.
    row: [u32; 3],
    listed: u32,
}

/// Addresses in the mapped image.
struct Places {
    levels: usize,
    listed: usize,
    grids: usize,
    slots: [usize; 2],
}

impl Places {
    fn of(light: &WorldLight, levels: &GiLevels, base: usize) -> Self {
        Self {
            levels: base + levels.table,
            listed: base + light.listed,
            grids: base + light.grids,
            slots: light.slots.map(|at| base + at),
        }
    }

    /// What the title would make the grids of `level` from. A level outside the table is brought to
    /// its nearest row, as the title does.
    ///
    /// # Safety
    /// The places are of a mapped image.
    unsafe fn asked(&self, level: i32) -> Asked {
        let level = level.clamp(0, GiLevels::ULTRA as i32) as usize;
        let row = self.levels + level * GiLevels::ROW;
        let [texels, volume, grids] = WorldLight::ROW_READS.map(|at| row + at);
        // SAFETY: this function's contract; the title reads the second as a byte.
        unsafe {
            Asked {
                level,
                row: [
                    dword(texels),
                    u32::from((volume as *const u8).read_volatile()),
                    dword(grids),
                ],
                listed: dword(self.listed),
            }
        }
    }

    /// Whether the grids are there.
    ///
    /// # Safety
    /// As [`Self::asked`].
    unsafe fn stand(&self) -> bool {
        // SAFETY: this function's contract.
        self.slots
            .iter()
            .all(|&at| unsafe { (at as *const usize).read_volatile() } != 0)
    }
}

/// # Safety
/// `at` is a dword of a mapped image.
unsafe fn dword(at: usize) -> u32 {
    // SAFETY: this function's contract.
    unsafe { (at as *const u32).read_volatile() }
}

/// Runs `title` for `level` unless the grids stand as it would make them: whether it ran.
///
/// # Safety
/// As [`Places::asked`].
unsafe fn make_unless_kept(
    places: &Places,
    standing: &mut Option<Asked>,
    level: i32,
    title: impl FnOnce(i32),
) -> bool {
    // SAFETY: this function's contract, here and below.
    let asked = unsafe { places.asked(level) };
    if *standing == Some(asked) && unsafe { places.stand() } {
        return false;
    }
    let sized_by = unsafe { dword(places.grids) };
    title(level);
    *standing = (sized_by == asked.row[2]).then_some(asked);
    true
}

/// In place of the title's function: a callback of its frame reset, one at a time.
extern "system" fn made_for(level: i32) {
    // SAFETY: stored by the detour before this hook can be reached; the title's own function and argument.
    let title: Make = unsafe { std::mem::transmute(MAKE.load(Ordering::Acquire)) };
    let Some(places) = PLACES.get() else {
        return title(level);
    };
    let mut standing = STANDING.lock().unwrap_or_else(PoisonError::into_inner);
    // SAFETY: the places are of the title's image, which stays mapped.
    if unsafe { make_unless_kept(places, &mut standing, level, |level| title(level)) } {
        tracing::debug!(
            level,
            "indirect light: the world's grids made by the title, empty"
        );
    } else {
        tracing::info!(
            level,
            "indirect light: the world's is kept through the renderer's reset (LEONIDA_KEEP_WORLD_LIGHT)"
        );
    }
}

/// Keeps the grids in the image at `base` if there is a table for its build and the switch has not
/// turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_KEEP_WORLD_LIGHT") {
        tracing::info!(
            "indirect light: the world's is emptied at every reset of the renderer (LEONIDA_KEEP_WORLD_LIGHT=0)"
        );
        return;
    }
    let Some((light, levels)) =
        leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.world_light.zip(h.gi_levels))
    else {
        tracing::warn!("hook: none for this build (the world's indirect light through a reset)");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`.
    if !unsafe { light.reads.stands(base) } {
        tracing::warn!(
            "indirect light: title+{:#x} is not the code the table names; it is emptied at every reset",
            light.reads.rva
        );
        return;
    }
    let _ = PLACES.set(Places::of(&light, &levels, base));
    let f = &light.make;
    // SAFETY: as above, its entry compared by the call; the replacement has the function's signature and no title code
    // runs yet.
    match unsafe {
        leonida_loader::detour(
            base + f.rva,
            &f.entry,
            f.rip_relative,
            made_for as *const () as usize,
            &MAKE,
        )
    } {
        Ok(()) => tracing::info!(
            "hook: the world's indirect light is kept through a reset that leaves it as it is (LEONIDA_KEEP_WORLD_LIGHT)"
        ),
        Err(e) => tracing::warn!(
            "indirect light: title+{:#x} not hooked: {e}; it is emptied at every reset",
            f.rva
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The title's data the function goes by, with figures of ours, and how much light the grids hold.
    struct Title {
        levels: Box<[u32; GiLevels::SIZE / 4]>,
        listed: Box<u32>,
        grids: Box<u32>,
        slots: Box<[usize; 2]>,
        light: u32,
        sized_by: u32,
    }

    impl Title {
        fn new(grids: [u32; 4]) -> Self {
            let mut levels = Box::new([0; GiLevels::SIZE / 4]);
            for (level, grids) in grids.into_iter().enumerate() {
                let row = level * GiLevels::ROW / 4;
                // (What lies around the volume's byte is not read: the title does not.)
                for (at, value) in WorldLight::ROW_READS
                    .into_iter()
                    .zip([8, 0xABCD_EF00, grids])
                {
                    levels[row + at / 4] = value;
                }
            }
            Self {
                levels,
                listed: Box::new(7),
                grids: Box::new(5),
                slots: Box::new([0; 2]),
                light: 0,
                sized_by: 0,
            }
        }

        fn places(&self) -> Places {
            let slots = self.slots.as_ptr() as usize;
            Places {
                levels: self.levels.as_ptr() as usize,
                listed: &raw const *self.listed as usize,
                grids: &raw const *self.grids as usize,
                slots: [slots, slots + 8],
            }
        }

        /// A reset at `level`, through the hook; the light left in the grids, and the number they were sized by.
        fn reset(&mut self, standing: &mut Option<Asked>, level: i32) -> (u32, u32) {
            let places = self.places();
            let new = self.levels
                [level.clamp(0, 3) as usize * GiLevels::ROW / 4 + WorldLight::ROW_READS[2] / 4];
            // SAFETY: the places are this title's, whose boxes stand.
            let made = unsafe {
                make_unless_kept(&places, standing, level, |_| {
                    self.light = 0;
                    *self.slots = [0x1000, 0x2000];
                    self.sized_by = *self.grids;
                    *self.grids = new;
                })
            };
            assert_eq!(
                made,
                self.light == 0,
                "kept is with its light, made is empty"
            );
            (self.light, self.sized_by)
        }
    }

    #[test]
    fn a_change_of_picture_size_leaves_the_light_in_the_grids() {
        let (mut title, mut standing) = (Title::new([5; 4]), None);
        assert_eq!(
            title.reset(&mut standing, 2),
            (0, 5),
            "the renderer's start makes them"
        );
        title.light = 100;
        for _ in 0..3 {
            assert_eq!(title.reset(&mut standing, 2), (100, 5));
        }
    }

    #[test]
    fn what_the_grids_are_made_from_makes_them_again() {
        type Change = fn(&mut Title) -> i32;
        let changes: [(&str, Change); 6] = [
            ("another level", |_| 1),
            ("the texels of a probe", |t| {
                t.levels[2 * GiLevels::ROW / 4 + WorldLight::ROW_READS[0] / 4] = 16;
                2
            }),
            ("a volume", |t| {
                t.levels[2 * GiLevels::ROW / 4 + WorldLight::ROW_READS[1] / 4] |= 1;
                2
            }),
            ("the list one buffer is as long as", |t| {
                *t.listed += 1;
                2
            }),
            ("torn down: the first", |t| {
                t.slots[0] = 0;
                2
            }),
            ("torn down: the last", |t| {
                t.slots[1] = 0;
                2
            }),
        ];
        for (what, change) in changes {
            let (mut title, mut standing) = (Title::new([5; 4]), None);
            title.reset(&mut standing, 2);
            title.light = 100;
            let level = change(&mut title);
            assert_eq!(title.reset(&mut standing, level).0, 0, "{what}");
            title.light = 50;
            assert_eq!(
                title.reset(&mut standing, level).0,
                50,
                "{what}: kept from then on"
            );
        }
    }

    #[test]
    fn grids_sized_by_the_number_of_the_level_before_are_made_once_more() {
        let (mut title, mut standing) = (Title::new([3, 5, 5, 5]), None);
        title.reset(&mut standing, 2);
        title.light = 100;
        assert_eq!(
            title.reset(&mut standing, 0),
            (0, 5),
            "the title sizes three grids as five"
        );
        title.light = 100;
        assert_eq!(
            title.reset(&mut standing, 0),
            (0, 3),
            "as it would have without us"
        );
        title.light = 100;
        assert_eq!(title.reset(&mut standing, 0), (100, 3));
    }

    #[test]
    fn a_level_outside_the_table_is_its_nearest_row() {
        let title = Title::new([2, 3, 4, 5]);
        let places = title.places();
        // SAFETY: as in `Title::reset`.
        let asked = |level| unsafe { places.asked(level) };
        assert_eq!((asked(-1), asked(9)), (asked(0), asked(3)));
        assert_eq!((asked(0).row, asked(3).row), ([8, 0, 2], [8, 0, 5]));
        assert_ne!(asked(1), asked(2));
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read, and no byte of it is said:
    /// all the title sizes the grids by is what [`Asked`] holds, a constant of its own or the number of grids.
    #[test]
    fn the_title_makes_the_grids_from_nothing_else() {
        use iced_x86::{Decoder, DecoderOptions, MemorySize, Mnemonic, OpKind, Register};
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        let hooks =
            leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD).expect("the build's hooks");
        let (light, levels) = (
            hooks.world_light.expect("the build's grids"),
            hooks.gi_levels.expect("the build's levels"),
        );
        let code = |rva: usize, len: usize| {
            let bytes = leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
            Decoder::with_ip(64, bytes, rva as u64, DecoderOptions::NONE)
                .into_iter()
                .collect::<Vec<_>>()
        };
        let reads = code(light.reads.rva, light.reads.entry.length());
        assert_eq!(
            reads
                .iter()
                .map(|i| (i.mnemonic(), i.memory_base()))
                .collect::<Vec<_>>(),
            [(Mnemonic::Mov, Register::RAX); 3]
        );
        assert_eq!(
            reads
                .iter()
                .map(|i| i.memory_displacement64() as usize)
                .collect::<Vec<_>>(),
            WorldLight::ROW_READS
        );
        // The row comes from the one call before them, which names the table.
        let head = code(light.make.rva, light.reads.rva - light.make.rva);
        let row_of = head
            .iter()
            .find(|i| i.mnemonic() == Mnemonic::Call)
            .expect("a call")
            .near_branch64() as usize;
        assert!(
            code(row_of, 0x24)
                .iter()
                .any(|i| i.is_ip_rel_memory_operand()
                    && i.ip_rel_memory_address() as usize == levels.table)
        );
        // Up to its last instruction (its unwind data's end), every number it loads from the image.
        let whole = code(light.make.rva, 0x3766);
        let numbers: std::collections::BTreeSet<usize> = whole
            .iter()
            .filter(|i| {
                i.op1_kind() == OpKind::Memory
                    && i.is_ip_rel_memory_operand()
                    && i.mnemonic() != Mnemonic::Lea
            })
            .filter(|i| {
                matches!(
                    i.memory_size(),
                    MemorySize::UInt32 | MemorySize::Int32 | MemorySize::UInt8 | MemorySize::Int8
                )
            })
            .map(|i| i.ip_rel_memory_address() as usize)
            .collect();
        // The grids' sizes in probes, which an initializer of the title gives before anything runs; and the number of
        // grids of the second set, set with the first's.
        let constants = [
            0x876_A900, 0x876_A904, 0x876_A9E0, 0x876_A9E4, 0x876_AA00, 0x876_AA04, 0x876_AA08,
        ];
        let expected = [light.listed, light.grids, light.grids + 0x8C]
            .into_iter()
            .chain(constants)
            .collect();
        assert_eq!(numbers, expected);
        let last = whole.iter().rev().find(|i| {
            i.op0_kind() == OpKind::Memory
                && i.is_ip_rel_memory_operand()
                && i.memory_size() == MemorySize::UInt64
        });
        assert_eq!(
            last.map(|i| i.ip_rel_memory_address() as usize),
            Some(light.slots[1]),
            "the last slot it fills"
        );
    }
}
