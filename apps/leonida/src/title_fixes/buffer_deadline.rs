//! Retail save-buffer requests have a timeout in 30 Hz frames. Express the same
//! allowance in milliseconds that go by with the title's frames, also while it is
//! paused. No changes to disk I/O or save data.
//! From a GPL-3.0-or-later port (README).
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::*};

use super::{image, patch_pair};

const REQUEST: (usize, &[u8]) = (0x142_0E90, &[0x41, 0x57, 0x41, 0x56, 0x56]);
const EXPIRED: (usize, &[u8]) = (0x259_67D0, &[0x56, 0x48, 0x83, 0xEC, 0x20]);

/// The title's own clock for this wait. It goes on while the game is paused, as its unpaused milliseconds do not.
const FRAME_COUNT: u32 = 0xABB_EF44;
/// The most one frame counts for: a long one (loading, a hitch) was one frame of the title's wait, and is no more here.
const FRAME_AT_MOST_US: u64 = 40_000;
const BUFFER_MODULE: u32 = 0x764_A92C;
const DEADLINE: usize = 4;
const CONSOLE_FRAMES_PER_SECOND: u32 = 30;

static TITLE: AtomicUsize = AtomicUsize::new(0);

fn address(rva: u32) -> usize {
    TITLE.load(Acquire) + rva as usize
}

macro_rules! title {
    ($rva:literal, fn($($argument:ty),*) $(-> $answer:ty)?) => {
        std::mem::transmute::<usize, unsafe extern "system" fn($($argument),*) $(-> $answer)?>(address($rva))
    };
}

/// # Safety
/// The image of this build is mapped at base and no title thread has started.
pub(super) unsafe fn install(hash: &str, base: usize) -> Result<(), String> {
    if !super::enabled("LEONIDA_BUFFER_DEADLINE") {
        return Ok(());
    }
    // SAFETY: verified retail image, still idle.
    unsafe { install_pair(hash, base) }
}

unsafe fn install_pair(hash: &str, base: usize) -> Result<(), String> {
    if hash != image::BUILD || base == 0 {
        tracing::warn!("title buffer deadlines: unsupported build, keeping the frame clock");
        return Ok(());
    }
    TITLE.store(base, Release);
    // SAFETY: the paired replacements verify both retail entries before changing
    // either. A mixed frame and millisecond clock must never reach the game.
    unsafe {
        patch_pair::replace(
            base,
            "title buffer deadlines in milliseconds",
            [REQUEST, EXPIRED],
            [request as *const () as usize, expired as *const () as usize],
        )
    }
}

/// The time that went by, a frame counting for [`FRAME_AT_MOST_US`] at most.
struct Clock {
    real_us: u64,
    frame: u32,
    total_us: u64,
}

impl Clock {
    fn to(&mut self, real_us: u64, frame: u32) -> u32 {
        let frames = u64::from(frame.wrapping_sub(self.frame));
        self.total_us += real_us.saturating_sub(self.real_us).min(frames * FRAME_AT_MOST_US);
        // (Within a frame nothing counts yet, and nothing is lost.)
        if frames != 0 {
            (self.real_us, self.frame) = (real_us, frame);
        }
        (self.total_us / 1000) as u32
    }
}

static CLOCK: Mutex<Clock> = Mutex::new(Clock { real_us: 0, frame: 0, total_us: 0 });

#[cfg(not(test))]
fn real_us() -> u64 {
    static BEGUN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    BEGUN.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
}

#[cfg(test)]
use tests::real_us;

fn now() -> u32 {
    let frame = unsafe { (address(FRAME_COUNT) as *const u32).read_volatile() };
    CLOCK.lock().unwrap_or_else(|e| e.into_inner()).to(real_us(), frame)
}

fn deadline_after(now: u32, frames: u32) -> u32 {
    if frames == 0 {
        return 0;
    }
    let allowed =
        (u64::from(frames) * 1000 / u64::from(CONSOLE_FRAMES_PER_SECOND)).min(0x7FFF_FFFF) as u32;
    let d = now.wrapping_add(allowed);
    if d == 0 { 1 } else { d }
}

extern "system" fn request(handle: *mut u32, bytes: u64, kind: u32, category: u32, frames: u32) {
    unsafe {
        title!(0x6B_9940, fn(*mut u32))(handle);
        let mut buffer = 0u32;
        title!(0x23D_5CD0, fn(*mut u32, u64, u32))(&mut buffer, bytes, kind);
        let mut object = 0u32;
        let module = (address(BUFFER_MODULE) as *const u32).read();
        title!(0x51D_0A60, fn(*mut u32, u32, u32))(&mut object, buffer, module);
        title!(0x4FE_FC40, fn(*mut u32, u32, u32))(handle, object, category);
        handle
            .byte_add(DEADLINE)
            .write(deadline_after(now(), frames));
    }
}

