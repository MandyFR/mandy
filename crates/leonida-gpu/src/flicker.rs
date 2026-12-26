//! How much of the picture blinks, said by numbers, and a switch that takes turns.
//!
//! - `LEONIDA_FLICKER=1`: each picture the title presents is copied back and made small by a thread
//!   of its own: one brightness for each square of 8 pixels. A square blinks where it is brighter
//!   than everything around it in both the picture before and the one after, or darker, with two
//!   others beside it: what moves or fades is not counted, what shows for one picture alone is. A
//!   line of the log every 600 pictures says how many of a thousand squares did.
//! - `LEONIDA_FLICKER_TURNS=<switch>:<pictures>`: that switch is on for so many pictures, then off for as
//!   many, on the same way through the same scene; the line gives the two apart. Only a switch
//!   asked again at each use can take turns ([`turn`]).
//!
//! Unset, each costs the read of a word a picture.
// Adapted from a GPL-3.0-or-later port (docs/credits.md): the idea and the thresholds.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

use crate::barriers::{ACCESS_COPY_SOURCE, bracket, record_textures};
use crate::host::Host;

/// The pixels across a square, and how much brighter or darker than what is around it a square that
/// blinks is, of 255.
const SQUARE: usize = 8;
const LEVEL: u8 = 5;
/// Pictures on their way at once: one more is left out and counted.
const SLOTS: usize = 6;
/// Pictures between two lines, and those left out behind the change of a turn (the ones on their
/// way, and what the title's own smoothing over time keeps of the other side).
const EVERY: usize = 600;
const SETTLE: u64 = 6;

/// A picture made small: a brightness for each square, `wide` a row.
struct Small {
    wide: usize,
    squares: Vec<u8>,
}

/// Where the colours are in a pixel of 32 bits.
#[derive(Clone, Copy)]
enum Pixel {
    Rgba8,
    Bgra8,
    Rgb10,
}

impl Pixel {
    fn of(format: i32) -> Option<Self> {
        Some(match format {
            27..=29 => Self::Rgba8,
            87 | 90 | 91 => Self::Bgra8,
            23 | 24 => Self::Rgb10,
            _ => return None,
        })
    }

    /// Its brightness, 256 times over.
    fn brightness(self, p: u32) -> u32 {
        let [r, g, b] = match self {
            Self::Rgba8 => [p & 255, p >> 8 & 255, p >> 16 & 255],
            Self::Bgra8 => [p >> 16 & 255, p >> 8 & 255, p & 255],
            Self::Rgb10 => [p >> 2 & 255, p >> 12 & 255, p >> 22 & 255],
        };
        54 * r + 183 * g + 19 * b
    }
}

/// `rows` of `width` pixels, `pitch` bytes apart, made small. What is left of a square at the edges
/// is not looked at.
fn small(rows: &[u8], pitch: usize, [width, height]: [usize; 2], pixel: Pixel) -> Small {
    let wide = width / SQUARE;
    let mut squares = Vec::with_capacity(wide * (height / SQUARE));
    let mut sums = vec![0u32; wide];
    for (y, row) in rows.chunks(pitch).take(height / SQUARE * SQUARE).enumerate() {
        for (sum, square) in sums.iter_mut().zip(row.chunks_exact(4 * SQUARE)) {
            let of = |p: &[u8]| pixel.brightness(u32::from_le_bytes([p[0], p[1], p[2], p[3]]));
            *sum += square.chunks_exact(4).map(of).sum::<u32>();
        }
        if y % SQUARE == SQUARE - 1 {
            squares.extend(sums.iter_mut().map(|sum| (std::mem::take(sum) / (256 * (SQUARE * SQUARE) as u32)) as u8));
        }
    }
    Small { wide, squares }
}

