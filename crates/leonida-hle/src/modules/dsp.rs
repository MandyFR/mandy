//! The console's audio DSP (`chad.dll`): streams that convolve blocks of
//! float samples with an impulse response (reverb), or run other block
//! transforms, on a coprocessor.
//!
//! A title connects once with a memory block for the DSP, activates
//! streams, and submits one command per block (gains, an input and an
//! output buffer). Activation hands back a status block whose second word is
//! the ticket of the last completed command and whose fourth is its result;
//! the title checks it one block later and treats a late command as an
//! overrun. Commands complete when submitted here.
//!
//! Mono 1024-sample convolution streams are computed on the CPU using
//! partitioned frequency-domain convolution ([`convolution`]) with a 1024-point
//! real-to-complex and complex-to-real FFT ([`fft`]). Unsupported stream kinds,
//! channel counts, or block sizes output silence.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering, fence};
use std::sync::{Mutex, OnceLock};

mod convolution;
mod fft;

use convolution::ConvolutionState;

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;

const CONVOLUTION: u32 = 1;
/// Option bits that need a stereo stream, and one convolution refuses.
const STEREO_OPTIONS: u32 = 2 | 8;
const NOT_FOR_CONVOLUTION: u32 = 4;

const BLOCK_SIZE: usize = 1024;

/// Whether the CPU convolution reverb is enabled. Read once so the audio
/// command path does not query the process environment for every block.
fn reverb_enabled_value(value: Option<&str>) -> bool {
    !value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        )
    })
}

/// `LEONIDA_DSP_REVERB_SCALE`: what the convolution's output is multiplied
/// by (0 to 4; 1 when unset or not a number). For comparing by ear: whether
/// the inverse transform's scale (`fft::IFFT_SCALE`, twice the one that undoes
/// an unscaled forward transform) is the console's is not known. The loudest
/// sample of each response, said when its stream starts, helps to tell.
fn reverb_scale_value(value: Option<&str>) -> f32 {
    value.and_then(|v| v.trim().parse::<f32>().ok()).filter(|s| (0.0..=4.0).contains(s)).unwrap_or(1.0)
}

fn reverb_scale() -> f32 {
    static SCALE: OnceLock<f32> = OnceLock::new();
    *SCALE.get_or_init(|| {
        let scale = reverb_scale_value(std::env::var("LEONIDA_DSP_REVERB_SCALE").ok().as_deref());
        if scale != 1.0 {
            tracing::info!(scale, "audio DSP: the reverb is scaled (LEONIDA_DSP_REVERB_SCALE)");
        }
        scale
    })
}

/// Says the length and the loudest sample of a new stream's response, for the
/// first few.
fn say_response(conv: &ConvolutionState) {
    static SAID: AtomicU32 = AtomicU32::new(0);
    if SAID.fetch_add(1, Ordering::Relaxed) < 8 {
        tracing::info!(
            partitions = conv.partitions(),
            loudest = format_args!("{:.4}", conv.loudest()),
            "audio DSP: a reverb starts; its response's loudest sample, as an unscaled transform's inverse gives it \
             (LEONIDA_DSP_REVERB_SCALE)"
        );
    }
}

fn reverb_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let enabled = reverb_enabled_value(std::env::var("LEONIDA_DSP_REVERB").ok().as_deref());
        if !enabled {
            tracing::info!("audio DSP: CPU convolution reverb disabled; passing dry input through");
        }
        enabled
    })
}

/// Whether an input block that overlaps its output block is copied before
/// the output is written (`LEONIDA_DSP_INPUT_COPY`, on unless `0`, `off`,
/// `false` or `no`).
fn input_copy() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| reverb_enabled_value(std::env::var("LEONIDA_DSP_INPUT_COPY").ok().as_deref()))
}

/// Whether two `BLOCK_SIZE` sample blocks share any sample.
fn blocks_overlap(input: *const f32, output: *mut f32) -> bool {
    let bytes = BLOCK_SIZE * size_of::<f32>();
    let (a, b) = (input as usize, output as usize);
    a < b.saturating_add(bytes) && b < a.saturating_add(bytes)
}

/// Counts blocks whose input and output overlap; the total is logged at INFO
/// the 1st, 2nd, 4th, 8th... time.
fn count_in_place() {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::info!(
            count = n,
            switch = "LEONIDA_DSP_INPUT_COPY",
            "audio DSP: blocks with overlapping input and output read whole before writing"
        );
    }
}

