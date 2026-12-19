//! Two diagnostics of the inputs the title hands our upscalers (DLSS, FSR,
//! DittoSR), for the temporal faults they show and the title's own path
//! does not (lone bright pixels that flicker, patches of light, shadows or
//! whole facades whose tint changes for part of a second):
//!
//! - [`dispatched`] counts, always, the resets sent with each dispatch by
//!   cause ([`CAUSE_TITLE`], [`CAUSE_NO_HISTORY`], [`CAUSE_GAP`]) and the
//!   dispatches whose jitter, motion vector scale or render size look
//!   wrong or changed, at INFO once a minute. A few atomics' worth of work
//!   a frame, under a lock no other thread takes.
//! - `LEONIDA_UPSCALER_INPUT_DUMP=<n>` (off by default): once the file
//!   [`TRIGGER`] appears in the data folder (`LEONIDA_DATA_DIR`; looked for
//!   at most once a frame, only while the switch is on), the upscaler's
//!   inputs of the next `n` frames are written to disk ([`capture`]):
//!   colour, depth, motion vectors, exposure, reactive and transparency
//!   masks where the title names them, as PFM where the format is one of
//!   floats or normalised integers this file reads ([`decoder`]), else the
//!   bytes as they are; and a JSON file per frame with the jitter, vector
//!   scale, resets, sizes, planes and field of view. The trigger file is
//!   deleted once taken.
//!
//! # The capture
//!
//! Recorded into the title's list after the upscaler's dispatch: each
//! input moved from the state the title states it in (common, for a view
//! placed in another texture's memory, whose copy rests there) to copy
//! source and copied into a read-back buffer of ours, then moved back;
//! and 8 bytes from an upload buffer of ours, a number of the capture's,
//! copied behind them. The list holds a ticket ([`Ticket`]) which is
//! dropped at its reset, after it has run or without running: the drop
//! hands the buffer to the writer thread, which reads the number to know
//! whether the copies ran, converts and writes the files. Nothing waits for
//! the card. Read-back memory in flight is bounded ([`IN_FLIGHT_BUDGET`])
//! and so is the writer's queue ([`QUEUE`]): a frame that finds either full
//! is skipped and said. These files are the game's pictures: they stay on
//! the machine that made them.
//!
//! Not part of any translation's key: no shader is prepared again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;
use crate::object::This;

/// The reset was the title's (its dispatch's flag).
pub(crate) const CAUSE_TITLE: u8 = 1;
/// Ours: the feature has no history to blend with (made at this dispatch,
/// for a new size, exposure mode or a change between Ray Reconstruction
/// and Super Resolution; or its last evaluation failed).
pub(crate) const CAUSE_NO_HISTORY: u8 = 2;
/// Ours: a dispatch of the title's before this one never reached the
/// upscaler, or failed (its history would skip a frame).
pub(crate) const CAUSE_GAP: u8 = 4;

/// The file whose appearance starts a capture.
pub(crate) const TRIGGER: &str = "dump-now";
/// The most frames one capture takes.
pub(crate) const MAX_FRAMES: u32 = 240;
/// Read-back memory the captures not yet written may hold.
const IN_FLIGHT_BUDGET: u64 = 1 << 30;
/// Captures the writer's queue holds.
const QUEUE: usize = 64;
/// `D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`.
const PLACEMENT: u64 = 512;
/// `D3D12_RESOURCE_STATE_COPY_SOURCE`.
const COPY_SOURCE: u32 = 0x800;
const REPORT_EVERY: Duration = Duration::from_secs(60);

// ----------------------------------------------------------------------------
// The counts

/// What a dispatch gave the upscaler, for the counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Seen {
    pub(crate) jitter: [f32; 2],
    pub(crate) scale: [f32; 2],
    pub(crate) render: [u32; 2],
}

/// Counts since the last report, and the dispatch before.
#[derive(Default, Debug, PartialEq)]
pub(crate) struct Tally {
    pub(crate) dispatches: u64,
    pub(crate) resets: u64,
    pub(crate) title: u64,
    pub(crate) no_history: u64,
    pub(crate) gap: u64,
    /// A jitter offset past half a pixel on an axis (or not finite).
    pub(crate) jitter_outside: u64,
    /// The same jitter as the dispatch before: no new sub-pixel position.
    pub(crate) jitter_repeated: u64,
    /// A motion vector scale other than the dispatch before's.
    pub(crate) scale_changed: u64,
    pub(crate) render_changed: u64,
    before: Option<Seen>,
}

impl Tally {
    pub(crate) fn note(&mut self, seen: Seen, causes: u8) {
        self.dispatches += 1;
        self.resets += u64::from(causes != 0);
        self.title += u64::from(causes & CAUSE_TITLE != 0);
        self.no_history += u64::from(causes & CAUSE_NO_HISTORY != 0);
        self.gap += u64::from(causes & CAUSE_GAP != 0);
        self.jitter_outside += u64::from(seen.jitter.iter().any(|j| !j.is_finite() || j.abs() > 0.5));
        if let Some(before) = self.before {
            self.jitter_repeated += u64::from(before.jitter.map(f32::to_bits) == seen.jitter.map(f32::to_bits));
            self.scale_changed += u64::from(before.scale.map(f32::to_bits) != seen.scale.map(f32::to_bits));
            self.render_changed += u64::from(before.render != seen.render);
        }
        self.before = Some(seen);
    }