impl Small {
    /// The places of the square at `at` and those around it.
    fn around(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        let (x, y, high) = (at % self.wide, at / self.wide, self.squares.len() / self.wide);
        (y.saturating_sub(1)..(y + 2).min(high))
            .flat_map(move |y| (x.saturating_sub(1)..(x + 2).min(self.wide)).map(move |x| y * self.wide + x))
    }

    /// The squares of a thousand that blink in this picture, `before` and `after` the ones beside it;
    /// none where the three are not of one size.
    fn blinks(&self, before: &Small, after: &Small) -> Option<f32> {
        let alike = |other: &Small| (other.wide, other.squares.len()) == (self.wide, self.squares.len());
        if self.squares.is_empty() || !alike(before) || !alike(after) {
            return None;
        }
        let side: Vec<i8> = (0..self.squares.len())
            .map(|at| {
                let beside = || self.around(at).flat_map(|n| [before.squares[n], after.squares[n]]);
                let (low, high) = beside().fold((u8::MAX, 0), |(low, high), v| (low.min(v), high.max(v)));
                let now = self.squares[at];
                i8::from(now > high.saturating_add(LEVEL)) - i8::from(now < low.saturating_sub(LEVEL))
            })
            .collect();
        let together = |at: usize| side[at] != 0 && self.around(at).filter(|&n| side[n] == side[at]).count() >= 3;
        let blinking = (0..side.len()).filter(|&at| together(at)).count();
        Some(1000.0 * blinking as f32 / side.len() as f32)
    }
}

/// `LEONIDA_FLICKER_TURNS`: the switch and the pictures of a turn.
fn turns() -> Option<&'static (String, u64)> {
    static TURNS: OnceLock<Option<(String, u64)>> = OnceLock::new();
    TURNS.get_or_init(|| parse(&std::env::var("LEONIDA_FLICKER_TURNS").ok()?)).as_ref()
}

fn parse(text: &str) -> Option<(String, u64)> {
    let (switch, pictures) = text.trim().split_once(':')?;
    let pictures = pictures.trim().parse().ok().filter(|&n| n > SETTLE + 2)?;
    (!switch.trim().is_empty()).then(|| (switch.trim().to_owned(), pictures))
}

/// The number of the picture the title makes now.
static NOW: AtomicU64 = AtomicU64::new(0);

/// Whether `switch` is on for the picture the title makes now, where it is the one that takes turns;
/// its own variable says nothing then.
pub(crate) fn turn(switch: &str) -> Option<bool> {
    let (taking, pictures) = turns()?;
    (taking == switch).then(|| on_at(NOW.load(Ordering::Relaxed), *pictures))
}

/// The odd turns are off.
fn on_at(picture: u64, pictures: u64) -> bool {
    picture / pictures % 2 == 0
}

/// The side a picture counts for, of turns of `pictures`: none for the first ones of a turn and its
/// last, beside which the other side shows.
fn side(picture: u64, pictures: u64) -> Option<bool> {
    let into = picture % pictures;
    (into >= SETTLE && into + 1 < pictures).then(|| on_at(picture, pictures))
}

/// The squares that blinked, picture by picture (what of a thousand, the picture's number).
#[derive(Default)]
struct Tally(Vec<(f32, u64)>);

impl Tally {
    fn text(&self) -> String {
        let mut all = self.0.clone();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some(&(worst, picture)) = all.last() else {
            return "no picture yet".to_owned();
        };
        let at = |part: usize| all[(all.len() * part / 1000).min(all.len() - 1)].0;
        let mean = all.iter().map(|v| v.0).sum::<f32>() / all.len() as f32;
        format!(
            "{} pictures, squares that blink of a thousand: mean {mean:.3}, median {:.3}, p99 {:.3}, worst {worst:.3} (picture {picture})",
            all.len(),
            at(500),
            at(990)
        )
    }
}

/// What the thread has seen.
#[derive(Default)]
struct Seen {
    last: VecDeque<(u64, Small)>,
    /// Off, then on; without turns all are on.
    sides: [Tally; 2],
    since: usize,
}

