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
//! Mono convolutions of 1024-frame blocks, the only kind the title has been
//! seen to use, are computed here ([`convolve`]): reverb, and the speakers in
//! the world (TVs, phone calls), whose sound goes through the DSP alone.
//! `LEONIDA_DSP_CONVOLVE=0` turns that off.
// shortcut: stereo and 512-frame convolutions and the other block transforms
// are not computed; their outputs are zeros.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

mod convolve;

/// Whether mono convolutions are computed (`LEONIDA_DSP_CONVOLVE=0`: not).
fn convolve_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_DSP_CONVOLVE").is_none_or(|v| v != "0"))
}

/// What the computed convolutions are scaled by: `LEONIDA_DSP_GAIN`, else 1.
/// The hardware's own scaling is not known. With the textbook 1/2048 of the
/// inverse FFT, TVs and phone calls sounded quiet next to the rest of the
/// mix; twice that was the default for a while but crackled, so GIMZZY larp's
/// default of 1 is used (an explicit value still wins).
const GAIN: f32 = 1.0;

fn gain() -> f32 {
    static GAIN_SET: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *GAIN_SET.get_or_init(|| {
        std::env::var("LEONIDA_DSP_GAIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(GAIN)
    })
}

/// Whether a command's two gains are a ramp over the block (`LEONIDA_DSP_RAMP=1`)
/// instead of the first one held for the whole block (the default).
fn ramp_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_DSP_RAMP").is_some_and(|v| v == "1"))
}

/// Whether the clipping counters run (`LEONIDA_DSP_CLIP_STATS=1`; off unless set to 1).
fn clip_stats_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_DSP_CLIP_STATS").is_some_and(|v| v == "1"))
}

/// The seconds between two clip-stats log lines.
const CLIP_REPORT_MS: u64 = 10_000;

/// Counters of the convolutions' output samples (`LEONIDA_DSP_CLIP_STATS=1`),
/// to tell without an ear whether the DSP clips, e.g. at gain 1 against 2.
/// Relaxed atomics; reported and reset by whichever block comes 10 s after
/// the last report.
struct ClipStats {
    over_one: AtomicU64,
    over_099: AtomicU64,
    samples: AtomicU64,
    blocks: AtomicU64,
    clipped_blocks: AtomicU64,
    /// Bits of the largest |x| seen; for non-negative floats they order as the floats do.
    peak_bits: AtomicU32,
    /// Milliseconds since the first block at which a line was last written.
    last_report_ms: AtomicU64,
}

impl ClipStats {
    const fn new() -> Self {
        Self {
            over_one: AtomicU64::new(0),
            over_099: AtomicU64::new(0),
            samples: AtomicU64::new(0),
            blocks: AtomicU64::new(0),
            clipped_blocks: AtomicU64::new(0),
            peak_bits: AtomicU32::new(0),
            last_report_ms: AtomicU64::new(0),
        }
    }

    /// Counts one output block.
    fn record(&self, block: &[f32]) {
        let (mut over_one, mut over_099, mut peak) = (0u64, 0u64, 0f32);
        for &x in block {
            let a = x.abs();
            over_one += u64::from(a > 1.0);
            over_099 += u64::from(a > 0.99);
            if a > peak {
                peak = a;
            }
        }
        self.samples.fetch_add(block.len() as u64, Ordering::Relaxed);
        self.blocks.fetch_add(1, Ordering::Relaxed);
        if over_one > 0 {
            self.over_one.fetch_add(over_one, Ordering::Relaxed);
            self.clipped_blocks.fetch_add(1, Ordering::Relaxed);
        }
        if over_099 > 0 {
            self.over_099.fetch_add(over_099, Ordering::Relaxed);
        }
        // NaN fails `a > peak` and so never gets here; infinity does.
        self.peak_bits.fetch_max(peak.to_bits(), Ordering::Relaxed);
    }