/// Runs `process` on one block of the title's samples. The CPU convolution
/// already reads its whole input before it writes, but the dry bypass
/// (`LEONIDA_DSP_REVERB=0`) writes sample `i` as it reads it: with an output
/// that starts a few samples after its input, each write overwrites input
/// still to be read. With `copy` (`LEONIDA_DSP_INPUT_COPY`), an input that
/// overlaps its output is first read whole into our own block, so the result
/// is the one separate buffers give, and no shared and mutable view of the
/// same samples coexist. Adapted from skuza-oss/vodka v0.7.1,
/// GPL-3.0-or-later.
///
/// # Safety
/// `input` and `output` each hold `BLOCK_SIZE` samples.
unsafe fn run_block(input: *const f32, output: *mut f32, copy: bool, process: impl FnOnce(&[f32], &mut [f32])) {
    let copied;
    let input: &[f32] = if copy && blocks_overlap(input, output) {
        count_in_place();
        // SAFETY: the caller's `BLOCK_SIZE` input block.
        copied = unsafe { input.cast::<[f32; BLOCK_SIZE]>().read_unaligned() };
        &copied
    } else {
        // SAFETY: as above.
        unsafe { std::slice::from_raw_parts(input, BLOCK_SIZE) }
    };
    // SAFETY: the caller's `BLOCK_SIZE` output block.
    let output = unsafe { std::slice::from_raw_parts_mut(output, BLOCK_SIZE) };
    process(input, output);
}

/// Dry bypass for a convolution stream, preserving the DSP command's gain ramp.
fn dry_passthrough(input: &[f32], output: &mut [f32], gains: [f32; 2]) {
    let gain_step = (gains[1] - gains[0]) / (BLOCK_SIZE as f32);
    for i in 0..BLOCK_SIZE {
        output[i] = input[i] * (gains[0] + gain_step * i as f32);
    }
}

pub struct Dsp {
    max_streams: u32,
    active: Mutex<u32>,
}

/// What activation describes.
#[repr(C, packed)]
pub struct StreamDesc {
    kind: u32,
    options: u32,
    frames: u32,
    channels: u32,
    ir_floats: u32,
    ir: *const f32,
}

/// The status block a stream's owner polls.
#[repr(C)]
pub struct Status {
    submitted: u32,
    completed: u32,
    reserved: u32,
    result: HRESULT,
}

pub struct Stream {
    dsp: *mut Dsp,
    frames: u32,
    channels: u32,
    status: Box<Status>,
    convolution: Option<ConvolutionState>,
    /// When its last block came.
    last: Option<std::time::Instant>,
}

/// One block of work.
#[repr(C)]
pub struct Command {
    gains: [f32; 2],
    input: *const f32,
    output: *mut f32,
    reserved: u64,
}

pub extern "system" fn XDspConnectWithMaximumStreamLimit(
    base: *mut c_void,
    base_length: u32,
    ir_seconds: u32,
    max_streams: u32,
    max_channels: u32,
    out: *mut *mut Dsp,
) -> HRESULT {
    if base.is_null()
        || !(0x1_0000..=0x1F40_0000).contains(&base_length)
        || ir_seconds > 0x80
        || max_streams > 0x100
        || max_channels > 2
    {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return E_POINTER;
    }
    tracing::debug!(
        base_length,
        ir_seconds,
        max_streams,
        max_channels,
        "audio DSP: connected"
    );
    let dsp = Box::new(Dsp {
        max_streams,
        active: Mutex::new(0),
    });
    // SAFETY: checked non-null.
    unsafe { out.write(Box::into_raw(dsp)) };
    S_OK
}

