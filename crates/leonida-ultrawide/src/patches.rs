//! What is changed in the title (build 1.0.2.1) for an output it does not list. Each group is one function that
//! gives (offset, bytes expected, new bytes); [`patch_list`] puts the groups together and [`differing`] compares
//! every expected byte before any is written.
//!
//! The title's own code is not kept here: a [`Place`] is where it is, its length and its hash, and what has to be
//! moved or put back is read from the image once it is known to be the code expected.

use leonida_core::title_code::Code;

use crate::Options;

/// Where, the bytes expected there and the ones written.
pub type Patch = (usize, Vec<u8>, Vec<u8>);
/// The title's code: where, and what it is.
pub(crate) type Place = (usize, Code);
/// The bytes of a place, if they are the ones expected.
pub(crate) type Take<'a> = &'a dyn Fn(Place) -> Option<Vec<u8>>;
/// The groups' answer: what to change, or the first place that is not the code expected.
type List = Result<Vec<Patch>, usize>;

/// The title's modes: 5 of (w, h, frames a second, 1).
const PRESETS: Place = (0x615_C0C0, Code::new(80, 0x11b6_8aa7_8f20_5533));
/// The jump of the check that no more than 2 MiB of the back buffers' block is left.
const ASSERT: Place = (0x247_AF2B, Code::new(2, 0x08ce_db07_b570_3f98));
const OUTPUT: Place = (0x224_352B, Code::new(61, 0xeef3_41e3_2f09_9491));
const UPSCALER_PICK: Place = (0x7E_9426, Code::new(3, 0x03b8_0618_83d4_6d60));
const UI_OUTPUT: Place = (0x1DE_411F, Code::new(8, 0x4d75_12d7_961a_0982));
const HOOK: Place = (0x4FA_3227, Code::new(5, 0x4ce6_62ee_c6d3_182b));
/// The 0xCC padding after the title's last function, up to the end of its code in the file.
const CAVE: usize = 0x5F4_0966;
const BACK_COPY: usize = 0x4FA_3249;
const BACK_CMP: usize = 0x4FA_322C;
const CAVE2: usize = CAVE + 0x6C;
const ASPECTS: Place = (0x654_FC80, Code::new(32, 0xb408_860d_c58f_fbfa));
const FOV_HOOK: Place = (0x416_324C, Code::new(8, 0xd186_5960_c044_d8c8));
const FOV_BACK: usize = 0x416_3254;
const FALLBACK: usize = 0x615_A3EC;
const SCREEN_RECT: usize = 0x580_48D8;
const SCREEN_RECT_END: usize = 0x580_48DC;
const NARROW_WINDOW: Place = (0x32B_E289, Code::new(2, 0x08ce_f807_b570_70df));
const PLANE_HEIGHT: Place = (0x5EB_2614, Code::new(7, 0xde7a_4998_073d_b1c9));
const PLANE_WIDTH: Place = (0x5EB_261B, Code::new(7, 0x3243_c7f8_be2a_f1c2));
const BASE_ASPECT_GETTER: usize = 0x73_C0D0;
const CAMERA_ASPECT_CALLS: [usize; 5] =
    [0x417_AB11, 0x419_3A69, 0x418_AAC9, 0x417_98AA, 0x416_3225];
const STUB: usize = 0x5F4_09EE;
const FOV_ASPECT_DISP: usize = 0x416_3244;
/// The call by which a camera's angle is scaled by the entry of [`ASPECTS`] nearest to the picture's shape, and not by
/// the shape itself. For 32:9 the title takes 16:9 there: the angle came out twice as wide, and at 21:9 1.6 to 2.9%
/// too wide. Without the call the shape stays what it is, divided by itself: the angle is the title's own.
const NEAREST_SHAPE_CALL: Place = (0x416_323B, Code::new(5, 0x65dd_af33_d43c_d67a));

fn f32b(v: f64) -> [u8; 4] {
    (v as f32).to_le_bytes()
}

fn rel(target: usize, next: usize) -> [u8; 4] {
    ((target as i64 - next as i64) as i32).to_le_bytes()
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap_or_default())
        .collect()
}

fn taken(take: Take, place: Place) -> Result<Vec<u8>, usize> {
    take(place).ok_or(place.0)
}

fn ui_cave(w: f64, h: f64) -> Vec<u8> {
    let (a, a2, b, b2) = (
        f32b(2.0 / 3840.0),
        f32b(2.0 / w),
        f32b(-2.0 / 2160.0),
        f32b(-2.0 / h),
    );
    let mut c = Vec::new();
    // Series S draws its UI (and pause map) into its own UI plane using (2/3840, -2/2160) already mapped to the full
    // plane; swapping to (2/w, -2/h) blew the 3D map terrain up by 3840/w x 2160/h and pushed it off screen.
    c.extend(hex("803d"));
    c.extend(rel(SERIES_S_UI, CAVE + c.len() + 5));
    c.push(0x00);
    let j_skip = c.len();
    c.extend(hex("7500")); // jne done
    c.extend(hex("488d9424c000000031c9"));
    let lp = c.len();
    c.extend(hex("8b048a3d"));
    c.extend(a);
    c.extend(hex("7509c7048a"));
    c.extend(a2);
    c.extend(hex("eb183d"));
    c.extend(b);
    c.extend(hex("7511817c8aec")); // jne next; cmp dword [rdx+rcx*4-0x14], a2
    c.extend(a2);
    c.extend(hex("7507c7048a"));
    c.extend(b2);
    c.extend(hex("ffc183f978"));
    c.extend([0x72, (lp as i64 - (c.len() as i64 + 2)) as u8]);
    let done = c.len();
    c[j_skip + 1] = (done - (j_skip + 2)) as u8;
    c.extend(hex("4584ff0f85"));
    c.extend(rel(BACK_COPY, CAVE + c.len() + 4));
    c.push(0xe9);
    c.extend(rel(BACK_CMP, CAVE + c.len() + 4));
    assert!(c.len() <= CAVE2 - CAVE);
    c
}

fn fov_cave(scale: f64, orig: &[u8]) -> Vec<u8> {
    let c2 = CAVE2;
    let mut c = hex("c5c2593d");
    c.extend(rel(c2 + 21, c2 + 8));
    let target = (FOV_HOOK.0 as i64 + 8 + i32::from_le_bytes(orig[4..8].try_into().unwrap()) as i64)
        as usize;
    c.extend(hex("c5f82e3d"));
    c.extend(rel(target, c2 + 16));
    c.push(0xe9);
    c.extend(rel(FOV_BACK, c2 + 21));
    c.extend(f32b(scale));
    c
}

/// Pause submenus at console (4K) proportions: hooks Scaleform MovieImpl::SetViewport (rcx movie, rdx viewport,
/// rsi the game's movie wrapper when called from SETVP_CALLER). Every pause screen is the same generic movie built
/// by one init (0x13cba40 returning to GENERIC_INIT_RET), and which screen it shows is only known later. So: the
/// pause sidebar is the first one built and stays alive under its submenus. A generic movie built while the
/// remembered root is alive and is the sidebar (wrapper +0x70/+0x74 = SIDEBAR_ID by then) is a submenu (Settings,
/// Help, Photo Studio, Load): it is marked and each full-screen viewport for it gets a canvas of (w*s, h*s) drawn
/// back at Viewport.Scale s = ui_scale. Any other generic movie (the sidebar, layers built at boot) becomes the root.
/// MENU_STATE: root wrapper, root movie, marked wrapper, marked movie.
const SETVP: Place = (0x13C_BCA0, Code::new(6, 0x8f00_cf00_e3b4_81c3));
const SETVP_CALLER: usize = 0x13CBB37;
const GENERIC_INIT_RET: usize = 0x40421B0; // at [rsp+0xb0] on SetViewport entry
const CAVE_END: usize = 0x5F40FF0; // end of the zero-filled .text tail
const MENU_CAVE: usize = 0x5F40B00;
// shortcut: the sidebar is recognised by wrapper fields +0x70/+0x74 (stable over three runs); if an update changes
// them the submenus simply stay unscaled. A dead root is read from freed heap, which the game's pools keep mapped.
const SIDEBAR_ID: (u32, u32) = (0x10, 0x7b);
static MENU_STATE: [std::sync::atomic::AtomicUsize; 4] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; 4];

