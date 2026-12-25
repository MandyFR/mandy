//! The area in which the title keeps objects in full detail holds still while the camera does
//! (`leonida_game::hooks::ViewCorners`, `LEONIDA_STEADY_NEAR_DETAIL`).
//!
//! The title finds that area from the four far corners of its view, some 10,000 units away. A corner is a
//! point of the screen taken back through the view's three matrices: multiplied together, turned round and
//! applied, all in single precision. The far plane is so far beyond the near one that the depths of the two
//! ends differ by five millionths of the whole, which is what single precision has left after the
//! translation of the camera, thousands of units from the origin. So the corners jump by hundreds of units
//! from one picture to the next as the sub-pixel jitter alone changes, the area's sides swing with them, and
//! a small thing next to the player (a flower, a bottle) that a side sweeps over is gone for one picture.
//!
//! The eight calls that ask for these corners now come here. The title's function runs as before, for the
//! near points and for whatever it is asked of a view that cannot be turned round; then the far point is
//! worked out again from the same three matrices and the same point of the screen in double precision
//! ([`seen_through`]) and put in place of the title's. Nothing else is asked of the corners, the function's
//! other callers keep it as it is, and neither the matrices nor any distance change: where the title's figure
//! was right, this one is the same.
//!
//! The defect is in the title's own code, not in how it runs here. On by default.
//! `LEONIDA_STEADY_NEAR_DETAIL=0` (or `off`) leaves the title's corners. Nothing is placed unless the
//! function and all eight calls are the ones the table names. One line, after [`SAY_AFTER`] corners, says how
//! far off the title's were.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use leonida_game::hooks::ViewCorners;

/// The corners after which the line is said: two minutes of play or so.
const SAY_AFTER: u32 = 30_000;

/// The title's function `(view, x, y, near, far)`: a point of the screen in pixels, and where it lies in the world on
/// the view's near and far planes (each with a fourth component of 1).
type Corner = unsafe extern "system" fn(*const u8, f32, f32, *mut [f32; 4], *mut [f32; 4]);

static TITLE: AtomicUsize = AtomicUsize::new(0);
static ASKED: AtomicU32 = AtomicU32::new(0);
/// The most the title's far point was off along an axis, as the bits of a number that is not negative (they compare as
/// the numbers do).
static OFF: AtomicU32 = AtomicU32::new(0);

/// Rows of four, for points written as rows.
type Matrix = [[f64; 4]; 4];

/// # Safety
/// A matrix of 16 numbers can be read at `at` of `view`.
unsafe fn matrix(view: *const u8, at: usize) -> Matrix {
    // SAFETY: this function's contract.
    unsafe { view.add(at).cast::<[[f32; 4]; 4]>().read_unaligned() }.map(|row| row.map(f64::from))
}

/// `first`, then `then`.
fn product(first: &Matrix, then: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| first[r][k] * then[k][c]).sum()))
}

/// The determinant, by the pairs of columns of the two upper rows with those of the two lower ones.
fn determinant(m: &Matrix) -> f64 {
    let pair = |r: usize, a: usize, b: usize| m[r][a] * m[r + 1][b] - m[r][b] * m[r + 1][a];
    pair(0, 0, 1) * pair(2, 2, 3) - pair(0, 0, 2) * pair(2, 1, 3)
        + pair(0, 0, 3) * pair(2, 1, 2)
        + pair(0, 1, 2) * pair(2, 0, 3)
        - pair(0, 1, 3) * pair(2, 0, 2)
        + pair(0, 2, 3) * pair(2, 0, 1)
}

/// The point of the world that `to_screen` takes to `on_screen`, up to the scale both have. By Cramer's rule each of its
/// components is the determinant with that row replaced, over one that all four share: the fourth divides it out.
/// `None` where there is no such point.
fn seen_through(to_screen: &Matrix, on_screen: [f64; 4]) -> Option<[f32; 4]> {
    let [x, y, z, w] = std::array::from_fn(|row| {
        let mut replaced = *to_screen;
        replaced[row] = on_screen;
        determinant(&replaced)
    });
    let point = [x / w, y / w, z / w].map(|v| v as f32);
    point
        .iter()
        .all(|v| v.is_finite())
        .then_some([point[0], point[1], point[2], 1.0])
}