    /// The counts, cleared; the dispatch before is kept.
    pub(crate) fn take(&mut self) -> Tally {
        let before = self.before;
        let mut taken = std::mem::take(self);
        taken.before = None;
        self.before = before;
        taken
    }
}

static TALLY: Mutex<(Option<Instant>, Tally)> = Mutex::new((None, Tally {
    dispatches: 0,
    resets: 0,
    title: 0,
    no_history: 0,
    gap: 0,
    jitter_outside: 0,
    jitter_repeated: 0,
    scale_changed: 0,
    render_changed: 0,
    before: None,
}));

/// The counts of one dispatch; the report once a minute at most (the
/// first a minute after the first dispatch).
fn count(upscaler: &'static str, seen: Seen, causes: u8) {
    let now = Instant::now();
    let mut tally = TALLY.lock().unwrap_or_else(|e| e.into_inner());
    let since = *tally.0.get_or_insert(now);
    tally.1.note(seen, causes);
    let elapsed = now.saturating_duration_since(since);
    if elapsed < REPORT_EVERY {
        return;
    }
    tally.0 = Some(now);
    let t = tally.1.take();
    drop(tally);
    tracing::info!(
        upscaler,
        seconds = elapsed.as_secs(),
        dispatches = t.dispatches,
        resets = t.resets,
        by_title = t.title,
        no_history = t.no_history,
        after_gap = t.gap,
        "upscaler resets: since the last report, by cause (the title's flag; ours: a feature with no history, a \
         dispatch missed or failed before)"
    );
    tracing::info!(
        upscaler,
        jitter_outside_half_pixel = t.jitter_outside,
        jitter_same_as_before = t.jitter_repeated,
        vector_scale_changed = t.scale_changed,
        render_size_changed = t.render_changed,
        "upscaler inputs: dispatches since the last report whose jitter or vector scale look wrong or changed \
         (expected 0 each)"
    );
}

// ----------------------------------------------------------------------------
// The switch and the trigger

/// `LEONIDA_UPSCALER_INPUT_DUMP`: unset, empty or an off word: off; a
/// whole number from 1: the frames a capture takes, at most
/// [`MAX_FRAMES`]. Anything else is off, with a warning.
pub(crate) fn parse_frames(value: Option<&str>) -> (Option<u32>, Option<String>) {
    let Some(raw) = value else { return (None, None) };
    let said = raw.trim();
    if matches!(said.to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no") {
        return (None, None);
    }
    match said.parse::<u32>() {
        Ok(n) if n > MAX_FRAMES => (Some(MAX_FRAMES), Some(format!("{n} frames asked; {MAX_FRAMES} taken"))),
        Ok(n) => (Some(n), None),
        Err(_) => (None, Some(format!("{said:?} is no number of frames; off"))),
    }
}

/// The frames a capture takes, where the switch is on; read once, said then.
fn frames() -> Option<u32> {
    static READ: OnceLock<Option<u32>> = OnceLock::new();
    *READ.get_or_init(|| {
        let (frames, warning) = parse_frames(std::env::var("LEONIDA_UPSCALER_INPUT_DUMP").ok().as_deref());
        if let Some(w) = warning {
            tracing::warn!("LEONIDA_UPSCALER_INPUT_DUMP: {w}");
        }
        if let Some(n) = frames {
            tracing::info!(
                frames = n,
                trigger = %trigger_path().display(),
                "upscaler input dump: on; create the trigger file to write the upscaler's inputs of the next frames \
                 (LEONIDA_UPSCALER_INPUT_DUMP)"
            );
        }
        frames
    })
}

/// Whether `LEONIDA_UPSCALER_INPUT_DUMP` is on.
pub(crate) fn on() -> bool {
    frames().is_some()
}

/// The data folder (`LEONIDA_DATA_DIR`, else its default), else the
/// working folder.
fn base() -> PathBuf {
    leonida_core::config::Config::load().map_or_else(|_| PathBuf::from("."), |c| c.data_dir)
}

fn trigger_path() -> &'static Path {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| base().join(TRIGGER))
}

/// Whether the trigger file is there; taken (deleted) if it is.
fn take_trigger(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    if let Err(e) = std::fs::remove_file(path) {
        tracing::warn!(path = %path.display(), "upscaler input dump: the trigger file could not be deleted ({e})");
    }
    true
}

/// When a dispatch is captured: the trigger looked for at most once a
/// frame, then the `n` frames after it, one dispatch each.
#[derive(Default, Debug)]
pub(crate) struct Arm {
    left: u32,
    seen: Option<u64>,
    session: u32,
    taken: u32,
}

/// A dispatch to capture: the capture's number, the frame's place in it
/// and whether it is the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Take {
    pub(crate) session: u32,
    pub(crate) index: u32,
    pub(crate) last: bool,
}

impl Arm {
    /// The dispatch of frame `frame`: whether to capture it. `trigger` is
    /// asked (and takes the file) only between captures, once a frame.
    pub(crate) fn step(&mut self, frame: u64, frames: u32, trigger: impl FnOnce() -> bool) -> Option<Take> {
        if self.seen == Some(frame) {
            return None;
        }
        self.seen = Some(frame);
        if self.left == 0 {
            if frames == 0 || !trigger() {
                return None;
            }
            self.session += 1;
            self.left = frames;
            self.taken = 0;
        }
        self.left -= 1;
        let index = self.taken;
        self.taken += 1;
        Some(Take { session: self.session, index, last: self.left == 0 })
    }
}