fn menu_cave(w: u32, h: u32, s: f64, state: usize, entry: &[u8]) -> Vec<u8> {
    let (cw, ch) = ((w as f64 * s).round() as u32, (h as f64 * s).round() as u32);
    let mut c = Vec::new();
    let mut fix: Vec<(usize, &str)> = vec![]; // rel32 slots to patch once the labels are known
    let mut jcc = |c: &mut Vec<u8>, op: &str, to: &'static str| {
        c.extend(hex(op));
        c.extend([0; 4]);
        fix.push((c.len() - 4, to));
    };
    c.extend(hex("4c8d15"));
    c.extend(rel(SETVP_CALLER, MENU_CAVE + 7)); // lea r10, [caller]
    c.extend(hex("4c391424"));
    jcc(&mut c, "0f85", "done"); // cmp [rsp], r10
    c.extend(hex("49ba"));
    c.extend((state as u64).to_le_bytes()); // mov r10, MENU_STATE
    c.extend(hex("4c8d1d"));
    c.extend(rel(GENERIC_INIT_RET, MENU_CAVE + c.len() + 4)); // lea r11, [init ret]
    c.extend(hex("4c399c24b0000000"));
    jcc(&mut c, "0f85", "check"); // cmp [rsp+0xb0], r11
    c.extend(hex("4d8b1a")); // mov r11, [r10]: root wrapper
    c.extend(hex("4d85db"));
    jcc(&mut c, "0f84", "root"); // test r11, r11
    c.extend(hex("41817b70"));
    c.extend(SIDEBAR_ID.0.to_le_bytes());
    jcc(&mut c, "0f85", "root");
    c.extend(hex("41817b74"));
    c.extend(SIDEBAR_ID.1.to_le_bytes());
    jcc(&mut c, "0f85", "root");
    c.extend(hex("4d8b9bc0000000")); // mov r11, [r11+0xc0]: its movie
    c.extend(hex("4d3b5a08"));
    jcc(&mut c, "0f85", "root"); // cmp r11, [r10+8]
    c.extend(hex("49897210"));
    c.extend(hex("49894a18"));
    jcc(&mut c, "e9", "size"); // mark (rsi, rcx)
    let l_root = c.len();
    c.extend(hex("498932"));
    c.extend(hex("49894a08")); // root = (rsi, rcx)
    c.extend(hex("49c7421000000000"));
    jcc(&mut c, "e9", "done"); // mov qword [r10+0x10], 0
    let l_check = c.len();
    c.extend(hex("49397210"));
    jcc(&mut c, "0f85", "done"); // cmp [r10+0x10], rsi
    c.extend(hex("49394a18"));
    jcc(&mut c, "0f85", "done"); // cmp [r10+0x18], rcx
    let l_size = c.len();
    c.extend(hex("817a10"));
    c.extend(w.to_le_bytes());
    jcc(&mut c, "0f85", "done");
    c.extend(hex("817a14"));
    c.extend(h.to_le_bytes());
    jcc(&mut c, "0f85", "done");
    for (off, v) in [
        (0x08u8, 0u32),
        (0x0c, 0),
        (0x10, cw),
        (0x14, ch),
        (0x2c, (s as f32).to_bits()),
        (0x00, cw),
        (0x04, ch),
    ] {
        if off == 0 {
            c.extend(hex("c702"));
        } else {
            c.extend([0xc7, 0x42, off]);
        }
        c.extend(v.to_le_bytes());
    }
    let l_done = c.len();
    for (at, to) in fix {
        let t = match to {
            "done" => l_done,
            "check" => l_check,
            "root" => l_root,
            _ => l_size,
        };
        c[at..at + 4].copy_from_slice(&rel(t, at + 4));
    }
    c.extend(entry); // the replaced entry: push rsi; push rdi; sub rsp, 0x68
    c.push(0xe9);
    c.extend(rel(SETVP.0 + entry.len(), MENU_CAVE + c.len() + 4));
    assert!(
        c.len() <= CAVE_END - MENU_CAVE,
        "past the end of the .text page tail"
    );
    c
}

/// The settings' output size (+0x204/+0x208, from settings.xml, matched against the mode list) handed to the screen
/// size setter at +0x224352b. The saved size can be stale (e.g. 3440x1440 after switching to 7680x4320: no mode
/// matches and the title falls back to 2560x1440), so write the size asked for into the settings and set it.
fn output_code(rx: u32, ry: u32) -> Vec<u8> {
    let (at, code) = OUTPUT;
    let len = code.length();
    let mut c = vec![0xb8];
    c.extend(rx.to_le_bytes());
    c.extend(hex("898604020000bf"));
    c.extend(ry.to_le_bytes());
    c.extend(hex("89be080200008b2d"));
    c.extend(rel(0xA9438D0, at + c.len() + 4));
    c.extend(hex("89c189fae8"));
    c.extend(rel(0x2478130, at + c.len() + 4));
    c.extend([
        0x39,
        0xfd,
        0x74,
        (len - (c.len() + 4)) as u8,
        0xb1,
        0x01,
        0xe8,
    ]);
    c.extend(rel(0xd8c3a0, at + c.len() + 4));
    c.extend([0xeb, (len - (c.len() + 2)) as u8]);
    assert!(c.len() <= len);
    c.resize(len, 0xcc);
    c
}

/// Pixels the title's render pools would have to hold (as a 4K-equivalent output) when the stock ones are too small,
/// else None. The title renders at 2/3 (4/9 of the pixels); the UI target is the UI size, which hud_scale below 1
/// grows (fine without growing up to 6450x2700; 12900x5400 failed in the heap).
fn pool_px(o: &Options) -> Option<u64> {
    let (rx, ry) = o.res;
    let render = u64::from(rx) * u64::from(ry);
    let ui = hud_k(o).map_or(0, |k| (rx as f64 * k * ry as f64 * k) as u64);
    (render > 3840 * 2160 || ui > 6450 * 2700).then_some(render.max(ui))
}

/// Whether the room this host gives the title (`apps/leonida` hooks' `capacities`: a 3840 MB write-combined heap
/// committed on demand, the alias pool, the back buffers' block sized from the output) covers this size. The
/// render-target heap grows with `pool_px` from the stock 2199 MB (fits 3840 MB up to ~14.4 M pixels).
pub fn host_covers(o: &Options) -> bool {
    pool_px(o).is_none_or(|px| px <= 14_400_000)
}