extern "system" fn expired(handle: *mut u32) -> u8 {
    unsafe {
        let deadline = handle.byte_add(DEADLINE).read();
        if deadline == 0 || title!(0x553_47E0, fn(*mut u32) -> u8)(handle) != 0 {
            return 0;
        }
        let now = now();
        let overdue = now.wrapping_sub(deadline) as i32;
        if overdue <= 0 {
            return 0;
        }
        title!(0x6B_9940, fn(*mut u32))(handle);
        tracing::warn!(
            overdue_ms = overdue as u32,
            "title buffer request: gave up waiting for memory"
        );
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
    };

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
    const SAVE_BUFFER_FRAMES: u32 = 100;
    const CONSOLE_WAIT_MS: u32 = 3333;

    #[derive(Debug, PartialEq)]
    enum Call {
        Released,
        Created(u64, u32),
        Looked(u32, u32),
        Requested(u32, u32),
    }

    static REAL_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    pub(super) fn real_us() -> u64 {
        REAL_US.load(Relaxed)
    }

    static CALLS: Mutex<Vec<Call>> = Mutex::new(Vec::new());
    static RESIDENT: AtomicUsize = AtomicUsize::new(0);
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn note(call: Call) {
        CALLS.lock().unwrap().push(call);
    }

    extern "system" fn release(handle: *mut u32) {
        note(Call::Released);
        unsafe { handle.cast::<[u32; 2]>().write([0, 0]) };
    }

    extern "system" fn create(buffer: *mut u32, bytes: u64, kind: u32) {
        note(Call::Created(bytes, kind));
        unsafe { buffer.write(0x51) };
    }

    extern "system" fn look(object: *mut u32, buffer: u32, module: u32) {
        note(Call::Looked(buffer, module));
        unsafe { object.write(0x62) };
    }

    extern "system" fn ask(handle: *mut u32, object: u32, category: u32) {
        note(Call::Requested(object, category));
        unsafe { handle.write(object | 0x1000_0000) };
    }

    extern "system" fn resident(_: *mut u32) -> u8 {
        RESIDENT.load(Relaxed) as u8
    }

    struct Image(usize);

    impl Drop for Image {
        fn drop(&mut self) {
            unsafe { VirtualFree(self.0 as *mut _, 0, MEM_RELEASE) };
        }
    }

    impl Image {
        fn new() -> Self {
            const BYTES: usize = 0xABC_0000;
            let base = unsafe {
                VirtualAlloc(std::ptr::null(), BYTES, MEM_RESERVE, PAGE_EXECUTE_READWRITE)
            } as usize;
            assert_ne!(base, 0);
            let image = Image(base);
            for (rva, stand_in) in [
                (0x6B_9940, release as *const () as usize),
                (0x23D_5CD0, create as *const () as usize),
                (0x51D_0A60, look as *const () as usize),
                (0x4FE_FC40, ask as *const () as usize),
                (0x553_47E0, resident as *const () as usize),
            ] {
                let mut jump = vec![0xFF, 0x25, 0, 0, 0, 0];
                jump.extend(stand_in.to_le_bytes());
                image.put(rva, &jump);
            }
            image.put(BUFFER_MODULE, &7u32.to_le_bytes());
            REAL_US.store(0, Relaxed);
            *CLOCK.lock().unwrap_or_else(|e| e.into_inner()) = Clock { real_us: 0, frame: 0, total_us: 0 };
            image.put(FRAME_COUNT, &0u32.to_le_bytes());
            image
        }

        fn put(&self, rva: u32, bytes: &[u8]) {
            let at = self.0 + rva as usize;
            unsafe {
                assert!(
                    !VirtualAlloc(
                        at as *const _,
                        bytes.len(),
                        MEM_COMMIT,
                        PAGE_EXECUTE_READWRITE
                    )
                    .is_null()
                );
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len());
            }
        }

        fn placed(
            &self,
        ) -> (
            extern "system" fn(*mut u32, u64, u32, u32, u32),
            extern "system" fn(*mut u32) -> u8,
        ) {
            self.put(REQUEST.0 as u32, REQUEST.1);
            self.put(EXPIRED.0 as u32, EXPIRED.1);
            unsafe { install_pair(BUILD, self.0) }.unwrap();
            unsafe {
                (
                    std::mem::transmute(self.0 + REQUEST.0),
                    std::mem::transmute(self.0 + EXPIRED.0),
                )
            }
        }

        fn frame(&self, count: u32, frames_per_second: u32) -> u32 {
            let elapsed = (u64::from(count) * 1000 / u64::from(frames_per_second)) as u32;
            self.put(FRAME_COUNT, &count.to_le_bytes());
            REAL_US.store(u64::from(elapsed) * 1000, Relaxed);
            elapsed
        }
    }

    #[test]
    fn neither_clock_is_replaced_on_an_unknown_build_or_second_site_mismatch() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let image = Image::new();
        image.put(REQUEST.0 as u32, REQUEST.1);
        image.put(EXPIRED.0 as u32, EXPIRED.1);
        unsafe { install_pair("unknown", image.0) }.unwrap();
        assert!(super::image::matches(image.0, REQUEST.0, REQUEST.1));
        image.put(EXPIRED.0 as u32, &[0xcc]);
        unsafe { install_pair(BUILD, image.0) }.unwrap();
        assert!(super::image::matches(image.0, REQUEST.0, REQUEST.1));
        assert!(super::image::matches(image.0, EXPIRED.0, &[0xcc]));
    }

    #[test]
    fn a_save_buffer_gets_the_console_s_wait_at_every_frame_rate() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        RESIDENT.store(0, Relaxed);
        let image = Image::new();
        let (request, expired) = image.placed();
        for frames_per_second in [30, 47, 60, 120, 240] {
            let mut handle = [0u32; 2];
            image.frame(0, frames_per_second);
            request(handle.as_mut_ptr(), 1_546_697, 1, 0x29, SAVE_BUFFER_FRAMES);
            let gave_up = (1..)
                .map(|count| image.frame(count, frames_per_second))
                .find(|_| expired(handle.as_mut_ptr()) != 0)
                .unwrap();
            let frame_ms = 1000 / frames_per_second + 1;
            assert!(
                (CONSOLE_WAIT_MS..=CONSOLE_WAIT_MS + frame_ms).contains(&gave_up),
                "{frames_per_second} fps gave up after {gave_up} ms"
            );
            assert_eq!(handle, [0, 0]);
        }
    }

    #[test]
    fn wrapping_past_u32_max_still_waits_full_console_duration() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        RESIDENT.store(0, Relaxed);
        let image = Image::new();
        let (request, expired) = image.placed();
        CLOCK.lock().unwrap().total_us = u64::from(u32::MAX - 1000) * 1000;
        let mut handle = [0u32; 2];
        request(handle.as_mut_ptr(), 64, 1, 0x29, SAVE_BUFFER_FRAMES);
        assert_eq!(handle[1], 2332);
        // (Sixty frames a second, so that no frame counts for less than it was.)
        let to = |ms: u32| {
            image.put(FRAME_COUNT, &(ms / 16).to_le_bytes());
            REAL_US.store(u64::from(ms) * 1000, Relaxed);
        };
        for elapsed in [1000, 1020, 3310, 3333] {
            to(elapsed);
            assert_eq!(expired(handle.as_mut_ptr()), 0, "expired at {elapsed} ms");
        }
        to(3360);
        assert_eq!(expired(handle.as_mut_ptr()), 1);
        assert_eq!(handle, [0, 0]);
        assert_eq!(
            deadline_after(0u32.wrapping_sub(CONSOLE_WAIT_MS), SAVE_BUFFER_FRAMES),
            1
        );
        assert_eq!(deadline_after(0, u32::MAX), 0x7FFF_FFFF);
    }

    #[test]
    fn a_hitch_is_one_frame_of_the_wait_and_a_frame_looked_at_twice_is_counted_once() {
        let mut clock = Clock { real_us: 0, frame: 0, total_us: 0 };
        assert_eq!([clock.to(10_000, 1), clock.to(15_000, 1), clock.to(20_000, 2)], [10, 10, 20]);
        // Nine seconds of loading in one frame; a counter that went back (another session) ends no wait by itself.
        assert_eq!(clock.to(9_000_000, 3), 60);
        assert_eq!(clock.to(8_000_000, 4), 60);
    }

    #[test]
    fn the_request_makes_the_title_s_calls_in_order() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let image = Image::new();
        let (request, _) = image.placed();
        CALLS.lock().unwrap().clear();
        let mut handle = [9u32, 9];
        request(
            handle.as_mut_ptr(),
            0x1_0000_0010,
            3,
            0x29,
            SAVE_BUFFER_FRAMES,
        );
        assert_eq!(
            std::mem::take(&mut *CALLS.lock().unwrap()),
            [
                Call::Released,
                Call::Created(0x1_0000_0010, 3),
                Call::Looked(0x51, 7),
                Call::Requested(0x62, 0x29)
            ]
        );
        assert_eq!(handle, [0x1000_0062, CONSOLE_WAIT_MS]);
    }

    #[test]
    fn no_deadline_or_a_resident_buffer_never_expires() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let image = Image::new();
        let (request, expired) = image.placed();
        for (frames, resident) in [(0, 0), (SAVE_BUFFER_FRAMES, 1)] {
            let mut handle = [0u32; 2];
            RESIDENT.store(resident, Relaxed);
            image.frame(0, 60);
            request(handle.as_mut_ptr(), 64, 1, 0x29, frames);
            let held = handle;
            image.frame(1_000_000, 60);
            assert_eq!(expired(handle.as_mut_ptr()), 0);
            assert_eq!(handle, held);
        }
        RESIDENT.store(0, Relaxed);
    }
}