static ARM: Mutex<Arm> = Mutex::new(Arm { left: 0, seen: None, session: 0, taken: 0 });
/// Read-back bytes of the captures not yet written.
static IN_FLIGHT: AtomicU64 = AtomicU64::new(0);
/// The capture's number written into the read-back buffer behind the copies.
static NEXT_MARK: AtomicU64 = AtomicU64::new(1);
/// Frames of the current capture written and skipped.
static WRITTEN: AtomicU32 = AtomicU32::new(0);
static SKIPPED: AtomicU32 = AtomicU32::new(0);
/// The current capture's folder.
static FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);

// ----------------------------------------------------------------------------
// The dispatch

/// What the upscaler was given beside the title's description.
pub(crate) struct Sent {
    pub(crate) upscaler: &'static str,
    /// The context's dispatch number (DLSS), else 0.
    pub(crate) dispatch: u64,
    pub(crate) jitter: [f32; 2],
    pub(crate) scale: [f32; 2],
    pub(crate) reset: bool,
    /// [`CAUSE_TITLE`], [`CAUSE_NO_HISTORY`], [`CAUSE_GAP`].
    pub(crate) causes: u8,
    /// The context's creation flags.
    pub(crate) flags: u32,
    /// Whether the upscaler's evaluation succeeded.
    pub(crate) evaluated: bool,
    /// DLSS's: what its feature and evaluation were given beyond the
    /// title's description, for `leonida dlss-replay` ([`crate::dlss_replay`]).
    pub(crate) dlss: Option<DlssSent>,
}

/// What a DLSS evaluation was given that the title's description does not
/// say: the frame's JSON `"dlss"` object.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DlssSent {
    /// The render size the feature was made for (the subrect is the
    /// dispatch's render size).
    pub(crate) feature_render: [u32; 2],
    pub(crate) perf_quality: i32,
    pub(crate) preset: u32,
    pub(crate) create_flags: i32,
    pub(crate) auto_exposure: bool,
    /// Ray Reconstruction's feature evaluated (not Super Resolution's).
    pub(crate) ray_reconstruction: bool,
    /// The colour given was clamped (`LEONIDA_UPSCALER_FIREFLY_CLAMP`): the
    /// dumped colour is the title's, before.
    pub(crate) firefly_clamp: bool,
    /// The title's reactive mask given as the bias mask (`LEONIDA_DLSS_REACTIVE`).
    pub(crate) bias_mask: bool,
    pub(crate) exposure_given: bool,
    /// The frame time sent.
    pub(crate) frame_ms: f32,
    /// The output's `DXGI_FORMAT`.
    pub(crate) output_format: u32,
}

impl DlssSent {
    pub(crate) fn json(&self) -> String {
        format!(
            "{{ \"feature_render\": [{}, {}], \"perf_quality\": {}, \"preset\": {}, \"create_flags\": {}, \
             \"auto_exposure\": {}, \"ray_reconstruction\": {}, \"firefly_clamp\": {}, \"bias_mask\": {}, \
             \"exposure_given\": {}, \"frame_ms\": {}, \"output_format\": {} }}",
            self.feature_render[0],
            self.feature_render[1],
            self.perf_quality,
            self.preset,
            self.create_flags,
            self.auto_exposure,
            self.ray_reconstruction,
            self.firefly_clamp,
            self.bias_mask,
            self.exposure_given,
            json_f32(self.frame_ms),
            self.output_format,
        )
    }
}

fn read<T: Copy>(desc: *const u8, offset: usize) -> T {
    // SAFETY: a field of the title's `ffxDispatchDescUpscale`, by the layout
    // of `ffx_upscale.h` (`crate::fsr` `DispatchUpscale`).
    unsafe { desc.add(offset).cast::<T>().read_unaligned() }
}

/// After an upscaler dispatch of the title's description `desc`, recorded
/// into `list` (after the upscaler, every input back in the state the
/// title states it in): the counts, and the capture where one is asked.
pub(crate) fn dispatched(list: &HostList, desc: *const u8, sent: &Sent) {
    let render: [u32; 2] = [read(desc, 0x178), read(desc, 0x17C)];
    count(sent.upscaler, Seen { jitter: sent.jitter, scale: sent.scale, render }, sent.causes);
    let Some(frames) = frames() else { return };
    let frame = crate::frame::current();
    let take = ARM.lock().unwrap_or_else(|e| e.into_inner()).step(frame, frames, || take_trigger(trigger_path()));
    let Some(take) = take else { return };
    if take.index == 0 {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let folder = base().join("upscaler-dumps").join(format!("{stamp}-{}", take.session));
        tracing::info!(
            frames,
            folder = %folder.display(),
            "upscaler input dump: the trigger file was found; the next frames' inputs go to this folder"
        );
        WRITTEN.store(0, Relaxed);
        SKIPPED.store(0, Relaxed);
        *FOLDER.lock().unwrap_or_else(|e| e.into_inner()) = Some(folder);
    }
    let folder = FOLDER.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(base);
    if let Err(why) = capture(list, desc, sent, take, frame, &folder) {
        skipped(take, &folder, &why);
    }
}

fn skipped(take: Take, folder: &Path, why: &str) {
    let n = SKIPPED.fetch_add(1, Relaxed);
    if n < 8 {
        tracing::warn!(index = take.index, "upscaler input dump: a frame skipped: {why}");
    }
    if take.last {
        finished(folder);
    }
}