/// Resolution and aspect: preset table, pool assert, UI composite projection, default viewport, in-game screen
/// rectangle, camera aspect (3D and cutscenes), FOV aspect factor. The heap, the page pool and the back buffers'
/// block are not touched here: `apps/leonida` hooks size them.
fn resolution((rx, ry): (u32, u32), (uw, uh): (u32, u32), take: Take) -> List {
    let (w, h) = (rx as f64, ry as f64);
    let mut p: Vec<Patch> = Vec::new();
    let presets = taken(take, PRESETS)?;
    for (i, cur) in presets.chunks(16).enumerate() {
        let d = |k: usize| u32::from_le_bytes([cur[k], cur[k + 1], cur[k + 2], cur[k + 3]]);
        if i == 4 || u64::from(d(0)) * u64::from(d(4)) >= u64::from(rx) * u64::from(ry) {
            let mut new = cur.to_vec();
            new[..4].copy_from_slice(&rx.to_le_bytes());
            new[4..8].copy_from_slice(&ry.to_le_bytes());
            p.push((PRESETS.0 + 16 * i, cur.to_vec(), new));
        }
    }
    p.push((ASSERT.0, taken(take, ASSERT)?, hex("eb01")));
    p.push((OUTPUT.0, taken(take, OUTPUT)?, output_code(rx, ry)));
    // Series S upscales with FSR4 (type 7, chosen at +0x7e93f0 when capability bit 0x40 is set), which only ships
    // 1920x1080 tables: any other output logs "maxUpscaleSize must be 1920x1080" and divides by zero at +0x28f03e8.
    // Take the title's own upscaler (type 6, what Series X uses) instead.
    if (rx, ry) != (1920, 1080) {
        p.push((UPSCALER_PICK.0, taken(take, UPSCALER_PICK)?, hex("909090")));
    }
    // UI_SIZE is the output size, except on Series S (flag +0xa9438f4) where +0x1de411f takes a fixed 3840x2160 and the
    // HUD came out 1.5x at 2560x1080. Always take the output size (Series X's branch).
    p.push((
        UI_OUTPUT.0,
        taken(take, UI_OUTPUT)?,
        hex("4c89f8904c89f690"),
    ));
    let cave = ui_cave(w, h);
    p.push((CAVE, vec![0xcc; cave.len()], cave));
    let mut j = vec![0xe9];
    j.extend(rel(CAVE, HOOK.0 + 5));
    p.push((HOOK.0, taken(take, HOOK)?, j));
    p.push((
        FALLBACK,
        [f32b(3840.0), f32b(2160.0)].concat(),
        [f32b(w), f32b(h)].concat(),
    ));
    p.push((
        SCREEN_RECT,
        rel(0xA9438EC, SCREEN_RECT_END).to_vec(),
        rel(0xA9438CC, SCREEN_RECT_END).to_vec(),
    ));
    // The pixel size the UI scales by (1/w, 1/h at 0xA9E8890) is also taken from the 4K size when a flag is set.
    p.push((
        0x1F77FC8,
        rel(0xA9438CC, 0x1F77FCC).to_vec(),
        rel(0xA9438EC, 0x1F77FCC).to_vec(),
    ));
    // Past 16:9 this writes a narrowed centered window (0x7659A3C/44) for the UI; always skip it (jbe -> jmp).
    p.push((NARROW_WINDOW.0, taken(take, NARROW_WINDOW)?, hex("eb2c")));
    p.push((
        0x1F77FD7,
        rel(0xA9438D0, 0x1F77FDB).to_vec(),
        rel(0xA9438F0, 0x1F77FDB).to_vec(),
    ));
    // Series S only (flag +0xa9438f4): the UI plane's target, sized from the 4K slot. The UI draws into it 1:1 at the
    // UI size (output * K), so it gets that size; the output size here drew the HUD K times larger, minimap cut off.
    let mov = |op: &str, v: u32| [hex(op), v.to_le_bytes().to_vec(), vec![0x90]].concat();
    p.push((PLANE_HEIGHT.0, taken(take, PLANE_HEIGHT)?, mov("41b9", uh)));
    p.push((PLANE_WIDTH.0, taken(take, PLANE_WIDTH)?, mov("41b8", uw)));
    let mut table: Vec<f32> = taken(take, ASPECTS)?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    let aspect = (w / h) as f32;
    if !table.iter().any(|t| (t - aspect).abs() < 0.005) {
        p.push((
            ASPECTS.0 + 0x14,
            f32b(1.25).to_vec(),
            aspect.to_le_bytes().to_vec(),
        ));
        table[5] = aspect;
    }
    let nearest = |a: &usize, b: &usize| {
        (table[*a] - aspect)
            .abs()
            .total_cmp(&(table[*b] - aspect).abs())
    };
    let entry = ASPECTS.0 + 4 * (0..table.len()).min_by(nearest).unwrap_or(5);
    let mut stub = hex("c5fa1005");
    stub.extend(rel(entry, STUB + 8));
    stub.push(0xc3);
    p.push((STUB, vec![0xcc; 9], stub));
    for c in CAMERA_ASPECT_CALLS {
        p.push((
            c + 1,
            rel(BASE_ASPECT_GETTER, c + 5).to_vec(),
            rel(STUB, c + 5).to_vec(),
        ));
    }
    p.push((
        FOV_ASPECT_DISP,
        rel(0x615A1C0, FOV_ASPECT_DISP + 4).to_vec(),
        rel(entry, FOV_ASPECT_DISP + 4).to_vec(),
    ));
    p.push((
        NEAREST_SHAPE_CALL.0,
        taken(take, NEAREST_SHAPE_CALL)?,
        hex("0f1f440000"),
    ));
    Ok(p)
}

/// "LOAD SAVED GAME?" and its like are full-screen 3840x2160 canvases set to stretch, so on a wider screen the text
/// was drawn stretched. Where the layout fetches such a canvas's design size (+0x12a5002, rbx its owner, rdi the
/// viewport size), first widen the design to the viewport's aspect: the stretch is then uniform and the band still
/// spans the screen. Any other fit mode, design size, or a screen no wider than 16:9 is left as it was.
const FIT_HOOK: usize = 0x12a5002;
const FIT_CAVE: usize = 0x5F40A00; // zero-filled .text tail, before MENU_CAVE
const DESIGN_GETTER: usize = 0x7bcd50;

fn fit_cave() -> Vec<u8> {
    let mut a = Asm {
        at: FIT_CAVE,
        c: vec![],
        labels: vec![],
        fix: vec![],
    };
    a.b("488b83e8000000")
        .b("4885c0")
        .j("0f84", "out") // mov rax, [rbx+0xe8]; test rax, rax
        .b("83781c01")
        .j("0f85", "out") // cmp dword [rax+0x1c], 1: stretch
        .b("80b95501000000")
        .j("0f84", "out") // cmp byte [rcx+0x155], 0: has its own design size
        .b("48b8")
        .d(3840f32.to_bits())
        .d(2160f32.to_bits()) // mov rax, (3840.0, 2160.0)
        .b("48398198000000")
        .j("0f85", "out") // cmp [rcx+0x98], rax
        .b("837f0400")
        .j("0f84", "out") // cmp dword [rdi+4], 0
        .b("c5fa10819c000000c5fa5907c5fa5e4704") // xmm0 = design.h * view.w / view.h
        .b("c5fa5f8198000000c5fa118198000000") // design.w = max(xmm0, design.w)
        .l("out")
        .b("e9")
        .to(DESIGN_GETTER);
    a.resolve();
    assert!(a.c.len() <= SHOWALL_CAVE - FIT_CAVE);
    a.c
}

/// Loading screen art: Scaleform movies of the loading screens (2560x1440 stage) are set to NoBorder (scale mode 3),
/// which zooms the stage until it covers the viewport, so on a wider screen the top and bottom of the art are cut off.
/// Where MovieImpl's view update reads the scale mode (+0x13cc16f `mov eax, [rsi+0xf0]`, the jump table over 0..3
/// next), NoBorder is taken as ShowAll (1): the whole stage, centred. Their layers reach past the stage (made to be
/// cropped), so at the update's entry (+0x13cc090, rcx the movie) such a movie also gets a scissor rect of the 16:9
/// stage (viewport at +0xa8: left, top, width, height at +0xb0..+0xbc, scissor +0xc0..+0xcc, flags +0xd0, 4 = use
/// scissor). SetViewport hands the game's viewport (no scissor) back each time it changes, and the update clips it
/// again. Only the loading screens were seen using NoBorder (every other movie is NoScale, laid out by the game).
const VIEW_UPDATE: Place = (0x13C_C090, Code::new(11, 0x91b4_66f7_2dac_0e33));
const SCALE_MODE_READ: Place = (0x13C_C16F, Code::new(6, 0xa94c_08a1_54b0_1774));
const SHOWALL_CAVE: usize = FIT_CAVE + 0x6E; // right after FIT_CAVE's code (0x6e bytes), up to MENU_CAVE