impl Seen {
    /// Picture number `picture`; a line where one is due.
    fn picture(&mut self, picture: u64, small: Small, turns: Option<&(String, u64)>) -> Option<String> {
        self.last.push_back((picture, small));
        if self.last.len() > 3 {
            self.last.pop_front();
        }
        self.since += 1;
        if let [(a, before), (b, now), (c, after)] = &*self.last.make_contiguous()
            && (a + 1, b + 1) == (*b, *c)
            && let Some(on) = turns.map_or(Some(true), |t| side(*b, t.1))
            && let Some(blinks) = now.blinks(before, after)
        {
            self.sides[usize::from(on)].0.push((blinks, *b));
        }
        if self.since < EVERY {
            return None;
        }
        self.since = 0;
        Some(match turns {
            None => self.sides[1].text(),
            Some((switch, _)) => format!("with {switch} on: {}; off: {}", self.sides[1].text(), self.sides[0].text()),
        })
    }
}

/// A picture's way to the thread, used again once it is read.
struct Slot {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    /// The fence's value behind its copy.
    value: u64,
    buffer: Option<(ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u64)>,
    picture: u64,
}

// SAFETY: host objects without a thread of their own, and plain values; one thread has a slot at a
// time.
unsafe impl Send for Slot {}

/// The presents' side.
struct Watch {
    fence: ID3D12Fence,
    sent: u64,
    free: Receiver<Slot>,
    to_read: Sender<Slot>,
    left_out: u64,
}

/// Copies back the picture `shown` that the title presents as its number `picture`, for the thread.
/// Nothing without `LEONIDA_FLICKER=1`.
pub(crate) fn presented(host: &Host, shown: &crate::resource::HostTexture, picture: u64) {
    static ON: OnceLock<bool> = OnceLock::new();
    static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
    NOW.store(picture + 1, Ordering::Relaxed);
    if !*ON.get_or_init(|| leonida_core::switch::on("LEONIDA_FLICKER")) {
        return;
    }
    let mut watch = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    if watch.is_none() {
        *watch = Watch::start(host).inspect_err(|e| tracing::warn!(error = %e, "LEONIDA_FLICKER: nothing is counted")).ok();
    }
    let Some(watch) = watch.as_mut() else { return };
    let Ok(mut slot) = watch.free.try_recv() else {
        watch.left_out += 1;
        if watch.left_out.is_power_of_two() {
            tracing::info!(pictures = watch.left_out, "LEONIDA_FLICKER: pictures left out, the ones before them not read yet");
        }
        return;
    };
    slot.picture = picture;
    slot.value = watch.sent + 1;
    match slot.copy(host, shown, &watch.fence) {
        Ok(()) => watch.sent += 1,
        // (Taken as read: the thread waits for a value the fence has.)
        Err(e) => {
            tracing::warn!(error = %e, "LEONIDA_FLICKER: a picture was not copied");
            (slot.value, slot.buffer) = (0, None);
        }
    }
    let _ = watch.to_read.send(slot);
}

impl Watch {
    fn start(host: &Host) -> windows::core::Result<Self> {
        let (to_read, reads) = channel::<Slot>();
        let (give_back, free) = channel();
        // SAFETY: plain object creation.
        let fence: ID3D12Fence = unsafe { host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE)? };
        for _ in 0..SLOTS {
            // SAFETY: as above.
            let slot = unsafe {
                let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list: ID3D12GraphicsCommandList =
                    host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                list.Close()?;
                Slot { allocator, list, value: 0, buffer: None, picture: 0 }
            };
            let _ = give_back.send(slot);
        }
        let done = Done(fence.clone());
        let read = move || {
            let done = done;
            let mut seen = Seen::default();
            for slot in reads {
                done.wait(slot.value);
                if let Some(line) = slot.small().and_then(|small| seen.picture(slot.picture, small, turns())) {
                    tracing::info!("flicker: {line}");
                }
                if give_back.send(slot).is_err() {
                    break;
                }
            }
        };
        let thread = std::thread::Builder::new().name("leonida-flicker".into()).spawn(read);
        thread.map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string()))?;
        tracing::info!("LEONIDA_FLICKER: a line every {EVERY} pictures; turns: {:?}", turns());
        Ok(Self { fence, sent: 0, free, to_read, left_out: 0 })
    }
}