fn finished(folder: &Path) {
    tracing::info!(
        written = WRITTEN.load(Relaxed),
        skipped = SKIPPED.load(Relaxed),
        folder = %folder.display(),
        "upscaler input dump: capture done"
    );
}

/// The description's resources: name, where the resource is.
const SLOTS: [(&str, usize); 6] =
    [("colour", 0x18), ("depth", 0x48), ("motion", 0x78), ("exposure", 0xA8), ("reactive", 0xD8), ("transparency", 0x108)];
/// Where an `FfxApiResource` holds its state.
const STATE_AT: usize = std::mem::offset_of!(crate::ffx::Resource, state);
const _: () = assert!(STATE_AT == 0x28);

/// One input copied.
struct Item {
    name: &'static str,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
    rows: u32,
    row_pitch: u32,
    row_bytes: u64,
    offset: u64,
    /// The legacy state the title states it in (0: common).
    state: u32,
    alias: bool,
}

/// A capture handed to the writer.
struct Job {
    folder: PathBuf,
    take: Take,
    meta: String,
    read_back: ID3D12Resource,
    size: u64,
    mark_at: u64,
    mark: u64,
    items: Vec<Item>,
    /// Kept until the list has run (its copy is in it).
    _upload: ID3D12Resource,
}

// SAFETY: D3D12 objects are free-threaded; the rest is plain data.
unsafe impl Send for Job {}

/// What the list holds: the job, handed to the writer at the list's reset.
struct Ticket(Option<Job>);

impl Drop for Ticket {
    fn drop(&mut self) {
        let Some(job) = self.0.take() else { return };
        let (take, folder, size) = (job.take, job.folder.clone(), job.size);
        let why = match writer().map(|w| w.try_send(job)) {
            Some(Ok(())) => return,
            Some(Err(TrySendError::Full(_))) => "the writer's queue is full",
            Some(Err(TrySendError::Disconnected(_))) | None => "the writer thread is not running",
        };
        IN_FLIGHT.fetch_sub(size, Relaxed);
        skipped(take, &folder, why);
    }
}

fn writer() -> Option<&'static SyncSender<Job>> {
    static WRITER: OnceLock<Option<SyncSender<Job>>> = OnceLock::new();
    WRITER
        .get_or_init(|| {
            let (send, receive) = std::sync::mpsc::sync_channel::<Job>(QUEUE);
            match std::thread::Builder::new().name("upscaler input dump".into()).spawn(move || write_all(&receive)) {
                Ok(_) => Some(send),
                Err(e) => {
                    tracing::warn!("upscaler input dump: no writer thread ({e})");
                    None
                }
            }
        })
        .as_ref()
}

fn committed(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, size: u64, state: D3D12_RESOURCE_STATES) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a buffer.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }
        .map_err(|e| format!("a buffer of {size} bytes ({e})"))?;
    made.ok_or_else(|| "a buffer not made".to_owned())
}

fn json_f32(v: f32) -> String {
    if v.is_finite() { format!("{v}") } else { "null".to_owned() }
}

fn json_pair(v: [f32; 2]) -> String {
    format!("[{}, {}]", json_f32(v[0]), json_f32(v[1]))
}

/// The frame's JSON, but for its inputs (added by the writer).
fn meta(desc: *const u8, sent: &Sent, take: Take, frame: u64) -> String {
    let mut causes = Vec::new();
    for (bit, name) in [(CAUSE_TITLE, "title"), (CAUSE_NO_HISTORY, "no history"), (CAUSE_GAP, "gap")] {
        if sent.causes & bit != 0 {
            causes.push(format!("\"{name}\""));
        }
    }
    let u32s = |at: usize| [read::<u32>(desc, at), read::<u32>(desc, at + 4)];
    let f32s = |at: usize| [read::<f32>(desc, at), read::<f32>(desc, at + 4)];
    let (render, upscale) = (u32s(0x178), u32s(0x180));
    let planes = f32s(0x19C);
    format!(
        "{{\n  \"session\": {},\n  \"index\": {},\n  \"frame\": {frame},\n  \"upscaler\": \"{}\",\n  \"dispatch\": {},\n  \
         \"evaluated\": {},\n  \"render_size\": [{}, {}],\n  \"output_size\": [{}, {}],\n  \"jitter_title\": {},\n  \
         \"jitter_sent\": {},\n  \"vectors_scale_title\": {},\n  \"vectors_scale_sent\": {},\n  \"reset_title\": {},\n  \
         \"reset_sent\": {},\n  \"reset_causes\": [{}],\n  \"frame_ms\": {},\n  \"pre_exposure\": {},\n  \
         \"camera_near\": {},\n  \"camera_far\": {},\n  \"camera_fov_vertical\": {},\n  \"view_space_to_meters\": {},\n  \
         \"context_flags\": {},\n  \"dispatch_flags\": {},\n  \"dlss\": {},\n  \"matrices\": null",
        take.session,
        take.index,
        sent.upscaler,
        sent.dispatch,
        sent.evaluated,
        render[0],
        render[1],
        upscale[0],
        upscale[1],
        json_pair(f32s(0x168)),
        json_pair(sent.jitter),
        json_pair(f32s(0x170)),
        json_pair(sent.scale),
        read::<u8>(desc, 0x198) != 0,
        sent.reset,
        causes.join(", "),
        json_f32(read(desc, 0x190)),
        json_f32(read(desc, 0x194)),
        json_f32(planes[0]),
        json_f32(planes[1]),
        json_f32(read(desc, 0x1A4)),
        json_f32(read(desc, 0x1A8)),
        sent.flags,
        read::<u32>(desc, 0x1AC),
        sent.dlss.map_or_else(|| "null".to_owned(), |d| d.json()),
    )
}