/// `entry` and `mode`: the title's code at the two places, put back in the cave.
fn showall_cave(entry: &[u8], mode: &[u8]) -> (Vec<u8>, usize) {
    let mut a = Asm {
        at: SHOWALL_CAVE,
        c: vec![],
        labels: vec![],
        fix: vec![],
    };
    a.b("83b9f000000003")
        .j("0f85", "out") // cmp dword [rcx+0xf0], 3 (NoBorder); jne out
        .b("8b81bc000000")
        .b("6bc010")
        .b("99")
        .b("41b809000000")
        .b("41f7f8") // eax = height * 16 / 9: the stage's width
        .b("448b89b8000000")
        .b("4439c8")
        .j("0f8d", "out") // r9d = width; cmp eax, r9d; jge out (not wider than 16:9)
        .b("4129c1")
        .b("41d1f9")
        .b("440389b0000000") // r9d = left + (width - eax) / 2
        .b("448989c0000000")
        .b("448b91b4000000")
        .b("448991c4000000") // scissor left; scissor top = top
        .b("8981c8000000")
        .b("448b91bc000000")
        .b("448991cc000000") // scissor width = eax; scissor height = height
        .b("8389d000000004") // or dword [rcx+0xd0], 4: use the scissor rect
        .l("out")
        .raw(entry)
        .b("e9")
        .to(VIEW_UPDATE.0 + entry.len());
    let mode_at = a.c.len();
    a.raw(mode) // mov eax, [rsi+0xf0]: the movie's scale mode
        .b("83f803")
        .b("7505")
        .b("b801000000") // cmp eax, 3 (NoBorder); jne +5; mov eax, 1 (ShowAll)
        .b("e9")
        .to(SCALE_MODE_READ.0 + mode.len());
    a.resolve();
    (a.c, mode_at)
}

fn loading_art(take: Take) -> List {
    let (entry, mode) = (taken(take, VIEW_UPDATE)?, taken(take, SCALE_MODE_READ)?);
    let (cave, mode_at) = showall_cave(&entry, &mode);
    let jmp = |from: usize, to: usize, len: usize| {
        let mut j = vec![0xe9];
        j.extend(rel(to, from + 5));
        j.resize(len, 0x90);
        j
    };
    let hooks = [
        (
            VIEW_UPDATE.0,
            jmp(VIEW_UPDATE.0, SHOWALL_CAVE, entry.len()),
            entry,
        ),
        (
            SCALE_MODE_READ.0,
            jmp(SCALE_MODE_READ.0, SHOWALL_CAVE + mode_at, mode.len()),
            mode,
        ),
    ];
    let mut p = vec![(SHOWALL_CAVE, vec![0; cave.len()], cave)];
    p.extend(hooks.map(|(at, new, old)| (at, old, new)));
    Ok(p)
}

/// The prompts, the loading art, the pause submenus and the HUD: caves in the zero-filled tail of the last .text page,
/// which is not in the exe file, and one page of ours at `hud_at`, the offset of [`HUD_MEM`] fresh bytes near the image.
fn interface(o: &Options, hud_at: usize, take: Take) -> List {
    let (rx, ry) = o.res;
    // The submenus are laid out at the HUD's factor (hud_k: 4K proportions, then hud_scale), not at 4K's: with hud_scale 1.2
    // the pause map's cursor ring and blips took the 4K layout while the rest of its UI took the scaled one.
    let menu_k = hud_k(o).filter(|k| *k > 1.001);
    let cave = fit_cave();
    let mut p = vec![(FIT_CAVE, vec![0; cave.len()], cave)];
    let call = |to: usize| [vec![0xe8], rel(to, FIT_HOOK + 5).to_vec()].concat();
    p.push((FIT_HOOK, call(DESIGN_GETTER), call(FIT_CAVE)));
    if !o.loading_fill {
        p.extend(loading_art(take)?);
    }
    if let Some(k) = menu_k {
        let entry = taken(take, SETVP)?;
        let cave = menu_cave(rx, ry, k, MENU_STATE.as_ptr() as usize, &entry);
        p.push((MENU_CAVE, vec![0; cave.len()], cave));
        let mut j = vec![0xe9];
        j.extend(rel(MENU_CAVE, SETVP.0 + 5));
        j.push(0x90);
        p.push((SETVP.0, entry, j));
    }
    if let Some(k) = hud_k(o) {
        let plane = plane_supported(o);
        let (mut code, mut sites) = hud_stubs(rx, ry, k, hud_at, plane, take)?;
        // Written with the size of the back buffers' block, all or none: the plane may be used from the start.
        code[PLANE_FLAG] = u8::from(plane);
        p.push((hud_at, vec![0; code.len()], code));
        p.append(&mut sites);
    }
    Ok(p)
}