/// The far point of (`x`, `y`) in `view`.
///
/// # Safety
/// `view` is one of the title's views.
unsafe fn far_point(view: *const u8, x: f32, y: f32) -> Option<[f32; 4]> {
    // SAFETY: this function's contract.
    let [camera, lens, screen] = [ViewCorners::CAMERA, ViewCorners::LENS, ViewCorners::SCREEN]
        .map(|at| unsafe { matrix(view, at) });
    seen_through(
        &product(&product(&camera, &lens), &screen),
        [f64::from(x), f64::from(y), 1.0, 1.0],
    )
}

/// Counts a corner and how far off the title's was; the line's text when it is due.
fn note(asked: &AtomicU32, off: &AtomicU32, title: [f32; 4], ours: [f32; 4]) -> Option<String> {
    let apart = (0..3)
        .map(|i| (title[i] - ours[i]).abs())
        .fold(0.0, f32::max);
    if apart.is_finite() {
        off.fetch_max(apart.to_bits(), Ordering::Relaxed);
    }
    (asked.fetch_add(1, Ordering::Relaxed) + 1 == SAY_AFTER).then(|| {
        format!(
            "near detail: over {SAY_AFTER} far corners of the view the title's were up to {:.0} units off (LEONIDA_STEADY_NEAR_DETAIL)",
            f32::from_bits(off.load(Ordering::Relaxed))
        )
    })
}

/// In place of the title's function in the eight calls.
unsafe extern "system" fn corner(
    view: *const u8,
    x: f32,
    y: f32,
    near: *mut [f32; 4],
    far: *mut [f32; 4],
) {
    // SAFETY: stored before the first call is changed; the title's own function and arguments.
    unsafe {
        std::mem::transmute::<usize, Corner>(TITLE.load(Ordering::Acquire))(view, x, y, near, far)
    };
    // SAFETY: the title's view, which its function has just read, and the point it has just written.
    unsafe {
        let Some(point) = far_point(view, x, y) else {
            return;
        };
        if let Some(line) = note(&ASKED, &OFF, far.read_unaligned(), point) {
            tracing::info!("{line}");
        }
        far.write_unaligned(point);
    }
}

/// Changes the eight calls, or none where any of the code is not the one the table names.
///
/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn place(table: &ViewCorners, base: usize) -> Result<(), String> {
    // SAFETY: this function's contract, here and below.
    if !unsafe { table.corner.stands(base) } {
        return Err(format!(
            "title+{:#x} is not the code the table names",
            table.corner.rva
        ));
    }
    if let Some(other) = table
        .calls
        .iter()
        .find(|call| !unsafe { call.stands(base) })
    {
        return Err(format!(
            "title+{:#x} is not the call the table names",
            other.rva
        ));
    }
    TITLE.store(base + table.corner.rva, Ordering::Release);
    for call in &table.calls {
        // SAFETY: a direct call of this exact image, compared above; the hook has the called function's signature.
        unsafe {
            leonida_loader::call_site(base + call.rva, &call.bytes(), corner as *const () as usize)
        }
        .map_err(|e| format!("title+{:#x}: {e}", call.rva))?;
    }
    Ok(())
}