/// The capture of one dispatch, recorded into `list`.
fn capture(list: &HostList, desc: *const u8, sent: &Sent, take: Take, frame: u64, folder: &Path) -> Result<(), String> {
    let host = crate::host::host().ok_or("no host device")?;
    let device = &host.device;
    let mut items = Vec::new();
    let mut copied: Vec<(This, ID3D12Resource, u32)> = Vec::new();
    let mut end = 0u64;
    for (name, at) in SLOTS {
        let title = read::<usize>(desc, at) as This;
        if title.is_null() || copied.iter().any(|c| c.0 == title) {
            continue;
        }
        let alias = crate::resource::alias_of(title).is_some();
        // Its host copy (a placed view's brought up to date), as the
        // upscalers' inputs are found.
        let Some(resource) = crate::dlss::input_resource(list, title) else { continue };
        let state = if alias {
            0
        } else {
            match crate::dlss::texture_state(read(desc, at + STATE_AT)) {
                Some(s) => s,
                None => continue,
            }
        };
        // SAFETY: a live resource.
        let d = unsafe { resource.GetDesc() };
        if d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || d.SampleDesc.Count != 1 {
            continue;
        }
        let offset = end.next_multiple_of(PLACEMENT);
        let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let (mut rows, mut row_bytes, mut total) = (0u32, 0u64, 0u64);
        // SAFETY: a plain query of the device for one subresource (mip 0,
        // plane 0: a depth texture's depth).
        unsafe {
            device.GetCopyableFootprints(&d, 0, 1, offset, Some(&mut layout), Some(&mut rows), Some(&mut row_bytes), Some(&mut total));
        }
        if total == u64::MAX || layout.Footprint.RowPitch == 0 {
            continue;
        }
        end = offset + total;
        items.push(Item {
            name,
            format: layout.Footprint.Format,
            width: layout.Footprint.Width,
            height: layout.Footprint.Height,
            rows,
            row_pitch: layout.Footprint.RowPitch,
            row_bytes,
            offset,
            state,
            alias,
        });
        copied.push((title, resource.clone(), state));
    }
    if items.is_empty() {
        return Err("no input could be copied".to_owned());
    }
    let mark_at = end.next_multiple_of(256);
    let size = mark_at + 256;
    if IN_FLIGHT.fetch_add(size, Relaxed) + size > IN_FLIGHT_BUDGET {
        IN_FLIGHT.fetch_sub(size, Relaxed);
        return Err(format!("{} MiB of read-back memory is waiting to be written", IN_FLIGHT_BUDGET >> 20));
    }
    let made = (|| {
        let read_back = committed(device, D3D12_HEAP_TYPE_READBACK, size, D3D12_RESOURCE_STATE_COPY_DEST)?;
        let upload = committed(device, D3D12_HEAP_TYPE_UPLOAD, 256, D3D12_RESOURCE_STATE_GENERIC_READ)?;
        Ok::<_, String>((read_back, upload))
    })();
    let (read_back, upload) = match made {
        Ok(m) => m,
        Err(e) => {
            IN_FLIGHT.fetch_sub(size, Relaxed);
            return Err(e);
        }
    };
    let mark = NEXT_MARK.fetch_add(1, Relaxed) | 1 << 63;
    // SAFETY: an upload buffer of 256 bytes, written whole before any use.
    unsafe {
        let mut mapped: *mut std::ffi::c_void = std::ptr::null_mut();
        if upload.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut mapped)).is_err() || mapped.is_null() {
            IN_FLIGHT.fetch_sub(size, Relaxed);
            return Err("the upload buffer could not be mapped".to_owned());
        }
        mapped.cast::<u64>().write_unaligned(mark);
        upload.Unmap(0, None);
    }
    let _direct = list.list.section();
    for (title, _, state) in &copied {
        if state & COPY_SOURCE == 0 {
            crate::barriers::title_transition(list, *title as usize, u32::MAX, *state, COPY_SOURCE);
        }
    }
    let l = &list.list;
    l.settle();
    for (item, (_, resource, _)) in items.iter().zip(&copied) {
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(&read_back) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: item.offset,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: item.format,
                        Width: item.width,
                        Height: item.height,
                        Depth: 1,
                        RowPitch: item.row_pitch,
                    },
                },
            },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(resource) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        // SAFETY: an open list; the title's live texture, in copy source,
        // and our buffer, which the list keeps.
        unsafe { l.CopyTextureRegion(&to, 0, 0, 0, &from, None) };
    }
    // SAFETY: an open list; our two buffers, kept by the list.
    unsafe { l.CopyBufferRegion(&read_back, mark_at, &upload, 0, 8) };
    for (title, _, state) in &copied {
        if state & COPY_SOURCE == 0 {
            crate::barriers::title_transition(list, *title as usize, u32::MAX, COPY_SOURCE, *state);
        }
    }
    for (_, resource, _) in &copied {
        list.keep(resource);
    }
    list.keep(&read_back);
    list.keep(&upload);
    list.hold(Box::new(Ticket(Some(Job {
        folder: folder.to_owned(),
        take,
        meta: meta(desc, sent, take, frame),
        read_back,
        size,
        mark_at,
        mark,
        items,
        _upload: upload,
    }))));
    Ok(())
}

