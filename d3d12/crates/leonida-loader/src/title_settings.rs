//! The title's ray-traced shadows at a chosen quality (`LEONIDA_RT_QUALITY=low|medium|high|ultra`, off by default).
//!
//! The title keeps its graphics settings in one block of 0x6F8 bytes; `frame_settings_mgr_apply(manager, block,
//! flag)` copies a block over the manager's current one and applies it, the boot one included, before anything reads
//! it. Its settings file (`storage\settings\settings.xml`) names only two of the five ray-tracing fields
//! (`rtLODLightShadows`, `rtDynamicShadows`): the sun's and the lamps' shadow quality and the structures' quality are
//! in the block alone. So the function is detoured and, at its entry, the block it is given gets the preset's values,
//! then the function runs as it was. Off, unset or not a value: nothing is placed and the title's own values run.
//!
//! The sun's and the lamps' ray-traced shadows are never written below Medium: the sun's Low draws the shadows as
//! blocky tiles (run N12-122-sunLow of the dilih fork). The first apply logs once what the title had and what was
//! written.
//!
//! After the dilih fork (GPL-3.0): the function, its entry bytes and the block's offsets from
//! `crates/*-game/src/hooks.rs` (`SettingsManager::apply`) and `crates/*-game/src/settings.rs` (the block's fields);
//! the sun's floor from `crates/*-hle/src/settings.rs` (`floor`); the preset table from `launcher/Launcher.cs` (the
//! Ray tracing row). Only offsets and short entry bytes of the 1.0.2.1 build are here (asset policy); the entry is
//! compared before it is written.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// `LEONIDA_RT_QUALITY`: `off` (the default), `low`, `medium`, `high` or `ultra`.
pub const RT_QUALITY_ENV: &str = "LEONIDA_RT_QUALITY";

/// `frame_settings_mgr_apply(manager, block, flag)`: push r15, r14, r13, r12, rsi, rdi, rbp, rbx.
const APPLY: usize = 0x1D7_0C40;
const APPLY_ENTRY: [u8; 12] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53];

/// The settings block's size, and the ray-tracing fields in it.
pub const BLOCK_SIZE: usize = 0x6F8;
/// Quality of the ray-tracing structures (i32, 0 Low .. 3 Ultra).
const BVH_QUALITY: usize = 0x4F8;
/// Ray-traced shadows of the sun (i32).
const SUN_SHADOWS: usize = 0x588;
/// Ray-traced shadows of local lights, the lamps (i32).
const LAMP_SHADOWS: usize = 0x58C;
/// Ray-traced shadows of distant lights (bool, one byte).
const DISTANT_LIGHT_SHADOWS: usize = 0x590;
/// Ray-traced shadows of moving objects (bool, one byte).
const MOVING_SHADOWS: usize = 0x591;

/// The title's quality levels, as its menu numbers them.
pub const LOW: i32 = 0;
pub const MEDIUM: i32 = 1;
pub const HIGH: i32 = 2;
pub const ULTRA: i32 = 3;

/// The choices of [`RT_QUALITY_ENV`] that write something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Low,
    Medium,
    High,
    Ultra,
}

/// What a quality writes: the three levels, and the two switches (`None` leaves the title's own).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub sun: i32,
    pub lamps: i32,
    pub bvh: i32,
    pub moving: Option<bool>,
    pub distant_lights: Option<bool>,
}

/// [`RT_QUALITY_ENV`]'s value read: `Ok(None)` for unset, empty or `off` (nothing written), `Err` for a value that is
/// none of the choices (nothing written either, said once).
pub fn parse(value: Option<&str>) -> Result<Option<Quality>, String> {
    let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else { return Ok(None) };
    match v.to_ascii_lowercase().as_str() {
        "off" | "0" => Ok(None),
        "low" => Ok(Some(Quality::Low)),
        "medium" => Ok(Some(Quality::Medium)),
        "high" => Ok(Some(Quality::High)),
        "ultra" => Ok(Some(Quality::Ultra)),
        _ => Err(v.to_owned()),
    }
}

/// The sun's and the lamps' shadows held at Medium at least.
pub fn floor(level: i32) -> i32 {
    level.max(MEDIUM)
}

/// The preset of `q`, after the dilih fork's launcher table, with the sun and the lamps at Medium at least (the
/// dilih fork's Low leaves the lamps Low; here they stay Medium). Medium and Low leave the moving shadows the title's;
/// Low turns the distant lights' off.
pub fn preset(q: Quality) -> Preset {
    let (level, moving, distant_lights) = match q {
        Quality::Ultra => (ULTRA, Some(true), Some(true)),
        Quality::High => (HIGH, Some(true), Some(true)),
        Quality::Medium => (MEDIUM, None, None),
        Quality::Low => (LOW, None, Some(false)),
    };
    Preset { sun: floor(level), lamps: floor(level), bvh: level, moving, distant_lights }
}