/// The fence on the thread's side.
struct Done(ID3D12Fence);

// SAFETY: a fence is used from any thread.
unsafe impl Send for Done {}

impl Done {
    fn wait(&self, value: u64) {
        // SAFETY: our fence (a removed device's reads as done).
        while unsafe { self.0.GetCompletedValue() } < value {
            std::thread::sleep(std::time::Duration::from_micros(500));
        }
    }
}

impl Slot {
    /// Records and sends the copy of `shown` into the slot's buffer, made anew where its size changed.
    fn copy(&mut self, host: &Host, shown: &crate::resource::HostTexture, fence: &ID3D12Fence) -> windows::core::Result<()> {
        // SAFETY: a live texture; the slot's last run has finished (the thread gave it back); the
        // list is closed before it runs.
        unsafe {
            let desc = shown.texture.GetDesc();
            let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
            let mut bytes = 0;
            host.device.GetCopyableFootprints(&desc, 0, 1, 0, Some(&mut footprint), None, None, Some(&mut bytes));
            if self.buffer.as_ref().is_none_or(|b| b.2 != bytes) {
                self.buffer = Some((buffer(host, bytes)?, footprint, bytes));
            }
            let Some((buffer, kept, _)) = self.buffer.as_mut() else { return Ok(()) };
            *kept = footprint;
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
            let (there, back) = bracket(shown, ACCESS_COPY_SOURCE);
            record_textures(&self.list, &there);
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(buffer),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&shown.texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            self.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            record_textures(&self.list, &back);
            self.list.Close()?;
        }
        host.run_own(&self.list, fence, self.value)
    }

    /// The picture its buffer holds, made small; none of a format not known here.
    fn small(&self) -> Option<Small> {
        let (buffer, footprint, bytes) = self.buffer.as_ref()?;
        let f = footprint.Footprint;
        let pixel = Pixel::of(f.Format.0)?;
        let mut data = std::ptr::null_mut();
        // SAFETY: the copy has run ([`Done::wait`]); the mapping spans the buffer's bytes.
        unsafe {
            buffer.Map(0, None, Some(&mut data)).ok()?;
            let rows = std::slice::from_raw_parts(data.cast::<u8>(), *bytes as usize);
            let small = small(rows, f.RowPitch as usize, [f.Width as usize, f.Height as usize], pixel);
            buffer.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            Some(small)
        }
    }
}