// ---- HUD scale ----
// The HUD lays itself out in the UI size (UI_SIZE, int w/h), read through 3 getters and 58 direct loads. In gameplay
// every one of them returns that size times K (a 4K-proportioned UI), so every movie is laid out, rendered and placed
// (D-pad-down markers included) for a K times larger screen and drawn back over the real one: 1/K the size. Scaling
// only the HUD lays it out wrong (the UI window is computed elsewhere), and switching sizes per UI mode (pause, D-pad
// view) left the HUD laid out for the other size, so it is the whole UI, all the time. A 16:9 UI size instead (HUD
// in a centered 16:9 box) stretches: the UI target is sized from it but D-pad markers stay in screen pixels.
const UI_SIZE: usize = 0x92D7924;
const HUD_UPDATE: Place = (0x59_0C90, Code::new(7, 0xe38b_89e4_3fe7_0f62)); // per-wrapper update (rcx = wrapper): viewport re-apply, Advance, display
const HUD_HASHES: [u32; 2] = [0x944FA9D9, 0x3D88F3F5]; // joaat("hud"), joaat("minimap") at [[wrapper+0xb0]]
pub const HUD_MEM: usize = 0x2000;
// Every instruction that loads UI_SIZE (+0 or +4) through a rip-relative operand, with its code.
#[rustfmt::skip]
const HUD_SITES: [Place; 66] = [
    (0x323_910E, Code::new(7, 0xd7f6_31f1_325f_f9d5)), (0x323_911C, Code::new(7, 0x6c97_3849_a58d_f3ef)),
    (0x5B6_D756, Code::new(7, 0x92bc_de41_4f24_f526)), (0x5B6_D7BF, Code::new(7, 0x9866_bdb4_81f6_5317)),
    (0x12_04CA, Code::new(8, 0x17ec_db7d_5ac0_55a1)), (0x12_04E1, Code::new(8, 0xf0ec_1055_66af_6600)),
    (0x20_B464, Code::new(8, 0x3cf9_ef15_c547_5e95)), (0x20_B46C, Code::new(10, 0x8a5e_4f6e_4282_a42a)),
    (0x73_C7C0, Code::new(8, 0x5470_0b71_7c59_dcc5)), (0x73_C7C8, Code::new(8, 0x020b_b731_16bc_e581)),
    (0x96_1776, Code::new(6, 0xd973_8fe3_9d47_83d1)), (0x96_177C, Code::new(7, 0x17be_504a_84de_dabe)),
    (0xCA_B820, Code::new(6, 0x62c6_4253_d6dd_f009)), (0xCA_B828, Code::new(6, 0xe1d7_8275_2efc_333d)),
    (0x156_B7A7, Code::new(8, 0x1322_39b5_2286_5436)), (0x156_B7D7, Code::new(8, 0x6599_0caa_2e02_e0fa)),
    (0x17C_0BFA, Code::new(6, 0x24d3_4451_99d1_287a)), (0x17C_0C08, Code::new(6, 0x51e4_7fbc_e8c2_bbb4)),
    (0x183_3FE3, Code::new(8, 0xdfc1_2f68_28ca_5332)), (0x183_3FED, Code::new(8, 0xd4af_76f0_3bdd_9728)),
    (0x1A4_B883, Code::new(8, 0x81b9_f234_c28b_6b56)), (0x1A4_B88F, Code::new(10, 0xab35_1fee_1fb5_ec2b)),
    (0x1ED_B02D, Code::new(6, 0xbcfa_a0e0_c893_8036)), (0x1ED_B046, Code::new(6, 0x5dfb_ae59_9537_ea5b)),
    (0x1ED_C2B4, Code::new(7, 0x222e_e5fe_093f_6f9e)), (0x1ED_C2BB, Code::new(7, 0x78bd_c7ee_ed74_0211)),
    (0x1FB_4E38, Code::new(6, 0x56d2_e58c_e6a9_0e8a)), (0x1FB_4E3E, Code::new(6, 0xc601_f555_4be5_6064)),
    (0x234_02DD, Code::new(8, 0x5d6a_8be2_bf73_2abc)), (0x234_02F3, Code::new(10, 0xc6fc_57cf_99c3_df17)),
    (0x25D_3945, Code::new(6, 0x2422_b034_f073_6bb3)), (0x25D_394B, Code::new(7, 0xc275_b2b0_7af2_8afa)),
    (0x25E_FAD0, Code::new(6, 0x4a58_95a6_af7f_5725)), (0x25E_FAE0, Code::new(6, 0xad5d_560b_cb3b_27f9)),
    (0x262_7EEF, Code::new(6, 0xafdc_b8bc_ff2d_e084)), (0x262_7EF5, Code::new(6, 0x4830_a7e2_75d2_dbe6)),
    (0x27F_6BC7, Code::new(6, 0x16ad_40e9_d4ad_c0a9)), (0x27F_6BCD, Code::new(6, 0x41dc_727a_ecda_d5c7)),
    (0x28C_0794, Code::new(8, 0xf4ef_26cd_7e89_612f)), (0x28C_07B1, Code::new(8, 0x3388_18c5_f316_75ac)),
    (0x28E_DCBB, Code::new(8, 0x227b_c6ee_73fd_7e93)), (0x28E_DD00, Code::new(10, 0xe29c_09a6_f64d_b42f)),
    (0x28F_DE4A, Code::new(6, 0x89ab_3ce2_c465_d688)), (0x28F_DE50, Code::new(6, 0x5c88_35b1_5de7_34a6)),
    (0x32B_CF46, Code::new(8, 0x3a13_3dca_2bf2_bdd5)), (0x32B_CF56, Code::new(8, 0x63a7_31d0_237b_beb1)),
    (0x32B_E26D, Code::new(8, 0x8976_14e0_94c0_b0c9)), (0x32B_E275, Code::new(8, 0x9a20_45e3_8306_071d)),
    (0x3A0_0051, Code::new(8, 0x1838_bebc_1a68_5157)), (0x3A0_0086, Code::new(10, 0x8040_f488_7499_2f73)),
    (0x3C2_DD60, Code::new(8, 0xea06_fbb7_9963_e6bf)), (0x3C2_DD68, Code::new(8, 0x096e_7f76_e235_8073)),
    (0x4F2_1F00, Code::new(6, 0x8faa_ed2a_5d09_22aa)), (0x4F2_1F10, Code::new(6, 0x6589_33bd_fffa_3436)),
    (0x5B6_7ADC, Code::new(7, 0x1b10_bb4d_30ee_12e3)), (0x5B6_7AE3, Code::new(7, 0xabd3_318e_dc56_acac)),
    (0x5B6_7BBA, Code::new(7, 0xe847_a12f_816e_f3c8)), (0x5B6_7BC1, Code::new(7, 0xb841_9789_2206_662f)),
    (0x5B6_D9CA, Code::new(8, 0x1a97_5d69_dd5f_88a7)), (0x5B6_D9D2, Code::new(8, 0x0f17_3d03_d3d3_83eb)),
    (0x5BC_2A2C, Code::new(6, 0xd8dc_d4a2_9b68_09f9)), (0x5BC_2A32, Code::new(6, 0xd7eb_4dfd_7cfa_963f)),
    (0x5BF_A640, Code::new(6, 0x3e3c_404b_3ee2_9795)), (0x5BF_A648, Code::new(7, 0xabaf_507a_79f9_aa94)),
    (0x5EF_BD20, Code::new(6, 0xb109_c854_0348_5c06)), (0x5EF_BD28, Code::new(6, 0xfb6b_d877_81e4_04f2)),
];

/// The menus and HUD are designed for 3840x2160: the factor that lays them out for a screen at least that big in both
/// directions. Below 16:9 the width decides (by height alone, 4:3 got 2880 wide and menu columns overlapped).
fn ui_scale(w: u32, h: u32) -> f64 {
    (2160.0 / h as f64).max(3840.0 / w as f64).max(1.0)
}

/// K = UI size multiplier (UI drawn 1/K the size); None = leave the UI alone.
fn hud_k(o: &Options) -> Option<f64> {
    let (rx, ry) = o.res;
    // 4K proportions (ui_scale), then hud_scale on top: 0.8 = 20% smaller. The UI target
    // can't be wider or taller than 16384 (the largest 2D texture), so very wide screens get a slightly larger UI.
    let k = (ui_scale(rx, ry) / o.hud_scale.unwrap_or(1.0)).min(16384.0 / rx.max(ry) as f64);
    if (k - 1.0).abs() > 1e-3 {
        return Some(k);
    }
    // The scaled UI path also aligns the pause map ring off 16:9.
    (rx * 9 != ry * 16).then_some(1.01)
}

