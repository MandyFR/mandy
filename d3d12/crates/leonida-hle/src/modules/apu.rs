// Portions copied from larp (https://github.com/gamingwithhomie/larp), commit 1250552d, GPL-3.0-or-later, by its contributors; modified 2026-12-06 for Mandy.

//! The console's audio decoder (`xapu.dll`): Opus packets in, float PCM out.
//!
//! A title connects once for one kind of processing, gets a block of memory
//! for its packets and output, and then queues per-stream commands
//! (activate, process, reset, deactivate) and dequeues one result per
//! command. We decode each command when it is queued, so its result is ready
//! at once; the order of results is the order of commands.
//!
//! Three kinds of processing: Opus decoding alone, Opus decoding then rate
//! conversion, and rate conversion of the title's float PCM. A converting
//! connection hands out its output in chunks of a fixed frame count, the
//! stream's pitch (input frames per output frame) moving toward each
//! command's target.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::alloc::Layout;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use opus_pure::OpusDecoder;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_NOTIMPL: HRESULT = 0x8000_4001_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
const QUEUE_FULL: HRESULT = 0x8AC8_1000_u32 as i32;
/// No result yet, which titles poll for.
pub(crate) const PENDING_RESULTS: HRESULT = 0x8AC8_1001_u32 as i32;
const INVALID_COMMAND: HRESULT = 0x8AC8_1002_u32 as i32;
const INVALID_STREAM: HRESULT = 0x8AC8_1003_u32 as i32;
const ALREADY_ACTIVE: HRESULT = 0x8AC8_1005_u32 as i32;
const BAD_PACKET: HRESULT = 0x8AC8_1008_u32 as i32;

/// Processing kinds.
const DECODE_OPUS: u32 = 1;
const DECODE_CONVERT_OPUS: u32 = 2;
const CONVERT_PCM: u32 = 3;

const ACTIVATE: u32 = 1;
const DEACTIVATE: u32 = 2;
const PROCESS: u32 = 3;
const NOTIFY: u32 = 4;
const RESET: u32 = 5;

/// Command option: signal the connection's event when the result is ready.
const SIGNAL: u32 = 1;
/// Command option (process): give out the converted frames there are, even
/// less than a chunk.
const FLUSH: u32 = 2;
/// Command option (reset): the decoder only, not the converter.
const RESET_DECODER: u32 = 4;
/// Connect options.
const DEINTERLEAVED_INPUT: u32 = 2;
const DEINTERLEAVED_OUTPUT: u32 = 4;
const RESULT_EVENT: u32 = 8;

/// The longest Opus packet duration at 48 kHz (120 ms).
const MAX_FRAMES: usize = 5760;

#[repr(C)]
pub struct ConnectInput {
    process: u32,
    streams: u32,
    commands_per_stream: u32,
    memory: u32,
    frames_per_output: u32,
    options: u32,
}

#[repr(C)]
pub struct ConnectOutput {
    memory: *mut c_void,
    result_event: HANDLE,
}

/// What every command starts with, and what its result echoes.
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct CommandId {
    kind: u32,
    stream: u32,
    sequence: u32,
    options: u32,
    context: u64,
}

#[repr(C, packed)]
struct Activate {
    id: CommandId,
    channels: u32,
    init_length: u32,
    init: *const c_void,
    start_pitch: f32,
    processing_length: u32,
    processing: *mut c_void,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Process {
    id: CommandId,
    pitch_ramp: f32,
    target_pitch: f32,
    first_frame: u32,
    frame_count: u32,
    input_length: u32,
    input: *const u8,
    output_length: u32,
    output: *mut u8,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ApuResult {
    id: CommandId,
    state: u32,
    state_data: u64,
    usec: u64,
    error: HRESULT,
    frames: u32,
    output_length: u32,
    output: *mut u8,
    pitch: f32,
    input_length: u32,
    input: *const u8,
}

// SAFETY: the raw pointers are title addresses carried through, never
// dereferenced after the result is made.
unsafe impl Send for ApuResult {}

pub struct Connection {
    memory: *mut u8,
    layout: Layout,
    event: HANDLE,
    options: u32,
    per_stream: u32,
    process: u32,
    /// Frames per converted output; 0 for decoding alone.
    chunk: usize,
    state: Mutex<State>,
}

struct State {
    streams: Vec<Option<Stream>>,
    /// Results not yet dequeued, per stream.
    queued: Vec<u32>,
    results: VecDeque<ApuResult>,
    commands: u32,
    dequeued: u32,
    /// A packet's decoded samples, kept between packets: not 46 KB allocated and zeroed per `PROCESS`.
    pcm: Vec<f32>,
}

// SAFETY: `memory` and `event` are owned by `Connection` and freed only in
// `Drop` once the last `Arc<Connection>` is released; mutable state is guarded
// by `Mutex<State>`.
unsafe impl Send for Connection {}
// SAFETY: see above; `event` is a Win32 handle safe to signal across threads.
unsafe impl Sync for Connection {}

impl Drop for Connection {
    fn drop(&mut self) {
        if !self.event.is_null() {
            // SAFETY: our event.
            unsafe { CloseHandle(self.event) };
        }
        // SAFETY: allocated in `XApuConnect` with this layout.
        unsafe { std::alloc::dealloc(self.memory, self.layout) };
    }
}

fn connections() -> &'static RwLock<HashMap<usize, Arc<Connection>>> {
    static CONNECTIONS: OnceLock<RwLock<HashMap<usize, Arc<Connection>>>> = OnceLock::new();
    CONNECTIONS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn register(connection: Arc<Connection>) -> *mut Connection {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(0x1000);
    let mut map = connections().write().unwrap_or_else(|e| e.into_inner());
    loop {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        if id != 0 && !map.contains_key(&id) {
            map.insert(id, connection);
            return id as *mut Connection;
        }
    }
}

fn lookup(handle: *mut Connection) -> Option<Arc<Connection>> {
    let id = handle as usize;
    if id == 0 {
        return None;
    }
    connections()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
}

fn remove(handle: *mut Connection) -> Option<Arc<Connection>> {
    let id = handle as usize;
    if id == 0 {
        return None;
    }
    connections()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id)
}

fn lock(c: &Connection) -> std::sync::MutexGuard<'_, State> {
    c.state.lock().unwrap_or_else(|e| e.into_inner())
}