/// A buffer of `bytes` the CPU reads.
fn buffer(host: &Host, bytes: u64) -> windows::core::Result<ID3D12Resource> {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation.
    unsafe {
        host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut made)?;
    }
    let made = made.ok_or_else(windows::core::Error::empty)?;
    crate::hostmem::committed(crate::hostmem::Pool::Diagnostics, &heap, &made);
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: usize = 20;

    /// A picture of 20 x 12 squares, all `level`, but for those `lit` names (x, y).
    fn picture(level: u8, lit: &[(usize, usize)], to: u8) -> Small {
        let mut squares = vec![level; WIDE * 12];
        lit.iter().for_each(|&(x, y)| squares[y * WIDE + x] = to);
        Small { wide: WIDE, squares }
    }

    #[test]
    fn a_picture_is_made_small_square_by_square() {
        // 17 x 9 pixels, 80 bytes a row: two squares, the rest at the edges left out.
        let made = |word: fn(usize) -> u32, pixel| {
            let row = |_| (0..20).flat_map(move |x| word(x).to_le_bytes());
            small(&(0..9).flat_map(row).collect::<Vec<u8>>(), 80, [17, 9], pixel)
        };
        let white = made(|x| if x < 8 { 0x00FF_FFFF } else { 0 }, Pixel::Rgba8);
        assert_eq!((white.wide, white.squares), (2, vec![255, 0]));
        // Red alone, where each format has it.
        let red = 54 * 255 / 256;
        assert_eq!(made(|_| 0xFF, Pixel::Rgba8).squares, [red as u8; 2]);
        assert_eq!(made(|_| 0xFF_0000, Pixel::Bgra8).squares, [red as u8; 2]);
        assert_eq!(made(|_| 0x3FF, Pixel::Rgb10).squares, [red as u8; 2]);
        assert!(Pixel::of(24).is_some() && Pixel::of(10).is_none(), "no half floats");
    }

    #[test]
    fn what_shows_for_one_picture_alone_blinks() {
        let three = [(5, 5), (6, 5), (5, 6)];
        let still = picture(40, &[], 0);
        let of = 1000.0 * 3.0 / 240.0;
        assert_eq!(picture(40, &three, 90).blinks(&still, &still), Some(of), "brighter");
        assert_eq!(picture(40, &three, 10).blinks(&still, &still), Some(of), "darker");
        assert_eq!(picture(40, &three, 45).blinks(&still, &still), Some(0.0), "by too little");
        assert_eq!(picture(40, &three[..2], 90).blinks(&still, &still), Some(0.0), "a speck");
        // What comes, goes or moves on by a square does not.
        let lit = picture(40, &three, 90);
        assert_eq!((lit.blinks(&still, &lit), lit.blinks(&lit, &still)), (Some(0.0), Some(0.0)));
        let moved = |by: usize| picture(40, &three.map(|(x, y)| (x + by, y)), 90);
        assert_eq!(moved(1).blinks(&moved(0), &moved(2)), Some(0.0));
        assert_eq!(lit.blinks(&still, &Small { wide: 10, squares: vec![40; 240] }), None, "another size");
    }

    #[test]
    fn a_switch_takes_turns_and_each_side_is_counted_apart() {
        assert_eq!(parse(" LEONIDA_X : 30 "), Some(("LEONIDA_X".to_owned(), 30)));
        for bad in ["", "LEONIDA_X", ":30", "LEONIDA_X:0", "LEONIDA_X:8", "LEONIDA_X:x"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!([0, 29, 30, 59, 60].map(|n| on_at(n, 30)), [true, true, false, false, true]);
        assert_eq!([5, 6, 28, 29, 30, 36].map(|n| side(n, 30)), [None, Some(true), Some(true), None, None, Some(false)]);

        // Three squares blink every other picture of the turns that are on.
        let turns = ("LEONIDA_X".to_owned(), 30);
        let mut seen = Seen::default();
        let show = |n: u64| picture(40, &[(5, 5), (6, 5), (5, 6)][..if on_at(n, 30) && n % 2 == 0 { 3 } else { 0 }], 90);
        let lines: Vec<String> = (0..600).filter_map(|n| seen.picture(n, show(n), Some(&turns))).collect();
        assert_eq!(lines.len(), 1);
        let (on, off) = lines[0].strip_prefix("with LEONIDA_X on: ").and_then(|l| l.split_once("; off: ")).expect("both sides");
        assert!(on.starts_with("230 pictures") && on.contains("worst 12.500"), "{on}");
        assert!(off.starts_with("230 pictures") && off.contains("mean 0.000") && off.contains("worst 0.000"), "{off}");
        // A picture left out: the ones beside it have no neighbour.
        let mut seen = Seen::default();
        for n in [0, 1, 3, 4] {
            assert!(seen.picture(n, show(n), None).is_none());
        }
        assert!(seen.sides[1].0.is_empty());
    }
}