pub extern "system" fn XDspDisconnect(dsp: *mut Dsp) -> HRESULT {
    if dsp.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspConnectWithMaximumStreamLimit`; disconnected
    // once, after its streams.
    drop(unsafe { Box::from_raw(dsp) });
    S_OK
}

fn valid(desc: &StreamDesc) -> bool {
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    let shape = if kind == CONVOLUTION {
        (1..=2).contains(&channels)
            && matches!(frames, 0x200 | 0x400)
            && options & NOT_FOR_CONVOLUTION == 0
    } else {
        channels == 1 && matches!(frames, 0x200 | 0x400 | 0x800)
    };
    shape && (options & STEREO_OPTIONS == 0 || channels == 2)
}

pub extern "system" fn XDspActivate(
    dsp: *mut Dsp,
    desc: *const StreamDesc,
    status: *mut *const Status,
    stream: *mut *mut Stream,
) -> HRESULT {
    if status.is_null() || stream.is_null() {
        return E_POINTER;
    }
    if dsp.is_null() || desc.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes its description.
    let desc = unsafe { &*desc };
    if !valid(desc) {
        return E_INVALIDARG;
    }
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    tracing::trace!(
        kind,
        options,
        frames,
        channels,
        "audio DSP stream: activated"
    );
    {
        // SAFETY: a connection from `XDspConnectWithMaximumStreamLimit`.
        let dsp = unsafe { &*dsp };
        let mut active = dsp.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active >= dsp.max_streams {
            return E_OUTOFMEMORY;
        }
        *active += 1;
    }
    let new = Box::new(Stream {
        dsp,
        frames: desc.frames,
        channels: desc.channels,
        status: Box::new(Status {
            submitted: 0,
            completed: 0,
            reserved: 0,
            result: S_OK,
        }),
        convolution: ConvolutionState::from_desc(desc).inspect(say_response),
        last: None,
    });
    // SAFETY: checked non-null.
    unsafe {
        status.write(&*new.status);
        stream.write(Box::into_raw(new));
    }
    S_OK
}

pub extern "system" fn XDspDeactivate(stream: *mut Stream) -> HRESULT {
    if stream.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspActivate`; deactivated once.
    let stream = unsafe { Box::from_raw(stream) };
    // SAFETY: the connection outlives its streams.
    let dsp = unsafe { &*stream.dsp };
    *dsp.active.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    S_OK
}

/// Processes one block and publishes completion: mono 1024-sample convolution
/// runs on the CPU; unsupported modes write silence.
pub extern "system" fn XDspSubmitCommand(
    stream: *mut Stream,
    command: *const Command,
    ticket: *mut u32,
) -> HRESULT {
    if stream.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a stream from `XDspActivate`, the title's command.
    let (stream, command) = unsafe { (&mut *stream, &*command) };
    super::audiothreads::title_thread("convolution");
    if stream.frames as usize == BLOCK_SIZE
        && let Some(last) = stream.last.replace(std::time::Instant::now())
    {
        crate::sound_log::mixer_gap(last);
    }
    if !command.output.is_null() {
        if let Some(conv) = stream.convolution.as_mut()
            && !command.input.is_null()
        {
            let gains = command.gains;
            // SAFETY: mono 1024-sample convolution stream; the title provides
            // one `BLOCK_SIZE` input block and one `BLOCK_SIZE` output block.
            crate::sound_log::convolution(|| unsafe {
                run_block(command.input, command.output, input_copy(), |input, output| {
                    if reverb_enabled() {
                        conv.process(input, output, gains.map(|g| g * reverb_scale()));
                    } else {
                        dry_passthrough(input, output, gains);
                    }
                });
            });
        } else {
            let samples = (stream.frames * stream.channels) as usize;
            // SAFETY: the title's output buffer holds one block of the stream.
            unsafe { std::ptr::write_bytes(command.output, 0, samples) };
        }
    }
    let status = &mut *stream.status;
    let next = status.submitted.wrapping_add(1);
    // SAFETY: the status block is read by title code on other threads; the
    // release fence ensures output samples are visible before `completed`.
    unsafe {
        std::ptr::write_volatile(&mut status.submitted, next);
        std::ptr::write_volatile(&mut status.result, S_OK);
        fence(Ordering::Release);
        std::ptr::write_volatile(&mut status.completed, next);
    }
    if !ticket.is_null() {
        // SAFETY: optional out parameter.
        unsafe { ticket.write(next) };
    }
    S_OK
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dsp",
        dlls: &["chad.dll"],
        exports: vec![
            hle_export!(XDspConnectWithMaximumStreamLimit),
            hle_export!(XDspDisconnect),
            hle_export!(XDspActivate),
            hle_export!(XDspDeactivate),
            hle_export!(XDspSubmitCommand),
        ],
    }
}