pub extern "system" fn XApuConnect(
    input: *const ConnectInput,
    output: *mut ConnectOutput,
    handle: *mut *mut Connection,
) -> HRESULT {
    if !output.is_null() {
        // SAFETY: checked non-null; clear output on failure paths.
        unsafe {
            output.write_unaligned(ConnectOutput {
                memory: std::ptr::null_mut(),
                result_event: std::ptr::null_mut(),
            });
        }
    }
    if !handle.is_null() {
        // SAFETY: checked non-null; clear handle on failure paths.
        unsafe { handle.write_unaligned(std::ptr::null_mut()) };
    }
    if input.is_null() || output.is_null() || handle.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; title pointers need not be aligned.
    let input = unsafe { input.read_unaligned() };
    if !(1..=500).contains(&input.streams)
        || !(1..=16).contains(&input.commands_per_stream)
        || input.memory == 0
    {
        return E_INVALIDARG;
    }
    // A converting connection names its output chunk, one of these frame
    // counts; decoding alone has none.
    match (input.process, input.frames_per_output) {
        (DECODE_OPUS, 0) => {}
        (DECODE_CONVERT_OPUS | CONVERT_PCM, 256 | 480 | 512 | 960 | 1024) => {}
        (DECODE_OPUS | DECODE_CONVERT_OPUS | CONVERT_PCM, _) => return E_INVALIDARG,
        (process, _) => {
            tracing::warn!(process, "audio decoder: unknown processing kind");
            return E_NOTIMPL;
        }
    }
    let Ok(layout) = Layout::from_size_align(input.memory as usize, 16) else {
        return E_INVALIDARG;
    };
    // SAFETY: non-zero size.
    let memory = unsafe { std::alloc::alloc_zeroed(layout) };
    if memory.is_null() {
        return E_OUTOFMEMORY;
    }
    let event = if input.options & RESULT_EVENT != 0 {
        // SAFETY: plain auto-reset event, no name.
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if event.is_null() {
            // SAFETY: allocated above with `layout`.
            unsafe { std::alloc::dealloc(memory, layout) };
            return E_OUTOFMEMORY;
        }
        event
    } else {
        std::ptr::null_mut()
    };
    let streams = input.streams as usize;
    tracing::info!(
        streams,
        process = input.process,
        frames_per_output = input.frames_per_output,
        memory = input.memory,
        options = input.options,
        "audio decoder connected"
    );
    let connection = Arc::new(Connection {
        memory,
        layout,
        event,
        options: input.options,
        per_stream: input.commands_per_stream,
        process: input.process,
        chunk: input.frames_per_output as usize,
        state: Mutex::new(State {
            streams: (0..streams).map(|_| None).collect(),
            queued: vec![0; streams],
            results: VecDeque::new(),
            commands: 0,
            dequeued: 0,
            pcm: Vec::new(),
        }),
    });
    let id = register(connection);
    // SAFETY: checked non-null; title pointers need not be aligned.
    unsafe {
        output.write_unaligned(ConnectOutput {
            memory: memory.cast(),
            result_event: event,
        });
        handle.write_unaligned(id);
    }
    S_OK
}

pub extern "system" fn XApuDisconnect(handle: *mut Connection) -> HRESULT {
    if remove(handle).is_some() {
        S_OK
    } else {
        E_INVALIDARG
    }
}

pub extern "system" fn XApuEnqueueCommand(
    handle: *mut Connection,
    command: *const CommandId,
    total: *mut u32,
) -> HRESULT {
    if command.is_null() {
        return E_INVALIDARG;
    }
    let Some(connection) = lookup(handle) else {
        return E_INVALIDARG;
    };
    // SAFETY: checked non-null; every command starts with an id.
    let id = unsafe { command.read_unaligned() };
    let mut state = lock(&connection);
    let stream = id.stream as usize;
    if stream >= state.streams.len() {
        return INVALID_STREAM;
    }
    if state.queued[stream] >= connection.per_stream {
        return QUEUE_FULL;
    }
    let mut result = ApuResult {
        id,
        state: 0,
        state_data: 0,
        usec: 0,
        error: S_OK,
        frames: 0,
        output_length: 0,
        output: std::ptr::null_mut(),
        pitch: 1.0,
        input_length: 0,
        input: std::ptr::null(),
    };
    let State { streams, pcm, .. } = &mut *state;
    let slot = &mut streams[stream];
    match id.kind {
        ACTIVATE => {
            // SAFETY: an activate command is this struct.
            let activate = unsafe { command.cast::<Activate>().read_unaligned() };
            let (channels, start_pitch) = (activate.channels, activate.start_pitch);
            tracing::debug!(stream, channels, start_pitch, "audio stream activated");
            result.error = if slot.is_some() {
                ALREADY_ACTIVE
            } else {
                match Stream::new(connection.process, channels, start_pitch) {
                    Some(s) => {
                        *slot = Some(s);
                        S_OK
                    }
                    None => E_INVALIDARG,
                }
            };
        }
        DEACTIVATE => *slot = None,
        RESET => {
            if let Some(s) = slot {
                s.reset(id.options & RESET_DECODER != 0);
            }
        }
        NOTIFY => {}
        PROCESS => {
            // SAFETY: a process command is this struct.
            let command = unsafe { command.cast::<Process>().read_unaligned() };
            match slot {
                Some(Stream {
                    decoder: Some(d),
                    converter: None,
                }) => process(d, connection.options, &command, &mut result, pcm),
                Some(s) => s.convert(&connection, &command, &mut result, pcm),
                None => result.error = INVALID_STREAM,
            }
        }
        _ => return INVALID_COMMAND,
    }
    state.queued[stream] += 1;
    state.commands = state.commands.wrapping_add(1);
    state.results.push_back(result);
    if !total.is_null() {
        // SAFETY: optional out parameter; title pointers need not be aligned.
        unsafe { total.write_unaligned(state.commands) };
    }
    if id.options & SIGNAL != 0 && !connection.event.is_null() {
        // SAFETY: our event.
        unsafe { SetEvent(connection.event) };
    }
    S_OK
}

