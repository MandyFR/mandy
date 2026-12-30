//! The engine's black bars above and below its cutscenes, left out if the player wants (`LEONIDA_NATIVE_CUTSCENE_BARS=0`, F1's "Black bars in cutscenes").
//! From an earlier port's `mousehook.rs`.
//!
//! Its update of the bars (+0x1914670) says whether they are drawn: `seta al`, `vucomiss xmm1, xmm9` (how far they are in, against 0), `seta cl`,
//! `or al, bl`, `and al, cl`. That flag decides two things only: whether they are drawn, and whether the passes leave out the scene under them.
//! Scripts, the HUD and the camera read how far the bars are in, which stays as it is.
//!
//! On a Mac the window draws them (`render/screen.rs`), over the finished picture and under the interface. The scene the passes leave out has the depth of
//! what is nearest, and there the blur of near things runs out of the bars into the picture, a band along each. With the flag never set the scene is
//! whole; how high the bars are the engine works out all the same, once the `jne` that skips it without the flag is a `je`.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

const SHOWN: usize = 0x191_488c;
const CODE: [u8; 17] = [0x0f, 0x97, 0xc0, 0xc4, 0xc1, 0x78, 0x2e, 0xc9, 0x0f, 0x97, 0xc1, 0x08, 0xd8, 0x20, 0xc8, 0x89, 0xf1];
/// The byte that makes `seta cl` (0x97) `setl cl` (0x9c), never true after a `vucomiss`. One byte, so it can change while the game runs.
const AT: usize = 9;
const BY_THE_ENGINE: u8 = 0x97;
const NEVER: u8 = 0x9c;
const _: () = assert!(CODE[AT] == BY_THE_ENGINE && CODE[AT - 1] == 0x0f);

/// `cmp byte [the flag], 1`, `jne` over what works out their height.
const SIZED: usize = 0x191_48af;
const SIZE_CODE: [u8; 13] = [0x80, 0x3d, 0x1f, 0xce, 0xfa, 0x07, 0x01, 0x0f, 0x85, 0x92, 0x00, 0x00, 0x00];
/// The byte that makes that `jne` (0x85) a `je` (0x84).
const SIZE_AT: usize = 8;
const IF_NOT_DRAWN: u8 = 0x84;
const _: () = assert!(SIZE_CODE[SIZE_AT] == 0x85 && SIZE_CODE[SIZE_AT - 1] == 0x0f);
/// How much of the height each takes, in what the engine copies for the frame it draws next (+0x49f440).
const COPIED: usize = 0x8D7_AAA4;

/// Where the parts of it are (0: not known), and who draws the bars.
struct Bars {
    byte: AtomicUsize,
    size_byte: AtomicUsize,
    height: AtomicUsize,
    /// The engine does.
    engines: AtomicBool,
    /// The window does.
    windows: AtomicBool,
}

static BARS: Bars = Bars::new();

impl Bars {
    const fn new() -> Bars {
        Bars { byte: AtomicUsize::new(0), size_byte: AtomicUsize::new(0), height: AtomicUsize::new(0), engines: AtomicBool::new(true), windows: AtomicBool::new(false) }
    }

    /// Finds the code in the program mapped at `base`.
    fn find(&self, base: usize) -> bool {
        // SAFETY: in the program's code, which is mapped.
        let is = |at: usize, code: &[u8]| unsafe { std::slice::from_raw_parts((base + at) as *const u8, code.len()) == code };
        if !is(SHOWN, &CODE) {
            return false;
        }
        if is(SIZED, &SIZE_CODE) {
            self.height.store(base + COPIED, Release);
            self.size_byte.store(base + SIZED + SIZE_AT, Release);
        }
        self.byte.store(base + SHOWN + AT, Release);
        true
    }

    /// `mac`: the window is to have them in place of the engine, if it can be told how high they are.
    fn show(&self, on: bool, mac: bool) -> bool {
        let at = self.byte.load(Acquire);
        if at == 0 {
            return false;
        }
        let size_byte = if mac { self.size_byte.load(Acquire) } else { 0 };
        let windows = size_byte != 0 && write(size_byte, IF_NOT_DRAWN);
        let by_the_engine = on && !windows;
        let before = (self.engines.load(Relaxed), self.windows.load(Relaxed));
        if before.0 != by_the_engine && !write(at, if by_the_engine { BY_THE_ENGINE } else { NEVER }) {
            tracing::warn!("the engine: its bars in cutscenes stay as they are, their code could not be changed");
            return false;
        }
        self.engines.store(by_the_engine, Relaxed);
        self.windows.store(on && windows, Relaxed);
        if before != (by_the_engine, on && windows) {
            tracing::info!("the engine: its bars in cutscenes are {}", if by_the_engine { "drawn" } else if on { "drawn by the window" } else { "left out" });
        }
        true
    }