// ----------------------------------------------------------------------------
// The writer

fn write_all(jobs: &Receiver<Job>) {
    while let Ok(job) = jobs.recv() {
        let (take, folder, size) = (job.take, job.folder.clone(), job.size);
        match write(&job) {
            Ok(()) => {
                WRITTEN.fetch_add(1, Relaxed);
                if take.last {
                    finished(&folder);
                }
            }
            Err(why) => skipped(take, &folder, &why),
        }
        drop(job);
        IN_FLIGHT.fetch_sub(size, Relaxed);
    }
}

fn write(job: &Job) -> Result<(), String> {
    std::fs::create_dir_all(&job.folder).map_err(|e| format!("{} ({e})", job.folder.display()))?;
    let mut mapped: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: our read-back buffer, which the card no longer writes (its
    // list has been reset), mapped whole for reading.
    unsafe { job.read_back.Map(0, Some(&D3D12_RANGE { Begin: 0, End: job.size as usize }), Some(&mut mapped)) }
        .map_err(|e| format!("the read-back buffer could not be mapped ({e})"))?;
    if mapped.is_null() {
        return Err("the read-back buffer could not be mapped".to_owned());
    }
    // SAFETY: the mapping of `size` bytes, read only, until the unmap below.
    let bytes = unsafe { std::slice::from_raw_parts(mapped.cast::<u8>().cast_const(), job.size as usize) };
    let result = write_mapped(job, bytes);
    // SAFETY: the mapping made above; nothing written.
    unsafe { job.read_back.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 })) };
    result
}

fn write_mapped(job: &Job, bytes: &[u8]) -> Result<(), String> {
    let at = job.mark_at as usize;
    let mark = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or_default());
    if mark != job.mark {
        return Err("its list did not run (the copies' mark is not there)".to_owned());
    }
    let stem = format!("frame-{:03}", job.take.index);
    let mut inputs = Vec::new();
    for item in &job.items {
        let height = item.height;
        let packed = rows(bytes, item.offset as usize, item.row_pitch as usize, item.row_bytes as usize, item.rows as usize)?;
        let (file, stored, channels) = match decoder(item.format) {
            Some(decode) if packed.len() == decode.size * item.width as usize * height as usize => {
                let floats = decode.floats(&packed);
                let name = format!("{stem}-{}.pfm", item.name);
                write_file(&job.folder.join(&name), &pfm(item.width, height, decode.channels, &floats))?;
                (name, "pfm", decode.channels)
            }
            _ => {
                let name = format!("{stem}-{}.raw", item.name);
                write_file(&job.folder.join(&name), &packed)?;
                (name, "raw", 0)
            }
        };
        inputs.push(format!(
            "    {{ \"name\": \"{}\", \"file\": \"{file}\", \"stored\": \"{stored}\", \"channels\": {channels}, \
             \"dxgi_format\": {}, \"width\": {}, \"height\": {height}, \"bytes_per_row\": {}, \"state\": {}, \
             \"placed_alias\": {} }}",
            item.name, item.format.0, item.width, item.row_bytes, item.state, item.alias,
        ));
    }
    let json = format!("{},\n  \"inputs\": [\n{}\n  ]\n}}\n", job.meta, inputs.join(",\n"));
    write_file(&job.folder.join(format!("{stem}.json")), json.as_bytes())
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|e| format!("{} ({e})", path.display()))
}

/// `height` rows of `row_bytes` each, `pitch` apart from `offset`, packed.
pub(crate) fn rows(bytes: &[u8], offset: usize, pitch: usize, row_bytes: usize, height: usize) -> Result<Vec<u8>, String> {
    let mut packed = Vec::with_capacity(row_bytes * height);
    for y in 0..height {
        let start = offset + y * pitch;
        let row = bytes.get(start..start + row_bytes).ok_or("a row past the read-back buffer")?;
        packed.extend_from_slice(row);
    }
    Ok(packed)
}

/// A portable float map: `channels` 1 (`Pf`) or 3 (`PF`), little-endian,
/// its rows bottom first; `data` is top first.
pub(crate) fn pfm(width: u32, height: u32, channels: usize, data: &[f32]) -> Vec<u8> {
    let header = format!("{}\n{width} {height}\n-1.0\n", if channels == 1 { "Pf" } else { "PF" });
    let row = width as usize * channels;
    let mut out = Vec::with_capacity(header.len() + data.len() * 4);
    out.extend_from_slice(header.as_bytes());
    for y in (0..height as usize).rev() {
        for v in &data[y * row..(y + 1) * row] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// How texels of a format become floats: bytes a texel, channels written
/// (1 or 3; a fourth, alpha, is dropped, a missing blue is 0).
pub(crate) struct Decoder {
    pub(crate) size: usize,
    pub(crate) channels: usize,
    texel: fn(&[u8], &mut [f32]),
}

impl Decoder {
    pub(crate) fn floats(&self, packed: &[u8]) -> Vec<f32> {
        let mut out = vec![0.0; packed.len() / self.size * self.channels];
        for (texel, o) in packed.chunks_exact(self.size).zip(out.chunks_exact_mut(self.channels)) {
            (self.texel)(texel, o);
        }
        out
    }
}

fn f32_at(b: &[u8], i: usize) -> f32 {
    f32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]])
}

fn f16_at(b: &[u8], i: usize) -> f32 {
    half(u16::from_le_bytes([b[2 * i], b[2 * i + 1]]))
}