/// One stream: its Opus decoder (none when converting the title's PCM)
/// and its rate converter (none when decoding alone).
struct Stream {
    decoder: Option<OpusDecoder>,
    converter: Option<Converter>,
}

impl Stream {
    fn new(process: u32, channels: u32, start_pitch: f32) -> Option<Stream> {
        if !(1..=2).contains(&channels) {
            return None;
        }
        let channels = channels as usize;
        let decoder = match process {
            CONVERT_PCM => None,
            _ => Some(OpusDecoder::new(48_000, channels).ok()?),
        };
        let converter = (process != DECODE_OPUS).then(|| Converter::new(channels, start_pitch));
        Some(Stream { decoder, converter })
    }

    /// Back to as activated: the decoder and the converter, or the decoder
    /// alone.
    fn reset(&mut self, decoder_only: bool) {
        if let Some(d) = &mut self.decoder {
            let _ = d.reset_state();
        }
        if !decoder_only && let Some(c) = &mut self.converter {
            c.reset();
        }
    }

    /// The frames a command brings (a packet decoded, from `first_frame` on
    /// and at most `frame_count` of them; or the title's float PCM),
    /// interleaved, into `frames`. False for a packet that does not decode.
    fn input_frames(
        &mut self,
        options: u32,
        command: &Process,
        bytes: &[u8],
        pcm: &mut Vec<f32>,
        frames: &mut Vec<f32>,
    ) -> bool {
        let channels = self.converter.as_ref().map_or(1, |c| c.channels);
        frames.clear();
        match &mut self.decoder {
            Some(decoder) => {
                if pcm.len() < MAX_FRAMES * channels {
                    pcm.resize(MAX_FRAMES * channels, 0.0);
                }
                let pcm = &mut pcm[..MAX_FRAMES * channels];
                let Ok(decoded) = decoder.decode(bytes, MAX_FRAMES, pcm) else {
                    return false;
                };
                let first = (command.first_frame as usize).min(decoded);
                let count = (decoded - first).min(command.frame_count as usize);
                frames.extend_from_slice(&pcm[first * channels..(first + count) * channels]);
            }
            None => {
                let samples = bytes.as_chunks::<4>().0;
                let count = samples.len() / channels;
                let sample = |i: usize| f32::from_le_bytes(samples[i]);
                if options & DEINTERLEAVED_INPUT != 0 && channels == 2 {
                    for i in 0..count {
                        frames.extend([sample(i), sample(count + i)]);
                    }
                } else {
                    frames.extend((0..count * channels).map(sample));
                }
            }
        }
        true
    }

    /// One command of a converting connection: its frames go into the
    /// converter, and a chunk of converted frames comes out once there is
    /// one (with `FLUSH`, whatever there is).
    fn convert(
        &mut self,
        connection: &Connection,
        command: &Process,
        result: &mut ApuResult,
        pcm: &mut Vec<f32>,
    ) {
        let (input, input_length) = (command.input, command.input_length);
        let (output, output_length) = (command.output, command.output_length);
        result.input = input;
        result.input_length = input_length;
        result.output = output;
        if input.is_null() || output.is_null() {
            result.error = E_INVALIDARG;
            return;
        }
        // SAFETY: the title's input in its connection memory.
        let bytes = unsafe { std::slice::from_raw_parts(input, input_length as usize) };
        let mut frames = Vec::new();
        if !self.input_frames(connection.options, command, bytes, pcm, &mut frames) {
            result.error = BAD_PACKET;
            return;
        }
        let Some(converter) = &mut self.converter else {
            result.error = INVALID_STREAM;
            return;
        };
        let channels = converter.channels;
        let pending = converter.input.len() / channels;
        converter.input.extend_from_slice(&frames);
        let used = converter
            .run(command.target_pitch, command.pitch_ramp)
            .min(pending + frames.len() / channels);

        let chunk = connection.chunk;
        let deinterleaved = connection.options & DEINTERLEAVED_OUTPUT != 0 && channels == 2;
        let ready = converter.output.len() / channels;
        let mut give = if ready >= chunk {
            chunk
        } else if command.id.options & FLUSH != 0 {
            ready
        } else {
            0
        };
        // A deinterleaved output has its second channel at `chunk`.
        let room = output_length as usize / 4;
        give = give.min(if deinterleaved {
            room.saturating_sub(chunk).min(chunk)
        } else {
            room / channels
        });
        let written = if deinterleaved {
            chunk + give
        } else {
            give * channels
        };
        if give > 0 {
            // SAFETY: `output` is non-null and holds `output_length` bytes, at
            // least `written * 4` (bounded by `room` above); written as bytes,
            // so it need not be aligned.
            let out = unsafe { std::slice::from_raw_parts_mut(output, written * 4) };
            let out = out.as_chunks_mut::<4>().0;
            for i in 0..give {
                for c in 0..channels {
                    let at = if deinterleaved {
                        c * chunk + i
                    } else {
                        i * channels + c
                    };
                    let sample = converter.output.pop_front().unwrap_or(0.0);
                    out[at] = sample.to_le_bytes();
                }
            }
        }
        let left = converter.output.len() / channels;
        let kept = converter.input.len() / channels;
        result.frames = give as u32;
        result.output_length = if give == 0 { 0 } else { (written * 4) as u32 };
        result.pitch = converter.pitch;
        let ready_state = if give > 0 { OUTPUT_READY } else { 0 };
        let more_state = if left >= chunk {
            MORE_OUTPUT_AVAILABLE
        } else {
            NEED_MORE_INPUT
        };
        result.state = ready_state | more_state;
        // Four u16s: converted frames kept, input frames this command used
        // up, unused, input frames kept unconverted.
        let field = |v: usize| (v as u64).min(0xffff);
        result.state_data = field(left) | field(used) << 16 | field(kept) << 48;
    }
}

/// Result states of a converting command.
const OUTPUT_READY: u32 = 1;
const NEED_MORE_INPUT: u32 = 2;
const MORE_OUTPUT_AVAILABLE: u32 = 4;

/// The pitches a converter takes: 1/8 to 8 input frames per output frame.
const MIN_PITCH: f32 = 0.125;
const MAX_PITCH: f32 = 8.0;