/// Steadies the corners in the image at `base` if there is a table for its build and the switch has not
/// turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_STEADY_NEAR_DETAIL") {
        tracing::info!(
            "near detail: the far corners of its area are the title's (LEONIDA_STEADY_NEAR_DETAIL=0)"
        );
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.view_corners) else {
        tracing::warn!(
            "hook: none for this build (near detail): small things near the player can be gone for a picture"
        );
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::info!(
            "hook: the area of full detail near the player holds still with the camera (LEONIDA_STEADY_NEAR_DETAIL)"
        ),
        Err(e) => tracing::warn!(
            "near detail: {e}; small things near the player can be gone for a picture"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [2560.0, 1440.0];
    const CORNERS: [[f32; 2]; 4] = [[0.0, 0.0], [SIZE[0], 0.0], SIZE, [0.0, SIZE[1]]];
    const NEAR: f64 = 0.05;
    const FAR: f64 = 10_000.0;
    /// Tangents of half the angles of view, across and up.
    const HALF: [f64; 2] = [0.8, 0.45];

    /// A view as the title keeps them, in its own precision: the matrices the function reads, among bytes of ours.
    #[repr(C, align(16))]
    struct View([u8; 0x240]);

    /// The camera at `eye`, turned `turn` about the vertical, its picture moved by `jitter` pixels.
    fn view(eye: [f64; 3], turn: f64, jitter: [f64; 2]) -> View {
        let (sin, cos) = turn.sin_cos();
        // Right, up and back, z being the world's vertical.
        let axes = [[cos, sin, 0.0], [0.0, 0.0, 1.0], [sin, -cos, 0.0]];
        let mut camera = [[0.0; 4]; 4];
        for (c, axis) in axes.iter().enumerate() {
            for r in 0..3 {
                camera[r][c] = axis[r];
                camera[3][c] -= axis[r] * eye[r];
            }
        }
        camera[3][3] = 1.0;
        let size = SIZE.map(f64::from);
        let [jx, jy] = [2.0 * jitter[0] / size[0], 2.0 * jitter[1] / size[1]];
        let deep = FAR / (NEAR - FAR);
        let lens = [
            [1.0 / HALF[0], 0.0, 0.0, 0.0],
            [0.0, 1.0 / HALF[1], 0.0, 0.0],
            [jx, jy, deep, -1.0],
            [0.0, 0.0, deep * NEAR, 0.0],
        ];
        let [w, h] = size.map(|v| v / 2.0);
        let screen = [
            [w, 0.0, 0.0, 0.0],
            [0.0, -h, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [w, h, 0.0, 1.0],
        ];
        let mut bytes = [0xA5; 0x240];
        for (at, m) in [
            (ViewCorners::CAMERA, camera),
            (ViewCorners::LENS, lens),
            (ViewCorners::SCREEN, screen),
        ] {
            for (i, value) in m.iter().flatten().enumerate() {
                bytes[at + 4 * i..at + 4 * i + 4].copy_from_slice(&(*value as f32).to_le_bytes());
            }
        }
        View(bytes)
    }

    fn ours(view: &View, [x, y]: [f32; 2]) -> [f32; 4] {
        // SAFETY: a view of ours with every matrix in it.
        unsafe { far_point(view.0.as_ptr(), x, y) }.expect("a view that can be turned round")
    }

    /// The jitters of a still camera, in pixels.
    const JITTERS: [[f64; 2]; 6] = [
        [0.0, 0.0],
        [0.25, -0.17],
        [-0.375, 0.28],
        [0.125, 0.39],
        [-0.44, -0.06],
        [0.31, 0.11],
    ];
    const EYE: [f64; 3] = [-3805.5, -6096.5, 12.5];

    /// How far a still camera's corners move from picture to picture, along an axis.
    fn swing(mut corner: impl FnMut(&View, [f32; 2]) -> [f32; 4]) -> f32 {
        let mut most = 0.0f32;
        for turn in [0.3, 1.9, 4.4] {
            for at in CORNERS {
                let seen: Vec<_> = JITTERS
                    .iter()
                    .map(|&jitter| corner(&view(EYE, turn, jitter), at))
                    .collect();
                for axis in 0..3 {
                    let along = || seen.iter().map(|p| p[axis]);
                    most = most
                        .max(along().fold(f32::MIN, f32::max) - along().fold(f32::MAX, f32::min));
                }
            }
        }
        most
    }

    /// What a pixel's jitter moves the far plane's corner by, truly: half a pixel's width there, twice, and the rounding
    /// of what the title keeps in single precision.
    const TRULY: f32 = 10.0;

    #[test]
    fn a_still_camera_s_far_corners_hold_still() {
        let most = swing(ours);
        assert!(most < TRULY, "{most} units");
    }

    #[test]
    fn the_far_corners_are_where_the_lens_puts_them() {
        for turn in [0.0_f64, 0.7, 2.5, -1.3] {
            let (sin, cos) = turn.sin_cos();
            let there = view(EYE, turn, [0.0, 0.0]);
            // The far plane the title's own rounded figures give, some way from the one asked for.
            // SAFETY: a view of ours.
            let lens = unsafe { matrix(there.0.as_ptr(), ViewCorners::LENS) };
            let far = lens[3][2] / (lens[2][2] + 1.0);
            assert!((far / FAR - 1.0).abs() < 0.02, "{far}");
            for at in CORNERS {
                let side = [
                    2.0 * f64::from(at[0] / SIZE[0]) - 1.0,
                    1.0 - 2.0 * f64::from(at[1] / SIZE[1]),
                ];
                let [right, up] = [side[0] * HALF[0] * far, side[1] * HALF[1] * far];
                let expected = [
                    EYE[0] + right * cos - far * sin,
                    EYE[1] + right * sin + far * cos,
                    EYE[2] + up,
                ];
                let seen = ours(&there, at);
                for axis in 0..3 {
                    assert!(
                        (f64::from(seen[axis]) - expected[axis]).abs() < 0.1,
                        "{turn} {at:?}: {seen:?}, not {expected:?}"
                    );
                }
                assert_eq!(seen[3], 1.0);
            }
        }
    }

    #[test]
    fn a_view_that_cannot_be_turned_round_has_no_corner() {
        let mut flat = view(EYE, 0.3, [0.0, 0.0]);
        flat.0[ViewCorners::LENS..ViewCorners::LENS + 64].fill(0);
        // SAFETY: a view of ours.
        assert_eq!(unsafe { far_point(flat.0.as_ptr(), 0.0, 0.0) }, None);
    }

    #[test]
    fn the_line_says_the_most_the_title_was_off_once() {
        let (asked, off) = (AtomicU32::new(0), AtomicU32::new(0));
        let mut lines = Vec::new();
        for n in 0..SAY_AFTER + 5 {
            let title = match n {
                7 => [0.0, -300.0, 0.0, 1.0],
                8 => [f32::NAN, 9999.0, 0.0, 1.0],
                9 => [f32::INFINITY, 0.0, 0.0, 1.0],
                _ => [20.0, 0.0, 0.0, 1.0],
            };
            lines.extend(note(&asked, &off, title, [0.0, 0.0, 0.0, 1.0]));
        }
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("up to 9999 units"), "{}", lines[0]);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. The title's own function, read from it into
    /// memory and run on the same views: the same place as ours within what its precision loses, and the defect.
    #[cfg(windows)]
    #[test]
    fn the_title_s_own_corners_swing_and_ours_do_not() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic};
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        #[repr(C, align(16))]
        struct Point([f32; 4]);

        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        if !(std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma"))
        {
            println!("SKIP: this processor cannot run the title's code");
            return;
        }
        let f = leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD)
            .and_then(|h| h.view_corners)
            .expect("the build's entry")
            .corner;
        let there = |rva: usize, len: usize| {
            leonida_core::title_code::in_file(&file, rva, len).expect("in the file")
        };
        let mut code = there(f.rva, f.entry.length()).to_vec();
        let whole: Vec<_> = Decoder::with_ip(
            64,
            there(f.rva, code.len()),
            f.rva as u64,
            DecoderOptions::NONE,
        )
        .into_iter()
        .collect();
        assert_eq!(
            whole.last().map(|i| i.mnemonic()),
            Some(Mnemonic::Ret),
            "the function, whole"
        );
        // The one constant it reads goes with it, after the code.
        let constant = code.len().next_multiple_of(16);
        let reads: Vec<_> = whole
            .iter()
            .filter(|i| i.is_ip_rel_memory_operand())
            .collect();
        let [read] = reads[..] else {
            panic!("{} constants", reads.len())
        };
        let end = read.next_ip() as usize - f.rva;
        code[end - 4..end].copy_from_slice(&((constant - end) as i32).to_le_bytes());
        code.resize(constant, 0xCC);
        code.extend(there(read.ip_rel_memory_address() as usize, 4));
        // SAFETY: a page of our own, made executable and freed here; the function follows the ABI, reads the view and the
        // constant and writes the two points.
        unsafe {
            let page = VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            );
            assert!(!page.is_null() && code.len() <= 4096);
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
            let run: Corner = std::mem::transmute(page);
            let mut apart = 0.0f32;
            let titles = |view: &View, at: [f32; 2]| {
                let (mut near, mut far) = (Point([0.0; 4]), Point([0.0; 4]));
                run(
                    view.0.as_ptr(),
                    at[0],
                    at[1],
                    &raw mut near.0,
                    &raw mut far.0,
                );
                let ours = ours(view, at);
                apart = (0..3)
                    .map(|i| (far.0[i] - ours[i]).abs())
                    .fold(apart, f32::max);
                far.0
            };
            let title = swing(titles);
            let steady = swing(ours);
            println!(
                "a still camera's far corners move by {title} units in the title, {steady} here; at most {apart} apart"
            );
            assert!(title > 10.0 * TRULY, "the defect: {title} units");
            assert!(steady < TRULY, "{steady} units");
            assert!(apart < 2000.0, "the same corner: {apart} units apart");
            VirtualFree(page, 0, MEM_RELEASE);
        }
    }
}