    fn over_all(&self) -> f32 {
        let at = self.height.load(Acquire);
        if at == 0 || !self.windows.load(Relaxed) {
            return 0.0;
        }
        // SAFETY: a number of the engine's data, at the program found.
        let height = unsafe { (at as *const f32).read_volatile() };
        if (0.0..=0.5).contains(&height) { height } else { 0.0 }
    }
}

/// One byte of the engine's code.
fn write(at: usize, byte: u8) -> bool {
    use windows_sys::Win32::System::{Diagnostics::Debug::WriteProcessMemory, Threading::GetCurrentProcess};
    // SAFETY: a byte of the engine's code, compared at the start; each value it gets makes a whole instruction. The call makes the page writable for
    // the write and flushes the code.
    unsafe { WriteProcessMemory(GetCurrentProcess(), at as _, (&raw const byte).cast(), 1, std::ptr::null_mut()) != 0 }
}

/// Whether the engine draws them.
pub fn shown() -> bool {
    BARS.engines.load(Relaxed)
}

/// How much of the picture's height the window makes black from above and from below, under the interface. 0: the engine draws them, or there are none.
pub(crate) fn over_all() -> f32 {
    BARS.over_all()
}

/// Has them drawn or not, from the next frame on. `false`: that cannot be changed here.
pub fn show(on: bool) -> bool {
    BARS.show(on, crate::panels::on_mac())
}

/// Finds the code in the program mapped at `base`.
pub(super) fn install(base: usize) {
    if !BARS.find(base) {
        tracing::warn!("the engine: its bars in cutscenes are not where they were; they stay");
        return;
    }
    show(!std::env::var("LEONIDA_NATIVE_CUTSCENE_BARS").is_ok_and(|v| v.trim() == "0"));
}

#[cfg(test)]
pub(crate) fn is_in(image: &[u8]) -> bool {
    image[SHOWN..].starts_with(&CODE) && image[SIZED..].starts_with(&SIZE_CODE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Vec<u8> {
        let mut image = vec![0u8; SIZED + SIZE_CODE.len()];
        image[SHOWN..][..CODE.len()].copy_from_slice(&CODE);
        image[SIZED..].copy_from_slice(&SIZE_CODE);
        assert!(is_in(&image));
        image
    }

    fn found(image: &[u8]) -> Bars {
        let bars = Bars::new();
        assert!(!bars.show(false, false), "not found yet");
        assert!(bars.find(image.as_ptr() as usize));
        bars
    }

    fn now<const N: usize>(image: &[u8], at: usize) -> [u8; N] {
        // SAFETY: inside it. (It changes behind the compiler's back.)
        std::array::from_fn(|i| unsafe { image.as_ptr().add(at + i).read_volatile() })
    }

    fn with<const N: usize>(mut code: [u8; N], at: usize, byte: u8) -> [u8; N] {
        code[at] = byte;
        code
    }

    #[test]
    fn one_byte_changes_and_comes_back() {
        let image = image();
        let bars = found(&image);
        assert!(bars.engines.load(Relaxed) && now(&image, SHOWN) == CODE);
        assert!(bars.show(false, false) && !bars.engines.load(Relaxed));
        assert_eq!(now(&image, SHOWN), with(CODE, AT, NEVER));
        assert!(bars.show(true, false) && bars.engines.load(Relaxed) && now(&image, SHOWN) == CODE);
        assert_eq!((now(&image, SIZED), bars.over_all()), (SIZE_CODE, 0.0), "all else is the engine's");
    }

    /// The engine draws none, says how high they would be, and the window has them, unless the player wants none.
    #[test]
    fn on_a_mac_the_window_has_them() {
        let image = image();
        let bars = found(&image);
        let height = 0.1f32;
        bars.height.store(&raw const height as usize, Release);
        for wanted in [true, false, true] {
            assert!(bars.show(wanted, true));
            assert_eq!(now(&image, SHOWN), with(CODE, AT, NEVER));
            assert_eq!(now(&image, SIZED), with(SIZE_CODE, SIZE_AT, IF_NOT_DRAWN));
            assert!(!bars.engines.load(Relaxed));
            assert_eq!(bars.over_all(), if wanted { 0.1 } else { 0.0 });
        }
        for wrong in [f32::NAN, -0.1, 0.6] {
            bars.height.store(&raw const wrong as usize, Release);
            assert_eq!(bars.over_all(), 0.0, "{wrong} is no height");
        }
    }

    /// Where their height is not to be had they stay the engine's, on a Mac too.
    #[test]
    fn bars_of_unknown_height_stay_the_engines() {
        let mut image = image();
        image[SIZED + 2] ^= 1;
        let bars = found(&image);
        assert!(bars.show(true, true) && bars.engines.load(Relaxed));
        assert_eq!((now(&image, SHOWN), bars.over_all()), (CODE, 0.0));
        assert!(bars.show(false, true) && !bars.engines.load(Relaxed));
        assert_eq!(now(&image, SHOWN), with(CODE, AT, NEVER));
    }
}