#[cfg(test)]
pub(super) fn test_desc(kind: u32, frames: u32, channels: u32, ir: &[f32]) -> StreamDesc {
    StreamDesc {
        kind,
        options: 0,
        frames,
        channels,
        ir_floats: ir.len() as u32,
        ir: if ir.is_empty() {
            std::ptr::null()
        } else {
            ir.as_ptr()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::fft::{FFT_SIZE, IFFT_SCALE};
    use super::*;

    #[test]
    fn the_reverb_is_scaled_only_by_a_number_in_its_range() {
        for (value, scale) in [("0.5", 0.5), (" 2 ", 2.0), ("0", 0.0), ("4", 4.0)] {
            assert_eq!(reverb_scale_value(Some(value)), scale, "{value}");
        }
        for value in [None, Some(""), Some("half"), Some("-1"), Some("4.1"), Some("NaN"), Some("inf")] {
            assert_eq!(reverb_scale_value(value), 1.0, "{value:?}");
        }
    }

    #[test]
    fn reverb_switch_defaults_on_and_accepts_off_values() {
        assert!(reverb_enabled_value(None));
        assert!(reverb_enabled_value(Some("1")));
        assert!(reverb_enabled_value(Some("true")));
        assert!(!reverb_enabled_value(Some("0")));
        assert!(!reverb_enabled_value(Some("off")));
        assert!(!reverb_enabled_value(Some(" false ")));
    }

    #[test]
    fn dry_bypass_preserves_input_and_gain_ramp() {
        let input = vec![1.0f32; BLOCK_SIZE];
        let mut output = vec![0.0f32; BLOCK_SIZE];
        dry_passthrough(&input, &mut output, [0.25, 0.75]);
        assert!((output[0] - 0.25).abs() < 1e-6);
        assert!((output[BLOCK_SIZE - 1] - (0.25 + 0.5 * 1023.0 / 1024.0)).abs() < 1e-6);
    }

    #[test]
    fn unsupported_modes_output_silence_and_publish_completion() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        let hr = XDspConnectWithMaximumStreamLimit(
            dsp_mem.as_mut_ptr().cast(),
            dsp_mem.len() as u32,
            1,
            4,
            2,
            &mut dsp,
        );
        assert_eq!(hr, S_OK);
        assert!(!dsp.is_null());

        let dummy_ir = vec![1.0f32; FFT_SIZE];
        for (kind, frames, channels, ir) in [
            (CONVOLUTION, BLOCK_SIZE as u32, 2, &[][..]),
            (CONVOLUTION, 0x200, 1, dummy_ir.as_slice()),
            (2, BLOCK_SIZE as u32, 1, &[][..]),
        ] {
            let desc = test_desc(kind, frames, channels, ir);
            let mut status_ptr = std::ptr::null();
            let mut stream = std::ptr::null_mut();
            assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, &mut stream), S_OK);
            assert!(!status_ptr.is_null());
            assert!(!stream.is_null());

            let samples = (frames * channels) as usize;
            let input = vec![1.0f32; samples];
            let mut output = vec![1.0f32; samples + 16];
            let cmd = Command {
                gains: [1.0, 1.0],
                input: input.as_ptr(),
                output: output.as_mut_ptr(),
                reserved: 0,
            };
            let mut ticket = 0u32;
            assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
            assert_eq!(ticket, 1);
            assert!(output[..samples].iter().all(|&s| s == 0.0));
            assert!(output[samples..].iter().all(|&s| s == 1.0));

            // SAFETY: `status_ptr` points to the stream's live status block until deactivation.
            let status = unsafe { &*status_ptr };
            assert_eq!(status.submitted, 1);
            assert_eq!(status.completed, 1);
            assert_eq!(status.result, S_OK);

            assert_eq!(XDspDeactivate(stream), S_OK);
        }

        assert_eq!(XDspDisconnect(dsp), S_OK);
    }

    #[test]
    fn active_mono_convolution_runs_through_submit_command() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(
            XDspConnectWithMaximumStreamLimit(
                dsp_mem.as_mut_ptr().cast(),
                dsp_mem.len() as u32,
                1,
                4,
                2,
                &mut dsp,
            ),
            S_OK
        );

        let mut ir = vec![0.0f32; FFT_SIZE];
        ir[2 * 4] = 1.0;
        let desc = test_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut status_ptr = std::ptr::null();
        let mut stream = std::ptr::null_mut();
        assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, &mut stream), S_OK);

        let mut input = vec![0.0f32; BLOCK_SIZE];
        input[0] = 1.0;
        let mut output = vec![0.0f32; BLOCK_SIZE];
        let cmd = Command {
            gains: [0.25, 0.75],
            input: input.as_ptr(),
            output: output.as_mut_ptr(),
            reserved: 0,
        };
        let mut ticket = 0u32;
        assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
        assert_eq!(ticket, 1);

        // SAFETY: `status_ptr` points to the stream's live status block until deactivation.
        let status = unsafe { &*status_ptr };
        assert_eq!(
            (status.submitted, status.completed, status.result),
            (1, 1, S_OK)
        );

        for (i, &sample) in output.iter().enumerate() {
            let n = (BLOCK_SIZE + i) as f32;
            let gain = 0.25 + 0.5 * (i as f32 / BLOCK_SIZE as f32);
            let expected = 2.0
                * (2.0 * std::f32::consts::PI * 4.0 * n / FFT_SIZE as f32).cos()
                * IFFT_SCALE
                * gain;
            assert!(
                (sample - expected).abs() < 1e-5,
                "sample {i}: {sample} vs {expected}"
            );
        }

        assert_eq!(XDspDeactivate(stream), S_OK);
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }

    #[test]
    fn dry_bypass_with_a_shifted_output_matches_separate_buffers() {
        // The output starts 3 samples after the input, inside it.
        let gains = [0.5, 1.0];
        let source: Vec<f32> = (0..BLOCK_SIZE).map(|i| i as f32 + 1.0).collect();
        let mut apart = vec![0.0f32; BLOCK_SIZE];
        dry_passthrough(&source, &mut apart, gains);

        let shifted = |copy: bool| {
            let mut buffer = source.clone();
            buffer.extend([0.0; 3]);
            let base = buffer.as_mut_ptr();
            // SAFETY: `buffer` holds `BLOCK_SIZE + 3` samples, so both blocks fit.
            unsafe {
                run_block(base, base.add(3), copy, |i, o| dry_passthrough(i, o, gains));
            }
            buffer[3..].to_vec()
        };
        // Without the copy each write overwrote input still to be read (not
        // run here: the two views of the same samples are undefined behaviour).
        assert_eq!(shifted(true), apart);
    }

    #[test]
    fn in_place_convolution_matches_separate_buffers() {
        assert!(blocks_overlap(8 as *const f32, 8 as *mut f32));
        assert!(blocks_overlap(8 as *const f32, (8 + 4 * 1023) as *mut f32));
        assert!(!blocks_overlap(8 as *const f32, (8 + 4 * 1024) as *mut f32));

        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(
            XDspConnectWithMaximumStreamLimit(dsp_mem.as_mut_ptr().cast(), dsp_mem.len() as u32, 1, 4, 2, &mut dsp),
            S_OK
        );
        let mut ir = vec![0.0f32; FFT_SIZE];
        ir[2 * 4] = 1.0;
        ir[2 * 9 + 1] = 0.5;
        let desc = test_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut streams = [std::ptr::null_mut(); 2];
        for stream in &mut streams {
            let mut status_ptr = std::ptr::null();
            assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, stream), S_OK);
        }
        for block in 0..3 {
            let input: Vec<f32> = (0..BLOCK_SIZE).map(|i| ((i * 7 + block * 13) % 31) as f32 / 31.0 - 0.5).collect();
            let mut apart = vec![0.0f32; BLOCK_SIZE];
            let cmd = Command { gains: [0.5, 1.0], input: input.as_ptr(), output: apart.as_mut_ptr(), reserved: 0 };
            let mut ticket = 0u32;
            assert_eq!(XDspSubmitCommand(streams[0], &cmd, &mut ticket), S_OK);
            let mut in_place = input.clone();
            let cmd = Command {
                gains: [0.5, 1.0],
                input: in_place.as_ptr(),
                output: in_place.as_mut_ptr(),
                reserved: 0,
            };
            assert_eq!(XDspSubmitCommand(streams[1], &cmd, &mut ticket), S_OK);
            assert_eq!(apart, in_place, "block {block}");
        }
        for stream in streams {
            assert_eq!(XDspDeactivate(stream), S_OK);
        }
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }
}

/// Sizes and offsets matching GDK `xdspaudio.h`.
#[cfg(test)]
mod abi {
    use super::*;

    #[test]
    fn layouts_match_the_console() {
        assert_layout!(StreamDesc, 28, {
            kind: 0,
            options: 4,
            frames: 8,
            channels: 12,
            ir_floats: 16,
            ir: 20,
        });
        assert_layout!(Status, 16, {
            submitted: 0,
            completed: 4,
            reserved: 8,
            result: 12,
        });
        assert_layout!(Command, 32, {
            gains: 0,
            input: 8,
            output: 16,
            reserved: 24,
        });
    }
}