/// The most converted frames a stream keeps (a third of a second at
/// 48 kHz, 16 chunks of 1024): at a low pitch each input frame makes up to
/// 8 output frames and a command gives out one chunk, so a title feeding a
/// packet per command would grow the queue without end. Past it, conversion
/// waits and the input is kept instead.
const OUTPUT_CAP: usize = 16 * 1024;
/// The most input frames a stream keeps unconverted; past it the oldest are
/// dropped, which a title draining its output never meets.
const INPUT_CAP: usize = 4 * MAX_FRAMES;

/// A stream's rate converter. Each output frame is read at a fractional
/// position in the input, between its two neighbouring frames, and the
/// position moves on by the pitch, which itself moves toward a command's
/// target by the ramp per output frame.
// shortcut: linear interpolation, not the hardware's filter; fine for voice
// and effects, audible aliasing on bright music pitched far down.
struct Converter {
    channels: usize,
    start_pitch: f32,
    pitch: f32,
    /// Input frames not used up yet, interleaved.
    input: Vec<f32>,
    /// Where in `input` the next output frame is read.
    position: f64,
    /// Converted frames not given out yet, interleaved.
    output: VecDeque<f32>,
}

impl Converter {
    fn new(channels: usize, start_pitch: f32) -> Converter {
        let start_pitch = if start_pitch.is_finite() {
            start_pitch.clamp(MIN_PITCH, MAX_PITCH)
        } else {
            1.0
        };
        Converter {
            channels,
            start_pitch,
            pitch: start_pitch,
            input: Vec::new(),
            position: 0.0,
            output: VecDeque::new(),
        }
    }

    fn reset(&mut self) {
        *self = Converter::new(self.channels, self.start_pitch);
    }

    /// Converts as far as the input reaches (an output frame needs the input
    /// frame after its position) and drops the input frames used up: their
    /// count.
    fn run(&mut self, target: f32, ramp: f32) -> usize {
        let channels = self.channels;
        let frames = self.input.len() / channels;
        let target = if target.is_finite() {
            target.clamp(MIN_PITCH, MAX_PITCH)
        } else {
            self.pitch
        };
        let ramp = if ramp.is_finite() { ramp.abs() } else { 0.0 };
        while (self.position as usize) + 1 < frames && self.output.len() < OUTPUT_CAP * channels {
            let at = self.position as usize;
            let t = (self.position - at as f64) as f32;
            for c in 0..channels {
                let a = self.input[at * channels + c];
                let b = self.input[(at + 1) * channels + c];
                self.output.push_back(a + (b - a) * t);
            }
            self.position += f64::from(self.pitch);
            // Without a ramp the pitch is the target at once.
            self.pitch = if ramp == 0.0 {
                target
            } else if self.pitch < target {
                (self.pitch + ramp).min(target)
            } else {
                (self.pitch - ramp).max(target)
            };
        }
        let used = (self.position as usize).min(frames);
        self.input.drain(..used * channels);
        self.position -= used as f64;
        let over = (self.input.len() / channels).saturating_sub(INPUT_CAP);
        if over > 0 {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                tracing::warn!(
                    over,
                    "audio converter: output not taken, oldest input dropped"
                );
            });
            self.input.drain(..over * channels);
            self.position = 0.0;
        }
        used
    }
}

/// Decodes one packet into the command's output buffer, keeping the frames
/// from `first_frame` on, at most `frame_count` of them.
fn process(decoder: &mut OpusDecoder, options: u32, command: &Process, result: &mut ApuResult, pcm: &mut Vec<f32>) {
    let channels = decoder.channels();
    let (input, input_length) = (command.input, command.input_length);
    let (output, output_length) = (command.output, command.output_length);
    result.input = input;
    result.input_length = input_length;
    result.output = output;
    if input.is_null() || output.is_null() || input_length == 0 {
        result.error = E_INVALIDARG;
        return;
    }
    // SAFETY: the title's packet in its connection memory.
    let packet = unsafe { std::slice::from_raw_parts(input, input_length as usize) };
    // Grown once to the largest packet; only the samples decoded into it are read.
    if pcm.len() < MAX_FRAMES * channels {
        pcm.resize(MAX_FRAMES * channels, 0.0);
    }
    let pcm = &mut pcm[..MAX_FRAMES * channels];
    let decoded = match decoder.decode(packet, MAX_FRAMES, pcm) {
        Ok(n) => n,
        Err(_) => {
            result.error = BAD_PACKET;
            return;
        }
    };
    let first = (command.first_frame as usize).min(decoded);
    let frames = (decoded - first)
        .min(command.frame_count as usize)
        .min(output_length as usize / (4 * channels));
    let kept = &pcm[first * channels..(first + frames) * channels];
    let bytes = frames * channels * 4;
    if bytes > 0 {
        // SAFETY: `output` is non-null and holds at least `bytes <= output_length` bytes;
        // writing raw bytes avoids requiring 4-byte alignment on the title's `*mut u8`.
        let out = unsafe { std::slice::from_raw_parts_mut(output, bytes) };
        if options & DEINTERLEAVED_OUTPUT != 0 && channels == 2 {
            let (left, right) = out.split_at_mut(frames * 4);
            let (left, _) = left.as_chunks_mut::<4>();
            let (right, _) = right.as_chunks_mut::<4>();
            for (i, frame) in kept.as_chunks::<2>().0.iter().enumerate() {
                left[i] = frame[0].to_le_bytes();
                right[i] = frame[1].to_le_bytes();
            }
        } else {
            for (dst, &sample) in out.as_chunks_mut::<4>().0.iter_mut().zip(kept) {
                *dst = sample.to_le_bytes();
            }
        }
    }
    result.frames = frames as u32;
    result.output_length = bytes as u32;
}

pub extern "system" fn XApuDequeueResult(handle: *mut Connection, out: *mut ApuResult) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let Some(connection) = lookup(handle) else {
        return E_INVALIDARG;
    };
    let mut state = lock(&connection);
    let Some(result) = state.results.pop_front() else {
        return PENDING_RESULTS;
    };
    let stream = result.id.stream as usize;
    state.queued[stream] -= 1;
    state.dequeued = state.dequeued.wrapping_add(1);
    // SAFETY: the title passes room for one result.
    unsafe { out.write_unaligned(result) };
    S_OK
}

