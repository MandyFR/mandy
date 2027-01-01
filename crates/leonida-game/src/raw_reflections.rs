//! What the title goes by for its ray-traced reflections, by build: the few globals `apps/leonida`
//! `raw_reflections.rs` sets so that they go raw (`leonida_gpu::rr::raw`), and the one choice of its
//! code that no global makes. Offsets are for one exact executable; the instructions that read or
//! write each of them are named by their length and hash, compared before anything is written.

use leonida_core::title_code::Code;

/// Instructions of the title's, and what they tell.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub rva: usize,
    pub code: Code,
}

const fn place(rva: usize, len: usize, fnv: u64) -> Place {
    Place { rva, code: Code::new(len, fnv) }
}

#[derive(Debug, Clone, Copy)]
pub struct RawReflections {
    /// BLAKE3 of the original executable, hex.
    pub blake3: &'static str,
    /// A byte: reflections traced on part of the screen are brought to its size by a pass of their
    /// own, before they are gathered over time. Read at every frame.
    pub upscale: usize,
    /// A dword, the level's: how many times the spatial filter goes over them. Written at the frame
    /// reset, read at every frame.
    pub blur: usize,
    /// A byte: their history is not theirs any more. The title sets it at its frame reset, and clears
    /// it once a frame has gone by it.
    pub cut: usize,
    /// A float, how many frames the title takes to trust the screen again behind a cut: of the points that
    /// rays of the opaque scene hit and the screen shows, it lights as the picture is the share
    /// `min(frames since, this) / this`, held to 0..1, and the frames since are 0 at a cut. Read at every
    /// frame, written with the title's settings.
    pub trust: usize,
    /// The three bytes that say whether rays look for what they hit on the screen first, by a value of
    /// the frame's: `al` made 0 or 1.
    pub on_screen: Place,
    /// What stands around those, and the instructions that go by the globals and by the level's three
    /// switches of the half grid (`crate::hooks::GiLevels::HALF_GRID`).
    pub told_by: &'static [Place],
}

impl RawReflections {
    /// In place of [`RawReflections::on_screen`]: `mov al, 0` and a byte of nothing.
    pub const NOT_ON_SCREEN: [u8; 3] = [0xB0, 0x00, 0x90];

    /// In [`RawReflections::trust`]: every such point at every frame, one that is cut too
    /// (`min(0, -1) / -1` is 1).
    pub const TRUST_AT_ONCE: f32 = -1.0;

    /// The first of its places where `read` (offset, length) has other code.
    pub fn mismatch(&self, read: impl Fn(usize, usize) -> Vec<u8>) -> Option<usize> {
        let mut all = self.told_by.iter().chain([&self.on_screen]);
        all.find(|p| !p.code.is(&read(p.rva, p.code.length()))).map(|p| p.rva)
    }
}

static BUILDS: [RawReflections; 1] = [RawReflections {
    // The game, 1.0.2.1 (game_scarlett_master.exe)
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    upscale: 0x6B4_DF58,
    blur: 0x6B4_E030,
    cut: 0x6B4_E038,
    trust: 0x6B4_E004,
    on_screen: place(0x359_2879, 3, 0x0615_f318_85d8_1495),
    told_by: &[
        // The set-up reads the level's count and its three switches...
        place(0x1EE_AA53, 30, 0x4601_57bf_21f7_e535),
        // ...and keeps the count.
        place(0x1EE_D73E, 6, 0x2a68_12d4_534d_f8c5),
        // The frame's reads of the count,
        place(0x358_E54A, 6, 0x4b69_e233_c498_cf55),
        place(0x52D_22F0, 10, 0x9bfe_bed1_352a_3ef9),
        // of the upscale,
        place(0x4D_76FD, 13, 0x6fa2_8860_5acc_8948),
        place(0x358_F388, 7, 0xfa46_d731_5e07_be41),
        place(0x359_1084, 7, 0x00ee_c797_337c_d416),
        place(0x359_6593, 7, 0xe4a0_4ef5_5ce8_6ebe),
        // and of the cut, which the frame then clears and the reset sets.
        place(0x22_AF02, 13, 0x7b62_327d_c889_0455),
        place(0x22_AF36, 6, 0xa400_c705_09c9_d14a),
        place(0x5C8_3131, 7, 0x24a8_6344_12a4_a3e4),
        // What the frame makes of the frames since a cut and of how many it takes.
        place(0x22_AFB6, 85, 0x5064_7fad_1391_c8a2),
        // The value of the frame's and what it is compared with, ahead of the choice.
        place(0x359_2869, 19, 0x6e67_557f_1dbc_9856),
    ],
}];

/// Those of the build whose executable has this hash.
pub fn raw_reflections(blake3_hex: &str) -> Option<&'static RawReflections> {
    BUILDS.iter().find(|b| b.blake3 == blake3_hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_that_is_not_the_build_s_is_told_by_its_place() {
        let build = &BUILDS[0];
        assert!(raw_reflections(build.blake3).is_some() && raw_reflections(&"0".repeat(64)).is_none());
        assert_eq!(build.mismatch(|_, len| vec![0; len]), Some(build.told_by[0].rva));
        assert_eq!(build.on_screen.code.length(), RawReflections::NOT_ON_SCREEN.len());
        assert!(!build.on_screen.code.is(&RawReflections::NOT_ON_SCREEN));
        // The three bytes change in one stroke: they lie in one line of sixteen.
        assert_eq!(build.on_screen.rva / 16, (build.on_screen.rva + 2) / 16);
        assert!([build.blur, build.trust].iter().all(|at| at % 4 == 0), "a dword is written whole");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR` (its folder or its executable); skipped
    /// without. It is only read, and no byte of it is said.
    #[test]
    fn every_place_is_the_build_s() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let there = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).map_or_else(Vec::new, <[u8]>::to_vec);
        for build in &BUILDS {
            let wrong = build.mismatch(there);
            assert!(wrong.is_none(), "title+{:#x}", wrong.unwrap_or_default());
            // Every one of the places that address the globals names them, by where it is.
            let names = |at: usize| {
                build.told_by.iter().any(|p| {
                    let code = there(p.rva, p.code.length());
                    // (A displacement from the end of an instruction; what follows it in one of them is at most five
                    // bytes of a constant or the start of the next.)
                    (0..code.len().saturating_sub(3)).any(|i| {
                        let by = i32::from_le_bytes(code[i..i + 4].try_into().unwrap()) as i64;
                        (0..=1).any(|constant| (p.rva + i + 4 + constant) as i64 + by == at as i64)
                    })
                })
            };
            for at in [build.upscale, build.blur, build.cut, build.trust] {
                assert!(names(at), "title+{at:#x}");
            }
        }
    }
}