    /// The log line for the counters so far, which are reset, once `now_ms`
    /// is `CLIP_REPORT_MS` past the last line; `None` before that.
    fn report(&self, now_ms: u64, gain: f32, ramp: bool) -> Option<String> {
        let last = self.last_report_ms.load(Ordering::Relaxed);
        if now_ms.saturating_sub(last) < CLIP_REPORT_MS
            || self.last_report_ms.compare_exchange(last, now_ms, Ordering::Relaxed, Ordering::Relaxed).is_err()
        {
            return None;
        }
        let over_one = self.over_one.swap(0, Ordering::Relaxed);
        let over_099 = self.over_099.swap(0, Ordering::Relaxed);
        let samples = self.samples.swap(0, Ordering::Relaxed);
        let blocks = self.clipped_blocks.swap(0, Ordering::Relaxed);
        self.blocks.store(0, Ordering::Relaxed);
        let peak = f32::from_bits(self.peak_bits.swap(0, Ordering::Relaxed));
        Some(format!(
            "dsp clip: {over_one} of {samples} samples over 1.0 ({over_099} over 0.99) in {blocks} blocks, peak {peak}, gain {gain}, ramp {}",
            if ramp { "on" } else { "off" }
        ))
    }
}

static CLIP_STATS: ClipStats = ClipStats::new();

/// Counts a finished output block and writes the line when due.
fn clip_stats_block(block: &[f32]) {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    CLIP_STATS.record(block);
    let now_ms = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
    if let Some(line) = CLIP_STATS.report(now_ms, gain(), ramp_on()) {
        tracing::info!("{line}");
    }
}

// Ported from GIMZZY larp (GPL-3.0-or-later), crates/larp-hle/src/modules/dsp.rs
// (`ramp`), itself based on CNF-Larp.
/// `XDspCommand`'s scales: frame `i` of the block is multiplied by
/// `begin + i * (end - begin) / frames` (both 1.0: unchanged).
fn ramp(output: &mut [f32], frames: u32, channels: u32, [begin, end]: [f32; 2]) {
    if (begin, end) == (1.0, 1.0) || frames == 0 {
        return;
    }
    let step = (end - begin) / frames as f32;
    let channels = channels.max(1) as usize;
    for (i, frame) in output.chunks_mut(channels).enumerate() {
        let scale = begin + i as f32 * step;
        frame.iter_mut().for_each(|s| *s *= scale);
    }
}

const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;

const CONVOLUTION: u32 = 1;
/// Option bits that need a stereo stream, and one convolution refuses.
const STEREO_OPTIONS: u32 = 2 | 8;
const NOT_FOR_CONVOLUTION: u32 = 4;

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
    submitted: AtomicU32,
    completed: AtomicU32,
    reserved: AtomicU32,
    result: AtomicI32,
}

// Ported from GIMZZY larp (GPL-3.0-or-later), crates/larp-hle/src/modules/dsp.rs,
// itself based on CNF-Larp: atomic status words and a submission lock.
const _: () = {
    assert!(size_of::<Status>() == 16);
    assert!(align_of::<Status>() == 4);
    assert!(std::mem::offset_of!(Status, submitted) == 0);
    assert!(std::mem::offset_of!(Status, completed) == 4);
    assert!(std::mem::offset_of!(Status, reserved) == 8);
    assert!(std::mem::offset_of!(Status, result) == 12);
};

struct SubmitState {
    last: u32,
    /// Set for a stream whose convolution is computed.
    convolver: Option<convolve::Convolver>,
}