/// The five fields as a block holds them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fields {
    pub sun: i32,
    pub lamps: i32,
    pub bvh: i32,
    pub moving: bool,
    pub distant_lights: bool,
}

/// The five fields read from `block`.
pub fn read(block: &[u8; BLOCK_SIZE]) -> Fields {
    let i32_at = |at: usize| i32::from_le_bytes(block[at..at + 4].try_into().expect("four bytes"));
    Fields {
        sun: i32_at(SUN_SHADOWS),
        lamps: i32_at(LAMP_SHADOWS),
        bvh: i32_at(BVH_QUALITY),
        moving: block[MOVING_SHADOWS] != 0,
        distant_lights: block[DISTANT_LIGHT_SHADOWS] != 0,
    }
}

/// `p` written into `block`; what it holds afterwards.
pub fn write(block: &mut [u8; BLOCK_SIZE], p: &Preset) -> Fields {
    block[SUN_SHADOWS..SUN_SHADOWS + 4].copy_from_slice(&p.sun.to_le_bytes());
    block[LAMP_SHADOWS..LAMP_SHADOWS + 4].copy_from_slice(&p.lamps.to_le_bytes());
    block[BVH_QUALITY..BVH_QUALITY + 4].copy_from_slice(&p.bvh.to_le_bytes());
    if let Some(on) = p.moving {
        block[MOVING_SHADOWS] = u8::from(on);
    }
    if let Some(on) = p.distant_lights {
        block[DISTANT_LIGHT_SHADOWS] = u8::from(on);
    }
    read(block)
}

fn level_name(v: i32) -> String {
    match v {
        LOW => "low".to_owned(),
        MEDIUM => "medium".to_owned(),
        HIGH => "high".to_owned(),
        ULTRA => "ultra".to_owned(),
        other => other.to_string(),
    }
}

/// One line of `was -> now` for the five fields.
pub fn describe(was: &Fields, now: &Fields) -> String {
    let on = |b: bool| if b { "on" } else { "off" };
    format!(
        "sun shadows {} -> {}, lamp shadows {} -> {}, structures {} -> {}, moving shadows {} -> {}, distant-light shadows {} -> {}",
        level_name(was.sun),
        level_name(now.sun),
        level_name(was.lamps),
        level_name(now.lamps),
        level_name(was.bvh),
        level_name(now.bvh),
        on(was.moving),
        on(now.moving),
        on(was.distant_lights),
        on(now.distant_lights)
    )
}

static AS_WAS: AtomicUsize = AtomicUsize::new(0);
/// The chosen quality's index + 1 (0: nothing chosen), set before the detour is placed.
static CHOSEN: AtomicUsize = AtomicUsize::new(0);
static LOGGED: AtomicBool = AtomicBool::new(false);

const QUALITIES: [Quality; 4] = [Quality::Low, Quality::Medium, Quality::High, Quality::Ultra];

/// In place of `frame_settings_mgr_apply(manager, block, flag)`: the preset into `block`, then the function as it was.
extern "system" fn applying(manager: usize, block: usize, flag: u32) -> u64 {
    let chosen = CHOSEN.load(Ordering::Relaxed);
    if block != 0 && (1..=QUALITIES.len()).contains(&chosen) {
        let q = QUALITIES[chosen - 1];
        // SAFETY: the title's settings block, BLOCK_SIZE bytes, writable, which the function is about to read whole
        // on this thread.
        let block = unsafe { &mut *(block as *mut [u8; BLOCK_SIZE]) };
        let was = read(block);
        let now = write(block, &preset(q));
        if !LOGGED.swap(true, Ordering::Relaxed) {
            tracing::info!("{RT_QUALITY_ENV}={q:?}: the title's first settings apply: {}", describe(&was, &now));
        }
    }
    // SAFETY: the function as it was, stored before the detour was written, with its own arguments.
    let original: extern "system" fn(usize, usize, u32) -> u64 = unsafe { std::mem::transmute(AS_WAS.load(Ordering::Acquire)) };
    original(manager, block, flag)
}