/// Tiny assembler: bytes at RVA `at`, rel32 to RVAs or to labels resolved by `done`.
struct Asm {
    at: usize,
    c: Vec<u8>,
    labels: Vec<(&'static str, usize)>,
    fix: Vec<(usize, &'static str)>,
}
impl Asm {
    fn b(&mut self, h: &str) -> &mut Self {
        self.c.extend(hex(h));
        self
    }
    fn raw(&mut self, code: &[u8]) -> &mut Self {
        self.c.extend(code);
        self
    }
    fn d(&mut self, v: u32) -> &mut Self {
        self.c.extend(v.to_le_bytes());
        self
    }
    fn to(&mut self, rva: usize) -> &mut Self {
        let n = self.at + self.c.len() + 4;
        self.c.extend(rel(rva, n));
        self
    }
    fn j(&mut self, op: &str, l: &'static str) -> &mut Self {
        self.b(op);
        self.fix.push((self.c.len(), l));
        self.c.extend([0; 4]);
        self
    }
    fn l(&mut self, l: &'static str) -> &mut Self {
        self.labels.push((l, self.c.len()));
        self
    }
    /// disp32 to `rva` for an instruction that has one imm8 after the displacement
    fn to_imm(&mut self, rva: usize) -> &mut Self {
        let n = self.at + self.c.len() + 5;
        self.c.extend(rel(rva, n));
        self
    }
    /// cmp byte [rip+rva], 0
    fn cmp0(&mut self, rva: usize) -> &mut Self {
        self.cmp_b(rva, 0)
    }
    /// cmp byte [rip+rva], imm8
    fn cmp_b(&mut self, rva: usize, imm: u8) -> &mut Self {
        self.b("803d");
        let n = self.at + self.c.len() + 5;
        self.c.extend(rel(rva, n));
        self.c.push(imm);
        self
    }
    fn rva(&self, l: &str) -> usize {
        self.at + self.labels.iter().find(|x| x.0 == l).unwrap().1
    }
    fn resolve(&mut self) {
        for (p, l) in std::mem::take(&mut self.fix) {
            let t = self
                .labels
                .iter()
                .find(|x| x.0 == l)
                .unwrap_or_else(|| panic!("label {l}"))
                .1;
            self.c[p..p + 4].copy_from_slice(&rel(t, p + 4));
        }
    }
    /// r10d = [[reg+0xb0]] when that is a plausible pointer; jump to `yes` for the hud/minimap hashes, else `no`.
    fn hud_hash(&mut self, rcx: bool, yes: &'static str, no: &'static str) -> &mut Self {
        self.b(if rcx {
            "4c8b91b0000000"
        } else {
            "4c8b96b0000000"
        }) // mov r10, [rcx/rsi+0xb0]
        .b("4981fa00000100")
        .j("0f82", no) // cmp r10, 0x10000; jb
        .b("49bbffffffffff7f0000")
        .b("4d39da")
        .j("0f87", no) // cmp r10, 0x7fffffffffff; ja
        .b("41f6c207")
        .j("0f85", no) // test r10b, 7; jnz
        .b("458b12"); // mov r10d, [r10]
        for h in HUD_HASHES {
            self.b("4181fa").d(h).j("0f84", yes);
        }
        self.j("e9", no)
    }
}

// The UI plane and the map must change coordinate systems together: one byte beside the HUD switch says that the
// plane has the UI's size, which is the case once the back buffers' block holds it ([`interface`]).
const PLANE_FLAG: usize = 0x29;

/// Whether the UI plane can be given the UI's size: asked for, at the default scale, at the two sizes it was seen at.
pub fn plane_supported(o: &Options) -> bool {
    o.plane
        && o.hud_scale.is_none()
        && matches!(
            (o.res, ui_size(o)),
            ((2560, 1080), (5120, 2160)) | ((3440, 1440), (5160, 2160))
        )
}

impl Asm {
    fn keep_ui_size(&mut self, plane: bool, target: &'static str) -> &mut Self {
        if plane {
            let flag = self.at + PLANE_FLAG;
            self.cmp_b(flag, 1).j("0f84", target);
        }
        self.cmp_b(SETTINGS_APPLY, 0x41).j("0f84", target)
    }
}

/// The HUD stub page at RVA `at`: (its bytes, the jumps into it). Page layout: 8 thread ids (threads inside a
/// hud/minimap update), the scaled UI size (+0x20), the switch byte (+0x28, 0), then code. Switch 0: every read of the UI size returns the scaled size; the game then sizes
/// every movie's render target and viewport for it and draws it back over the screen. 1: everything native.
/// 2: like 0, but only threads inside a hud/minimap update.
type Stubs = (Vec<u8>, Vec<Patch>);

fn hud_stubs(w: u32, h: u32, k: f64, at: usize, plane: bool, take: Take) -> Result<Stubs, usize> {
    let (tids, gs, off) = (at, at + 0x20, at + 0x28);
    let r = |v: f64| v.round() as u32;
    let mut a = Asm {
        at,
        c: vec![0; 0x20],
        labels: vec![],
        fix: vec![],
    };
    a.d(r(w as f64 * k)).d(r(h as f64 * k)).c.resize(0x80, 0);
    // chk: ZF = the current thread is in a hud/minimap update. Keeps every register but the flags.
    a.l("chk").b("50").b("658b042548000000"); // push rax; mov eax, gs:[0x48] (thread id)
    for i in 0..8 {
        a.b("3b05").to(tids + 4 * i).j("0f84", "chk_y");
    }
    a.b("58c3").l("chk_y").b("58c3");
    // HUD_UPDATE entry: hud/minimap wrappers run the original with this thread's id in a free slot.
    let upd = taken(take, HUD_UPDATE)?;
    // Pause map overlays (see pause_map) were given the target map size ((w, h) without the UI plane, (3840, 2160) with
    // it) before their movie existed: while the movie viewport (movie +0xa8, ints) is still the scaled size,
    // flag the viewport for re-apply (+0xcc |= 0x40).
    let (sw, sh) = (r(w as f64 * k), r(h as f64 * k));
    let pair = |x: u32, y: u32| (x as f32).to_bits() as u64 | ((y as f32).to_bits() as u64) << 32;
    a.l("upd")
        .b("4c8b91a0000000")
        .b("49bb")
        .c
        .extend(pair(w, h).to_le_bytes());
    a.cmp0(SERIES_S_UI)
        .j("0f84", "upd_chk")
        .keep_ui_size(plane, "upd_hash")
        .b("49bb")
        .c
        .extend(pair(3840, 2160).to_le_bytes());
    a.l("upd_chk")
        .b("4d39da")
        .j("0f85", "upd_hash") // mov r10, [rcx+0xa0]; cmp r10, r11; jne
        .b("4c8b91c0000000")
        .b("4d85d2")
        .j("0f84", "upd_hash")
        .b("49bb")
        .c
        .extend((sw as u64 | (sh as u64) << 32).to_le_bytes());
    a.b("4d399aa8000000")
        .j("0f85", "upd_hash")
        .b("8089cc00000040"); // cmp [movie+0xa8], (sw, sh) ints; jne; or byte [rcx+0xcc], 0x40
    a.l("upd_hash")
        .hud_hash(true, "upd_hud", "upd_orig")
        .l("upd_orig")
        .raw(&upd)
        .b("e9")
        .to(HUD_UPDATE.0 + upd.len())
        .l("upd_hud")
        .b("534883ec20")
        .b("65448b0c2548000000") // push rbx; sub rsp, 0x20; mov r9d, gs:[0x48]
        .b("488d1d")
        .to(tids)
        .b("4531db") // lea rbx, [tids]; xor r11d, r11d
        .l("upd_s1")
        .b("31c0")
        .b("f0460fb10c9b")
        .j("0f84", "upd_s2") // xor eax, eax; lock cmpxchg [rbx+r11*4], r9d
        .b("41ffc3")
        .b("4183fb08")
        .j("0f82", "upd_s1")
        .b("31db")
        .j("e9", "upd_s3") // no free slot: rbx = 0
        .l("upd_s2")
        .b("4a8d1c9b") // lea rbx, [rbx+r11*4]
        .l("upd_s3")
        .j("e8", "upd_orig")
        .b("4885db")
        .j("0f84", "upd_s4")
        .b("c70300000000") // free the slot
        .l("upd_s4")
        .b("4883c4205bc3");
    let mut p: Vec<Patch> = vec![];
    // Each load: (flags kept) the scaled copy while the switch is 0 (or 2 on a hud/minimap update thread), else the real one.
    for place in HUD_SITES {
        let site = place.0;
        let ins = taken(take, place)?;
        let n = ins.len();
        let d = if n == 10 { 5 } else { n - 4 }; // vpinsrd carries an imm8 after the displacement
        let target = (site + n)
            .wrapping_add_signed(i32::from_le_bytes(ins[d..d + 4].try_into().unwrap()) as isize);
        if target != UI_SIZE && target != UI_SIZE + 4 {
            return Err(site);
        }
        let stub = at + a.c.len();
        // per-site labels: the three forward jumps are patched by hand below
        a.b("9c"); // pushfq
        a.cmp0(off).b("0f84").d(0); // cmp byte [off], 0; je scaled
        let j0 = a.c.len();
        a.b("803d").to_imm(off).b("02").b("0f85").d(0); // cmp byte [off], 2; jne native
        let j1 = a.c.len();
        let chk = a.rva("chk");
        a.b("e8").to(chk).b("0f85").d(0); // call chk; jne native
        let j2 = a.c.len();
        for (i, src) in [gs + (target - UI_SIZE), target].into_iter().enumerate() {
            let here = a.c.len();
            let set = |a: &mut Asm, j: usize| {
                a.c[j - 4..j].copy_from_slice(&((here - j) as u32).to_le_bytes())
            };
            if i == 0 {
                set(&mut a, j0);
            } else {
                set(&mut a, j1);
                set(&mut a, j2);
            }
            a.b("9d"); // popfq
            let s = a.c.len();
            a.c.extend(&ins);
            let next = at + a.c.len();
            a.c[s + d..s + d + 4].copy_from_slice(&rel(src, next));
            a.b("e9").to(site + n);
        }
        let mut j = vec![0xe9];
        j.extend(rel(stub, site + 5));
        j.resize(n, 0x90);
        p.push((site, ins, j));
    }
    pause_map(
        &mut a,
        &mut p,
        (w, h),
        (r(w as f64 * k), r(h as f64 * k)),
        plane,
        take,
    )?;
    for place in HUD_DEPTH {
        p.push((place.0, taken(take, place)?, vec![0x90; 6]));
    }
    a.resolve();
    assert!(a.c.len() <= HUD_MEM);
    let mut j = vec![0xe9];
    j.extend(rel(a.rva("upd"), HUD_UPDATE.0 + 5));
    j.resize(upd.len(), 0x90);
    p.push((HUD_UPDATE.0, upd, j));
    Ok((a.c, p))
}

// ---- pause map under the scaled UI ----
// The map is a 3D view plus two overlay movies (blips, player, route), all sized from the UI size, while its cursor
// ring lives in a 16:9 stage centred in the UI. With the scaled UI the camera drew a UI-sized window into the screen
// (map zoomed about the top-left, player at K x the centre). Fix: the camera window and the overlay movies get the
// native size when they were handed the scaled UI size, and the cursor keeps its UI position in 16:9-stage px (+0x140
// of the cursor, which the ring's UI binding reads) while every game reader of it gets camera (native) px.
/// Set on Series S, where the UI (pause map included) is drawn into its own plane: UI-sized, scaled to the screen.
const SERIES_S_UI: usize = 0xA9438F4;
/// `frame_settings_mgr_apply`, whose first byte is 0x41 as the title has it (push r15). `apps/leonida` hooks' detour of
/// it (`leonida_hle::settings`) keeps `uiResolution` at 3840x2160, and the pause map overlays then project in that
/// size instead of the scaled UI size.
const SETTINGS_APPLY: usize = 0x1D70C40;
/// vinsertps xmm0, xmm2, xmm3, 0x10: SetWindow (w, h)
const MAP_CAM: Place = (0xAC_A563, Code::new(6, 0x1ebe_973c_634e_37a5));
/// vinsertps xmm6, xmm7, xmm6, 0x10: overlay size
const MAP_OVERLAYS: Place = (0x2A6_0E7D, Code::new(6, 0xefd4_97ed_ac57_b660));
/// Map window from the UI size (pause map) or constants.
const MAP_WINDOW: Place = (0x183_3EA0, Code::new(7, 0xe38b_e9e4_3fe7_b282));
/// vmovss xmm1, [rbx]; lea rsi, [rdi+0x140]
const CURSOR_X: Place = (0x232_4701, Code::new(11, 0x6c97_75b9_f5c9_7c1e));
/// vmovss xmm1, [rbx+4]
const CURSOR_Y: Place = (0x232_4714, Code::new(5, 0xf543_d39b_6a9b_cf45));
/// px for the map renderer 0x2a7ebe0: vmovsd xmm0, [rsi]; lea rdx, [rsp+0x40]; vmovaps [rdx], xmm0
const CURSOR_DRAW: Place = (0x232_474A, Code::new(13, 0xf22a_6a14_0e10_d1c2));
/// Loads of the cursor's +0x140 (place, xmm, camera px; false = UI px for the normaliser that divides by it).
const CURSOR_READS: [(Place, u8, bool); 5] = [
    ((0x232_4F1D, Code::new(8, 0xa0b4_1db5_5ddb_4a37)), 0, true), // pick 0x2a7eb60
    ((0x232_2FEC, Code::new(8, 0x9c10_0adf_d15a_b744)), 0, true), // hover / blip hit 0x2324d50
    ((0x232_40FA, Code::new(8, 0xa0b4_1db5_5ddb_4a37)), 0, true), // getter 0x23240d0 (marker placement)
    ((0x232_415D, Code::new(8, 0xe820_ef57_e220_6801)), 6, true), // query 0x22da890
    ((0x232_4356, Code::new(8, 0xa0b4_1db5_5ddb_4a37)), 0, false), // normaliser 0x2324330 (px / UI size)
];
// With the render size equal to the output size (an upscaler at its native size) the game gives the HUD the render-sized
// 3D depth buffer, which cut prompts and the rest of the scaled HUD off outside it. NOP the two `jne`s that choose it, so
// the game always allocates its own HUD depth (at the UI size) and hands that out, as it already does when it upscales.
const HUD_DEPTH: [Place; 2] = [
    (0x31_A7DC, Code::new(6, 0xd165_1057_aae0_d11e)), // getter: native size -> scene depth
    (0x1ED_BA18, Code::new(6, 0xf5b9_35a8_036b_135b)), // allocation: native size -> no HUD depth
];

/// The renderer converts camera px to and from window units with the map window (renderer +0x19a44), which stays
/// UI-sized, while its camera (+0x1a4e0, size at +0x1ac00) has the native size: locking stored the anchor at 1/K of the
/// screen and every 2D/3D toggle while locked threw the view toward the top-left. These read the camera's size instead
/// (the same as the window on Series S, where the camera keeps the UI size).
/// (place, where the size is in the camera, for the offset in the last four bytes of the instruction)
const MAP_CAM_SIZE: [(Place, u32); 5] = [
    ((0x2A7_D60B, Code::new(8, 0x5dae_dc38_c753_bd0d)), 0x1AC00), // project 0x2a7d600: px / size
    ((0x2A7_D664, Code::new(8, 0x6898_a43c_fd70_f4dd)), 0x1AC00), // unproject 0x2a7d660: units * size
    ((0x2A7_D822, Code::new(8, 0x527e_aac5_78c5_144c)), 0x1AC00), // pick 0x2a7d690, 2D branch: x / w
    ((0x2A7_D82E, Code::new(8, 0x44d7_40d7_7f36_4c90)), 0x1AC04), // ... y / h
    ((0x22C_76D2, Code::new(7, 0x1271_82a6_da16_42af)), 0x1AC00), // visible area 0x22c76a0: unprojects (0, 0) and (w, h)
];

#[rustfmt::skip]
fn pause_map(a: &mut Asm, p: &mut Vec<Patch>, (w, h): (u32, u32), (sw, sh): (u32, u32), plane: bool, take: Take) -> Result<(), usize> {
    let pair = |x: u32, y: u32| (x as f32).to_bits() as u64 | ((y as f32).to_bits() as u64) << 32;
    // A jump at the place to the code that comes next; gives the code that was there and what follows it.
    let mut hook = |a: &mut Asm, place: Place| -> Result<(Vec<u8>, usize), usize> {
        let old = taken(take, place)?;
        let mut j = vec![0xe9];
        j.extend(rel(a.at + a.c.len(), place.0 + 5));
        j.resize(old.len(), 0x90);
        let back = place.0 + old.len();
        p.push((place.0, old.clone(), j));
        Ok((old, back))
    };
    // The original vinsertps, then xmm0 / xmm6 low pair (sw, sh) -> (w, h) without the UI plane; with it keep (sw, sh)
    // unless SETTINGS_APPLY is detoured to keep 3840x2160, in which case map to (3840, 2160).
    for (site, x, sx, set, done) in [
        (MAP_CAM, 0, "cam_s", "cam_set", "cam_done"),
        (MAP_OVERLAYS, 6, "ovl_s", "ovl_set", "ovl_done"),
    ] {
        let (old, back) = hook(a, site)?;
        a.raw(&old).b("9c5051").b(if x == 0 { "c4e1f97ec0" } else { "c4e1f97ef0" }) // pushfq; push rax; push rcx; vmovq rax, xmm
            .b("48b9").c.extend(pair(sw, sh).to_le_bytes());
        a.b("4839c8").j("0f85", done) // cmp rax, rcx; jne done
            .cmp0(SERIES_S_UI).j("0f85", sx)
            .b("48b8").c.extend(pair(w, h).to_le_bytes());
        a.j("e9", set).l(sx).keep_ui_size(plane, done)
            .b("48b8").c.extend(pair(3840, 2160).to_le_bytes());
        a.l(set).b(if x == 0 { "c4e3f922c000" } else { "c4e3c922f000" }).l(done).b("59589d").b("e9").to(back);
    }
    // Store: UI px -> 16:9-stage px (3840x2160, shown at scale s and offset o). Map renderer and readers: stage px -> camera px.
    let (old, back) = hook(a, CURSOR_X)?;
    a.raw(&old[..4]).j("c5f25c0d", "map_ox").j("c5f2590d", "map_is").raw(&old[4..]).b("e9").to(back);
    let (old, back) = hook(a, CURSOR_Y)?;
    a.raw(&old).j("c5f25c0d", "map_oy").j("c5f2590d", "map_is").b("e9").to(back);
    let (old, back) = hook(a, CURSOR_DRAW)?;
    // Camera px = stage px + offset, times (w/sw, h/sh) without the UI plane; with it keep UI px unless 3840x2160 is kept.
    a.raw(&old[..4]).j("c5f85905", "map_s").j("c5f85805", "map_o").b("9c").cmp0(SERIES_S_UI).j("0f85", "draw_s")
        .j("c5f85905", "map_f").j("e9", "draw_done")
        .l("draw_s").keep_ui_size(plane, "draw_done").j("c5f85905", "map_fs")
        .l("draw_done").b("9d").raw(&old[4..]).b("e9").to(back);
    const READ_S: [(&str, &str); 5] = [
        ("rd_s0", "rd_d0"), ("rd_s1", "rd_d1"), ("rd_s2", "rd_d2"), ("rd_s3", "rd_d3"), ("rd_s4", "rd_d4"),
    ];
    for (i, (place, x, cam)) in CURSOR_READS.into_iter().enumerate() {
        let (old, back) = hook(a, place)?;
        a.raw(&old).j(if x == 0 { "c5f85905" } else { "c5c85935" }, "map_s").j(if x == 0 { "c5f85805" } else { "c5c85835" }, "map_o");
        if cam {
            let mul = if x == 0 { "c5f85905" } else { "c5c85935" };
            a.b("9c").cmp0(SERIES_S_UI).j("0f85", READ_S[i].0)
                .j(mul, "map_f").j("e9", READ_S[i].1)
                .l(READ_S[i].0).keep_ui_size(plane, READ_S[i].1).j(mul, "map_fs")
                .l(READ_S[i].1).b("9d");
        }
        a.b("e9").to(back);
    }
    // The overlay movies are created UI-sized before the map gets its window and the size setter above runs only on a
    // later resize: when MAP_WINDOW (rcx = map) leaves the map with the scaled UI size, its two overlay wrappers
    // (map+0x198f0 +0x38 / +0x90) still at that size get the target map size and their viewport re-applied (+0xcc |= 0x40).
    let (old, back) = hook(a, MAP_WINDOW)?;
    a.b("53").b("4889cb").b("4883ec20").j("e8", "mw_orig") // push rbx; mov rbx, rcx; sub rsp, 0x20; call original
        .b("4c8b93349a0100").b("49bb").c.extend(pair(sw, sh).to_le_bytes()); // mov r10, [rbx+0x19a34]; mov r11, (sw, sh)
    a.b("4d39da").j("0f85", "mw_done") // cmp r10, r11; jne done
        .b("48ba").c.extend(pair(w, h).to_le_bytes());
    a.cmp0(SERIES_S_UI).j("0f84", "mw_set")
        .keep_ui_size(plane, "mw_done")
        .b("48ba").c.extend(pair(3840, 2160).to_le_bytes());
    a.l("mw_set");
    for (off, next) in [("28990100", "mw_n1"), ("80990100", "mw_done")] {
        a.b("488b8b").b(off).b("4885c9").j("0f84", next) // mov rcx, [rbx+0x198f0+0x38 / 0x90]; test rcx, rcx; jz
            .b("4c3999a0000000").j("0f85", next) // cmp [rcx+0xa0], r11; jne
            .b("488991a0000000").b("488991a8000000").b("8089cc00000040"); // mov [rcx+0xa0], rdx; mov [rcx+0xa8], rdx; or byte [rcx+0xcc], 0x40
        if next == "mw_n1" { a.l("mw_n1"); }
    }
    a.l("mw_done").b("4883c4205bc3") // add rsp, 0x20; pop rbx; ret
        .l("mw_orig").raw(&old).b("e9").to(back);
    for (place, size) in MAP_CAM_SIZE {
        let old = taken(take, place)?;
        let mut new = old.clone();
        new[old.len() - 4..].copy_from_slice(&size.to_le_bytes());
        p.push((place.0, old, new));
    }
    let (ox, oy) = (((sw as f64 - sh as f64 * 16.0 / 9.0) / 2.0).max(0.0), ((sh as f64 - sw as f64 * 9.0 / 16.0) / 2.0).max(0.0));
    a.c.resize((a.c.len() + 15) & !15, 0xcc);
    a.l("map_o").l("map_ox").c.extend(f32b(ox));
    a.l("map_oy").c.extend(f32b(oy));
    a.c.extend([0; 8]);
    a.l("map_f");
    for v in [w as f64 / sw as f64, h as f64 / sh as f64, 1.0, 1.0] { a.c.extend(f32b(v)); }
    a.l("map_fs");
    for v in [3840.0 / sw as f64, 2160.0 / sh as f64, 1.0, 1.0] { a.c.extend(f32b(v)); }
    // Below 16:9 (or a UI under 2160 high) the stage is shown smaller than 3840x2160: the cursor ring sat at s x its spot.
    let s = (sw as f64).min(sh as f64 * 16.0 / 9.0) / 3840.0;
    a.l("map_s");
    for v in [s, s, 1.0, 1.0] { a.c.extend(f32b(v)); }
    a.l("map_is").c.extend(f32b(1.0 / s));
    Ok(())
}

/// The addresses [`alloc_near`] tries, nearest first on each side and all within rel32 reach of the whole image: above
/// it, then below. Windows can load the game so high that nothing fits above it.
fn near_addresses(base: usize, size: usize, bytes: usize) -> impl Iterator<Item = usize> {
    const GRANULE: usize = 0x10000;
    let above = (base + size).next_multiple_of(GRANULE);
    let below = base - base % GRANULE;
    let room = bytes.next_multiple_of(GRANULE);
    (0..0x4000)
        .map(move |i| above + i * GRANULE)
        .chain((0..0x4000).map_while(move |i| {
            below
                .checked_sub(room + i * GRANULE)
                .filter(|&a| a >= GRANULE)
        }))
}

/// Fresh memory for code and the words it changes, within rel32 reach of the game's image of `size` bytes at `base`.
/// Never freed.
pub fn alloc_near(base: usize, size: usize, bytes: usize) -> Option<usize> {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc,
    };
    near_addresses(base, size, bytes).find_map(|a| {
        // SAFETY: a fresh allocation at a free address, or null.
        let p = unsafe {
            VirtualAlloc(
                a as *const _,
                bytes,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
        };
        (!p.is_null()).then_some(p as usize)
    })
}

/// Camera field of view multiplier.
fn fov(scale: f64, take: Take) -> List {
    let orig = taken(take, FOV_HOOK)?;
    let mut j = vec![0xe9];
    j.extend(rel(CAVE2, FOV_HOOK.0 + 5));
    j.extend([0x90; 3]);
    let cave = fov_cave(scale, &orig);
    Ok(vec![
        (CAVE2, vec![0xcc; cave.len()], cave),
        (FOV_HOOK.0, orig, j),
    ])
}

/// The UI size (the output times hud_k).
pub fn ui_size(o: &Options) -> (u32, u32) {
    let res = o.res;
    hud_k(o).map_or(res, |k| {
        (
            (res.0 as f64 * k).round() as u32,
            (res.1 as f64 * k).round() as u32,
        )
    })
}

/// Everything the options ask for, with the HUD's page at the offset `hud_at`.
pub(crate) fn patch_list(o: &Options, hud_at: usize, take: Take) -> List {
    let mut p = resolution(o.res, ui_size(o), take)?;
    if let Some(scale) = o.fov {
        p.extend(fov(scale, take)?);
    }
    p.extend(interface(o, hud_at, take)?);
    Ok(p)
}

/// Offsets of the patches whose expected bytes are not there.
pub(crate) fn differing(p: &[Patch], read: &dyn Fn(usize, usize) -> Option<Vec<u8>>) -> Vec<usize> {
    p.iter()
        .filter(|(at, old, _)| read(*at, old.len()).as_ref() != Some(old))
        .map(|x| x.0)
        .collect()
}

pub(crate) fn offsets(v: &[usize]) -> String {
    let mut s = v
        .iter()
        .take(8)
        .map(|a| format!("title+{a:#x}"))
        .collect::<Vec<_>>()
        .join(", ");
    if v.len() > 8 {
        s += &format!(" and {} more", v.len() - 8);
    }
    s
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