pub(crate) fn half(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let man = f32::from(h & 0x3ff);
    match exp {
        0 => sign * man * 2f32.powi(-24),
        31 if man == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        e => sign * (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    }
}

/// An unsigned float of `bits` with a 5-bit exponent and `man_bits` of
/// mantissa (the 11- and 10-bit floats of `R11G11B10_FLOAT`).
pub(crate) fn small_float(bits: u32, man_bits: u32) -> f32 {
    let exp = ((bits >> man_bits) & 0x1f) as i32;
    let man = (bits & ((1 << man_bits) - 1)) as f32;
    let one = (1u32 << man_bits) as f32;
    match exp {
        0 => man / one * 2f32.powi(-14),
        31 if man == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + man / one) * 2f32.powi(e - 15),
    }
}

fn u32_at(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// The decoder of `format`, where it is one of the formats read here.
pub(crate) fn decoder(format: DXGI_FORMAT) -> Option<Decoder> {
    let d = |size, channels, texel| Some(Decoder { size, channels, texel });
    match format {
        DXGI_FORMAT_R32G32B32A32_FLOAT => d(16, 3, |b, o| (0..3).for_each(|i| o[i] = f32_at(b, i))),
        DXGI_FORMAT_R32G32B32_FLOAT => d(12, 3, |b, o| (0..3).for_each(|i| o[i] = f32_at(b, i))),
        DXGI_FORMAT_R16G16B16A16_FLOAT => d(8, 3, |b, o| (0..3).for_each(|i| o[i] = f16_at(b, i))),
        DXGI_FORMAT_R32G32_FLOAT => d(8, 3, |b, o| (0..2).for_each(|i| o[i] = f32_at(b, i))),
        DXGI_FORMAT_R16G16_FLOAT => d(4, 3, |b, o| (0..2).for_each(|i| o[i] = f16_at(b, i))),
        DXGI_FORMAT_R11G11B10_FLOAT => d(4, 3, |b, o| {
            let v = u32_at(b);
            o[0] = small_float(v & 0x7ff, 6);
            o[1] = small_float((v >> 11) & 0x7ff, 6);
            o[2] = small_float(v >> 22, 5);
        }),
        // A depth plane's footprint is typeless: its bits are a float.
        DXGI_FORMAT_R32_FLOAT | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_TYPELESS => d(4, 1, |b, o| o[0] = f32_at(b, 0)),
        DXGI_FORMAT_R16_FLOAT => d(2, 1, |b, o| o[0] = f16_at(b, 0)),
        DXGI_FORMAT_R16_UNORM | DXGI_FORMAT_D16_UNORM => {
            d(2, 1, |b, o| o[0] = f32::from(u16::from_le_bytes([b[0], b[1]])) / 65535.0)
        }
        DXGI_FORMAT_R8_UNORM => d(1, 1, |b, o| o[0] = f32::from(b[0]) / 255.0),
        DXGI_FORMAT_R8G8_UNORM => d(2, 3, |b, o| (0..2).for_each(|i| o[i] = f32::from(b[i]) / 255.0)),
        DXGI_FORMAT_R8G8B8A8_UNORM => d(4, 3, |b, o| (0..3).for_each(|i| o[i] = f32::from(b[i]) / 255.0)),
        DXGI_FORMAT_B8G8R8A8_UNORM => d(4, 3, |b, o| (0..3).for_each(|i| o[i] = f32::from(b[2 - i]) / 255.0)),
        DXGI_FORMAT_R10G10B10A2_UNORM => d(4, 3, |b, o| {
            let v = u32_at(b);
            (0..3).for_each(|i| o[i] = ((v >> (10 * i)) & 0x3ff) as f32 / 1023.0);
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_off_a_count_and_caps_it() {
        for off in [None, Some(""), Some("0"), Some(" off "), Some("no")] {
            assert_eq!(parse_frames(off), (None, None), "{off:?}");
        }
        assert_eq!(parse_frames(Some(" 8 ")), (Some(8), None));
        let (n, warning) = parse_frames(Some("100000"));
        assert_eq!(n, Some(MAX_FRAMES));
        assert!(warning.is_some());
        for bad in ["-3", "lots", "2.5"] {
            let (n, warning) = parse_frames(Some(bad));
            assert_eq!(n, None, "{bad}");
            assert!(warning.is_some(), "{bad}");
        }
    }

    #[test]
    fn the_trigger_is_looked_for_once_a_frame_and_takes_n_frames() {
        let mut arm = Arm::default();
        let mut asked = 0;
        // No file: asked once per frame, never twice in a frame.
        for frame in [1, 1, 2] {
            assert_eq!(arm.step(frame, 3, || { asked += 1; false }), None);
        }
        assert_eq!(asked, 2);
        // The file at frame 3: frames 3, 4 and 5 taken, one dispatch each,
        // and the trigger not asked while they are.
        let mut takes = Vec::new();
        for frame in [3, 3, 4, 5, 6] {
            if let Some(t) = arm.step(frame, 3, || { asked += 1; true }) {
                takes.push((frame, t));
            }
        }
        assert_eq!(
            takes,
            vec![
                (3, Take { session: 1, index: 0, last: false }),
                (4, Take { session: 1, index: 1, last: false }),
                (5, Take { session: 1, index: 2, last: true }),
                (6, Take { session: 2, index: 0, last: false }),
            ]
        );
        // Asked at frame 3 and again at 6, once the first capture was done.
        assert_eq!(asked, 4);
    }

    #[test]
    fn the_trigger_file_is_deleted_once_taken() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join(TRIGGER);
        assert!(!take_trigger(&path));
        std::fs::write(&path, b"").expect("the trigger");
        assert!(take_trigger(&path));
        assert!(!path.exists());
        assert!(!take_trigger(&path));
    }

    #[test]
    fn a_small_picture_is_written_as_pfm_bottom_row_first() {
        // 2x2, three channels: the top row (0, 1), the bottom row (2, 3).
        let data: Vec<f32> = (0..4).flat_map(|p| [p as f32, 0.5, -1.0]).collect();
        let out = pfm(2, 2, 3, &data);
        let header = b"PF\n2 2\n-1.0\n";
        assert_eq!(&out[..header.len()], header);
        let floats: Vec<f32> =
            out[header.len()..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(floats.len(), 12);
        // The bottom row (pixels 2, 3) first.
        assert_eq!(&floats[..6], &[2.0, 0.5, -1.0, 3.0, 0.5, -1.0]);
        assert_eq!(&floats[6..], &[0.0, 0.5, -1.0, 1.0, 0.5, -1.0]);
        // One channel: `Pf`.
        assert!(pfm(1, 1, 1, &[7.0]).starts_with(b"Pf\n1 1\n-1.0\n"));
    }

    #[test]
    fn rows_are_packed_out_of_their_pitch() {
        let mut bytes = vec![0xEEu8; 1024];
        bytes[512..515].copy_from_slice(&[1, 2, 3]);
        bytes[512 + 256..512 + 259].copy_from_slice(&[4, 5, 6]);
        assert_eq!(rows(&bytes, 512, 256, 3, 2).unwrap(), vec![1, 2, 3, 4, 5, 6]);
        // A row past the buffer is an error, not a panic.
        assert!(rows(&bytes[..600], 512, 256, 3, 2).is_err());
    }

    #[test]
    fn the_formats_read_give_their_values() {
        assert_eq!(half(0x3C00), 1.0);
        assert_eq!(half(0xC000), -2.0);
        assert_eq!(half(0x3555), 0.333_251_95);
        assert!(half(0x7C00).is_infinite() && half(0x7E00).is_nan());
        // 1.0 in an 11-bit float: exponent 15, mantissa 0.
        assert_eq!(small_float(15 << 6, 6), 1.0);
        assert_eq!(small_float(16 << 5 | 16, 5), 3.0);
        let rgba16 = decoder(DXGI_FORMAT_R16G16B16A16_FLOAT).unwrap();
        let texel = [0x3C00u16, 0x4000, 0xC000, 0x3C00].iter().flat_map(|h| h.to_le_bytes()).collect::<Vec<_>>();
        assert_eq!((rgba16.size, rgba16.channels), (8, 3));
        assert_eq!(rgba16.floats(&texel), vec![1.0, 2.0, -2.0]);
        let vectors = decoder(DXGI_FORMAT_R16G16_FLOAT).unwrap();
        assert_eq!(vectors.floats(&[0x00, 0x3C, 0x00, 0xBC]), vec![1.0, -1.0, 0.0]);
        let depth = decoder(DXGI_FORMAT_R32_TYPELESS).unwrap();
        assert_eq!(depth.floats(&0.25f32.to_le_bytes()), vec![0.25]);
        let bgra = decoder(DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
        assert_eq!(bgra.floats(&[0, 0, 255, 255]), vec![1.0, 0.0, 0.0]);
        let r11 = decoder(DXGI_FORMAT_R11G11B10_FLOAT).unwrap();
        let one = (15u32 << 6) | (15 << 6) << 11 | (15 << 5) << 22;
        assert_eq!(r11.floats(&one.to_le_bytes()), vec![1.0, 1.0, 1.0]);
        assert!(decoder(DXGI_FORMAT_BC7_UNORM).is_none());
    }

    #[test]
    fn resets_are_counted_by_cause_and_inputs_by_what_changed() {
        let seen = |jitter: [f32; 2], scale: f32, render: u32| Seen { jitter, scale: [scale, scale], render: [render, render] };
        let mut tally = Tally::default();
        tally.note(seen([0.25, -0.25], 1.0, 100), CAUSE_TITLE | CAUSE_NO_HISTORY);
        tally.note(seen([0.25, -0.25], 1.0, 100), 0);
        tally.note(seen([0.75, 0.0], 2.0, 100), CAUSE_GAP);
        tally.note(seen([f32::NAN, 0.0], 2.0, 90), 0);
        let t = tally.take();
        assert_eq!((t.dispatches, t.resets, t.title, t.no_history, t.gap), (4, 2, 1, 1, 1));
        assert_eq!((t.jitter_outside, t.jitter_repeated, t.scale_changed, t.render_changed), (2, 1, 1, 1));
        // Taken: the counts start again, the dispatch before is kept.
        tally.note(seen([f32::NAN, 0.0], 2.0, 90), 0);
        let t = tally.take();
        assert_eq!((t.dispatches, t.resets, t.scale_changed, t.render_changed), (1, 0, 0, 0));
    }

    #[test]
    fn the_frame_json_is_valid_for_values_not_finite() {
        assert_eq!(json_f32(f32::NAN), "null");
        assert_eq!(json_f32(f32::INFINITY), "null");
        assert_eq!(json_pair([0.5, -0.25]), "[0.5, -0.25]");
    }
}