pub struct Stream {
    dsp: *mut Dsp,
    frames: u32,
    channels: u32,
    /// Serializes submissions so tickets advance monotonically, convolution
    /// state is never raced, and each output buffer finishes before
    /// `status.completed` publishes it.
    submit: Mutex<SubmitState>,
    status: Box<Status>,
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
    tracing::info!(
        base_length,
        ir_seconds,
        max_streams,
        max_channels,
        "audio DSP connected"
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
    let (ir, ir_floats) = (desc.ir, desc.ir_floats);
    let convolver = if convolve_on() && kind == CONVOLUTION && channels == 1 && frames == 0x400 && !ir.is_null() {
        // SAFETY: the title's description says the impulse response holds this many floats.
        convolve::Convolver::new(unsafe { std::slice::from_raw_parts(ir, ir_floats as usize) })
    } else {
        None
    };
    tracing::debug!(
        kind,
        options,
        frames,
        channels,
        ir_floats,
        computed = convolver.is_some(),
        "audio DSP stream activated"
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
        submit: Mutex::new(SubmitState { last: 0, convolver }),
        status: Box::new(Status {
            submitted: AtomicU32::new(0),
            completed: AtomicU32::new(0),
            reserved: AtomicU32::new(0),
            result: AtomicI32::new(S_OK),
        }),
    });
    let raw = Box::into_raw(new);
    // SAFETY: checked non-null; `raw` stays heap-allocated until
    // `XDspDeactivate`, and `status` is derived from `raw` after releasing
    // `Box` ownership so concurrent reads never alias a unique borrow.
    unsafe {
        status.write(std::ptr::from_ref(&*(*raw).status));
        stream.write(raw);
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

/// Completes the command at once: its output block is the convolution where
/// it is computed, silence otherwise.
pub extern "system" fn XDspSubmitCommand(
    stream: *mut Stream,
    command: *const Command,
    ticket: *mut u32,
) -> HRESULT {
    if stream.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a stream from `XDspActivate`, the title's command; a shared
    // borrow avoids aliasing the `Status` block polled on other threads.
    let (stream, command) = unsafe { (&*stream, &*command) };
    let mut submit = stream.submit.lock().unwrap_or_else(|e| e.into_inner());
    let next = submit.last.wrapping_add(1);
    submit.last = next;
    stream.status.submitted.store(next, Ordering::Release);
    let samples = (stream.frames * stream.channels) as usize;
    if !command.output.is_null() && !command.input.is_null() && let Some(convolver) = submit.convolver.as_mut() {
        // SAFETY: the title's input and output buffers each hold one block of the stream.
        let (input, output) = unsafe {
            (std::slice::from_raw_parts(command.input, samples), std::slice::from_raw_parts_mut(command.output, samples))
        };
        if ramp_on() {
            convolver.process(input, output, gain());
            ramp(output, stream.frames, stream.channels, command.gains);
        } else {
            convolver.process(input, output, command.gains[0] * gain());
        }
        if clip_stats_on() {
            clip_stats_block(output);
        }
    } else if !command.output.is_null() {
        // SAFETY: the title's output buffer holds one block of the stream.
        unsafe { std::ptr::write_bytes(command.output, 0, samples) };
    }
    stream.status.result.store(S_OK, Ordering::Relaxed);
    // Release-pairs with title threads polling `completed` so the output
    // block and `result` are visible before `next` is observed.
    stream.status.completed.store(next, Ordering::Release);
    drop(submit);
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
mod tests {
    use super::*;

    #[test]
    fn convolution_stream_as_the_title_drives_it() {
        let mut base = vec![0u8; 0x10_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(
            XDspConnectWithMaximumStreamLimit(
                base.as_mut_ptr().cast(),
                0x10_0000,
                24,
                0x80,
                1,
                &mut dsp
            ),
            S_OK
        );
        let ir = vec![0f32; 0x800];
        // Stereo convolution with option 2, as the title asks for.
        let desc = StreamDesc {
            kind: CONVOLUTION,
            options: 2,
            frames: 0x400,
            channels: 2,
            ir_floats: 0x800,
            ir: ir.as_ptr(),
        };
        let (mut status, mut stream) = (std::ptr::null(), std::ptr::null_mut());
        assert_eq!(XDspActivate(dsp, &desc, &mut status, &mut stream), S_OK);
        let mut output = vec![1f32; 0x800];
        let input = vec![0.5f32; 0x800];
        let command = Command {
            gains: [1.0, 1.0],
            input: input.as_ptr(),
            output: output.as_mut_ptr(),
            reserved: 0,
        };
        let mut ticket = 0;
        assert_eq!(XDspSubmitCommand(stream, &command, &mut ticket), S_OK);
        // SAFETY: the stream's status block.
        let (completed, result) = unsafe { ((*status).completed.load(Ordering::Acquire), (*status).result.load(Ordering::Acquire)) };
        assert_eq!((completed, result), (ticket, S_OK));
        assert!(output.iter().all(|&s| s == 0.0));
        assert_eq!(XDspDeactivate(stream), S_OK);

        // Mono streams refuse stereo options; transforms are mono only.
        let bad = StreamDesc {
            channels: 1,
            ..desc
        };
        assert_eq!(
            XDspActivate(dsp, &bad, &mut status, &mut stream),
            E_INVALIDARG
        );
        let transform = StreamDesc {
            kind: 2,
            options: 0,
            channels: 1,
            ir_floats: 0,
            ir: std::ptr::null(),
            ..desc
        };
        assert_eq!(
            XDspActivate(dsp, &transform, &mut status, &mut stream),
            S_OK
        );
        assert_eq!(XDspDeactivate(stream), S_OK);
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }

    #[test]
    fn clip_stats_count_a_clipping_block_and_not_a_quiet_one() {
        let stats = ClipStats::new();
        stats.record(&[0.5, -0.995, 1.0, 0.0]);
        let line = stats.report(CLIP_REPORT_MS, 1.0, false).unwrap();
        assert_eq!(line, "dsp clip: 0 of 4 samples over 1.0 (2 over 0.99) in 0 blocks, peak 1, gain 1, ramp off");
        stats.record(&[0.2, -1.5, 2.0, 1.01]);
        stats.record(&[0.1, 0.2]);
        let line = stats.report(2 * CLIP_REPORT_MS, 2.0, true).unwrap();
        assert_eq!(line, "dsp clip: 3 of 6 samples over 1.0 (3 over 0.99) in 1 blocks, peak 2, gain 2, ramp on");
        // reset: the next period starts from nothing
        let line = stats.report(3 * CLIP_REPORT_MS, 1.0, false).unwrap();
        assert_eq!(line, "dsp clip: 0 of 0 samples over 1.0 (0 over 0.99) in 0 blocks, peak 0, gain 1, ramp off");
    }

    #[test]
    fn clip_stats_report_at_most_every_ten_seconds() {
        let stats = ClipStats::new();
        stats.record(&[2.0]);
        assert!(stats.report(CLIP_REPORT_MS - 1, 1.0, false).is_none());
        assert!(stats.report(CLIP_REPORT_MS, 1.0, false).is_some());
        assert!(stats.report(CLIP_REPORT_MS + 5_000, 1.0, false).is_none());
        // a refused report keeps the counters
        stats.record(&[2.0]);
        stats.record(&[0.0]);
        assert!(stats.report(2 * CLIP_REPORT_MS, 1.0, false).unwrap().contains("1 of 2 samples over 1.0"));
    }

    #[test]
    fn clip_stats_are_off_without_the_switch() {
        // not set in the test environment: nothing is counted by a submitted block
        if std::env::var_os("LEONIDA_DSP_CLIP_STATS").is_none() {
            assert!(!clip_stats_on());
            assert_eq!(CLIP_STATS.samples.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn the_default_gain_is_one() {
        assert_eq!(GAIN, 1.0);
    }

    #[test]
    fn ramp_scales_each_frame_from_begin_towards_end() {
        let mut block = vec![1f32; 4];
        ramp(&mut block, 4, 1, [0.0, 1.0]);
        assert_eq!(block, [0.0, 0.25, 0.5, 0.75]);
        // stereo: both channels of a frame share a scale
        let mut stereo = vec![2f32; 8];
        ramp(&mut stereo, 4, 2, [1.0, 0.0]);
        assert_eq!(stereo, [2.0, 2.0, 1.5, 1.5, 1.0, 1.0, 0.5, 0.5]);
        // unity gains leave the block as it was, bit for bit
        let mut same = vec![0.1f32, -0.7, 3.0];
        let before = same.clone();
        ramp(&mut same, 3, 1, [1.0, 1.0]);
        assert_eq!(same, before);
    }

    #[test]
    fn a_mono_convolution_is_computed() {
        let mut base = vec![0u8; 0x10_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(XDspConnectWithMaximumStreamLimit(base.as_mut_ptr().cast(), 0x10_0000, 24, 0x80, 1, &mut dsp), S_OK);
        // a response of one sample, 0.5, two samples late
        let ir = convolve::layout(&[0.0, 0.0, 0.5]);
        let desc = StreamDesc {
            kind: CONVOLUTION,
            options: 0,
            frames: 0x400,
            channels: 1,
            ir_floats: ir.len() as u32,
            ir: ir.as_ptr(),
        };
        let (mut status, mut stream) = (std::ptr::null(), std::ptr::null_mut());
        assert_eq!(XDspActivate(dsp, &desc, &mut status, &mut stream), S_OK);
        let input: Vec<f32> = (0..0x400).map(|i| (i % 7) as f32 / 7.0).collect();
        let mut output = vec![0f32; 0x400];
        let command = Command { gains: [1.0, 1.0], input: input.as_ptr(), output: output.as_mut_ptr(), reserved: 0 };
        let mut ticket = 0;
        assert_eq!(XDspSubmitCommand(stream, &command, &mut ticket), S_OK);
        for n in 2..0x400 {
            let want = input[n - 2] * 0.5 * gain();
            assert!((output[n] - want).abs() < 1e-4, "sample {n}: {} vs {want}", output[n]);
        }
        assert_eq!(XDspDeactivate(stream), S_OK);
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }
}