pub extern "system" fn XApuGetResultCount(handle: *mut Connection, total: *mut u32) -> u32 {
    let Some(connection) = lookup(handle) else {
        return 0;
    };
    let state = lock(&connection);
    if !total.is_null() {
        // SAFETY: optional out parameter; title pointers need not be aligned.
        unsafe { total.write_unaligned(state.dequeued) };
    }
    state.results.len() as u32
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "apu",
        dlls: &["xapu.dll"],
        exports: vec![
            hle_export!(XApuConnect),
            hle_export!(XApuDisconnect),
            hle_export!(XApuEnqueueCommand),
            hle_export!(XApuDequeueResult),
            hle_export!(XApuGetResultCount),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus_pure::{Application, OpusEncoder};

    fn id(kind: u32, stream: u32) -> CommandId {
        CommandId {
            kind,
            stream,
            sequence: 7,
            options: 0,
            context: 0x1234,
        }
    }

    #[test]
    fn decodes_opus_as_the_title_drives_it() {
        assert_eq!(size_of::<ApuResult>(), 0x50);
        // 256 mono/stereo streams, two commands each, as the title connects.
        let input = ConnectInput {
            process: DECODE_OPUS,
            streams: 256,
            commands_per_stream: 2,
            memory: 0x10_4000,
            frames_per_output: 0,
            options: 1,
        };
        let mut output = ConnectOutput {
            memory: std::ptr::null_mut(),
            result_event: std::ptr::null_mut(),
        };
        let mut handle = std::ptr::null_mut();
        assert_eq!(XApuConnect(&input, &mut output, &mut handle), S_OK);
        let base = output.memory.cast::<u8>();

        let activate = Activate {
            id: id(ACTIVATE, 3),
            channels: 2,
            init_length: 0,
            init: std::ptr::null(),
            start_pitch: 1.0,
            processing_length: 0,
            processing: std::ptr::null_mut(),
        };
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const activate).cast(), std::ptr::null_mut()),
            S_OK
        );

        // A 20 ms stereo packet of a 440 Hz tone.
        let tone: Vec<f32> = (0..960 * 2)
            .map(|i| ((i / 2) as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
            .collect();
        let mut encoder = OpusEncoder::new(48_000, 2, Application::Audio).unwrap();
        let mut packet = [0u8; 1500];
        let n = encoder.encode(&tone, 960, &mut packet).unwrap();
        // SAFETY: inside the connection memory.
        unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base, n) };
        let process = Process {
            id: id(PROCESS, 3),
            pitch_ramp: 0.0,
            target_pitch: 1.0,
            first_frame: 0,
            frame_count: 960,
            input_length: n as u32,
            input: base,
            output_length: 0xf00 * 2,
            output: base.wrapping_add(0x14000),
        };
        let mut total = 0;
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const process).cast(), &mut total),
            S_OK
        );
        assert_eq!(total, 2);
        // Two results queued for stream 3: its queue is full.
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const process).cast(), &mut total),
            QUEUE_FULL
        );
        assert_eq!(XApuGetResultCount(handle, std::ptr::null_mut()), 2);

        let mut result = std::mem::MaybeUninit::<ApuResult>::zeroed();
        assert_eq!(XApuDequeueResult(handle, result.as_mut_ptr()), S_OK);
        // SAFETY: written above.
        let first = unsafe { result.assume_init() };
        let (kind, error, context) = (first.id.kind, first.error, first.id.context);
        assert_eq!((kind, error, context), (ACTIVATE, S_OK, 0x1234));
        assert_eq!(XApuDequeueResult(handle, result.as_mut_ptr()), S_OK);
        // SAFETY: written above.
        let decoded = unsafe { result.assume_init() };
        let (kind, error, frames, length) = (
            decoded.id.kind,
            decoded.error,
            decoded.frames,
            decoded.output_length,
        );
        assert_eq!((kind, error, frames, length), (PROCESS, S_OK, 960, 960 * 8));
        // SAFETY: the decoder wrote 960 stereo frames there.
        let pcm =
            unsafe { std::slice::from_raw_parts(base.wrapping_add(0x14000).cast::<f32>(), 1920) };
        let energy: f32 = pcm.iter().map(|s| s * s).sum::<f32>() / 1920.0;
        assert!(energy > 0.01, "decoded a tone, energy {energy}");
        assert_eq!(
            XApuDequeueResult(handle, result.as_mut_ptr()),
            PENDING_RESULTS
        );
        let mut dequeued = 0;
        assert_eq!(XApuGetResultCount(handle, &mut dequeued), 0);
        assert_eq!(dequeued, 2);

        // A process on a stream that was never activated fails in its result.
        let mut stray = process;
        stray.id.stream = 4;
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const stray).cast(), &mut total),
            S_OK
        );
        assert_eq!(XApuDequeueResult(handle, result.as_mut_ptr()), S_OK);
        // SAFETY: written above.
        let error = unsafe { result.assume_init() }.error;
        assert_eq!(error, INVALID_STREAM);
        assert_eq!(XApuDisconnect(handle), S_OK);
    }

    #[test]
    fn decodes_into_unaligned_output_interleaved_and_deinterleaved() {
        let tone: Vec<f32> = (0..960 * 2)
            .map(|i| {
                let phase = (i / 2) as f32 * std::f32::consts::TAU / 48_000.0;
                if i % 2 == 0 {
                    (phase * 440.0).sin() * 0.5
                } else {
                    (phase * 880.0).sin() * 0.25
                }
            })
            .collect();
        let mut encoder = OpusEncoder::new(48_000, 2, Application::Audio).unwrap();
        let mut packet = [0u8; 1500];
        let n = encoder.encode(&tone, 960, &mut packet).unwrap();

        for (options, deinterleaved) in [(0u32, false), (DEINTERLEAVED_OUTPUT, true)] {
            let input = ConnectInput {
                process: DECODE_OPUS,
                streams: 4,
                commands_per_stream: 4,
                memory: 0x4_0000,
                frames_per_output: 0,
                options,
            };
            let mut output = ConnectOutput {
                memory: std::ptr::null_mut(),
                result_event: std::ptr::null_mut(),
            };
            let mut handle = std::ptr::null_mut();
            assert_eq!(XApuConnect(&input, &mut output, &mut handle), S_OK);
            let base = output.memory.cast::<u8>();

            // Invalid channel counts fail cleanly without activating the stream.
            for bad_channels in [0u32, 3, u32::MAX] {
                let bad = Activate {
                    id: id(ACTIVATE, 0),
                    channels: bad_channels,
                    init_length: 0,
                    init: std::ptr::null(),
                    start_pitch: 1.0,
                    processing_length: 0,
                    processing: std::ptr::null_mut(),
                };
                assert_eq!(
                    XApuEnqueueCommand(handle, (&raw const bad).cast(), std::ptr::null_mut()),
                    S_OK
                );
                let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
                assert_eq!(XApuDequeueResult(handle, res.as_mut_ptr()), S_OK);
                // SAFETY: written by `XApuDequeueResult`.
                let err = unsafe { res.assume_init() }.error;
                assert_eq!(err, E_INVALIDARG, "channels={bad_channels}");
            }

            // Activate two identical stereo decoders so aligned and unaligned outputs match bit-for-bit.
            for stream in [0u32, 1] {
                let activate = Activate {
                    id: id(ACTIVATE, stream),
                    channels: 2,
                    init_length: 0,
                    init: std::ptr::null(),
                    start_pitch: 1.0,
                    processing_length: 0,
                    processing: std::ptr::null_mut(),
                };
                assert_eq!(
                    XApuEnqueueCommand(handle, (&raw const activate).cast(), std::ptr::null_mut()),
                    S_OK
                );
                let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
                assert_eq!(XApuDequeueResult(handle, res.as_mut_ptr()), S_OK);
                // SAFETY: written by `XApuDequeueResult`.
                let err = unsafe { res.assume_init() }.error;
                assert_eq!(err, S_OK);
            }

            // SAFETY: inside the connection memory.
            unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base, n) };
            let aligned_out = base.wrapping_add(0x10000);
            let unaligned_out = base.wrapping_add(0x20001); // 1 mod 4: misaligned for f32

            for (stream, out_ptr, frame_count) in [
                (0u32, aligned_out, 960u32),
                (1u32, unaligned_out, 960u32),
                (1u32, base.wrapping_add(0x30003), 0u32), // zero frames at misaligned ptr
            ] {
                let proc_cmd = Process {
                    id: id(PROCESS, stream),
                    pitch_ramp: 0.0,
                    target_pitch: 1.0,
                    first_frame: 0,
                    frame_count,
                    input_length: n as u32,
                    input: base,
                    output_length: 960 * 8,
                    output: out_ptr,
                };
                assert_eq!(
                    XApuEnqueueCommand(handle, (&raw const proc_cmd).cast(), std::ptr::null_mut()),
                    S_OK
                );
                let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
                assert_eq!(XApuDequeueResult(handle, res.as_mut_ptr()), S_OK);
                // SAFETY: written by `XApuDequeueResult`.
                let decoded = unsafe { res.assume_init() };
                let (err, frames, len) = (decoded.error, decoded.frames, decoded.output_length);
                assert_eq!((err, frames, len), (S_OK, frame_count, frame_count * 8));
            }

            // SAFETY: both output regions are inside connection memory and hold 960 * 8 bytes.
            let (aligned_bytes, unaligned_bytes) = unsafe {
                (
                    std::slice::from_raw_parts(aligned_out, 960 * 8),
                    std::slice::from_raw_parts(unaligned_out, 960 * 8),
                )
            };
            assert_eq!(
                unaligned_bytes, aligned_bytes,
                "unaligned output must match aligned output (deinterleaved={deinterleaved})"
            );
            let samples: Vec<f32> = unaligned_bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect();
            let energy: f32 = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
            assert!(
                energy > 0.01,
                "expected decoded tone (deinterleaved={deinterleaved}), energy={energy}"
            );
            assert_eq!(XApuDisconnect(handle), S_OK);
        }
    }

    #[test]
    fn connect_accepts_unaligned_input_output_and_handle() {
        let input = ConnectInput {
            process: DECODE_OPUS,
            streams: 2,
            commands_per_stream: 2,
            memory: 0x1000,
            frames_per_output: 0,
            options: 0,
        };
        let mut in_buf = vec![0u8; size_of::<ConnectInput>() + 1];
        let mut out_buf = vec![0xAAu8; size_of::<ConnectOutput>() + 1];
        let mut handle_buf = vec![0xBBu8; size_of::<*mut Connection>() + 1];
        let mut total_buf = vec![0xCCu8; size_of::<u32>() + 1];

        let in_ptr = in_buf.as_mut_ptr().wrapping_add(1).cast::<ConnectInput>();
        let out_ptr = out_buf.as_mut_ptr().wrapping_add(1).cast::<ConnectOutput>();
        let handle_ptr = handle_buf
            .as_mut_ptr()
            .wrapping_add(1)
            .cast::<*mut Connection>();
        let total_ptr = total_buf.as_mut_ptr().wrapping_add(1).cast::<u32>();

        // SAFETY: buffers are sized to hold each struct/scalar at offset +1.
        unsafe { in_ptr.write_unaligned(input) };
        assert_eq!(XApuConnect(in_ptr, out_ptr, handle_ptr), S_OK);
        // SAFETY: written above.
        let handle = unsafe { handle_ptr.read_unaligned() };
        let output = unsafe { out_ptr.read_unaligned() };
        assert!(!handle.is_null() && !output.memory.is_null());

        let notify = id(NOTIFY, 0);
        assert_eq!(XApuEnqueueCommand(handle, &notify, total_ptr), S_OK);
        // SAFETY: written above.
        assert_eq!(unsafe { total_ptr.read_unaligned() }, 1);
        assert_eq!(XApuGetResultCount(handle, total_ptr), 1);
        assert_eq!(unsafe { total_ptr.read_unaligned() }, 0);
        let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
        assert_eq!(XApuDequeueResult(handle, res.as_mut_ptr()), S_OK);
        assert_eq!(XApuDisconnect(handle), S_OK);
    }

    #[test]
    fn stale_and_foreign_handles_are_rejected_without_uaf() {
        let input = ConnectInput {
            process: DECODE_OPUS,
            streams: 2,
            commands_per_stream: 2,
            memory: 0x1000,
            frames_per_output: 0,
            options: 0,
        };
        let mut output = ConnectOutput {
            memory: std::ptr::null_mut(),
            result_event: std::ptr::null_mut(),
        };
        let mut handle = std::ptr::null_mut();
        assert_eq!(XApuConnect(&input, &mut output, &mut handle), S_OK);
        assert_eq!(XApuDisconnect(handle), S_OK);

        let notify = id(NOTIFY, 0);
        let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
        let mut total = 77u32;
        for bad in [handle, 0xdead_beefusize as *mut Connection] {
            assert_eq!(XApuDisconnect(bad), E_INVALIDARG);
            assert_eq!(XApuEnqueueCommand(bad, &notify, &mut total), E_INVALIDARG);
            assert_eq!(XApuDequeueResult(bad, res.as_mut_ptr()), E_INVALIDARG);
            assert_eq!(XApuGetResultCount(bad, &mut total), 0);
            assert_eq!(total, 77);
        }

        // Failed XApuConnect clears non-null output and handle.
        let bad_input = ConnectInput {
            streams: 0,
            ..input
        };
        let mut out_dirty = ConnectOutput {
            memory: 0x1234usize as *mut c_void,
            result_event: 0x5678usize as HANDLE,
        };
        let mut handle_dirty = 0x9abcusize as *mut Connection;
        assert_eq!(
            XApuConnect(&bad_input, &mut out_dirty, &mut handle_dirty),
            E_INVALIDARG
        );
        assert!(out_dirty.memory.is_null() && out_dirty.result_event.is_null());
        assert!(handle_dirty.is_null());
    }

    /// The converter at pitch 1 gives its input back one frame behind
    /// (each output frame needs the next input frame); at pitch 2 every
    /// other frame; a ramp moves the pitch by its step per output frame,
    /// and an out-of-range target is clamped.
    #[test]
    fn the_converter_reads_the_input_at_its_pitch() {
        let mut c = Converter::new(1, 1.0);
        c.input.extend((0..8).map(|i| i as f32));
        assert_eq!(c.run(1.0, 0.0), 7);
        assert_eq!(
            c.output.drain(..).collect::<Vec<_>>(),
            [0., 1., 2., 3., 4., 5., 6.]
        );
        assert_eq!(c.input, [7.0], "the last frame waits for the next");

        let mut c = Converter::new(1, 2.0);
        c.input.extend((0..9).map(|i| i as f32));
        assert_eq!(c.run(2.0, 0.0), 8);
        assert_eq!(c.output.drain(..).collect::<Vec<_>>(), [0., 2., 4., 6.]);

        let mut c = Converter::new(2, 0.5);
        c.input.extend([0.0, 10.0, 1.0, 11.0]);
        c.run(0.5, 0.0);
        assert_eq!(
            c.output.drain(..).collect::<Vec<_>>(),
            [0.0, 10.0, 0.5, 10.5]
        );

        let mut c = Converter::new(1, 1.0);
        c.input.extend((0..64).map(|i| i as f32));
        c.run(1.5, 0.25);
        assert_eq!(c.pitch, 1.5);
        let out: Vec<f32> = c.output.drain(..4).collect();
        assert_eq!(out, [0.0, 1.0, 2.25, 3.75]);
        c.input.extend([0.0; 4]);
        c.run(100.0, 0.0);
        assert_eq!(c.pitch, MAX_PITCH);
        c.reset();
        assert_eq!((c.pitch, c.input.len(), c.output.len()), (1.0, 0, 0));
        assert_eq!(Converter::new(1, f32::NAN).pitch, 1.0);
    }

    /// At the lowest pitch with nothing taken, the converted frames stop at
    /// their cap and the input kept stops at its own.
    #[test]
    fn the_converter_queues_are_capped() {
        let mut c = Converter::new(2, MIN_PITCH);
        for _ in 0..16 {
            c.input.extend(std::iter::repeat_n(0.25, MAX_FRAMES * 2));
            c.run(MIN_PITCH, 0.0);
            assert!(c.output.len() <= OUTPUT_CAP * 2);
            assert!(c.input.len() <= INPUT_CAP * 2);
        }
        assert_eq!(c.output.len(), OUTPUT_CAP * 2);
        assert_eq!(c.input.len(), INPUT_CAP * 2);
        // Taking output lets conversion go on.
        c.output.drain(..1024 * 2);
        c.run(MIN_PITCH, 0.0);
        assert_eq!(c.output.len(), OUTPUT_CAP * 2);
    }

    fn connect(
        process: u32,
        frames_per_output: u32,
        options: u32,
    ) -> (HRESULT, *mut Connection, *mut u8) {
        let input = ConnectInput {
            process,
            streams: 2,
            commands_per_stream: 4,
            memory: 0x4_0000,
            frames_per_output,
            options,
        };
        let mut output = ConnectOutput {
            memory: std::ptr::null_mut(),
            result_event: std::ptr::null_mut(),
        };
        let mut handle = std::ptr::null_mut();
        let hr = XApuConnect(&input, &mut output, &mut handle);
        (hr, handle, output.memory.cast())
    }

    fn run_command<T>(handle: *mut Connection, command: &T) -> ApuResult {
        assert_eq!(
            XApuEnqueueCommand(handle, (command as *const T).cast(), std::ptr::null_mut()),
            S_OK
        );
        let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
        assert_eq!(XApuDequeueResult(handle, res.as_mut_ptr()), S_OK);
        // SAFETY: written by `XApuDequeueResult`.
        unsafe { res.assume_init() }
    }

    fn activate(handle: *mut Connection, stream: u32, channels: u32, start_pitch: f32) -> HRESULT {
        let command = Activate {
            id: id(ACTIVATE, stream),
            channels,
            init_length: 0,
            init: std::ptr::null(),
            start_pitch,
            processing_length: 0,
            processing: std::ptr::null_mut(),
        };
        run_command(handle, &command).error
    }

    /// Converting connections name a chunk of a size the console has; plain
    /// decoding names none, and an unknown kind is still not implemented.
    #[test]
    fn converting_connections_need_an_output_chunk() {
        for (process, frames, expected) in [
            (DECODE_OPUS, 0, S_OK),
            (DECODE_OPUS, 480, E_INVALIDARG),
            (DECODE_CONVERT_OPUS, 0, E_INVALIDARG),
            (DECODE_CONVERT_OPUS, 480, S_OK),
            (CONVERT_PCM, 1024, S_OK),
            (CONVERT_PCM, 500, E_INVALIDARG),
            (9, 0, E_NOTIMPL),
        ] {
            let (hr, handle, _) = connect(process, frames, 0);
            assert_eq!(hr, expected, "process {process}, {frames} frames");
            if hr == S_OK {
                assert_eq!(XApuDisconnect(handle), S_OK);
            }
        }
    }

    /// Float PCM in, a chunk of converted frames out once there is one: at
    /// pitch 2, 300 input frames make 150 output frames, short of a chunk of
    /// 256; 300 more make a chunk, the rest kept; `FLUSH` gives what is left.
    /// Deinterleaved input and output put the right channel after the left.
    #[test]
    fn pcm_is_converted_in_chunks() {
        let (hr, handle, base) =
            connect(CONVERT_PCM, 256, DEINTERLEAVED_INPUT | DEINTERLEAVED_OUTPUT);
        assert_eq!(hr, S_OK);
        assert_eq!(activate(handle, 0, 2, 2.0), S_OK);
        assert_eq!(activate(handle, 0, 2, 2.0), ALREADY_ACTIVE);
        assert_eq!(activate(handle, 1, 3, 1.0), E_INVALIDARG);

        // 300 frames: left i, right -i, deinterleaved.
        let frames = 300usize;
        let samples: Vec<f32> = (0..frames)
            .map(|i| i as f32)
            .chain((0..frames).map(|i| -(i as f32)))
            .collect();
        // SAFETY: inside the connection memory.
        unsafe {
            std::ptr::copy_nonoverlapping(samples.as_ptr().cast::<u8>(), base, samples.len() * 4);
        }
        let out = base.wrapping_add(0x1_0001); // unaligned on purpose
        let command = |options: u32| Process {
            id: CommandId {
                options,
                ..id(PROCESS, 0)
            },
            pitch_ramp: 0.0,
            target_pitch: 2.0,
            first_frame: 0,
            frame_count: 0,
            input_length: (samples.len() * 4) as u32,
            input: base,
            output_length: 512 * 4,
            output: out,
        };
        let read = |at: usize| {
            // SAFETY: inside the connection memory, read as bytes.
            f32::from_le_bytes(unsafe { out.add(at * 4).cast::<[u8; 4]>().read() })
        };

        // 300 frames at pitch 2: 150 out, under a chunk.
        let r = run_command(handle, &command(0));
        assert_eq!((r.error, r.frames, r.output_length), (S_OK, 0, 0));
        assert_eq!({ r.state }, NEED_MORE_INPUT);
        assert_eq!({ r.pitch }, 2.0);
        assert_eq!(r.state_data & 0xffff, 150, "converted frames kept");
        assert_eq!(r.state_data >> 16 & 0xffff, 300, "input frames used up");

        // 300 more: 300 out, a chunk given.
        let r = run_command(handle, &command(0));
        assert_eq!((r.error, r.frames, r.output_length), (S_OK, 256, 512 * 4));
        assert_eq!(r.state & OUTPUT_READY, OUTPUT_READY);
        assert_eq!((read(0), read(1), read(255)), (0.0, 2.0, 210.0));
        assert_eq!(
            (read(256), read(257)),
            (0.0, -2.0),
            "right channel after the chunk"
        );
        assert_eq!(r.state_data & 0xffff, 300 - 256);

        // A flush gives the 44 left, even less than a chunk.
        let flush = Process {
            input_length: 0,
            ..command(FLUSH)
        };
        let r = run_command(handle, &flush);
        assert_eq!((r.error, r.frames), (S_OK, 44));
        assert_eq!({ r.state }, OUTPUT_READY | NEED_MORE_INPUT);

        // A full reset drops the converter's frames; a decoder-only reset
        // on a PCM stream has none to drop and keeps the pitch.
        let reset = CommandId {
            options: RESET_DECODER,
            ..id(RESET, 0)
        };
        assert_eq!({ run_command(handle, &reset).error }, S_OK);
        assert_eq!({ run_command(handle, &id(RESET, 0)).error }, S_OK);
        let r = run_command(handle, &id(DEACTIVATE, 0));
        assert_eq!({ r.error }, S_OK);
        assert_eq!({ run_command(handle, &command(0)).error }, INVALID_STREAM);
        assert_eq!(XApuDisconnect(handle), S_OK);
    }

    /// An Opus packet decoded then converted: 960 frames at pitch 1 make
    /// 959 out, so one chunk of 480 and 479 kept, short of the next chunk.
    #[test]
    fn opus_is_decoded_then_converted() {
        let tone: Vec<f32> = (0..960).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        let mut encoder = OpusEncoder::new(48_000, 1, Application::Audio).unwrap();
        let mut packet = [0u8; 1500];
        let n = encoder.encode(&tone, 960, &mut packet).unwrap();

        let (hr, handle, base) = connect(DECODE_CONVERT_OPUS, 480, 0);
        assert_eq!(hr, S_OK);
        assert_eq!(activate(handle, 0, 1, 1.0), S_OK);
        // SAFETY: inside the connection memory.
        unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base, n) };
        let command = Process {
            id: id(PROCESS, 0),
            pitch_ramp: 0.0,
            target_pitch: 1.0,
            first_frame: 0,
            frame_count: 960,
            input_length: n as u32,
            input: base,
            output_length: 480 * 4,
            output: base.wrapping_add(0x1_0000),
        };
        let r = run_command(handle, &command);
        assert_eq!((r.error, r.frames, r.output_length), (S_OK, 480, 480 * 4));
        assert_eq!({ r.state }, OUTPUT_READY | NEED_MORE_INPUT);
        assert_eq!(r.state_data & 0xffff, 959 - 480);

        let garbage = [0xffu8; 3];
        let bad = Process {
            input_length: 3,
            input: garbage.as_ptr(),
            ..command
        };
        assert_eq!({ run_command(handle, &bad).error }, BAD_PACKET);
        assert_eq!(XApuDisconnect(handle), S_OK);
    }
}
