// The end of the module that has the usual engine's bound for sparkles (`classic/modules.rs`, made by `build.rs`): its program and numbers, for
// `render/sparkles.rs`.

/// (What it holds is this engine's to give back.)
fn hand_over(_: Option<Clamps>) {}

/// Words its program is given, and the marks among them.
pub const WORDS: usize = 12;
pub const VALID: u32 = 1;
pub const INVERTED: u32 = 2;

/// The words for a picture of `render`; `scale`: of how it moved, to its pixels.
pub fn words(clamps: &Clamps, render: [u32; 2], scale: [f32; 2], pre_exposure: f32, marks: u32) -> [u32; WORDS] {
    [
        render[0],
        render[1],
        scale[0].to_bits(),
        scale[1].to_bits(),
        clamps.high.unwrap_or(DEFAULT_K).to_bits(),
        clamps.alpha.to_bits(),
        (1.0 / pre_exposure).to_bits(),
        DEPTH_TOLERANCE.to_bits(),
        marks,
        RELEASE,
        (1.0 / clamps.low.unwrap_or(DEFAULT_K_LOW)).to_bits(),
        DARKEST_RAISED.to_bits(),
    ]
}

/// The program; the count of what it changed is at `u0` of `space1`.
pub fn code(clamps: &Clamps) -> Result<Vec<u8>, String> {
    let counts = "RWByteAddressBuffer changed : register(u3);";
    let text = shader(clamps.high.is_some(), clamps.low.is_some());
    assert!(text.contains(counts), "the usual engine's program for sparkles is another");
    let text = text.replace(counts, "RWByteAddressBuffer changed : register(u0, space1);");
    crate::classic::host::compile(&text, windows::core::s!("main"), windows::core::s!("cs_5_1")).map_err(|e| format!("its program does not compile: {e}"))
}