/// Places the detour in the image at `base` whose original BLAKE3 is `hash`, when [`RT_QUALITY_ENV`] chooses a
/// quality; whether it is placed.
///
/// # Safety
/// `base` is the mapped title executable whose original BLAKE3 is `hash`, and no title code runs yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    let q = match parse(std::env::var(RT_QUALITY_ENV).ok().as_deref()) {
        Ok(Some(q)) => q,
        Ok(None) => return false,
        Err(v) => {
            tracing::warn!("{RT_QUALITY_ENV}={v} is not off, low, medium, high or ultra: the title's ray tracing settings stay its own");
            return false;
        }
    };
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::info!("{RT_QUALITY_ENV}: not placed: another build than 1.0.2.1");
        return false;
    }
    let index = QUALITIES.iter().position(|&x| x == q).expect("a listed quality");
    CHOSEN.store(index + 1, Ordering::Relaxed);
    // SAFETY: the build's image, its entry compared first by `detour`; no title code runs yet.
    match unsafe { crate::detour::detour(base + APPLY, &APPLY_ENTRY, &[], applying as *const () as usize, &AS_WAS) } {
        Ok(()) => {
            tracing::debug!("hook: frame_settings_mgr_apply at title+{APPLY:#x} ({RT_QUALITY_ENV})");
            true
        }
        Err(e) => {
            CHOSEN.store(0, Ordering::Relaxed);
            tracing::warn!("{RT_QUALITY_ENV}: frame_settings_mgr_apply at title+{APPLY:#x} not placed: {e}; the title's ray tracing settings stay its own");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_unset_and_empty_write_nothing() {
        assert_eq!(parse(None), Ok(None));
        assert_eq!(parse(Some("")), Ok(None));
        assert_eq!(parse(Some(" off ")), Ok(None));
        assert_eq!(parse(Some("0")), Ok(None));
        assert_eq!(parse(Some("High")), Ok(Some(Quality::High)));
        assert_eq!(parse(Some("extreme")), Err("extreme".to_owned()));
    }

    #[test]
    fn the_presets() {
        let p = |sun, lamps, bvh, moving, distant_lights| Preset { sun, lamps, bvh, moving, distant_lights };
        assert_eq!(preset(Quality::Ultra), p(ULTRA, ULTRA, ULTRA, Some(true), Some(true)));
        assert_eq!(preset(Quality::High), p(HIGH, HIGH, HIGH, Some(true), Some(true)));
        assert_eq!(preset(Quality::Medium), p(MEDIUM, MEDIUM, MEDIUM, None, None));
        assert_eq!(preset(Quality::Low), p(MEDIUM, MEDIUM, LOW, None, Some(false)));
    }

    #[test]
    fn sun_and_lamps_never_below_medium() {
        assert_eq!(floor(LOW), MEDIUM);
        assert_eq!(floor(-1), MEDIUM);
        assert_eq!(floor(MEDIUM), MEDIUM);
        assert_eq!(floor(ULTRA), ULTRA);
        for q in QUALITIES {
            let p = preset(q);
            assert!(p.sun >= MEDIUM && p.lamps >= MEDIUM, "{q:?}");
        }
    }

    #[test]
    fn the_block_gets_the_preset_and_nothing_else() {
        let mut block = [0xAB_u8; BLOCK_SIZE];
        block[SUN_SHADOWS..SUN_SHADOWS + 4].copy_from_slice(&LOW.to_le_bytes());
        block[MOVING_SHADOWS] = 1;
        block[DISTANT_LIGHT_SHADOWS] = 1;
        let before = block;
        let now = write(&mut block, &preset(Quality::Low));
        assert_eq!(now, Fields { sun: MEDIUM, lamps: MEDIUM, bvh: LOW, moving: true, distant_lights: false });
        let touched = |i: usize| {
            [SUN_SHADOWS, LAMP_SHADOWS, BVH_QUALITY].iter().any(|&at| (at..at + 4).contains(&i)) || i == DISTANT_LIGHT_SHADOWS
        };
        for (i, (now, was)) in block.iter().zip(before.iter()).enumerate() {
            if !touched(i) {
                assert_eq!(now, was, "byte {i:#x}");
            }
        }
    }

    #[test]
    fn the_fields_lie_in_the_block() {
        for at in [BVH_QUALITY, SUN_SHADOWS, LAMP_SHADOWS] {
            assert!(at + 4 <= BLOCK_SIZE);
        }
        assert!(MOVING_SHADOWS < BLOCK_SIZE && DISTANT_LIGHT_SHADOWS < BLOCK_SIZE);
        assert!((5..=crate::detour::MAX_DISPLACED).contains(&APPLY_ENTRY.len()));
    }

    #[test]
    fn the_first_apply_line_names_before_and_after() {
        let was = Fields { sun: LOW, lamps: LOW, bvh: HIGH, moving: true, distant_lights: true };
        let now = Fields { sun: MEDIUM, lamps: MEDIUM, bvh: LOW, moving: true, distant_lights: false };
        assert_eq!(
            describe(&was, &now),
            "sun shadows low -> medium, lamp shadows low -> medium, structures high -> low, moving shadows on -> on, \
             distant-light shadows on -> off"
        );
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        let other = blake3::hash(b"another build");
        // SAFETY: refused before anything is read (the variable is unset in the tests, or the build is another).
        assert!(!unsafe { place(0x1000, &other) });
    }
}
